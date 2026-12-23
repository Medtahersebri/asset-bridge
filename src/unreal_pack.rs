use crate::library::{AssetKind, LibraryItem};
use crate::normalize_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Cap embedded preview scanning to 4 MiB so 100MB+ `.uasset`/`.umap` files are never read wholly into RAM.
pub const MAX_UASSET_PREVIEW_SCAN_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct UprojectInfo {
    pub path: String,
    pub name: String,
    pub engine_association: Option<String>,
    pub plugins: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct UnrealPackSummary {
    pub pack_name: String,
    pub uproject_path: Option<String>,
    pub engine_version: Option<String>,
    pub asset_count: usize,
    pub preview_image: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UassetLocation {
    pub uproject_path: Option<PathBuf>,
    pub content_dir: PathBuf,
    pub pack_name: Option<String>,
    pub engine_version: Option<String>,
}

/// Parse `.uproject` JSON metadata (`EngineAssociation`, project name, enabled plugins).
pub fn parse_uproject_info(uproject_path: &Path) -> Option<UprojectInfo> {
    let raw = fs::read_to_string(uproject_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let engine_association = val
        .get("EngineAssociation")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let plugins = val
        .get("Plugins")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let enabled = p.get("Enabled").and_then(|e| e.as_bool()).unwrap_or(true);
                    if !enabled {
                        return None;
                    }
                    p.get("Name")
                        .and_then(|n| n.as_str())
                        .map(ToString::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    let name = uproject_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("UnrealProject")
        .to_string();

    Some(UprojectInfo {
        path: normalize_path(uproject_path),
        name,
        engine_association,
        plugins,
    })
}

fn find_uproject_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("uproject"))
                .unwrap_or(false)
        {
            return Some(p);
        }
    }
    None
}

/// Discover enclosing `.uproject` / `Content/` or standalone `.uasset`/`.umap` pack root.
/// Supports both standard `<Project>/Content/...` layouts and standalone `.uasset` asset packs
/// placed outside a `Content/` folder.
pub fn discover_uasset_location(path: &Path, root_dir: &Path) -> UassetLocation {
    let mut content_dir: Option<PathBuf> = None;
    let mut uproject_opt: Option<PathBuf> = None;

    let mut cur = path.parent();
    while let Some(dir) = cur {
        if content_dir.is_none()
            && dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case("Content"))
                .unwrap_or(false)
        {
            content_dir = Some(dir.to_path_buf());
            if let Some(proj_root) = dir.parent()
                && let Some(uproj) = find_uproject_in_dir(proj_root)
            {
                uproject_opt = Some(uproj);
                break;
            }
        }
        if uproject_opt.is_none()
            && let Some(uproj) = find_uproject_in_dir(dir)
        {
            uproject_opt = Some(uproj);
            if content_dir.is_some() {
                break;
            }
        }
        if dir == root_dir {
            break;
        }
        cur = dir.parent();
    }

    let engine_version = uproject_opt
        .as_deref()
        .and_then(parse_uproject_info)
        .and_then(|info| info.engine_association);

    if let Some(cdir) = content_dir {
        let pack_name = uproject_opt
            .as_deref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(ToString::to_string)
            .or_else(|| {
                cdir.parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map(ToString::to_string)
            });
        return UassetLocation {
            uproject_path: uproject_opt,
            content_dir: cdir,
            pack_name,
            engine_version,
        };
    }

    if let Some(ref uproj) = uproject_opt
        && let Some(proj_dir) = uproj.parent()
    {
        let pack_name = uproj
            .file_stem()
            .and_then(|s| s.to_str())
            .map(ToString::to_string);
        return UassetLocation {
            uproject_path: uproject_opt.clone(),
            content_dir: proj_dir.to_path_buf(),
            pack_name,
            engine_version,
        };
    }

    // Standalone .uasset / .umap pack outside Content/ and without a .uproject
    let rel = path.strip_prefix(root_dir).unwrap_or(path);
    let components: Vec<String> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str().map(ToString::to_string))
        .collect();

    let (pack_root, pack_name) = if components.len() >= 2 {
        (root_dir.join(&components[0]), Some(components[0].clone()))
    } else {
        let name = root_dir
            .file_name()
            .and_then(|s| s.to_str())
            .map(ToString::to_string);
        (root_dir.to_path_buf(), name)
    };

    UassetLocation {
        uproject_path: None,
        content_dir: pack_root,
        pack_name,
        engine_version: None,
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

fn find_pack_level_preview_in_dir(dir: &Path) -> Option<String> {
    for rel in [
        "Preview.png",
        "FeaturedImage.png",
        "Thumbnail.png",
        "Media/Preview.png",
        "Resources/Icon128.png",
        "preview.jpg",
        "thumbnail.jpg",
    ] {
        let candidate = dir.join(rel);
        if candidate.is_file() {
            return Some(normalize_path(&candidate));
        }
    }
    None
}

/// Extract a sidecar, bounded embedded PNG, or pack-level preview for an Unreal `.uasset`/`.umap`.
pub fn extract_uasset_preview(
    path: &Path,
    root_dir: &Path,
    uproject_opt: Option<&PathBuf>,
    item_id: &str,
) -> Option<String> {
    extract_uasset_preview_with_cap(
        path,
        root_dir,
        uproject_opt,
        item_id,
        MAX_UASSET_PREVIEW_SCAN_BYTES,
    )
}

/// Bounded variant of `extract_uasset_preview` capping bytes read from `.uasset`/`.umap`.
pub fn extract_uasset_preview_with_cap(
    path: &Path,
    root_dir: &Path,
    uproject_opt: Option<&PathBuf>,
    item_id: &str,
    max_scan_bytes: u64,
) -> Option<String> {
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

    if max_scan_bytes > 0
        && let Ok(file) = File::open(path)
    {
        let mut bytes = Vec::new();
        if file.take(max_scan_bytes).read_to_end(&mut bytes).is_ok() {
            let png_hdr = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
            let png_end = [b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];
            if let Some(s) = find_bytes(&bytes, &png_hdr, 0)
                && let Some(e) = find_bytes(&bytes, &png_end, s + png_hdr.len())
            {
                let slice = &bytes[s..e + png_end.len()];
                if image::load_from_memory(slice).is_ok() {
                    let previews_dir = crate::connectors::bridge_home_dir().join("previews");
                    if fs::create_dir_all(&previews_dir).is_ok() {
                        let out_path = previews_dir.join(format!("{item_id}.png"));
                        if fs::write(&out_path, slice).is_ok() {
                            return Some(normalize_path(&out_path));
                        }
                    }
                }
            }
        }
    }

    if let Some(uproj) = uproject_opt
        && let Some(proj_dir) = uproj.parent()
        && let Some(found) = find_pack_level_preview_in_dir(proj_dir)
    {
        return Some(found);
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

/// Annotate Unreal pack items with pack-level metadata (pack asset count tags, engine version tag,
/// and pack-level preview fallback for items without individual previews).
pub fn annotate_unreal_pack_metadata(items: &mut [LibraryItem]) {
    let mut pack_counts: HashMap<String, usize> = HashMap::new();
    let mut pack_previews: HashMap<String, String> = HashMap::new();

    let pack_key = |it: &LibraryItem| -> String {
        it.uproject_path
            .clone()
            .or_else(|| it.pack_name.clone())
            .unwrap_or_else(|| it.root_path.clone())
    };

    for item in items.iter() {
        if item.kind != AssetKind::Uasset {
            continue;
        }
        let key = pack_key(item);
        *pack_counts.entry(key.clone()).or_insert(0) += 1;
        if let Some(ref prev) = item.preview_image
            && !pack_previews.contains_key(&key)
        {
            pack_previews.insert(key, prev.clone());
        }
    }

    for item in items.iter_mut() {
        if item.kind != AssetKind::Uasset {
            continue;
        }
        let key = pack_key(item);
        if item.preview_image.is_none()
            && let Some(fallback_prev) = pack_previews.get(&key)
        {
            item.preview_image = Some(fallback_prev.clone());
        }
        if item.preview_image.is_none()
            && let Some(ref pack_name) = item.pack_name
        {
            let candidate_dir = Path::new(&item.root_path).join(pack_name);
            if candidate_dir.is_dir()
                && let Some(found) = find_pack_level_preview_in_dir(&candidate_dir)
            {
                item.preview_image = Some(found);
            }
        }
        if let Some(ref ver) = item.engine_version {
            let ver_tag = format!("ue-{}", ver.to_lowercase());
            if !item.tags.contains(&ver_tag) {
                item.tags.push(ver_tag);
            }
        }
        if let Some(count) = pack_counts.get(&key)
            && *count > 1
        {
            let pack_tag = format!("pack-assets:{}", count);
            item.tags.retain(|t| !t.starts_with("pack-assets:"));
            item.tags.push(pack_tag);
        }
    }
}

/// Summarize Unreal Engine asset packs across library items.
pub fn summarize_unreal_packs(items: &[LibraryItem]) -> Vec<UnrealPackSummary> {
    let mut map: HashMap<String, UnrealPackSummary> = HashMap::new();
    for item in items {
        if item.kind != AssetKind::Uasset {
            continue;
        }
        let key = item
            .uproject_path
            .clone()
            .or_else(|| item.pack_name.clone())
            .unwrap_or_else(|| item.root_path.clone());
        let entry = map.entry(key).or_insert_with(|| UnrealPackSummary {
            pack_name: item
                .pack_name
                .clone()
                .unwrap_or_else(|| "UnrealPack".to_string()),
            uproject_path: item.uproject_path.clone(),
            engine_version: item.engine_version.clone(),
            asset_count: 0,
            preview_image: item.preview_image.clone(),
        });
        entry.asset_count += 1;
        if entry.engine_version.is_none() {
            entry.engine_version = item.engine_version.clone();
        }
        if entry.preview_image.is_none() {
            entry.preview_image = item.preview_image.clone();
        }
    }
    let mut out: Vec<UnrealPackSummary> = map.into_values().collect();
    out.sort_by(|a, b| a.pack_name.cmp(&b.pack_name));
    out
}
