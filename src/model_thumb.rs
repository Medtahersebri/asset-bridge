use crate::connectors::bridge_home_dir;
use crate::normalize_path;
use image::{DynamicImage, Rgb, RgbImage};
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

const THUMB_SIZE: u32 = 256;
const MAX_MODEL_BYTES: u64 = 10 * 1024 * 1024;
const MAX_VERTICES: usize = 200_000;
const MAX_FACES: usize = 50_000;

#[derive(Clone, Copy, Debug, Default)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }

    fn normalize(self) -> Self {
        let l = self.len();
        if l > 1e-8 {
            Self::new(self.x / l, self.y / l, self.z / l)
        } else {
            Self::new(0.0, 0.0, 1.0)
        }
    }
}

struct MeshData {
    vertices: Vec<Vec3>,
    faces: Vec<[usize; 3]>,
}

fn parse_obj(path: &Path) -> io::Result<MeshData> {
    let file = fs::File::open(path)?;
    let reader = BufReader::new(file);
    let mut vertices = Vec::new();
    let mut faces = Vec::new();

    for line_res in reader.lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("v ") {
            if vertices.len() >= MAX_VERTICES {
                continue;
            }
            let mut parts = rest.split_whitespace();
            if let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next())
                && let (Ok(x), Ok(y), Ok(z)) = (xs.parse::<f32>(), ys.parse::<f32>(), zs.parse::<f32>())
                && x.is_finite()
                && y.is_finite()
                && z.is_finite()
            {
                vertices.push(Vec3::new(x, y, z));
            }
        } else if let Some(rest) = trimmed.strip_prefix("f ") {
            if faces.len() >= MAX_FACES {
                break;
            }
            let vcount = vertices.len() as isize;
            if vcount == 0 {
                continue;
            }
            let mut poly = Vec::with_capacity(4);
            for tok in rest.split_whitespace() {
                let idx_str = tok.split('/').next().unwrap_or("");
                if let Ok(raw) = idx_str.parse::<isize>() {
                    let resolved = if raw > 0 {
                        raw - 1
                    } else if raw < 0 {
                        vcount + raw
                    } else {
                        continue;
                    };
                    if resolved >= 0 && (resolved as usize) < vertices.len() {
                        poly.push(resolved as usize);
                    }
                }
            }
            if poly.len() >= 3 {
                for i in 1..(poly.len() - 1) {
                    if faces.len() >= MAX_FACES {
                        break;
                    }
                    faces.push([poly[0], poly[i], poly[i + 1]]);
                }
            }
        }
    }

    Ok(MeshData { vertices, faces })
}

fn parse_stl(path: &Path) -> io::Result<MeshData> {
    let bytes = fs::read(path)?;
    if bytes.len() < 15 {
        return Ok(MeshData {
            vertices: Vec::new(),
            faces: Vec::new(),
        });
    }

    let is_binary = if bytes.len() >= 84 {
        let tri_count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        let expected = 84usize.saturating_add(tri_count.saturating_mul(50));
        expected == bytes.len() || !bytes.starts_with(b"solid")
    } else {
        false
    };

    let mut vertices = Vec::new();
    let mut faces = Vec::new();

    if is_binary && bytes.len() >= 84 {
        let tri_count = (u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize)
            .min(MAX_FACES);
        let available = (bytes.len() - 84) / 50;
        let count = tri_count.min(available);
        vertices.reserve(count * 3);
        faces.reserve(count);

        for i in 0..count {
            let base = 84 + i * 50 + 12; // skip 12-byte normal
            let mut tri_idx = [0usize; 3];
            let mut valid = true;
            for (k, slot) in tri_idx.iter_mut().enumerate() {
                let off = base + k * 12;
                let x = f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
                let y = f32::from_le_bytes([bytes[off + 4], bytes[off + 5], bytes[off + 6], bytes[off + 7]]);
                let z = f32::from_le_bytes([bytes[off + 8], bytes[off + 9], bytes[off + 10], bytes[off + 11]]);
                if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                    valid = false;
                    break;
                }
                *slot = vertices.len();
                vertices.push(Vec3::new(x, y, z));
            }
            if valid {
                faces.push(tri_idx);
            }
        }
        return Ok(MeshData { vertices, faces });
    }

    // ASCII STL
    let text = String::from_utf8_lossy(&bytes);
    let mut tri_verts = Vec::with_capacity(3);
    for line in text.lines() {
        if faces.len() >= MAX_FACES {
            break;
        }
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("vertex ") {
            let mut parts = rest.split_whitespace();
            if let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next())
                && let (Ok(x), Ok(y), Ok(z)) = (xs.parse::<f32>(), ys.parse::<f32>(), zs.parse::<f32>())
                && x.is_finite()
                && y.is_finite()
                && z.is_finite()
            {
                let idx = vertices.len();
                vertices.push(Vec3::new(x, y, z));
                tri_verts.push(idx);
                if tri_verts.len() == 3 {
                    faces.push([tri_verts[0], tri_verts[1], tri_verts[2]]);
                    tri_verts.clear();
                }
            }
        }
    }

    Ok(MeshData { vertices, faces })
}

fn push_box_mesh(min: Vec3, max: Vec3, vertices: &mut Vec<Vec3>, faces: &mut Vec<[usize; 3]>) {
    let base = vertices.len();
    vertices.extend_from_slice(&[
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(max.x, max.y, max.z),
        Vec3::new(min.x, max.y, max.z),
    ]);
    let box_tris = [
        [0, 1, 2], [0, 2, 3],
        [4, 6, 5], [4, 7, 6],
        [0, 4, 5], [0, 5, 1],
        [1, 5, 6], [1, 6, 2],
        [2, 6, 7], [2, 7, 3],
        [3, 7, 4], [3, 4, 0],
    ];
    for t in box_tris {
        faces.push([base + t[0], base + t[1], base + t[2]]);
    }
}

fn parse_glb(path: &Path) -> io::Result<MeshData> {
    let mut file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if bytes.len() < 20 {
        return Ok(MeshData {
            vertices: Vec::new(),
            faces: Vec::new(),
        });
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if magic != 0x46546C67 {
        return Ok(MeshData {
            vertices: Vec::new(),
            faces: Vec::new(),
        });
    }

    let mut pos = 12usize;
    let mut json_slice: Option<&[u8]> = None;
    let mut bin_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_len = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        let chunk_type = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]);
        pos += 8;
        if pos + chunk_len > bytes.len() {
            break;
        }
        if chunk_type == 0x4E4F534A && json_slice.is_none() {
            json_slice = Some(&bytes[pos..pos + chunk_len]);
        } else if chunk_type == 0x004E4942 && bin_slice.is_none() {
            bin_slice = Some(&bytes[pos..pos + chunk_len]);
        }
        pos += chunk_len;
    }

    let Some(json_bytes) = json_slice else {
        return Ok(MeshData {
            vertices: Vec::new(),
            faces: Vec::new(),
        });
    };
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(json_bytes) else {
        return Ok(MeshData {
            vertices: Vec::new(),
            faces: Vec::new(),
        });
    };

    let accessors = doc.get("accessors").and_then(|v| v.as_array());
    let buffer_views = doc.get("bufferViews").and_then(|v| v.as_array());
    let meshes = doc.get("meshes").and_then(|v| v.as_array());

    let mut vertices = Vec::new();
    let mut faces = Vec::new();

    if let (Some(accessors), Some(buffer_views), Some(meshes), Some(bin)) =
        (accessors, buffer_views, meshes, bin_slice)
    {
        for mesh in meshes {
            let Some(prims) = mesh.get("primitives").and_then(|v| v.as_array()) else {
                continue;
            };
            for prim in prims {
                if faces.len() >= MAX_FACES || vertices.len() >= MAX_VERTICES {
                    break;
                }
                let Some(pos_acc_idx) = prim
                    .get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(|v| v.as_u64())
                    .map(|i| i as usize)
                else {
                    continue;
                };
                let Some(pos_acc) = accessors.get(pos_acc_idx) else {
                    continue;
                };
                let comp_type = pos_acc.get("componentType").and_then(|v| v.as_u64()).unwrap_or(0);
                let acc_type = pos_acc.get("type").and_then(|v| v.as_str()).unwrap_or("");
                let count = pos_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let Some(bv_idx) = pos_acc.get("bufferView").and_then(|v| v.as_u64()).map(|i| i as usize) else {
                    continue;
                };
                let Some(bv) = buffer_views.get(bv_idx) else {
                    continue;
                };
                if comp_type != 5126 || acc_type != "VEC3" || count == 0 {
                    continue;
                }

                let bv_off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let acc_off = pos_acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let stride = bv
                    .get("byteStride")
                    .and_then(|v| v.as_u64())
                    .map(|s| s as usize)
                    .unwrap_or(12)
                    .max(12);
                let start = bv_off + acc_off;
                let base_v = vertices.len();
                let max_read = count.min(MAX_VERTICES.saturating_sub(base_v));

                for i in 0..max_read {
                    let off = start + i * stride;
                    if off + 12 > bin.len() {
                        break;
                    }
                    let x = f32::from_le_bytes([bin[off], bin[off + 1], bin[off + 2], bin[off + 3]]);
                    let y = f32::from_le_bytes([bin[off + 4], bin[off + 5], bin[off + 6], bin[off + 7]]);
                    let z = f32::from_le_bytes([bin[off + 8], bin[off + 9], bin[off + 10], bin[off + 11]]);
                    if x.is_finite() && y.is_finite() && z.is_finite() {
                        vertices.push(Vec3::new(x, y, z));
                    } else {
                        vertices.push(Vec3::default());
                    }
                }
                let local_v_count = vertices.len() - base_v;
                if local_v_count < 3 {
                    continue;
                }

                if let Some(idx_acc_idx) = prim.get("indices").and_then(|v| v.as_u64()).map(|i| i as usize)
                    && let Some(idx_acc) = accessors.get(idx_acc_idx)
                    && let Some(idx_bv_idx) = idx_acc.get("bufferView").and_then(|v| v.as_u64()).map(|i| i as usize)
                    && let Some(idx_bv) = buffer_views.get(idx_bv_idx)
                {
                    let idx_comp = idx_acc.get("componentType").and_then(|v| v.as_u64()).unwrap_or(0);
                    let idx_count = idx_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let idx_start = idx_bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize
                        + idx_acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let tri_total = (idx_count / 3).min(MAX_FACES.saturating_sub(faces.len()));

                    for t in 0..tri_total {
                        let read_idx = |k: usize| -> Option<usize> {
                            let i = t * 3 + k;
                            match idx_comp {
                                5123 => {
                                    let o = idx_start + i * 2;
                                    if o + 2 <= bin.len() {
                                        Some(u16::from_le_bytes([bin[o], bin[o + 1]]) as usize)
                                    } else {
                                        None
                                    }
                                }
                                5125 => {
                                    let o = idx_start + i * 4;
                                    if o + 4 <= bin.len() {
                                        Some(u32::from_le_bytes([bin[o], bin[o + 1], bin[o + 2], bin[o + 3]]) as usize)
                                    } else {
                                        None
                                    }
                                }
                                5121 => bin.get(idx_start + i).map(|&b| b as usize),
                                _ => None,
                            }
                        };
                        if let (Some(a), Some(b), Some(c)) = (read_idx(0), read_idx(1), read_idx(2))
                            && a < local_v_count
                            && b < local_v_count
                            && c < local_v_count
                        {
                            faces.push([base_v + a, base_v + b, base_v + c]);
                        }
                    }
                } else {
                    // Non-indexed triangle list
                    let tri_total = (local_v_count / 3).min(MAX_FACES.saturating_sub(faces.len()));
                    for t in 0..tri_total {
                        faces.push([base_v + t * 3, base_v + t * 3 + 1, base_v + t * 3 + 2]);
                    }
                }
            }
        }
    }

    // Fallback: if no triangles extracted, render bounding boxes from POSITION min/max
    if faces.is_empty()
        && let Some(accessors) = doc.get("accessors").and_then(|v| v.as_array())
        && let Some(meshes) = doc.get("meshes").and_then(|v| v.as_array())
    {
        for mesh in meshes {
            let Some(prims) = mesh.get("primitives").and_then(|v| v.as_array()) else {
                continue;
            };
            for prim in prims {
                let Some(pos_idx) = prim
                    .get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(|v| v.as_u64())
                    .map(|i| i as usize)
                else {
                    continue;
                };
                if let Some(acc) = accessors.get(pos_idx)
                    && let (Some(min_arr), Some(max_arr)) = (
                        acc.get("min").and_then(|v| v.as_array()),
                        acc.get("max").and_then(|v| v.as_array()),
                    )
                    && min_arr.len() == 3
                    && max_arr.len() == 3
                {
                    let min = Vec3::new(
                        min_arr[0].as_f64().unwrap_or(0.0) as f32,
                        min_arr[1].as_f64().unwrap_or(0.0) as f32,
                        min_arr[2].as_f64().unwrap_or(0.0) as f32,
                    );
                    let max = Vec3::new(
                        max_arr[0].as_f64().unwrap_or(0.0) as f32,
                        max_arr[1].as_f64().unwrap_or(0.0) as f32,
                        max_arr[2].as_f64().unwrap_or(0.0) as f32,
                    );
                    push_box_mesh(min, max, &mut vertices, &mut faces);
                }
            }
        }
    }

    Ok(MeshData { vertices, faces })
}

fn rotate_isometric(v: Vec3) -> Vec3 {
    // Yaw 45 deg around Y, then pitch ~35.264 deg around X
    let yaw = std::f32::consts::FRAC_PI_4;
    let pitch = (1.0_f32 / 2.0_f32.sqrt()).atan();
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();

    let x1 = v.x * cy + v.z * sy;
    let y1 = v.y;
    let z1 = -v.x * sy + v.z * cy;

    let x2 = x1;
    let y2 = y1 * cp - z1 * sp;
    let z2 = y1 * sp + z1 * cp;

    Vec3::new(x2, y2, z2)
}

fn render_mesh_to_png(mesh: &MeshData, out_png: &Path) -> io::Result<bool> {
    if mesh.vertices.is_empty() || mesh.faces.is_empty() {
        return Ok(false);
    }

    let mut min_v = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut max_v = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for v in &mesh.vertices {
        min_v.x = min_v.x.min(v.x);
        min_v.y = min_v.y.min(v.y);
        min_v.z = min_v.z.min(v.z);
        max_v.x = max_v.x.max(v.x);
        max_v.y = max_v.y.max(v.y);
        max_v.z = max_v.z.max(v.z);
    }

    let center = Vec3::new(
        (min_v.x + max_v.x) * 0.5,
        (min_v.y + max_v.y) * 0.5,
        (min_v.z + max_v.z) * 0.5,
    );
    let diag = max_v.sub(min_v).len();
    if !diag.is_finite() || diag < 1e-6 {
        return Ok(false);
    }

    let mut proj_min_x = f32::INFINITY;
    let mut proj_max_x = f32::NEG_INFINITY;
    let mut proj_min_y = f32::INFINITY;
    let mut proj_max_y = f32::NEG_INFINITY;

    let rotated: Vec<Vec3> = mesh
        .vertices
        .iter()
        .map(|v| {
            let r = rotate_isometric(v.sub(center));
            proj_min_x = proj_min_x.min(r.x);
            proj_max_x = proj_max_x.max(r.x);
            proj_min_y = proj_min_y.min(r.y);
            proj_max_y = proj_max_y.max(r.y);
            r
        })
        .collect();

    let span_x = (proj_max_x - proj_min_x).max(1e-5);
    let span_y = (proj_max_y - proj_min_y).max(1e-5);
    let span = span_x.max(span_y);
    let size_f = THUMB_SIZE as f32;
    let scale = (size_f * 0.74) / span;
    let cx = (proj_min_x + proj_max_x) * 0.5;
    let cy = (proj_min_y + proj_max_y) * 0.5;

    let screen_pts: Vec<Vec3> = rotated
        .into_iter()
        .map(|r| {
            Vec3::new(
                size_f * 0.5 + (r.x - cx) * scale,
                size_f * 0.5 - (r.y - cy) * scale,
                r.z,
            )
        })
        .collect();

    let mut img = RgbImage::new(THUMB_SIZE, THUMB_SIZE);
    for y in 0..THUMB_SIZE {
        let t = y as f32 / (THUMB_SIZE - 1) as f32;
        let r = (18.0 * (1.0 - t) + 11.0 * t) as u8;
        let g = (21.0 * (1.0 - t) + 13.0 * t) as u8;
        let b = (28.0 * (1.0 - t) + 18.0 * t) as u8;
        for x in 0..THUMB_SIZE {
            img.put_pixel(x, y, Rgb([r, g, b]));
        }
    }

    let mut zbuf = vec![f32::NEG_INFINITY; (THUMB_SIZE * THUMB_SIZE) as usize];
    let key_light = Vec3::new(0.45, 0.75, 0.50).normalize();
    let rim_light = Vec3::new(-0.6, -0.2, 0.75).normalize();

    for &[i0, i1, i2] in &mesh.faces {
        let p0 = screen_pts[i0];
        let p1 = screen_pts[i1];
        let p2 = screen_pts[i2];

        let min_x = p0.x.min(p1.x).min(p2.x).floor().max(0.0) as i32;
        let max_x = p0.x.max(p1.x).max(p2.x).ceil().min(size_f - 1.0) as i32;
        let min_y = p0.y.min(p1.y).min(p2.y).floor().max(0.0) as i32;
        let max_y = p0.y.max(p1.y).max(p2.y).ceil().min(size_f - 1.0) as i32;
        if min_x > max_x || min_y > max_y {
            continue;
        }

        let area = (p1.x - p0.x) * (p2.y - p0.y) - (p2.x - p0.x) * (p1.y - p0.y);
        if area.abs() < 1e-4 {
            continue;
        }

        // Compute normal in view space (screen Y is flipped relative to rotated Y)
        let v0 = Vec3::new(p0.x, -p0.y, p0.z);
        let v1 = Vec3::new(p1.x, -p1.y, p1.z);
        let v2 = Vec3::new(p2.x, -p2.y, p2.z);
        let n = v1.sub(v0).cross(v2.sub(v0)).normalize();

        let ndotl_key = n.dot(key_light).abs();
        let ndotl_rim = n.dot(rim_light).abs();
        let lit = (0.20 + 0.68 * ndotl_key + 0.16 * ndotl_rim).min(1.0);

        let cr = (42.0 + 178.0 * lit).clamp(0.0, 255.0) as u8;
        let cg = (48.0 + 182.0 * lit).clamp(0.0, 255.0) as u8;
        let cb = (60.0 + 184.0 * lit).clamp(0.0, 255.0) as u8;

        let inv_area = 1.0 / area;
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((p1.x - px) * (p2.y - py) - (p2.x - px) * (p1.y - py)) * inv_area;
                let w1 = ((p2.x - px) * (p0.y - py) - (p0.x - px) * (p2.y - py)) * inv_area;
                let w2 = 1.0 - w0 - w1;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let z = w0 * p0.z + w1 * p1.z + w2 * p2.z;
                    let idx = (y as u32 * THUMB_SIZE + x as u32) as usize;
                    if z > zbuf[idx] {
                        zbuf[idx] = z;
                        img.put_pixel(x as u32, y as u32, Rgb([cr, cg, cb]));
                    }
                }
            }
        }
    }

    if let Some(parent) = out_png.parent() {
        fs::create_dir_all(parent)?;
    }
    DynamicImage::ImageRgb8(img)
        .save(out_png)
        .map_err(|e| io::Error::other(format!("Failed to save 3D thumbnail: {e}")))?;
    Ok(true)
}

/// Render a 256x256 dark-background isometric shaded PNG thumbnail for `.obj`, `.stl`, or `.glb` meshes.
/// Skips files larger than 10 MB and caps parsing at 50k faces.
pub fn generate_model_thumbnail(mesh_path: &Path, out_png: &Path) -> io::Result<bool> {
    let meta = fs::metadata(mesh_path)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_MODEL_BYTES {
        return Ok(false);
    }

    let ext = mesh_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    let mesh = match ext.as_str() {
        "obj" => parse_obj(mesh_path)?,
        "stl" => parse_stl(mesh_path)?,
        "glb" => parse_glb(mesh_path)?,
        _ => return Ok(false),
    };

    render_mesh_to_png(&mesh, out_png)
}

/// Ensure a 3D model preview PNG exists in `~/.asset_bridge/previews/<item_id>.png` and return its normalized path.
pub fn ensure_model_preview(mesh_path: &Path, item_id: &str) -> Option<String> {
    let ext = mesh_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "obj" | "stl" | "glb") {
        return None;
    }
    let out_path = bridge_home_dir()
        .join("previews")
        .join(format!("{item_id}.png"));
    if out_path.is_file() {
        return Some(normalize_path(&out_path));
    }
    match generate_model_thumbnail(mesh_path, &out_path) {
        Ok(true) => Some(normalize_path(&out_path)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "asset_bridge_model_thumb_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_obj_thumbnail_renders_valid_png() {
        let dir = unique_tmp_dir("obj");
        let obj_path = dir.join("cube.obj");
        let out_png = dir.join("previews").join("cube.png");

        let obj_src = "\
v -1.0 -1.0  1.0
v  1.0 -1.0  1.0
v  1.0  1.0  1.0
v -1.0  1.0  1.0
v -1.0 -1.0 -1.0
v  1.0 -1.0 -1.0
v  1.0  1.0 -1.0
v -1.0  1.0 -1.0
f 1 2 3 4
f 5 8 7 6
f 1 5 6 2
f 2 6 7 3
f 3 7 8 4
f 4 8 5 1
";
        fs::write(&obj_path, obj_src).unwrap();

        let rendered = generate_model_thumbnail(&obj_path, &out_png).unwrap();
        assert!(rendered);
        assert!(out_png.is_file());
        let bytes = fs::read(&out_png).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n");

        let img = image::open(&out_png).unwrap();
        assert_eq!(img.width(), 256);
        assert_eq!(img.height(), 256);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_stl_binary_and_ascii_thumbnails_render_valid_pngs() {
        let dir = unique_tmp_dir("stl");

        // Binary STL (1 triangle)
        let bin_stl = dir.join("tri_bin.stl");
        let bin_png = dir.join("tri_bin.png");
        let mut buf = vec![0u8; 80];
        buf.extend_from_slice(&1u32.to_le_bytes());
        // normal
        buf.extend_from_slice(&0.0f32.to_le_bytes());
        buf.extend_from_slice(&0.0f32.to_le_bytes());
        buf.extend_from_slice(&1.0f32.to_le_bytes());
        // v1, v2, v3
        for (x, y, z) in [(0.0f32, 0.0f32, 0.0f32), (2.0, 0.0, 0.0), (1.0, 2.0, 1.0)] {
            buf.extend_from_slice(&x.to_le_bytes());
            buf.extend_from_slice(&y.to_le_bytes());
            buf.extend_from_slice(&z.to_le_bytes());
        }
        buf.extend_from_slice(&0u16.to_le_bytes());
        fs::write(&bin_stl, &buf).unwrap();

        assert!(generate_model_thumbnail(&bin_stl, &bin_png).unwrap());
        let bin_bytes = fs::read(&bin_png).unwrap();
        assert_eq!(&bin_bytes[0..8], b"\x89PNG\r\n\x1a\n");

        // ASCII STL (1 triangle)
        let ascii_stl = dir.join("tri_ascii.stl");
        let ascii_png = dir.join("tri_ascii.png");
        let ascii_src = "\
solid tetra
  facet normal 0 0 1
    outer loop
      vertex 0 0 0
      vertex 1 0 0
      vertex 0 1 1
    endloop
  endfacet
endsolid tetra
";
        fs::write(&ascii_stl, ascii_src).unwrap();

        assert!(generate_model_thumbnail(&ascii_stl, &ascii_png).unwrap());
        let ascii_bytes = fs::read(&ascii_png).unwrap();
        assert_eq!(&ascii_bytes[0..8], b"\x89PNG\r\n\x1a\n");

        let _ = fs::remove_dir_all(&dir);
    }
}
