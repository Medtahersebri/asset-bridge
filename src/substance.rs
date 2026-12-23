use crate::normalize_path;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

const MAX_EMBEDDED_SCAN_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct SubstanceMetadata {
    pub graphs: Vec<String>,
    pub outputs: Vec<String>,
    pub parameters: Vec<String>,
    pub rendered_maps: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct SubstanceCliPaths {
    pub cooker: PathBuf,
    pub renderer: PathBuf,
    pub includes_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct SubstanceRenderResult {
    pub preview_image: String,
    pub cooked_sbsar: Option<String>,
    pub texture_overrides: HashMap<String, String>,
    pub metadata: SubstanceMetadata,
}

/// Detect installed Substance 3D Designer CLI tools (`sbscooker`, `sbsrender`) and package include dirs.
pub fn find_substance_cli() -> Option<SubstanceCliPaths> {
    let mut candidate_dirs = vec![
        PathBuf::from(r"C:\Program Files\Adobe\Adobe Substance 3D Designer"),
        PathBuf::from(r"C:\Program Files\Allegorithmic\Substance Designer"),
        PathBuf::from(r"C:\Program Files\Adobe\Adobe Substance 3D Automation Toolkit"),
    ];

    if let Ok(env_dir) = std::env::var("SUBSTANCE_DESIGNER_DIR")
        && !env_dir.trim().is_empty()
    {
        candidate_dirs.insert(0, PathBuf::from(env_dir));
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.join("sbscooker.exe").is_file() || dir.join("sbscooker").is_file() {
                candidate_dirs.push(dir);
            }
        }
    }

    for dir in candidate_dirs {
        let cooker = ["sbscooker.exe", "sbscooker"]
            .into_iter()
            .map(|n| dir.join(n))
            .find(|p| p.is_file());
        let renderer = ["sbsrender.exe", "sbsrender"]
            .into_iter()
            .map(|n| dir.join(n))
            .find(|p| p.is_file());
        if let (Some(cooker), Some(renderer)) = (cooker, renderer) {
            let mut includes_dirs = Vec::new();
            for rel in ["resources/packages", "packages"] {
                let inc = dir.join(rel);
                if inc.is_dir() && !includes_dirs.contains(&inc) {
                    includes_dirs.push(inc);
                }
            }
            let default_inc =
                PathBuf::from(r"C:\Program Files\Adobe\Adobe Substance 3D Designer\resources\packages");
            if default_inc.is_dir() && !includes_dirs.contains(&default_inc) {
                includes_dirs.push(default_inc);
            }
            return Some(SubstanceCliPaths {
                cooker,
                renderer,
                includes_dirs,
            });
        }
    }
    None
}

fn push_unique(vec: &mut Vec<String>, seen: &mut HashSet<String>, val: &str) {
    let trimmed = val.trim();
    if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
        vec.push(trimmed.to_string());
    }
}

fn extract_v_attr(fragment: &str) -> Option<String> {
    let needle = "v=\"";
    let start = fragment.find(needle)? + needle.len();
    let rest = &fragment[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn extract_identifier_tag_value(block: &str) -> Option<String> {
    let tag_start = block.find("<identifier")?;
    let after = &block[tag_start..];
    let tag_end = after.find('>')?;
    extract_v_attr(&after[..=tag_end])
}

fn extract_section_identifiers(xml: &str, open_tag: &str, close_tag: &str, item_tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = xml;
    while let Some(sec_start) = cursor.find(open_tag) {
        let after_open = &cursor[sec_start + open_tag.len()..];
        let Some(sec_end) = after_open.find(close_tag) else {
            break;
        };
        let section = &after_open[..sec_end];
        let mut inner = section;
        while let Some(item_pos) = inner.find(item_tag) {
            let from_item = &inner[item_pos + item_tag.len()..];
            if let Some(id) = extract_identifier_tag_value(from_item) {
                push_unique(&mut out, &mut seen, &id);
            }
            inner = from_item;
        }
        cursor = &after_open[sec_end + close_tag.len()..];
    }
    out
}

/// Parse graph names, output channels, and exposed parameters from `.sbs` XML content.
pub fn parse_sbs_xml_str(xml: &str) -> SubstanceMetadata {
    let mut graphs = Vec::new();
    let mut seen_graphs = HashSet::new();

    let mut cursor = xml;
    while let Some(g_start) = cursor.find("<graph>") {
        let after_g = &cursor[g_start + "<graph>".len()..];
        let g_end = after_g.find("</graph>").unwrap_or(after_g.len());
        let graph_block = &after_g[..g_end];
        if let Some(id) = extract_identifier_tag_value(graph_block) {
            push_unique(&mut graphs, &mut seen_graphs, &id);
        }
        cursor = &after_g[g_end..];
    }

    let mut outputs =
        extract_section_identifiers(xml, "<graphOutputs>", "</graphOutputs>", "<graphoutput>");
    if outputs.is_empty() {
        outputs = extract_section_identifiers(xml, "<graphOutputs>", "</graphOutputs>", "<graphOutput>");
    }

    let mut parameters =
        extract_section_identifiers(xml, "<paraminputs>", "</paraminputs>", "<paraminput>");
    if parameters.is_empty() {
        parameters =
            extract_section_identifiers(xml, "<paramInputs>", "</paramInputs>", "<paramInput>");
    }
    parameters.retain(|p| !p.starts_with('$'));

    SubstanceMetadata {
        graphs,
        outputs,
        parameters,
        rendered_maps: HashMap::new(),
    }
}

/// Parse `.sbs` XML metadata from a file on disk.
pub fn parse_sbs_metadata(sbs_path: &Path) -> Option<SubstanceMetadata> {
    let file = File::open(sbs_path).ok()?;
    let mut xml = String::new();
    file.take(MAX_EMBEDDED_SCAN_BYTES)
        .read_to_string(&mut xml)
        .ok()?;
    let meta = parse_sbs_xml_str(&xml);
    if meta.graphs.is_empty() && meta.outputs.is_empty() && meta.parameters.is_empty() {
        None
    } else {
        Some(meta)
    }
}

/// Parse `sbsrender info` stdout into `SubstanceMetadata`.
pub fn parse_sbsar_info_output(stdout: &str) -> SubstanceMetadata {
    let mut graphs = Vec::new();
    let mut outputs = Vec::new();
    let mut parameters = Vec::new();
    let mut seen_g = HashSet::new();
    let mut seen_o = HashSet::new();
    let mut seen_p = HashSet::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if let Some(rest) = line.strip_prefix("GRAPH-URL ") {
            let name = rest.trim().strip_prefix("pkg://").unwrap_or(rest.trim());
            push_unique(&mut graphs, &mut seen_g, name);
        } else if let Some(rest) = line.strip_prefix("OUTPUT ") {
            if let Some(name) = rest.split_whitespace().next() {
                push_unique(&mut outputs, &mut seen_o, name);
            }
        } else if let Some(rest) = line.strip_prefix("INPUT ")
            && let Some(name) = rest.split_whitespace().next()
            && !name.starts_with('$')
        {
            push_unique(&mut parameters, &mut seen_p, name);
        }
    }

    SubstanceMetadata {
        graphs,
        outputs,
        parameters,
        rendered_maps: HashMap::new(),
    }
}

/// Pure-Rust binary/ASCII fallback metadata scan for `.sbsar` archives when `sbsrender` is unavailable.
pub fn parse_sbsar_binary_fallback(bytes: &[u8]) -> SubstanceMetadata {
    let text = String::from_utf8_lossy(bytes);
    if text.contains("<graph>") && text.contains("<identifier") {
        let xml_meta = parse_sbs_xml_str(&text);
        if !xml_meta.graphs.is_empty() || !xml_meta.outputs.is_empty() {
            return xml_meta;
        }
    }

    let mut graphs = Vec::new();
    let mut outputs = Vec::new();
    let mut seen_g = HashSet::new();
    let mut seen_o = HashSet::new();

    let mut rest = text.as_ref();
    while let Some(pos) = rest.find("pkg://") {
        let after = &rest[pos + "pkg://".len()..];
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/')))
            .unwrap_or(after.len());
        let name = &after[..end];
        if !name.is_empty() && name.len() <= 96 {
            push_unique(&mut graphs, &mut seen_g, name);
        }
        rest = &after[end..];
    }

    let lower = text.to_lowercase();
    for known in [
        "basecolor",
        "base_color",
        "diffuse",
        "normal",
        "roughness",
        "metallic",
        "height",
        "ambient_occlusion",
        "opacity",
        "emissive",
    ] {
        if lower.contains(known) {
            push_unique(&mut outputs, &mut seen_o, known);
        }
    }

    SubstanceMetadata {
        graphs,
        outputs,
        parameters: Vec::new(),
        rendered_maps: HashMap::new(),
    }
}

/// Parse `.sbsar` metadata using `sbsrender info` when installed, falling back to binary/ASCII inspection.
pub fn parse_sbsar_metadata(sbsar_path: &Path) -> Option<SubstanceMetadata> {
    if let Some(cli) = find_substance_cli()
        && let Ok(out) = Command::new(&cli.renderer)
            .arg("info")
            .arg(sbsar_path)
            .output()
        && out.status.success()
    {
        let meta = parse_sbsar_info_output(&String::from_utf8_lossy(&out.stdout));
        if !meta.graphs.is_empty() || !meta.outputs.is_empty() || !meta.parameters.is_empty() {
            return Some(meta);
        }
    }

    let file = File::open(sbsar_path).ok()?;
    let mut buf = Vec::new();
    file.take(4 * 1024 * 1024).read_to_end(&mut buf).ok()?;
    let meta = parse_sbsar_binary_fallback(&buf);
    if meta.graphs.is_empty() && meta.outputs.is_empty() && meta.parameters.is_empty() {
        None
    } else {
        Some(meta)
    }
}

/// Parse either `.sbs` or `.sbsar` metadata based on file extension.
pub fn parse_substance_metadata(path: &Path) -> Option<SubstanceMetadata> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "sbs" => parse_sbs_metadata(path),
        "sbsar" => parse_sbsar_metadata(path),
        _ => None,
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || start + needle.len() > haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|pos| start + pos)
}

/// Extract an embedded PNG thumbnail, `.sbs` XML image reference, or matching sidecar preview.
pub fn extract_substance_preview(path: &Path, root_dir: &Path, item_id: &str) -> Option<String> {
    let parent = path.parent().unwrap_or(root_dir);
    let stem = path.file_stem()?.to_string_lossy();
    for suffix in ["", "_preview", "_thumb", "_render"] {
        for ext in ["png", "jpg", "jpeg", "webp"] {
            let candidate = parent.join(format!("{stem}{suffix}.{ext}"));
            if candidate.is_file() {
                return Some(normalize_path(&candidate));
            }
        }
    }

    let ext_lower = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    if ext_lower == "sbs"
        && let Ok(file) = File::open(path)
    {
        let mut xml = String::new();
        if file.take(MAX_EMBEDDED_SCAN_BYTES).read_to_string(&mut xml).is_ok() {
                for marker in ["v=\"", "filepath=\"", "icon=\""] {
                    let mut rest = xml.as_str();
                    while let Some(idx) = rest.find(marker) {
                        let after = &rest[idx + marker.len()..];
                        if let Some(end) = after.find('"') {
                            let val = &after[..end];
                            let lower_val = val.to_lowercase();
                            if (lower_val.ends_with(".png")
                                || lower_val.ends_with(".jpg")
                                || lower_val.ends_with(".jpeg")
                                || lower_val.ends_with(".webp"))
                                && !val.starts_with("pkg://")
                            {
                                let candidate = parent.join(val.trim_start_matches("./"));
                                if candidate.is_file() {
                                    return Some(normalize_path(&candidate));
                                }
                            }
                            rest = &after[end + 1..];
                    } else {
                        break;
                    }
                }
            }
        }
    }

    if let Ok(file) = File::open(path) {
        let mut bytes = Vec::new();
        if file.take(MAX_EMBEDDED_SCAN_BYTES).read_to_end(&mut bytes).is_ok() {
            let png_hdr = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
            let png_end = [b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];
            let mut best_slice: Option<&[u8]> = None;
            let mut cursor = 0usize;
            while let Some(s) = find_bytes(&bytes, &png_hdr, cursor) {
                if let Some(e) = find_bytes(&bytes, &png_end, s + png_hdr.len()) {
                    let end_idx = e + png_end.len();
                    let slice = &bytes[s..end_idx];
                    if best_slice.map(|b| slice.len() > b.len()).unwrap_or(true)
                        && image::load_from_memory(slice).is_ok()
                    {
                        best_slice = Some(slice);
                    }
                    cursor = end_idx;
                } else {
                    break;
                }
            }
            if let Some(img_bytes) = best_slice {
                let previews_dir = crate::connectors::bridge_home_dir().join("previews");
                if fs::create_dir_all(&previews_dir).is_ok() {
                    let out_path = previews_dir.join(format!("{item_id}.png"));
                    if fs::write(&out_path, img_bytes).is_ok() {
                        return Some(normalize_path(&out_path));
                    }
                }
            }
        }
    }

    for entry in WalkDir::new(parent)
        .max_depth(2)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
            continue;
        }
        let stem_l = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if stem_l.contains("preview") || stem_l.contains("thumb") || stem_l.contains("render") {
            return Some(normalize_path(p));
        }
    }

    None
}

/// Build `sbscooker` CLI arguments including `--includes` for detected Substance Designer packages.
pub fn build_cooker_args(sbs_path: &Path, out_dir: &Path, includes_dirs: &[PathBuf]) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("--inputs"),
        sbs_path.as_os_str().to_os_string(),
        OsString::from("--output-path"),
        out_dir.as_os_str().to_os_string(),
        OsString::from("--output-name"),
        OsString::from("cooked"),
    ];
    for inc in includes_dirs {
        if inc.is_dir() {
            args.push(OsString::from("--includes"));
            args.push(inc.as_os_str().to_os_string());
        }
    }
    args
}

fn classify_rendered_pbr_key(stem_lower: &str) -> Option<&'static str> {
    let tokens = crate::library::split_tokens(stem_lower);
    let has_tok = |cand: &[&str]| tokens.iter().any(|t| cand.contains(&t.as_str()));

    if has_tok(&["basecolor", "albedo", "color"]) || stem_lower.contains("base_color") {
        Some("BASE_COLOR")
    } else if has_tok(&["orm", "rma", "arm", "maskmap"]) {
        Some("ORM")
    } else if has_tok(&["normal", "nrm", "norm", "normaldx", "normalgl"])
        || stem_lower.contains("normal_dx")
        || stem_lower.contains("normal_gl")
        || stem_lower.contains("nor_dx")
        || stem_lower.contains("nor_gl")
    {
        Some("NORMAL")
    } else if has_tok(&["roughness", "rough"]) {
        Some("ROUGHNESS")
    } else if has_tok(&["metallic", "metalness", "metal"]) {
        Some("METALLIC")
    } else if has_tok(&["ambient", "ao", "occlusion"])
        || stem_lower.contains("ambient_occlusion")
        || stem_lower.contains("ambientocclusion")
    {
        Some("AMBIENT_OCLUSION")
    } else if has_tok(&["displacement", "disp"]) {
        Some("DISPLACEMENT")
    } else if has_tok(&["height", "bump"]) {
        Some("HEIGHT")
    } else if has_tok(&["opacity", "alpha"]) {
        Some("ALPHA")
    } else if has_tok(&["emissive", "emission"]) {
        Some("EMISSION")
    } else {
        None
    }
}

/// Map a list of rendered Substance PNGs into PBR logical keys (`BASE_COLOR`, `NORMAL`, etc.)
/// and select the best thumbnail preview image.
pub fn map_rendered_pngs_to_pbr(pngs: &[PathBuf]) -> (HashMap<String, String>, Option<String>) {
    let mut rendered_maps = HashMap::new();
    let mut diffuse_fallback: Option<PathBuf> = None;

    for p in pngs {
        let stem_lower = p
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        if let Some(key) = classify_rendered_pbr_key(&stem_lower) {
            rendered_maps
                .entry(key.to_string())
                .or_insert_with(|| normalize_path(p));
        } else if stem_lower.contains("diffuse") && diffuse_fallback.is_none() {
            diffuse_fallback = Some(p.clone());
        }
    }

    if !rendered_maps.contains_key("BASE_COLOR")
        && let Some(ref diff) = diffuse_fallback
    {
        rendered_maps.insert("BASE_COLOR".to_string(), normalize_path(diff));
    }

    let preview = rendered_maps
        .get("BASE_COLOR")
        .cloned()
        .or_else(|| diffuse_fallback.as_ref().map(|p| normalize_path(p)))
        .or_else(|| {
            pngs.iter()
                .find(|p| {
                    let s = p
                        .file_stem()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    !s.contains("normal")
                        && !s.contains("rough")
                        && !s.contains("metal")
                        && !s.contains("height")
                        && !s.contains("occlusion")
                        && !s.contains("disp")
                })
                .map(|p| normalize_path(p))
        })
        .or_else(|| pngs.first().map(|p| normalize_path(p)));

    (rendered_maps, preview)
}

/// Check `~/.asset_bridge/sbs_cache/<item_id>/` for previously rendered PBR maps.
pub fn load_cached_sbs_outputs(item_id: &str) -> Option<SubstanceRenderResult> {
    let out_dir = crate::connectors::bridge_home_dir()
        .join("sbs_cache")
        .join(item_id);
    if !out_dir.is_dir() {
        return None;
    }
    let mut pngs: Vec<PathBuf> = fs::read_dir(&out_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("png"))
                .unwrap_or(false)
        })
        .collect();
    pngs.sort();
    if pngs.is_empty() {
        return None;
    }
    let (rendered_maps, preview_opt) = map_rendered_pngs_to_pbr(&pngs);
    let preview_image = preview_opt?;
    let cooked_path = out_dir.join("cooked.sbsar");
    let cooked_sbsar = cooked_path.is_file().then(|| normalize_path(&cooked_path));
    let mut metadata = cooked_path
        .is_file()
        .then(|| parse_sbsar_metadata(&cooked_path))
        .flatten()
        .unwrap_or_default();
    metadata.rendered_maps = rendered_maps.clone();

    Some(SubstanceRenderResult {
        preview_image,
        cooked_sbsar,
        texture_overrides: rendered_maps,
        metadata,
    })
}

/// Cook (for `.sbs`) and render PBR PNG outputs (for `.sbs` or `.sbsar`) into `~/.asset_bridge/sbs_cache/<item_id>/`.
pub fn cook_and_render_substance(
    input_path: &Path,
    item_id: &str,
) -> io::Result<SubstanceRenderResult> {
    let cli = find_substance_cli().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "Adobe Substance 3D Designer (sbscooker.exe / sbsrender.exe) not found.",
        )
    })?;
    let out_dir = crate::connectors::bridge_home_dir()
        .join("sbs_cache")
        .join(item_id);
    cook_and_render_substance_in_dir(input_path, &out_dir, &cli)
}

/// Cook and render `.sbs` or `.sbsar` into an explicit cache directory.
pub fn cook_and_render_substance_in_dir(
    input_path: &Path,
    out_dir: &Path,
    cli: &SubstanceCliPaths,
) -> io::Result<SubstanceRenderResult> {
    fs::create_dir_all(out_dir)?;

    let ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    let (sbsar_to_render, cooked_sbsar, mut metadata) = if ext == "sbs" {
        let meta = parse_sbs_metadata(input_path).unwrap_or_default();
        let cooker_args = build_cooker_args(input_path, out_dir, &cli.includes_dirs);
        let cook_out = Command::new(&cli.cooker).args(&cooker_args).output()?;
        let cooked_path = out_dir.join("cooked.sbsar");
        if !cook_out.status.success() || !cooked_path.is_file() {
            let err = String::from_utf8_lossy(&cook_out.stderr);
            let out = String::from_utf8_lossy(&cook_out.stdout);
            let msg = if err.trim().is_empty() {
                out.trim()
            } else {
                err.trim()
            };
            return Err(io::Error::other(format!("sbscooker failed: {}", msg)));
        }
        let cooked_norm = normalize_path(&cooked_path);
        (cooked_path, Some(cooked_norm), meta)
    } else if ext == "sbsar" {
        let meta = parse_sbsar_metadata(input_path).unwrap_or_default();
        (input_path.to_path_buf(), None, meta)
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Unsupported Substance extension: {}", ext),
        ));
    };

    let render_out = Command::new(&cli.renderer)
        .arg("render")
        .arg("--inputs")
        .arg(&sbsar_to_render)
        .arg("--output-path")
        .arg(out_dir)
        .arg("--output-format")
        .arg("png")
        .arg("--set-value")
        .arg("$outputsize@9,9")
        .output()?;
    if !render_out.status.success() {
        let err = String::from_utf8_lossy(&render_out.stderr);
        let out = String::from_utf8_lossy(&render_out.stdout);
        let msg = if err.trim().is_empty() {
            out.trim()
        } else {
            err.trim()
        };
        return Err(io::Error::other(format!("sbsrender failed: {}", msg)));
    }

    if metadata.graphs.is_empty()
        && metadata.outputs.is_empty()
        && let Some(info_meta) = parse_sbsar_metadata(&sbsar_to_render)
    {
        metadata.graphs = info_meta.graphs;
        metadata.outputs = info_meta.outputs;
        if metadata.parameters.is_empty() {
            metadata.parameters = info_meta.parameters;
        }
    }

    let mut pngs: Vec<PathBuf> = fs::read_dir(out_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("png"))
                .unwrap_or(false)
        })
        .collect();
    pngs.sort();

    let (rendered_maps, preview_opt) = map_rendered_pngs_to_pbr(&pngs);
    let preview_image = preview_opt.ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "sbsrender produced no PNGs")
    })?;
    metadata.rendered_maps = rendered_maps.clone();

    Ok(SubstanceRenderResult {
        preview_image,
        cooked_sbsar,
        texture_overrides: rendered_maps,
        metadata,
    })
}
