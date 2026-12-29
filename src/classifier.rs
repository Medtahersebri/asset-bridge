use image::GenericImageView;
use ort::session::Session;
use ort::value::Tensor;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const EMBEDDINGS_JSON: &str = include_str!("../models/category_embeddings.json");

#[derive(Deserialize)]
struct CategoryEmbeddingsFile {
    dim: usize,
    input_size: usize,
    categories: HashMap<String, Vec<f32>>,
}

#[derive(Debug, Clone, Default)]
pub struct ImageHeaderProps {
    pub width: u32,
    pub height: u32,
    pub aspect_ratio: f32,
    pub is_square: bool,
    pub is_equirectangular: bool,
    pub resolution_label: String,
}

#[derive(Debug, Clone)]
pub struct VisionPrediction {
    pub category: String,
    pub confidence: f32,
    pub top_tags: Vec<String>,
    pub is_junk: bool,
    pub junk_reason: Option<String>,
    pub is_unsure: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ImageSignalProfile {
    pub is_power_of_two: bool,
    pub is_screen_ratio: bool,
    pub flat_ui_ratio: f32,
    pub tileability_score: f32,
    pub luma_bimodality: f32,
    pub saturation_mean: f32,
}

fn is_pow2_ge(n: u32, min_val: u32) -> bool {
    n >= min_val && n.is_power_of_two()
}

/// Fast Tier-2 pixel-signal analysis on a 32x32 downsample (no full-res retention).
pub fn analyze_image_signals(path: &Path) -> Option<ImageSignalProfile> {
    let hdr = probe_image_header(path)?;
    let img = image::open(path).ok()?;
    let small = img.resize_exact(32, 32, image::imageops::FilterType::Triangle).to_rgb8();

    let is_power_of_two = is_pow2_ge(hdr.width, 256) && is_pow2_ge(hdr.height, 256);
    let ar = hdr.aspect_ratio;
    let is_screen_ratio = (1.72..=1.83).contains(&ar) // 16:9
        || (1.56..=1.64).contains(&ar) // 16:10
        || (0.54..=0.59).contains(&ar) // 9:16 mobile screenshot
        || (1.30..=1.37).contains(&ar); // 4:3

    let mut flat_pairs = 0u32;
    let mut total_pairs = 0u32;
    let mut bimodal_px = 0u32;
    let mut sat_sum = 0.0_f32;
    let total_px = (32 * 32) as f32;

    for y in 0..32u32 {
        for x in 0..32u32 {
            let p = small.get_pixel(x, y);
            let max_c = p[0].max(p[1]).max(p[2]);
            let min_c = p[0].min(p[1]).min(p[2]);
            let luma = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            if !(35..=220).contains(&luma) {
                bimodal_px += 1;
            }
            if max_c > 0 {
                sat_sum += (max_c - min_c) as f32 / max_c as f32;
            }
            if x + 1 < 32 {
                let q = small.get_pixel(x + 1, y);
                let diff = p[0].abs_diff(q[0]) as u16 + p[1].abs_diff(q[1]) as u16 + p[2].abs_diff(q[2]) as u16;
                if diff <= 4 {
                    flat_pairs += 1;
                }
                total_pairs += 1;
            }
            if y + 1 < 32 {
                let q = small.get_pixel(x, y + 1);
                let diff = p[0].abs_diff(q[0]) as u16 + p[1].abs_diff(q[1]) as u16 + p[2].abs_diff(q[2]) as u16;
                if diff <= 4 {
                    flat_pairs += 1;
                }
                total_pairs += 1;
            }
        }
    }

    let mut border_diff = 0u32;
    for i in 0..32u32 {
        let top = small.get_pixel(i, 0);
        let bot = small.get_pixel(i, 31);
        let left = small.get_pixel(0, i);
        let right = small.get_pixel(31, i);
        border_diff += top[0].abs_diff(bot[0]) as u32 + top[1].abs_diff(bot[1]) as u32 + top[2].abs_diff(bot[2]) as u32;
        border_diff += left[0].abs_diff(right[0]) as u32 + left[1].abs_diff(right[1]) as u32 + left[2].abs_diff(right[2]) as u32;
    }
    let mean_border_err = border_diff as f32 / (64.0 * 3.0);
    let tileability_score = (1.0 - mean_border_err / 255.0).clamp(0.0, 1.0);

    Some(ImageSignalProfile {
        is_power_of_two,
        is_screen_ratio,
        flat_ui_ratio: flat_pairs as f32 / total_pairs.max(1) as f32,
        tileability_score,
        luma_bimodality: bimodal_px as f32 / total_px,
        saturation_mean: sat_sum / total_px,
    })
}

/// 3-tier artist-asset gatekeeper for loose standalone images.
/// Keeps clean 3D packs at ~0ms overhead while filtering UI screenshots, documents, and memes in messy folders.
pub fn is_likely_artist_asset_3tier(
    path: &Path,
    stem_lower: &str,
    ext_lower: &str,
    hdr: Option<&ImageHeaderProps>,
    in_3d_folder: bool,
) -> (bool, Option<String>) {
    // Tier 1: Format, folder context, power-of-two, and explicit 3D/PBR naming (0ms)
    if matches!(ext_lower, "exr" | "hdr") || in_3d_folder {
        return (true, None);
    }
    if let Some(h) = hdr {
        if is_pow2_ge(h.width, 256) && is_pow2_ge(h.height, 256) {
            return (true, None);
        }
        // Only treat exact 2:1 (e.g. 4096x2048) as equirectangular in Tier 1; odd crops like 2289x1184 must go through Tier 2/3!
        if h.width >= 1024 && h.width == h.height * 2 && h.width % 16 == 0 {
            return (true, None);
        }
    }
    let tokens: Vec<&str> = stem_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.contains(&"contactsheet")
        || tokens.windows(2).any(|w| w == ["contact", "sheet"])
    {
        return (false, Some("contact-sheet".to_string()));
    }
    const ARTIST_TOKENS: &[&str] = &[
        "albedo", "basecolor", "diffuse", "roughness", "normal", "metallic",
        "metalness", "ao", "ambient", "height", "displacement", "bump", "specular", "gloss",
        "opacity", "emissive", "hdri", "hdr", "sky", "dome", "gobo", "decal", "grunge",
        "tile", "seamless", "pbr", "wood", "metal", "stone", "concrete", "brick", "fabric",
        "cloth", "leather", "bark", "foliage", "rock", "sand", "marble", "granite",
    ];
    let has_3d_token = tokens.iter().any(|tok| ARTIST_TOKENS.contains(tok))
        || tokens.windows(2).any(|w| w == ["base", "color"]);
    if has_3d_token {
        return (true, None);
    }

    // Tier 2: Fast pixel signals on 32x32 downsample (~1ms, only for ambiguous loose images)
    if let Some(sig) = analyze_image_signals(path) {
        if sig.flat_ui_ratio >= 0.65 && !sig.is_power_of_two {
            return (false, Some("flat-ui-or-document".to_string()));
        }
        if sig.is_screen_ratio && sig.flat_ui_ratio >= 0.48 && sig.tileability_score < 0.88 {
            return (false, Some("screen-ratio-ui".to_string()));
        }
    }

    // Tier 3: MobileCLIP2-S0 negative prototype check (~15ms, only for remaining ambiguous loose images)
    if let Some(lock) = VisionClassifier::global()
        && let Ok(mut guard) = lock.lock()
        && let Some(pred) = guard.classify_image(path)
        && pred.is_junk
    {
        return (false, pred.junk_reason);
    }

    (true, None)
}

/// Fast header-only image dimension probe (no full-pixel decode).
pub fn probe_image_header(path: &Path) -> Option<ImageHeaderProps> {
    let (w, h) = image::image_dimensions(path).ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let aspect = w as f32 / h as f32;
    let is_square = (0.95..=1.05).contains(&aspect);
    let is_equirectangular = (1.90..=2.10).contains(&aspect);
    let max_dim = w.max(h);
    let resolution_label = if max_dim >= 15000 {
        "16K".to_string()
    } else if max_dim >= 7600 {
        "8K".to_string()
    } else if max_dim >= 3800 {
        "4K".to_string()
    } else if max_dim >= 1900 {
        "2K".to_string()
    } else if max_dim >= 950 {
        "1K".to_string()
    } else {
        format!("{}x{}", w, h)
    };
    Some(ImageHeaderProps {
        width: w,
        height: h,
        aspect_ratio: aspect,
        is_square,
        is_equirectangular,
        resolution_label,
    })
}

/// Fast header-only check (with strided pixel check only on small <=2MB files) for non-opaque alpha.
pub fn image_has_non_opaque_alpha(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "tga" | "tif" | "tiff" | "webp" | "exr") {
        return false;
    }
    let Ok(reader) = image::ImageReader::open(path).and_then(|r| r.with_guessed_format()) else {
        return false;
    };
    let Ok(decoder) = reader.into_decoder() else {
        return false;
    };
    use image::ImageDecoder;
    if !decoder.color_type().has_alpha() {
        return false;
    }
    let file_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(u64::MAX);
    if file_len > 2_000_000 {
        let lower = path.to_string_lossy().to_lowercase();
        return lower.contains("leaf")
            || lower.contains("leaves")
            || lower.contains("foliage")
            || lower.contains("decal")
            || lower.contains("alpha")
            || lower.contains("fence")
            || lower.contains("grate")
            || lower.contains("lace");
    }
    let Ok(img) = image::open(path) else {
        return false;
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let step_x = (w / 32).max(1) as usize;
    let step_y = (h / 32).max(1) as usize;
    for y in (0..h as usize).step_by(step_y) {
        for x in (0..w as usize).step_by(step_x) {
            if rgba.get_pixel(x as u32, y as u32)[3] < 250 {
                return true;
            }
        }
    }
    false
}

/// Detect if a scalar/grayscale texture map is completely uniform (e.g. solid-black 0.0 Metalness or solid-white 1.0 AO).
/// Returns `Some(normalized_0_to_1)` if all sampled pixels are within 2/255 of each other.
pub fn detect_uniform_scalar(path: &Path) -> Option<f32> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "tga" | "tif" | "tiff" | "webp" | "bmp") {
        return None;
    }
    let img = image::open(path).ok()?;
    let luma = img.to_luma8();
    let (w, h) = luma.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let step_x = (w / 32).max(1) as usize;
    let step_y = (h / 32).max(1) as usize;
    let mut min_v = 255u8;
    let mut max_v = 0u8;
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in (0..h as usize).step_by(step_y) {
        for x in (0..w as usize).step_by(step_x) {
            let v = luma.get_pixel(x as u32, y as u32)[0];
            if v < min_v {
                min_v = v;
            }
            if v > max_v {
                max_v = v;
            }
            sum += v as u64;
            count += 1;
        }
    }
    if count > 0 && max_v.saturating_sub(min_v) <= 2 {
        let mean = (sum as f32 / count as f32) / 255.0;
        Some((mean * 100.0).round() / 100.0)
    } else {
        None
    }
}

/// Canonicalize a filename stem and return `(base_stem, resolution_or_thumb_rank)`.
/// Higher rank = higher resolution primary asset; lower rank (e.g. `_sm`, `_thumb`, `_preview`, `512`) = companion thumbnail.
pub fn canonical_stem_and_rank(stem_lower: &str, ext_lower: &str) -> (String, u32) {
    let mut s = stem_lower.trim().to_string();
    let mut rank: u32 = match ext_lower {
        "exr" | "hdr" => 9000,
        "tif" | "tiff" => 6000,
        "png" | "tga" => 4000,
        _ => 2000,
    };

    let mut is_thumb_companion = false;
    for suffix in ["_thumb", "-thumb", " thumb", "_preview", "-preview", " preview", "_sm", "-sm", "_small"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim_end_matches(['_', '-', ' ']).to_string();
            is_thumb_companion = true;
            break;
        }
    }

    for (res_suf, res_rank) in [
        ("_16k", 16384),
        (" 16k", 16384),
        ("_8k", 8192),
        (" 8k", 8192),
        ("_4k", 4096),
        (" 4k", 4096),
        ("_2k", 2048),
        (" 2k", 2048),
        ("_1k", 1024),
        (" 1k", 1024),
        ("_512", 512),
        ("_256", 256),
    ] {
        if let Some(stripped) = s.strip_suffix(res_suf) {
            s = stripped.trim_end_matches(['_', '-', ' ']).to_string();
            rank = res_rank + match ext_lower {
                "exr" | "hdr" => 500,
                "tif" | "tiff" => 300,
                "png" => 200,
                _ => 0,
            };
            break;
        }
    }

    if is_thumb_companion {
        rank = 10;
    }

    (s, rank)
}

fn is_variation_suffix_token(tok: &str) -> bool {
    if matches!(
        tok,
        "16k"
            | "8k"
            | "4k"
            | "2k"
            | "1k"
            | "4096"
            | "2048"
            | "1024"
            | "512"
            | "256"
            | "sm"
            | "small"
            | "thumb"
            | "thumbnail"
            | "preview"
            | "var"
            | "variant"
            | "alt"
            | "tint"
            | "tinted"
            | "copy"
            | "opt"
            | "warm"
            | "cool"
            | "light"
            | "dark"
            | "pale"
            | "deep"
            | "bright"
            | "muted"
            | "faded"
            | "red"
            | "blue"
            | "green"
            | "yellow"
            | "orange"
            | "purple"
            | "pink"
            | "brown"
            | "black"
            | "white"
            | "gray"
            | "grey"
            | "beige"
            | "tan"
            | "cream"
            | "ivory"
            | "teal"
            | "cyan"
            | "olive"
            | "ochre"
            | "clean"
            | "dirty"
            | "aged"
            | "worn"
            | "weathered"
            | "new"
            | "old"
    ) {
        return true;
    }

    // Single-letter variant suffix (_a, _b, _c, ...)
    if tok.len() == 1 && tok.as_bytes()[0].is_ascii_lowercase() {
        return true;
    }

    // Short numeric variation index (_1, _01, _002)
    if (1..=3).contains(&tok.len()) && tok.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }

    // Prefix + digits patterns: v1, ver2, var1, variant2, alt1, lod0..lod9, tint2, copy2, opt1
    for prefix in ["v", "ver", "var", "variant", "alt", "lod", "tint", "copy", "opt"] {
        if let Some(rest) = tok.strip_prefix(prefix)
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            return true;
        }
    }

    // Scale multiplier tokens: 1x, 2x, 4x, ...
    if let Some(rest) = tok.strip_suffix('x')
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }

    false
}

/// Normalize an asset or material name into a canonical variation key by stripping
/// trailing variation, LOD, scale, resolution, and color/tint tokens while keeping
/// distinct base materials separate.
pub fn canonical_variation_key(name: &str) -> String {
    let mut cleaned = name.trim().to_lowercase();
    for ext in [
        ".png", ".jpg", ".jpeg", ".webp", ".tga", ".tif", ".tiff", ".exr", ".hdr", ".sbsar",
        ".fbx", ".obj", ".glb", ".gltf", ".usd", ".usda", ".usdc", ".usdz", ".uasset",
    ] {
        if let Some(stripped) = cleaned.strip_suffix(ext) {
            cleaned = stripped.to_string();
            break;
        }
    }

    let mut tokens: Vec<&str> = cleaned
        .split(['_', '-', ' ', '.'])
        .filter(|t| !t.is_empty())
        .collect();

    while tokens.len() > 1 {
        let last = *tokens.last().unwrap();
        if is_variation_suffix_token(last) {
            tokens.pop();
        } else {
            break;
        }
    }

    tokens.join("_")
}

pub struct VisionClassifier {
    _env: ort::environment::Environment,
    session: Session,
    embeddings: CategoryEmbeddingsFile,
}

static VISION_INSTANCE: OnceLock<Option<Mutex<VisionClassifier>>> = OnceLock::new();

fn resolve_asset_file(rel: &str) -> Option<PathBuf> {
    let direct = PathBuf::from(rel);
    if direct.is_file() {
        return Some(std::fs::canonicalize(&direct).unwrap_or(direct));
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            let candidate = ancestor.join(rel);
            if candidate.is_file() {
                return Some(std::fs::canonicalize(&candidate).unwrap_or(candidate));
            }
        }
    }
    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
        let candidate = Path::new(manifest_dir).join(rel);
        if candidate.is_file() {
            return Some(std::fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }
    None
}

impl VisionClassifier {
    pub fn global() -> Option<&'static Mutex<VisionClassifier>> {
        VISION_INSTANCE
            .get_or_init(|| match Self::load() {
                Ok(c) => Some(Mutex::new(c)),
                Err(e) => {
                    eprintln!("Asset Bridge VisionClassifier load error: {}", e);
                    None
                }
            })
            .as_ref()
    }

    fn load() -> Result<Self, Box<dyn std::error::Error>> {
        let embeddings: CategoryEmbeddingsFile = serde_json::from_str(EMBEDDINGS_JSON)?;
        let env = if let Some(dll) = resolve_asset_file("onnxruntime.dll") {
            ort::init_from(dll)?.build()?
        } else {
            ort::init().build()?
        };
        let model_path = resolve_asset_file("models/vision_model_quantized.onnx")
            .ok_or("models/vision_model_quantized.onnx not found")?;
        let session = Session::builder(&env)?
            .with_intra_threads(4)?
            .commit_from_file(model_path)?;
        Ok(Self {
            _env: env,
            session,
            embeddings,
        })
    }

    pub fn classify_image(&mut self, image_path: &Path) -> Option<VisionPrediction> {
        let img = image::open(image_path).ok()?;
        let sz = self.embeddings.input_size as u32;
        let resized = img.resize_exact(sz, sz, image::imageops::FilterType::Triangle);
        let rgb = resized.to_rgb8();
        let plane = (sz * sz) as usize;
        let mut nchw = vec![0.0_f32; 3 * plane];
        for (y, x, px) in rgb.enumerate_pixels() {
            let idx = (y * sz + x) as usize;
            nchw[idx] = px[0] as f32 / 255.0;
            nchw[plane + idx] = px[1] as f32 / 255.0;
            nchw[2 * plane + idx] = px[2] as f32 / 255.0;
        }
        // Check dims sanity
        let _ = resized.dimensions();

        let tensor = Tensor::from_array(([1usize, 3, sz as usize, sz as usize], nchw.into_boxed_slice())).ok()?;
        let outputs = self.session.run(ort::inputs!["pixel_values" => tensor]).ok()?;
        let (_, data) = outputs["image_embeds"].try_extract_tensor::<f32>().ok()?;
        if data.len() < self.embeddings.dim {
            return None;
        }
        let emb = &data[..self.embeddings.dim];
        let norm = emb.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-8);

        let ext_lower = image_path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        let path_lower = image_path.to_string_lossy().to_lowercase();
        let hdr = probe_image_header(image_path);
        let is_sdr_img = matches!(ext_lower.as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp");
        let allow_hdri = !is_sdr_img
            || hdr.as_ref().map(|h| h.is_equirectangular && h.width >= 1024).unwrap_or(false)
            || path_lower.contains("hdri")
            || path_lower.contains("equirect")
            || path_lower.contains("skydome");

        let mut pos_scored: Vec<(&str, f32)> = Vec::new();
        let mut junk_scored: Vec<(&str, f32)> = Vec::new();
        for (cat, text_emb) in &self.embeddings.categories {
            let dot: f32 = emb
                .iter()
                .zip(text_emb.iter())
                .map(|(a, b)| (a / norm) * b)
                .sum();
            if cat.starts_with("junk_") {
                junk_scored.push((cat.as_str(), dot));
            } else {
                if cat == "hdri" && !allow_hdri {
                    continue;
                }
                pos_scored.push((cat.as_str(), dot));
            }
        }
        pos_scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        junk_scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        let (best_cat, best_sim) = pos_scored.first().copied()?;
        let (best_junk_cat, best_junk_sim) = junk_scored.first().copied().unwrap_or(("", -1.0));
        let is_junk = best_junk_sim >= best_sim + 0.02
            || (best_junk_sim >= 0.22 && best_sim < 0.16)
            || best_sim < 0.09;
        let is_unsure = !is_junk && best_sim < 0.14;
        let junk_reason = if is_junk {
            Some(if best_junk_sim >= 0.18 {
                best_junk_cat.to_string()
            } else {
                "low-asset-similarity".to_string()
            })
        } else {
            None
        };

        // Map CLIP cosine similarity (~0.18..0.38) to intuitive 0..1 confidence
        let confidence = ((best_sim - 0.14) / 0.22).clamp(0.05, 0.99);
        let top_tags = pos_scored
            .iter()
            .take(3)
            .filter(|(_, s)| *s > best_sim - 0.04)
            .map(|(c, _)| (*c).to_string())
            .collect();

        Some(VisionPrediction {
            category: best_cat.to_string(),
            confidence,
            top_tags,
            is_junk,
            junk_reason,
            is_unsure,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_canonical_stem_and_rank_pairs_low_res_companions() {
        let (b1, r1) = canonical_stem_and_rank("sky_dome_4k", "exr");
        let (b2, r2) = canonical_stem_and_rank("sky_dome_4k_sm", "jpg");
        let (b3, r3) = canonical_stem_and_rank("sky_dome_1k", "jpg");
        assert_eq!(b1, "sky_dome");
        assert_eq!(b2, "sky_dome");
        assert_eq!(b3, "sky_dome");
        assert!(r1 > r3);
        assert_eq!(r2, 10);
    }

    #[test]
    fn test_canonical_variation_key_groups_near_duplicates_only() {
        assert_eq!(canonical_variation_key("Brick_Wall_v1"), "brick_wall");
        assert_eq!(canonical_variation_key("Brick_Wall_v2"), "brick_wall");
        assert_eq!(canonical_variation_key("brick-wall-var01"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_tint"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_alt2"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_lod0"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_lod4"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_1x"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_2x_4k"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_red"), "brick_wall");
        assert_eq!(canonical_variation_key("brick_wall_warm"), "brick_wall");

        // Distinct materials must remain separate
        assert_ne!(
            canonical_variation_key("brick_wall_v1"),
            canonical_variation_key("stone_wall_v1")
        );
        assert_ne!(
            canonical_variation_key("oak_plank_01"),
            canonical_variation_key("pine_plank_01")
        );
        assert_ne!(
            canonical_variation_key("metal_copper"),
            canonical_variation_key("metal_bronze")
        );
        assert_ne!(
            canonical_variation_key("red_brick"),
            canonical_variation_key("blue_brick")
        );
        assert_eq!(canonical_variation_key("v1"), "v1");
    }

    #[test]
    fn test_3tier_gatekeeper_rejects_flat_ui_keeps_pow2_texture() {
        let tmp_ui = std::env::temp_dir().join("ab_test_16x9_ui.png");
        let mut ui = image::RgbImage::from_pixel(320, 180, image::Rgb([24, 26, 30]));
        for y in 20..150 {
            for x in 40..280 {
                if y % 24 < 6 {
                    ui.put_pixel(x, y, image::Rgb([190, 195, 205]));
                }
            }
        }
        ui.save(&tmp_ui).unwrap();
        let hdr_ui = probe_image_header(&tmp_ui);
        let (keep_ui, reason_ui) = is_likely_artist_asset_3tier(&tmp_ui, "capture_01", "png", hdr_ui.as_ref(), false);
        let _ = std::fs::remove_file(&tmp_ui);
        assert!(!keep_ui, "16:9 flat UI screenshot should be filtered out");
        assert!(reason_ui.is_some());

        let tmp_tex = std::env::temp_dir().join("ab_test_pow2_tex.png");
        let tex = image::RgbImage::from_fn(256, 256, |x, y| {
            let v = ((x * 37 + y * 53) % 255) as u8;
            image::Rgb([v, v.wrapping_add(20), v.wrapping_sub(15)])
        });
        tex.save(&tmp_tex).unwrap();
        let hdr_tex = probe_image_header(&tmp_tex);
        let (keep_tex, _) = is_likely_artist_asset_3tier(&tmp_tex, "random_name", "png", hdr_tex.as_ref(), false);
        let _ = std::fs::remove_file(&tmp_tex);
        assert!(keep_tex, "256x256 power-of-two texture should be kept");
    }

    #[test]
    fn test_vision_classifier_loads_and_classifies_if_present() {
        if let Some(lock) = VisionClassifier::global() {
            let tmp = std::env::temp_dir().join("ab_vision_smoke.png");
            let img = image::RgbImage::from_fn(64, 64, |x, y| {
                if (x / 8 + y / 8) % 2 == 0 {
                    image::Rgb([240, 240, 240])
                } else {
                    image::Rgb([15, 15, 15])
                }
            });
            img.save(&tmp).unwrap();
            let pred = lock.lock().unwrap().classify_image(&tmp).unwrap();
            let _ = std::fs::remove_file(&tmp);
            assert!(!pred.category.is_empty());
            assert!(pred.confidence > 0.0);
        }
    }
}
