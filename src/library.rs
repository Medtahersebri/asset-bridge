use crate::classifier::{
    canonical_stem_and_rank, canonical_variation_key, detect_uniform_scalar, probe_image_header,
    VisionClassifier,
};
use crate::connectors::dcc_inbox_dir;
pub use crate::substance::SubstanceMetadata;
use crate::unreal_pack::{
    annotate_unreal_pack_metadata, discover_uasset_location, extract_uasset_preview,
};
use crate::{
    default_type_map, discover_textures, generate_script_with_engine, infer_material_type, load_type_map,
    normalize_path, AssetStub, GenerateResult, PassConfig, TypeMapConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, TryLockError};
use std::time::{Duration, UNIX_EPOCH};
use walkdir::WalkDir;

static LIBRARY_SAVE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static LIBRARY_TX_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static LIBRARY_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static STUDIO_READ_ONLY_CLI: AtomicBool = AtomicBool::new(false);

pub const DEFAULT_LIBRARY_FILE: &str = "asset_bridge_library.json";

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct PathMapping {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct StudioConfig {
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub path_mappings: Vec<PathMapping>,
}

pub fn set_studio_read_only_override(enabled: bool) {
    STUDIO_READ_ONLY_CLI.store(enabled, Ordering::Relaxed);
}

pub fn is_studio_read_only_override() -> bool {
    if STUDIO_READ_ONLY_CLI.load(Ordering::Relaxed) {
        return true;
    }
    std::env::var("ASSET_BRIDGE_READ_ONLY")
        .map(|v| {
            let t = v.trim();
            t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
        })
        .unwrap_or(false)
}

pub fn studio_config_path() -> PathBuf {
    crate::connectors::bridge_home_dir().join("studio_config.json")
}

pub fn load_studio_config_from(path: &Path) -> io::Result<StudioConfig> {
    if !path.exists() {
        return Ok(StudioConfig::default());
    }
    let text = fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn save_studio_config_to(path: &Path, config: &StudioConfig) -> io::Result<()> {
    let json = serde_json::to_string_pretty(config)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, json.as_bytes())
}

pub fn load_studio_config() -> StudioConfig {
    load_studio_config_from(&studio_config_path()).unwrap_or_default()
}

pub fn save_studio_config(config: &StudioConfig) -> io::Result<()> {
    save_studio_config_to(&studio_config_path(), config)
}

pub fn is_studio_read_only() -> bool {
    is_studio_read_only_override() || load_studio_config().read_only
}

fn normalize_mapping_prefix(s: &str) -> String {
    let replaced = s.trim().replace('\\', "/");
    if replaced == "/" {
        replaced
    } else {
        replaced.trim_end_matches('/').to_string()
    }
}

fn is_windows_prefix(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || p.starts_with("//")
}

/// Remap a stored studio/NAS path to a local workstation path using per-user `PathMapping` rules.
/// Normalizes `\` vs `/` separators and matches Windows drive/UNC prefixes case-insensitively.
pub fn remap_studio_path(path: &str, mappings: &[PathMapping]) -> String {
    if path.is_empty() || mappings.is_empty() {
        return path.to_string();
    }
    let norm_path = path.replace('\\', "/");
    let mut best_match: Option<(usize, String, &str)> = None;

    for m in mappings {
        let norm_from = normalize_mapping_prefix(&m.from);
        let norm_to = normalize_mapping_prefix(&m.to);
        if norm_from.is_empty() || norm_to.is_empty() {
            continue;
        }
        let matched_rest = if norm_from == "/" {
            norm_path.starts_with('/').then_some(norm_path.as_str())
        } else if norm_path.len() >= norm_from.len() {
            let prefix = &norm_path[..norm_from.len()];
            let prefix_eq = if is_windows_prefix(&norm_from) {
                prefix.eq_ignore_ascii_case(&norm_from)
            } else {
                prefix == norm_from
            };
            let boundary_ok = norm_path.len() == norm_from.len()
                || norm_path.as_bytes()[norm_from.len()] == b'/';
            if prefix_eq && boundary_ok {
                Some(&norm_path[norm_from.len()..])
            } else {
                None
            }
        } else {
            None
        };

        if let Some(rest) = matched_rest {
            let take = match &best_match {
                Some((best_len, _, _)) => norm_from.len() > *best_len,
                None => true,
            };
            if take {
                best_match = Some((norm_from.len(), norm_to, rest));
            }
        }
    }

    match best_match {
        Some((_, norm_to, rest)) => {
            if norm_to == "/" {
                if rest.is_empty() {
                    "/".to_string()
                } else {
                    rest.to_string()
                }
            } else if rest.is_empty() {
                norm_to
            } else if rest.starts_with('/') {
                format!("{norm_to}{rest}")
            } else {
                format!("{norm_to}/{rest}")
            }
        }
        None => path.to_string(),
    }
}

fn remap_item_paths(item: &mut LibraryItem, mappings: &[PathMapping]) {
    item.root_path = remap_studio_path(&item.root_path, mappings);
    if let Some(ref mut preview) = item.preview_image {
        *preview = remap_studio_path(preview, mappings);
    }
    if let Some(ref mut uproject) = item.uproject_path {
        *uproject = remap_studio_path(uproject, mappings);
    }
    for v in &mut item.variations {
        remap_item_paths(v, mappings);
    }
}

/// Apply per-user studio path mappings in memory without mutating the library file on disk.
pub fn apply_studio_mappings(store: &mut LibraryStore, mappings: &[PathMapping]) {
    if mappings.is_empty() {
        return;
    }
    for src in &mut store.sources {
        src.path = remap_studio_path(&src.path, mappings);
        src.online = Path::new(&src.path).exists();
    }
    for item in &mut store.items {
        remap_item_paths(item, mappings);
    }
}

pub fn load_library_mapped(path: &Path) -> io::Result<LibraryStore> {
    let mut store = load_library(path)?;
    let cfg = load_studio_config();
    apply_studio_mappings(&mut store, &cfg.path_mappings);
    Ok(store)
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Model,
    Material,
    Hdri,
    Gobo,
    Texture,
    Sequence,
    Uasset,
    Volume,
    LightProfile,
    Decal,
    Sbsar,
    Audio,
    Video,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LibrarySource {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub item_count: usize,
    pub last_scanned: String,
    #[serde(default)]
    pub online: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LibraryItem {
    pub id: String,
    pub source_id: String,
    pub name: String,
    pub kind: AssetKind,
    pub root_path: String,
    pub mesh: String,
    pub relative_path: String,
    pub material_type: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub preview_image: Option<String>,
    #[serde(default)]
    pub texture_overrides: HashMap<String, String>,
    pub pass_config: PassConfig,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub frame_count: Option<usize>,
    #[serde(default)]
    pub sequence_frames: Vec<String>,
    #[serde(default)]
    pub pack_name: Option<String>,
    #[serde(default)]
    pub lod_variants: Vec<String>,
    #[serde(default)]
    pub uproject_path: Option<String>,
    #[serde(default)]
    pub uasset_package: Option<String>,
    #[serde(default)]
    pub format_ext: Option<String>,
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub classification_confidence: Option<f32>,
    #[serde(default)]
    pub classification_source: Option<String>,
    #[serde(default)]
    pub user_locked: bool,
    #[serde(default)]
    pub uniform_maps: HashMap<String, f32>,
    #[serde(default)]
    pub substance_metadata: Option<SubstanceMetadata>,
    #[serde(default)]
    pub engine_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variations: Vec<LibraryItem>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct LibraryStore {
    #[serde(default)]
    pub sources: Vec<LibrarySource>,
    #[serde(default)]
    pub items: Vec<LibraryItem>,
}

fn strip_res_tokens_for_grouping(s: &str) -> String {
    s.to_lowercase()
        .split(['_', '-', ' ', '/'])
        .filter(|tok| {
            !matches!(
                *tok,
                "" | "16k" | "8k" | "4k" | "2k" | "1k" | "4096" | "2048" | "1024" | "512" | "sm" | "thumb"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn item_resolution_rank(item: &LibraryItem) -> u32 {
    let r = item.resolution.as_deref().unwrap_or("").to_uppercase();
    match r.as_str() {
        "4K" => 500,
        "2K" => 400,
        "8K" => 350,
        "1K" => 300,
        "16K" => 250,
        _ => {
            let n = item.name.to_lowercase();
            if n.contains("4k") {
                500
            } else if n.contains("2k") {
                400
            } else if n.contains("8k") {
                350
            } else if n.contains("1k") {
                300
            } else {
                100
            }
        }
    }
}

fn parent_dir_for_grouping(item: &LibraryItem) -> String {
    let norm = item.relative_path.replace('\\', "/");
    match norm.rsplit_once('/') {
        Some((parent, _)) => strip_res_tokens_for_grouping(parent),
        None => String::new(),
    }
}

fn has_resolution_token(item: &LibraryItem) -> bool {
    let combined = format!("{} {}", item.name, item.relative_path).to_lowercase();
    combined
        .split(['_', '-', ' ', '/', '.'])
        .any(|tok| matches!(tok, "16k" | "8k" | "4k" | "2k" | "1k" | "4096" | "2048" | "1024" | "512" | "sm" | "thumb"))
}

/// Group 4K/8K resolution variants into a single primary item per folder/stem.
pub fn group_library_resolutions(store: &LibraryStore) -> LibraryStore {
    let mut bucket_order: Vec<String> = Vec::new();
    let mut buckets: HashMap<String, Vec<LibraryItem>> = HashMap::new();

    for item in &store.items {
        let key = if !has_resolution_token(item) {
            item.id.clone()
        } else {
            let parent = parent_dir_for_grouping(item);
            let base = strip_res_tokens_for_grouping(&item.name);
            let stem = if base.is_empty() {
                item.name.to_lowercase()
            } else {
                base
            };
            format!("{}::{:?}::{}::{}", item.source_id, item.kind, parent, stem)
        };
        if !buckets.contains_key(&key) {
            bucket_order.push(key.clone());
        }
        buckets.entry(key).or_default().push(item.clone());
    }

    let mut grouped = Vec::with_capacity(bucket_order.len());
    for key in bucket_order {
        if let Some(mut group) = buckets.remove(&key) {
            group.sort_by(|a, b| {
                item_resolution_rank(b)
                    .cmp(&item_resolution_rank(a))
                    .then_with(|| a.name.cmp(&b.name))
            });
            grouped.push(group.remove(0));
        }
    }

    LibraryStore {
        sources: store.sources.clone(),
        items: grouped,
    }
}

/// Group duplicate and near-duplicate material/asset variations (e.g. `_v1`/`_v2`, `_var1`,
/// `_tint`, `_alt`, `_lod0..4`, `_1x/_2x`, trailing color/variant tokens) within the same
/// source, kind, and parent folder, attaching `variation_group`, `variation_count`, and
/// `variations` to grouped primary items.
pub fn group_library_variations(store: &LibraryStore) -> LibraryStore {
    let mut bucket_order: Vec<String> = Vec::new();
    let mut buckets: HashMap<String, (String, Vec<LibraryItem>)> = HashMap::new();

    for item in &store.items {
        let var_key = canonical_variation_key(&item.name);
        let parent = parent_dir_for_grouping(item);
        let bucket_key = format!(
            "{}::{:?}::{}::{}",
            item.source_id, item.kind, parent, var_key
        );
        if !buckets.contains_key(&bucket_key) {
            bucket_order.push(bucket_key.clone());
        }
        buckets
            .entry(bucket_key)
            .or_insert_with(|| (var_key.clone(), Vec::new()))
            .1
            .push(item.clone());
    }

    let mut grouped = Vec::with_capacity(bucket_order.len());
    for bucket_key in bucket_order {
        if let Some((var_key, mut group)) = buckets.remove(&bucket_key) {
            if group.len() == 1 {
                grouped.push(group.remove(0));
            } else {
                group.sort_by(|a, b| {
                    item_resolution_rank(b)
                        .cmp(&item_resolution_rank(a))
                        .then_with(|| a.name.cmp(&b.name))
                });
                let variations: Vec<LibraryItem> = group
                    .iter()
                    .map(|m| {
                        let mut c = m.clone();
                        c.variation_group = Some(var_key.clone());
                        c.variation_count = None;
                        c.variations = Vec::new();
                        c
                    })
                    .collect();
                let mut primary = group.remove(0);
                primary.variation_group = Some(var_key);
                primary.variation_count = Some(variations.len());
                primary.variations = variations;
                grouped.push(primary);
            }
        }
    }

    LibraryStore {
        sources: store.sources.clone(),
        items: grouped,
    }
}

pub fn load_library(path: &Path) -> io::Result<LibraryStore> {
    if !path.exists() {
        return Ok(LibraryStore::default());
    }
    let text = fs::read_to_string(path)?;
    let mut store: LibraryStore =
        serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    for src in &mut store.sources {
        src.online = Path::new(&src.path).exists();
    }
    // Backfill preview_image for HDRIs/Gobos/Textures saved before .hdr/.exr previews were enabled
    for item in &mut store.items {
        if item.preview_image.is_none()
            && matches!(
                item.kind,
                AssetKind::Hdri | AssetKind::Gobo | AssetKind::Texture | AssetKind::Decal
            )
        {
            item.preview_image = Some(format!(
                "{}/{}",
                item.root_path.trim_end_matches('/'),
                item.relative_path.trim_start_matches('/')
            ));
        }
    }
    Ok(store)
}

pub fn save_library(path: &Path, store: &LibraryStore) -> io::Result<()> {
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let _guard = LIBRARY_SAVE_LOCK
        .lock()
        .map_err(|_| io::Error::other("Library save lock poisoned"))?;

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let seq = LIBRARY_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("library.json");
    let tmp_name = format!("{}.{}.{}.tmp", file_name, std::process::id(), seq);
    let tmp_path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    };

    if let Err(err) = fs::write(&tmp_path, json.as_bytes()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn normalize_root_path(root_dir: &Path) -> String {
    let s = normalize_path(root_dir);
    let trimmed = s.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("{trimmed}/")
    } else {
        trimmed.to_string()
    }
}

/// Split PascalCase/camelCase/underscores/dashes into lowercase descriptive tokens.
pub fn split_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = input.chars().collect();
    for i in 0..chars.len() {
        let c = chars[i];
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(cur.to_lowercase());
                cur.clear();
            }
            continue;
        }
        if c.is_uppercase()
            && !cur.is_empty()
            && (chars.get(i - 1).map(|p| p.is_lowercase()).unwrap_or(false)
                || chars.get(i + 1).map(|n| n.is_lowercase()).unwrap_or(false))
        {
            tokens.push(cur.to_lowercase());
            cur.clear();
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        tokens.push(cur.to_lowercase());
    }
    tokens
}

fn is_noise_token(t: &str) -> bool {
    if t.len() < 2 {
        return true;
    }
    if t.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    // Skip GSG pack codes like ma020, a001, gsg
    if t == "gsg" || t == "fbx" || t == "obj" || t == "png" || t == "jpg" || t == "exr" {
        return true;
    }
    if (t.starts_with("ma") && t.len() >= 3 && t.len() <= 5 && t[2..].chars().all(|c| c.is_ascii_digit()))
        || (t.starts_with('a') && t.len() >= 3 && t.len() <= 5 && t[1..].chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    false
}

/// Infer a rich category from folder path + asset filename + YAML material types.
pub fn infer_rich_category(
    path: &Path,
    root: &Path,
    kind: &AssetKind,
    config: &TypeMapConfig,
) -> String {
    match kind {
        AssetKind::Hdri => return "hdri".to_string(),
        AssetKind::Gobo => return "gobo".to_string(),
        AssetKind::Volume => return "volume".to_string(),
        AssetKind::LightProfile => return "lighting".to_string(),
        AssetKind::Decal => return "decals".to_string(),
        AssetKind::Sbsar => return "substance".to_string(),
        AssetKind::Audio => return "audio".to_string(),
        AssetKind::Video => return "video".to_string(),
        AssetKind::Sequence => {
            let lower = normalize_path(path).to_lowercase();
            if lower.contains("gobo") {
                return "gobo".to_string();
            }
        }
        _ => {}
    }

    let rel = path.strip_prefix(root).unwrap_or(path);
    let text_lower = normalize_path(rel).to_lowercase();
    let tokens: Vec<String> = split_tokens(&text_lower);

    if let Some((plugin_cat, _)) = crate::plugins::match_plugin_classification_rule(&tokens, &text_lower) {
        return plugin_cat;
    }

    let rules: &[(&[&str], &str)] = &[
        (&["skin", "microskin", "face", "pore", "pores", "wrinkle", "wrinkles", "iris", "eyelid", "dermis", "anatomy"], "skin"),
        (&["decal", "decals", "sticker", "stickers", "label", "labels", "sign", "signs", "signage", "graffiti", "poster", "posters"], "decals"),
        (&["mask", "masks", "alpha", "alphas", "opacity", "stencil", "stencils", "cutout", "cutouts"], "masks"),
        (&["imperfection", "imperfections", "scratch", "scratches", "fingerprint", "fingerprints", "smudge", "smudges", "dust", "grunge", "dirt", "stain", "stains"], "imperfections"),
        (&["noise", "perlin", "voronoi", "fractal", "caustic", "caustics", "ripple", "ripples"], "patterns"),
        (&["metal", "metals", "steel", "copper", "brass", "iron", "chrome", "aluminum", "aluminium", "gold", "silver", "titanium"], "metal"),
        (&["wood", "woods", "timber", "oak", "walnut", "pine", "maple", "birch", "plank", "planks", "parquet"], "wood"),
        (&["glass", "crystal", "window", "windows", "mirror", "mirrors", "lens", "lenses"], "glass"),
        (&["cloth", "fabric", "fabrics", "textile", "textiles", "linen", "cotton", "wool", "velvet", "silk", "curtain", "curtains", "carpet", "rug", "rugs"], "cloth"),
        (&["stone", "stones", "marble", "granite", "slate", "rock", "rocks", "brick", "bricks", "terrazzo", "travertine", "cobble", "cobblestone", "flagstone", "sandstone", "limestone", "ceramic", "porcelain"], "stone"),
        (&["concrete", "cement", "plaster", "stucco", "asphalt"], "concrete"),
        (&["leather", "hide", "suede"], "leather"),
        (&["plastic", "plastics", "polymer", "acrylic", "rubber", "vinyl"], "plastic"),
        (&["foliage", "plant", "plants", "tree", "trees", "leaf", "leaves", "grass", "botanical", "nature"], "foliage"),
        (&["building", "buildings", "city", "arch", "baseboard", "column", "columns", "door", "doors", "wall", "walls", "roof", "roofs", "warehouse", "walkup", "architecture"], "architecture"),
        (&["chair", "chairs", "table", "tables", "sofa", "desk", "lamp", "lamps", "cabinet", "shelf", "shelves", "furniture", "couch", "bed"], "furniture"),
        (&["weapon", "weapons", "sword", "swords", "gun", "guns", "rifle", "axe", "katana", "knife", "knives", "grenade", "shield"], "weapons"),
        (&["lighting", "softbox", "umbrella", "spotlight", "spotlights", "arealight", "area_light"], "lighting"),
        (&["studio", "backdrop", "backdrops", "cyc", "photography", "prop", "props", "doodad", "doodads"], "props"),
    ];

    for (keywords, category) in rules {
        if tokens.iter().any(|t| keywords.contains(&t.as_str()))
            || keywords
                .iter()
                .any(|kw| kw.contains('_') && text_lower.contains(kw))
        {
            return (*category).to_string();
        }
    }

    infer_material_type(path, root, config)
}

/// Extract clean searchable tags from the relative path & filename.
pub fn extract_smart_tags(rel_path: &str, kind: &AssetKind, category: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let push = |t: String, tags: &mut Vec<String>, seen: &mut HashSet<String>| {
        if !t.is_empty() && seen.insert(t.clone()) {
            tags.push(t);
        }
    };

    push(category.to_string(), &mut tags, &mut seen);
    let kind_tag = match kind {
        AssetKind::Model => "3d",
        AssetKind::Material => "material",
        AssetKind::Hdri => "hdri",
        AssetKind::Gobo => "gobo",
        AssetKind::Texture => "texture",
        AssetKind::Sequence => "sequence",
        AssetKind::Uasset => "unreal",
        AssetKind::Volume => "vdb",
        AssetKind::LightProfile => "ies",
        AssetKind::Decal => "decal",
        AssetKind::Sbsar => "sbsar",
        AssetKind::Audio => "audio",
        AssetKind::Video => "video",
    };
    push(kind_tag.to_string(), &mut tags, &mut seen);

    let lower_path = rel_path.to_lowercase();
    if lower_path.ends_with(".usd")
        || lower_path.ends_with(".usda")
        || lower_path.ends_with(".usdc")
        || lower_path.ends_with(".usdz")
    {
        push("usd".to_string(), &mut tags, &mut seen);
    }
    if lower_path.contains("megascans") || lower_path.contains("quixel") {
        push("megascans".to_string(), &mut tags, &mut seen);
    }
    if lower_path.contains("kitbash") || lower_path.contains("kb3d") {
        push("kitbash".to_string(), &mut tags, &mut seen);
    }
    if lower_path.contains("atlas") {
        push("atlas".to_string(), &mut tags, &mut seen);
    }
    if category == "foliage"
        || lower_path.contains("foliage")
        || lower_path.contains("3d_plant")
        || lower_path.contains("3dplant")
        || lower_path.contains("botanical")
    {
        push("foliage".to_string(), &mut tags, &mut seen);
    }
    if category == "decals" || *kind == AssetKind::Decal || lower_path.contains("decal") {
        push("decal".to_string(), &mut tags, &mut seen);
    }

    for seg in rel_path.split('/') {
        for tok in split_tokens(seg) {
            if !is_noise_token(&tok) && tags.len() < 12 {
                push(tok, &mut tags, &mut seen);
            }
        }
    }
    tags
}

fn infer_uasset_class_tag(stem: &str, ext: &str) -> &'static str {
    if ext == "umap" {
        return "level";
    }
    let up = stem.to_uppercase();
    if up.starts_with("SM_") {
        "static-mesh"
    } else if up.starts_with("SK_") {
        "skeletal-mesh"
    } else if up.starts_with("MI_") {
        "material-instance"
    } else if up.starts_with("M_") {
        "material"
    } else if up.starts_with("BP_") {
        "blueprint"
    } else if up.starts_with("NS_") || up.starts_with("NE_") {
        "niagara"
    } else if up.starts_with("T_") {
        "texture"
    } else {
        "unreal-asset"
    }
}

fn find_preview_image(
    dir: &Path,
    root: &Path,
    texture_overrides: &HashMap<String, String>,
) -> Option<String> {
    let preview_exts = ["png", "jpg", "jpeg", "webp"];
    for entry in WalkDir::new(dir)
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
        if !preview_exts.contains(&ext.as_str()) {
            continue;
        }
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if stem.contains("preview") || stem.contains("thumb") || stem.contains("render") {
            return Some(normalize_path(p));
        }
    }
    texture_overrides
        .get("BASE_COLOR")
        .map(|rel| normalize_path(&root.join(rel)))
}

const MAX_ORBX_ZIP_ENTRIES: usize = 2048;
const MAX_ORBX_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;

/// Safely inspect an `.orbx` (ZIP-format Octane package) central directory and extract an embedded
/// preview image (`preview.png`, `thumbnail.png`, `*.png`/`*.jpg`) into `previews_dir`.
pub fn extract_orbx_preview_to(
    path: &Path,
    previews_dir: &Path,
    item_id: &str,
) -> Option<String> {
    use std::io::Read;

    let file = fs::File::open(path).ok()?;
    let reader = io::BufReader::new(file);
    let mut archive = zip::ZipArchive::new(reader).ok()?;

    let entry_count = archive.len().min(MAX_ORBX_ZIP_ENTRIES);
    // Tuple: (priority_tier, path_depth, neg_size, index, out_ext)
    // Lower priority_tier and lower path_depth are preferred.
    let mut best: Option<(u8, usize, std::cmp::Reverse<u64>, usize, &'static str)> = None;

    for i in 0..entry_count {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name();
        if raw_name.contains("..") || raw_name.starts_with('/') || raw_name.starts_with('\\') {
            continue;
        }
        let Some(safe_rel) = entry.enclosed_name() else {
            continue;
        };
        let Some(ext_os) = safe_rel.extension() else {
            continue;
        };
        let ext = ext_os.to_string_lossy().to_lowercase();
        let out_ext: &'static str = match ext.as_str() {
            "png" => "png",
            "jpg" | "jpeg" => "jpg",
            _ => continue,
        };
        if entry.size() == 0 || entry.size() > MAX_ORBX_PREVIEW_BYTES {
            continue;
        }

        let file_name = safe_rel
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let stem = safe_rel
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        let priority = if matches!(file_name.as_str(), "preview.png" | "preview.jpg" | "preview.jpeg") {
            0
        } else if matches!(
            file_name.as_str(),
            "thumbnail.png" | "thumbnail.jpg" | "thumbnail.jpeg" | "thumb.png" | "thumb.jpg" | "thumb.jpeg"
        ) {
            1
        } else if stem.contains("preview") || stem.contains("thumb") || stem.contains("render") {
            2
        } else {
            3
        };

        let depth = safe_rel.components().count();
        let candidate = (priority, depth, std::cmp::Reverse(entry.size()), i, out_ext);
        if best.map(|b| candidate < b).unwrap_or(true) {
            best = Some(candidate);
        }
    }

    let (_, _, _, best_idx, out_ext) = best?;
    let entry = archive.by_index(best_idx).ok()?;
    let mut buf = Vec::new();
    if entry
        .take(MAX_ORBX_PREVIEW_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
    {
        return None;
    }
    if buf.is_empty() || (buf.len() as u64) > MAX_ORBX_PREVIEW_BYTES {
        return None;
    }
    if image::load_from_memory(&buf).is_err() {
        return None;
    }

    fs::create_dir_all(previews_dir).ok()?;
    let out_path = previews_dir.join(format!("{item_id}.{out_ext}"));
    fs::write(&out_path, &buf).ok()?;
    Some(normalize_path(&out_path))
}

/// Extract an embedded preview image from an `.orbx` package into the default previews cache.
pub fn extract_orbx_preview(path: &Path, item_id: &str) -> Option<String> {
    let previews_dir = crate::connectors::bridge_home_dir().join("previews");
    extract_orbx_preview_to(path, &previews_dir, item_id)
}

fn sanitize_id(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect()
}

fn classify_with_confidence(
    path: &Path,
    root: &Path,
    kind: &AssetKind,
    header_props: Option<&crate::classifier::ImageHeaderProps>,
    preview_for_ai: Option<&Path>,
    config: &TypeMapConfig,
) -> (String, f32, String, Vec<String>) {
    match kind {
        AssetKind::Hdri => return ("hdri".to_string(), 0.96, "header".to_string(), Vec::new()),
        AssetKind::Gobo => return ("gobo".to_string(), 0.92, "rules".to_string(), Vec::new()),
        AssetKind::Volume => return ("volume".to_string(), 0.95, "header".to_string(), Vec::new()),
        AssetKind::LightProfile => return ("lighting".to_string(), 0.95, "header".to_string(), Vec::new()),
        AssetKind::Decal => return ("decals".to_string(), 0.88, "rules".to_string(), Vec::new()),
        AssetKind::Sbsar => return ("substance".to_string(), 0.95, "header".to_string(), Vec::new()),
        AssetKind::Audio => return ("audio".to_string(), 0.95, "header".to_string(), Vec::new()),
        AssetKind::Video => return ("video".to_string(), 0.95, "header".to_string(), Vec::new()),
        _ => {}
    }

    let cat = infer_rich_category(path, root, kind, config);
    let mut conf = if cat != "default" { 0.82_f32 } else { 0.25_f32 };
    let mut source = if cat != "default" { "rules" } else { "unsure" }.to_string();
    let extra_tags: Vec<String> = Vec::new();

    if let Some(p) = header_props
        && p.is_equirectangular
        && cat == "hdri"
    {
        conf = 0.96;
        source = "header".to_string();
    }

    // If rules are not confident, leave as fallback during fast scan (users can run AI Classify anytime)
    let _ = preview_for_ai;

    (cat, conf, source, extra_tags)
}

/// Run the bundled MobileCLIP2-S0 vision classifier over any non-locked items with low confidence or "default" category.
pub fn smart_classify_library(library_path: &Path) -> io::Result<usize> {
    smart_classify_library_with_progress(library_path, |_, _, _, _| {})
}

pub fn smart_classify_library_with_progress<F>(
    library_path: &Path,
    mut on_progress: F,
) -> io::Result<usize>
where
    F: FnMut(usize, usize, usize, &str),
{
    let mut store = load_library(library_path)?;
    let Some(lock) = VisionClassifier::global() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Bundled MobileCLIP model or onnxruntime.dll failed to load",
        ));
    };

    let candidate_indices: Vec<usize> = store
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            !item.user_locked
                && (item.material_type == "default"
                    || item.classification_confidence.unwrap_or(0.5) < 0.65)
        })
        .map(|(idx, _)| idx)
        .collect();

    let total = candidate_indices.len();
    let mut updated = 0usize;
    let mut guard = lock
        .lock()
        .map_err(|_| io::Error::other("Vision classifier lock poisoned"))?;

    for (pos, idx) in candidate_indices.into_iter().enumerate() {
        let item = &mut store.items[idx];
        let mut img_candidate: Option<PathBuf> = None;

        if let Some(ref prev) = item.preview_image {
            let p = PathBuf::from(prev);
            if p.is_file() {
                img_candidate = Some(p);
            } else {
                let joined = Path::new(&item.root_path).join(prev);
                if joined.is_file() {
                    img_candidate = Some(joined);
                }
            }
        }
        if img_candidate.is_none()
            && let Some(bc) = item.texture_overrides.get("BASE_COLOR")
        {
            let joined = Path::new(&item.root_path).join(bc);
            if joined.is_file() {
                img_candidate = Some(joined);
            }
        }

        if let Some(p) = img_candidate {
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tga" | "tif" | "tiff"
            )
                && let Some(pred) = guard.classify_image(&p)
            {
                if pred.is_junk {
                    item.classification_confidence = Some(pred.confidence);
                    item.classification_source = Some("ai-non-asset".to_string());
                    if let Some(reason) = pred.junk_reason
                        && !item.tags.contains(&reason)
                    {
                        item.tags.push(reason);
                    }
                    updated += 1;
                } else if pred.is_unsure || pred.confidence < 0.30 {
                    item.classification_confidence = Some(pred.confidence);
                    item.classification_source = Some("unsure".to_string());
                    updated += 1;
                } else if pred.confidence >= 0.30 {
                    item.material_type = pred.category;
                    item.classification_confidence = Some(pred.confidence);
                    item.classification_source = Some("ai".to_string());
                    for t in pred.top_tags {
                        if !item.tags.contains(&t) {
                            item.tags.push(t);
                        }
                    }
                    updated += 1;
                }
            }
        }

        if pos == 0 || (pos + 1) % 5 == 0 || pos + 1 == total {
            on_progress(pos + 1, total, updated, &item.name);
        }
    }

    if updated > 0 {
        save_library(library_path, &store)?;
    }
    Ok(updated)
}

/// Cook and render a `.sbs` or `.sbsar` Substance material preview + PBR maps using installed Substance CLI tools.
pub fn render_sbs_preview_item(library_path: &Path, item_id: &str) -> io::Result<LibraryItem> {
    let mut store = load_library(library_path)?;
    let idx = store
        .items
        .iter()
        .position(|i| i.id == item_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Item not found"))?;
    let sbs_path = Path::new(&store.items[idx].root_path).join(&store.items[idx].relative_path);
    if !sbs_path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Source Substance file not found on disk (drive may be offline).",
        ));
    }
    let res = crate::substance::cook_and_render_substance(&sbs_path, item_id)?;
    let item = &mut store.items[idx];
    item.preview_image = Some(res.preview_image);
    for (k, v) in res.texture_overrides {
        item.texture_overrides.insert(k, v);
    }
    let mut meta = item.substance_metadata.clone().unwrap_or_default();
    if meta.graphs.is_empty() {
        meta.graphs = res.metadata.graphs;
    }
    if meta.outputs.is_empty() {
        meta.outputs = res.metadata.outputs;
    }
    if meta.parameters.is_empty() {
        meta.parameters = res.metadata.parameters;
    }
    meta.rendered_maps = res.metadata.rendered_maps;
    item.substance_metadata = Some(meta);

    let updated = item.clone();
    save_library(library_path, &store)?;
    Ok(updated)
}

/// Batch cook & render previews and PBR maps for all online `.sbs` / `.sbsar` items missing a `preview_image` or rendered maps.
pub fn batch_render_sbs_with_progress<F>(library_path: &Path, mut on_progress: F) -> io::Result<usize>
where
    F: FnMut(usize, usize, usize, &str),
{
    if crate::substance::find_substance_cli().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Adobe Substance 3D Designer (sbscooker.exe / sbsrender.exe) not found.",
        ));
    }
    let mut store = load_library(library_path)?;
    let indices: Vec<usize> = store
        .items
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            it.kind == AssetKind::Sbsar
                && matches!(it.format_ext.as_deref(), Some("sbs") | Some("sbsar"))
                && (it.preview_image.is_none() || it.texture_overrides.is_empty())
                && Path::new(&it.root_path).join(&it.relative_path).is_file()
        })
        .map(|(i, _)| i)
        .collect();
    let total = indices.len();
    let mut rendered = 0usize;
    for (pos, idx) in indices.into_iter().enumerate() {
        let item_id = store.items[idx].id.clone();
        let item_name = store.items[idx].name.clone();
        let sbs_path = Path::new(&store.items[idx].root_path).join(&store.items[idx].relative_path);
        if let Ok(res) = crate::substance::cook_and_render_substance(&sbs_path, &item_id) {
            let item = &mut store.items[idx];
            item.preview_image = Some(res.preview_image);
            for (k, v) in res.texture_overrides {
                item.texture_overrides.insert(k, v);
            }
            let mut meta = item.substance_metadata.clone().unwrap_or_default();
            if meta.graphs.is_empty() {
                meta.graphs = res.metadata.graphs;
            }
            if meta.outputs.is_empty() {
                meta.outputs = res.metadata.outputs;
            }
            if meta.parameters.is_empty() {
                meta.parameters = res.metadata.parameters;
            }
            meta.rendered_maps = res.metadata.rendered_maps;
            item.substance_metadata = Some(meta);
            rendered += 1;
            if rendered.is_multiple_of(5) {
                let _ = save_library(library_path, &store);
            }
        }
        on_progress(pos + 1, total, rendered, &item_name);
    }
    if rendered > 0 {
        save_library(library_path, &store)?;
    }
    Ok(rendered)
}
fn now_iso_like() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

fn is_ignored_dir(entry: &walkdir::DirEntry) -> bool {
    if !entry.file_type().is_dir() {
        return false;
    }
    let name = entry.file_name().to_string_lossy().to_lowercase();
    matches!(
        name.as_str(),
        "__macosx"
            | ".git"
            | "intermediate"
            | "saved"
            | "deriveddatacache"
            | "binaries"
            | "screenshots"
            | "memes"
            | "node_modules"
            | ".vscode"
            | ".idea"
    )
}

fn is_non_asset_junk_image(
    lower_rel: &str,
    stem_lower: &str,
    props: Option<&crate::classifier::ImageHeaderProps>,
) -> bool {
    if stem_lower.starts_with("screenshot")
        || stem_lower.starts_with("screen shot")
        || stem_lower.starts_with("screen_capture")
        || stem_lower.starts_with("snip")
        || stem_lower.starts_with("whatsapp")
        || stem_lower.starts_with("img_")
        || stem_lower.starts_with("pxl_")
        || stem_lower.starts_with("dsc_")
        || stem_lower.contains("meme")
    {
        return true;
    }
    let in_3d_folder = lower_rel.contains("texture")
        || lower_rel.contains("material")
        || lower_rel.contains("/maps/")
        || lower_rel.contains("hdri")
        || lower_rel.contains("gobo")
        || lower_rel.contains("decal")
        || lower_rel.contains("surface")
        || lower_rel.contains("megascans");
    if !in_3d_folder
        && let Some(p) = props
        && matches!(
            (p.width, p.height),
            (1920, 1080) | (1280, 720) | (2560, 1440) | (1080, 1920) | (1366, 768)
        )
    {
        return true;
    }
    false
}

fn split_lod_stem(stem: &str) -> Option<(String, u32)> {
    let trimmed = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &stem[trimmed.len()..];
    if digits.is_empty() {
        return None;
    }
    let num = digits.parse::<u32>().ok()?;
    for sep in ["_lod_", "-lod-", "_lod", "-lod", " lod"] {
        if trimmed.len() >= sep.len() {
            let split_at = trimmed.len() - sep.len();
            if trimmed.is_char_boundary(split_at)
                && trimmed[split_at..].eq_ignore_ascii_case(sep)
            {
                let base = trimmed[..split_at]
                    .trim_end_matches(['_', '-', ' '])
                    .to_string();
                if !base.is_empty() {
                    return Some((base, num));
                }
            }
        }
    }
    None
}

fn infer_pack_name(path: &Path, root_dir: &Path) -> Option<String> {
    let rel = path.strip_prefix(root_dir).ok()?;
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str().map(|s| s.to_string()))
        .collect();
    for i in 0..parts.len().saturating_sub(1) {
        let lower = parts[i].to_lowercase();
        if matches!(
            lower.as_str(),
            "meshes" | "models" | "geometry" | "textures" | "maps" | "content"
        ) && i > 0
        {
            return Some(parts[i - 1].clone());
        }
        if lower.starts_with("kb3d_") || lower.contains("kitbash") {
            return Some(parts[i].clone());
        }
    }
    None
}

struct LockedItemState {
    material_type: String,
    tags: Vec<String>,
    favorite: bool,
    preview_image: Option<String>,
    texture_overrides: HashMap<String, String>,
    uniform_maps: HashMap<String, f32>,
    substance_metadata: Option<SubstanceMetadata>,
}

/// Scan a folder path for 3D Models, Materials, HDRIs, Gobos, and Standalone Textures.
pub fn add_or_rescan_source(
    library_path: &Path,
    name: String,
    root_dir: &Path,
    default_tags: Vec<String>,
    type_map_path: &Path,
) -> io::Result<LibraryStore> {
    add_or_rescan_source_with_progress(library_path, name, root_dir, default_tags, type_map_path, |_, _, _| {})
}

/// Progress-reporting variant of `add_or_rescan_source`.
pub fn add_or_rescan_source_with_progress<F>(
    library_path: &Path,
    name: String,
    root_dir: &Path,
    default_tags: Vec<String>,
    type_map_path: &Path,
    mut on_progress: F,
) -> io::Result<LibraryStore>
where
    F: FnMut(usize, usize, &str),
{
    if !root_dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Path does not exist: {}", root_dir.display()),
        ));
    }

    let type_map_config = if type_map_path.exists() {
        load_type_map(type_map_path)?
    } else {
        default_type_map()
    };

    let _tx_guard = LIBRARY_TX_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut store = load_library(library_path)?;
    let root_norm = normalize_root_path(root_dir);
    let source_id = store
        .sources
        .iter()
        .find(|s| normalize_root_path(Path::new(&s.path)) == root_norm)
        .map(|s| s.id.clone())
        .unwrap_or_else(|| sanitize_id(&root_norm));

    let locked_overrides: HashMap<String, LockedItemState> = store
        .items
        .iter()
        .filter(|i| i.source_id == source_id && i.user_locked)
        .map(|i| {
            (
                i.id.clone(),
                LockedItemState {
                    material_type: i.material_type.clone(),
                    tags: i.tags.clone(),
                    favorite: i.favorite,
                    preview_image: i.preview_image.clone(),
                    texture_overrides: i.texture_overrides.clone(),
                    uniform_maps: i.uniform_maps.clone(),
                    substance_metadata: i.substance_metadata.clone(),
                },
            )
        })
        .collect();

    let custom_previews: HashMap<String, String> = store
        .items
        .iter()
        .filter(|i| i.source_id == source_id)
        .filter_map(|i| {
            i.preview_image
                .as_ref()
                .filter(|p| p.contains("custom_previews"))
                .map(|p| (i.id.clone(), p.clone()))
        })
        .collect();

    store.items.retain(|item| item.source_id != source_id);

    let mesh_exts = [
        "fbx", "obj", "gltf", "glb", "blend", "usd", "usda", "usdc", "usdz", "abc",
        "stl", "ply", "dae", "3ds", "lwo", "c4d", "ma", "mb", "max",
        "hip", "hiplc", "hipnc", "bgeo", "ztl", "zpr", "spp", "step", "stp", "iges", "igs",
    ];
    let image_exts = ["png", "jpg", "jpeg", "tif", "tiff", "exr", "hdr", "tga", "webp"];
    let mut covered_dirs: HashSet<PathBuf> = HashSet::new();
    let mut covered_files: HashSet<PathBuf> = HashSet::new();
    let mut new_items: Vec<LibraryItem> = Vec::new();
    let mut counter: u32 = 1;

    // Single-pass directory walk to index all files and folders once
    let mut all_files: Vec<PathBuf> = Vec::new();
    let mut all_dirs: Vec<PathBuf> = Vec::new();
    for entry in WalkDir::new(root_dir)
        .into_iter()
        .filter_entry(|e| !is_ignored_dir(e))
        .filter_map(|e| e.ok())
    {
        let p = entry.path();
        if p.is_file() {
            all_files.push(p.to_path_buf());
        } else if p.is_dir() && p != root_dir {
            all_dirs.push(p.to_path_buf());
        }
    }

    // Pass 1: Discover 3D Models with LOD collapsing & KitBash pack detection
    let mut model_groups: HashMap<(PathBuf, String, String), Vec<(u32, PathBuf)>> = HashMap::new();
    for path in &all_files {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !mesh_exts.contains(&ext.as_str()) {
            continue;
        }
        let parent = path.parent().unwrap_or(root_dir).to_path_buf();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Asset".to_string());
        let (base_stem, lod_idx) = split_lod_stem(&stem).unwrap_or((stem.clone(), 0));
        model_groups
            .entry((parent, base_stem, ext))
            .or_default()
            .push((lod_idx, path.to_path_buf()));
    }

    for ((parent, base_stem, ext), mut variants) in model_groups {
        variants.sort_by_key(|(lod, _)| *lod);
        let primary_path = &variants[0].1;
        covered_dirs.insert(parent.clone());

        let rel_path = primary_path.strip_prefix(root_dir).unwrap_or(primary_path);
        let rel_norm = normalize_path(rel_path);
        let lod_variants: Vec<String> = if variants.len() > 1 {
            variants
                .iter()
                .map(|(_, p)| normalize_path(p.strip_prefix(root_dir).unwrap_or(p)))
                .collect()
        } else {
            Vec::new()
        };

        let pack_name = infer_pack_name(primary_path, root_dir);
        let category = infer_rich_category(primary_path, root_dir, &AssetKind::Model, &type_map_config);
        let is_default_cat = category == "default";
        let texture_overrides = discover_textures(primary_path, root_dir);
        for tex_rel in texture_overrides.values() {
            covered_files.insert(root_dir.join(tex_rel));
        }
        if pack_name.is_some()
            && let Some(pack_root) = parent.parent()
        {
            for tex_dir_name in ["Textures", "textures", "Maps", "maps"] {
                let candidate = pack_root.join(tex_dir_name);
                if candidate.is_dir() {
                    covered_dirs.insert(candidate);
                }
            }
        }
        let item_id = format!("{}_{}", source_id, sanitize_id(&rel_norm));
        let preview_image = find_preview_image(&parent, root_dir, &texture_overrides)
            .or_else(|| crate::model_thumb::ensure_model_preview(primary_path, &item_id));

        let item_name = if variants.len() > 1 {
            base_stem
        } else {
            primary_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Asset".to_string())
        };

        let mut tags = default_tags.clone();
        for t in extract_smart_tags(&rel_norm, &AssetKind::Model, &category) {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        if variants.len() > 1 && !tags.contains(&"lod".to_string()) {
            tags.push("lod".to_string());
        }
        if let Some(ref pn) = pack_name {
            let p_tok = pn.to_lowercase();
            if !tags.contains(&p_tok) {
                tags.push(p_tok);
            }
        }

        new_items.push(LibraryItem {
            id: item_id.clone(),
            source_id: source_id.clone(),
            name: item_name.clone(),
            kind: AssetKind::Model,
            root_path: root_norm.clone(),
            mesh: rel_norm.clone(),
            relative_path: rel_norm,
            material_type: category,
            tags,
            preview_image,
            texture_overrides,
            pass_config: PassConfig {
                object_id: counter,
                mat_id: counter,
                id_mask_name: format!("{}_id", item_id),
                aovs: vec![
                    "BaseColor".to_string(),
                    "Roughness".to_string(),
                    "Normal".to_string(),
                ],
            },
            favorite: false,
            frame_count: None,
            sequence_frames: Vec::new(),
            pack_name,
            lod_variants,
            uproject_path: None,
            uasset_package: None,
            format_ext: Some(ext),
            resolution: None,
            width: None,
            height: None,
            classification_confidence: Some(if is_default_cat { 0.35 } else { 0.85 }),
            classification_source: Some(if is_default_cat { "fallback" } else { "rules" }.to_string()),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        });
        on_progress(new_items.len(), 0, &item_name);
        counter += 1;
    }

    // Pass 1b: Discover Unreal Engine .uasset / .umap packs (.uproject / Content/ and standalone packs)
    for path in &all_files {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if ext != "uasset" && ext != "umap" {
            continue;
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let stem_lower = stem.to_lowercase();
        if stem_lower.ends_with("_builtdata") || stem_lower.starts_with("t_") || stem_lower.starts_with("tex_") {
            continue;
        }
        let rel_norm = normalize_path(path.strip_prefix(root_dir).unwrap_or(path));
        let rel_lower = rel_norm.to_lowercase();
        if rel_lower.contains("/developers/") {
            continue;
        }
        let loc = discover_uasset_location(path, root_dir);
        let pkg_rel = path
            .strip_prefix(&loc.content_dir)
            .ok()
            .map(normalize_path)
            .unwrap_or_else(|| rel_norm.clone());
        let pkg_no_ext = pkg_rel
            .rsplit_once('.')
            .map(|(a, _)| a)
            .unwrap_or(&pkg_rel);
        let uasset_package = format!("/Game/{}", pkg_no_ext);
        let category = infer_rich_category(path, root_dir, &AssetKind::Uasset, &type_map_config);
        let pack_name = infer_pack_name(path, root_dir).or(loc.pack_name);
        let item_id = format!("{}_ue_{}", source_id, sanitize_id(&rel_norm));
        let preview_image = extract_uasset_preview(path, root_dir, loc.uproject_path.as_ref(), &item_id);

        let mut tags = default_tags.clone();
        let ue_class = infer_uasset_class_tag(&stem, &ext);
        for extra in ["unreal-only", ue_class] {
            if !tags.iter().any(|t| t == extra) {
                tags.push(extra.to_string());
            }
        }
        for t in extract_smart_tags(&rel_norm, &AssetKind::Uasset, &category) {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        new_items.push(LibraryItem {
            id: item_id.clone(),
            source_id: source_id.clone(),
            name: stem.clone(),
            kind: AssetKind::Uasset,
            root_path: root_norm.clone(),
            mesh: rel_norm.clone(),
            relative_path: rel_norm,
            material_type: category,
            tags,
            preview_image,
            texture_overrides: HashMap::new(),
            pass_config: PassConfig {
                object_id: counter,
                mat_id: counter,
                id_mask_name: format!("{}_id", item_id),
                aovs: vec!["BaseColor".to_string()],
            },
            favorite: false,
            frame_count: None,
            sequence_frames: Vec::new(),
            pack_name,
            lod_variants: Vec::new(),
            uproject_path: loc.uproject_path.map(|p| normalize_path(&p)),
            uasset_package: Some(uasset_package),
            format_ext: Some(ext),
            resolution: None,
            width: None,
            height: None,
            classification_confidence: Some(0.90),
            classification_source: Some("rules".to_string()),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: loc.engine_version,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        });
        on_progress(new_items.len(), 0, &stem);
        counter += 1;
    }
    annotate_unreal_pack_metadata(&mut new_items);

    // Pass 1c: Discover Volumes (.vdb), IES Light Profiles (.ies), Substance (.sbsar / .sbs), and Plugin formats
    let plugin_formats = crate::plugins::enabled_plugin_formats();
    let mut plugin_ext_map: HashMap<String, &crate::plugins::PluginFormatDef> = HashMap::new();
    for fmt in &plugin_formats {
        for ext in &fmt.extensions {
            let clean = ext.trim().trim_start_matches('.').to_lowercase();
            if !clean.is_empty() {
                plugin_ext_map.entry(clean).or_insert(fmt);
            }
        }
    }
    let mut vdb_groups: HashMap<(PathBuf, String), Vec<(u64, PathBuf)>> = HashMap::new();
    for path in &all_files {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let is_builtin_1c = matches!(
            ext.as_str(),
            "vdb" | "ies" | "sbsar" | "sbs" | "cube" | "3dl" | "mtlx" | "svg" | "ai" | "eps"
        );
        let plugin_fmt = if !is_builtin_1c && !covered_files.contains(path) {
            plugin_ext_map.get(&ext).copied()
        } else {
            None
        };
        if !is_builtin_1c && plugin_fmt.is_none() {
            continue;
        }
        if ext == "vdb" {
            let parent = path.parent().unwrap_or(root_dir).to_path_buf();
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Volume".to_string());
            if let Some((prefix, frame_num, _)) = split_sequence_stem(&stem) {
                vdb_groups
                    .entry((parent, prefix))
                    .or_default()
                    .push((frame_num, path.to_path_buf()));
            } else {
                vdb_groups
                    .entry((parent, stem))
                    .or_default()
                    .push((0, path.to_path_buf()));
            }
            continue;
        }

        let kind = if let Some(fmt) = plugin_fmt {
            match fmt.kind.to_lowercase().as_str() {
                "model" => AssetKind::Model,
                "material" => AssetKind::Material,
                "hdri" => AssetKind::Hdri,
                "gobo" => AssetKind::Gobo,
                "volume" => AssetKind::Volume,
                "lightprofile" => AssetKind::LightProfile,
                "decal" => AssetKind::Decal,
                "sbsar" => AssetKind::Sbsar,
                "sequence" => AssetKind::Sequence,
                "uasset" => AssetKind::Uasset,
                "audio" => AssetKind::Audio,
                "video" => AssetKind::Video,
                _ => AssetKind::Texture,
            }
        } else if ext == "ies" {
            AssetKind::LightProfile
        } else if matches!(ext.as_str(), "sbsar" | "sbs") {
            AssetKind::Sbsar
        } else if matches!(ext.as_str(), "cube" | "3dl") {
            AssetKind::Texture
        } else if ext == "mtlx" {
            AssetKind::Material
        } else {
            AssetKind::Decal
        };
        let rel_norm = normalize_path(path.strip_prefix(root_dir).unwrap_or(path));
        let item_name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| ext.to_uppercase());
        let category = if let Some(fmt) = plugin_fmt {
            let inferred = infer_rich_category(path, root_dir, &kind, &type_map_config);
            if inferred != "default" {
                inferred
            } else if !fmt.category.is_empty() {
                fmt.category.clone()
            } else {
                "default".to_string()
            }
        } else if kind == AssetKind::Sbsar {
            let inferred = infer_rich_category(path, root_dir, &AssetKind::Material, &type_map_config);
            if inferred == "default" {
                "substance".to_string()
            } else {
                inferred
            }
        } else {
            infer_rich_category(path, root_dir, &kind, &type_map_config)
        };
        let item_id = format!("{}_{}_{}", source_id, ext, sanitize_id(&rel_norm));
        let mut texture_overrides = HashMap::new();
        let mut substance_metadata = if kind == AssetKind::Sbsar {
            crate::substance::parse_substance_metadata(path)
        } else {
            None
        };
        let mut preview_image = if kind == AssetKind::Sbsar {
            crate::substance::extract_substance_preview(path, root_dir, &item_id).or_else(|| {
                find_preview_image(
                    path.parent().unwrap_or(root_dir),
                    root_dir,
                    &HashMap::new(),
                )
            })
        } else if ext == "orbx" {
            extract_orbx_preview(path, &item_id).or_else(|| {
                find_preview_image(
                    path.parent().unwrap_or(root_dir),
                    root_dir,
                    &HashMap::new(),
                )
            })
        } else {
            find_preview_image(
                path.parent().unwrap_or(root_dir),
                root_dir,
                &HashMap::new(),
            )
        };
        if kind == AssetKind::Sbsar
            && let Some(cached) = crate::substance::load_cached_sbs_outputs(&item_id)
        {
            if preview_image.is_none() {
                preview_image = Some(cached.preview_image);
            }
            for (k, v) in cached.texture_overrides {
                texture_overrides.entry(k).or_insert(v);
            }
            let mut meta = substance_metadata.unwrap_or_default();
            if meta.graphs.is_empty() {
                meta.graphs = cached.metadata.graphs;
            }
            if meta.outputs.is_empty() {
                meta.outputs = cached.metadata.outputs;
            }
            if meta.parameters.is_empty() {
                meta.parameters = cached.metadata.parameters;
            }
            meta.rendered_maps = cached.metadata.rendered_maps;
            substance_metadata = Some(meta);
        }
        let mut tags = default_tags.clone();
        if let Some(fmt) = plugin_fmt {
            for t in &fmt.tags {
                let tl = t.trim().to_lowercase();
                if !tl.is_empty() && !tags.contains(&tl) {
                    tags.push(tl);
                }
            }
        }
        let rel_lower = rel_norm.to_lowercase();
        let rel_tokens = split_tokens(&rel_lower);
        if let Some((_, rule_tags)) = crate::plugins::match_plugin_classification_rule(&rel_tokens, &rel_lower) {
            for t in rule_tags {
                let tl = t.trim().to_lowercase();
                if !tl.is_empty() && !tags.contains(&tl) {
                    tags.push(tl);
                }
            }
        }
        for t in extract_smart_tags(&rel_norm, &kind, &category) {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        new_items.push(LibraryItem {
            id: item_id.clone(),
            source_id: source_id.clone(),
            name: item_name.clone(),
            kind,
            root_path: root_norm.clone(),
            mesh: rel_norm.clone(),
            relative_path: rel_norm,
            material_type: category,
            tags,
            preview_image,
            texture_overrides,
            pass_config: PassConfig {
                object_id: counter,
                mat_id: counter,
                id_mask_name: format!("{}_id", item_id),
                aovs: vec!["BaseColor".to_string()],
            },
            favorite: false,
            frame_count: None,
            sequence_frames: Vec::new(),
            pack_name: infer_pack_name(path, root_dir),
            lod_variants: Vec::new(),
            uproject_path: None,
            uasset_package: None,
            format_ext: Some(ext),
            resolution: None,
            width: None,
            height: None,
            classification_confidence: Some(0.95),
            classification_source: Some("header".to_string()),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        });
        on_progress(new_items.len(), 0, &item_name);
        counter += 1;
    }

    for ((_dir, prefix), mut frames) in vdb_groups {
        frames.sort_by_key(|(n, _)| *n);
        let first_path = &frames[0].1;
        let rel_first = normalize_path(first_path.strip_prefix(root_dir).unwrap_or(first_path));
        let frame_count = if frames.len() > 1 { Some(frames.len()) } else { None };
        let sequence_frames: Vec<String> = if frames.len() > 1 {
            frames.iter().map(|(_, p)| normalize_path(p)).collect()
        } else {
            Vec::new()
        };
        let item_name = if let Some(fc) = frame_count {
            format!("{} ({}f)", prefix, fc)
        } else {
            prefix
        };
        let category = infer_rich_category(first_path, root_dir, &AssetKind::Volume, &type_map_config);
        let preview_image = find_preview_image(
            first_path.parent().unwrap_or(root_dir),
            root_dir,
            &HashMap::new(),
        );
        let mut tags = default_tags.clone();
        for t in extract_smart_tags(&rel_first, &AssetKind::Volume, &category) {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        let item_id = format!("{}_vdb_{}", source_id, sanitize_id(&rel_first));
        new_items.push(LibraryItem {
            id: item_id.clone(),
            source_id: source_id.clone(),
            name: item_name.clone(),
            kind: AssetKind::Volume,
            root_path: root_norm.clone(),
            mesh: rel_first.clone(),
            relative_path: rel_first,
            material_type: category,
            tags,
            preview_image,
            texture_overrides: HashMap::new(),
            pass_config: PassConfig {
                object_id: counter,
                mat_id: counter,
                id_mask_name: format!("{}_id", item_id),
                aovs: vec!["Volume".to_string()],
            },
            favorite: false,
            frame_count,
            sequence_frames,
            pack_name: infer_pack_name(first_path, root_dir),
            lod_variants: Vec::new(),
            uproject_path: None,
            uasset_package: None,
            format_ext: Some("vdb".to_string()),
            resolution: None,
            width: None,
            height: None,
            classification_confidence: Some(0.95),
            classification_source: Some("header".to_string()),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        });
        on_progress(new_items.len(), 0, &item_name);
        counter += 1;
    }

    // Pass 2: Discover standalone PBR Material folders (no mesh, >=2 PBR maps or explicit material folder)
    for dir in &all_dirs {
        if covered_dirs.contains(dir) {
            continue;
        }
        let dir_name_lower = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if matches!(dir_name_lower.as_str(), "textures" | "maps" | "tex")
            && let Some(parent) = dir.parent()
            && covered_dirs.contains(parent)
        {
            continue;
        }
        // Skip container/category folders that hold other asset subfolders (only leaf material folders or folders with Textures/)
        let has_non_tex_subdir = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                e.path().is_dir()
                    && !matches!(
                        e.file_name().to_string_lossy().to_lowercase().as_str(),
                        "textures" | "maps" | "tex"
                    )
            });
        if has_non_tex_subdir {
            continue;
        }

        let pseudo_mesh = dir.join("material.mat");
        let texture_overrides = discover_textures(&pseudo_mesh, root_dir);
        if texture_overrides.len() < 2 && !texture_overrides.contains_key("BASE_COLOR") {
            continue;
        }

        covered_dirs.insert(dir.to_path_buf());
        for tex_rel in texture_overrides.values() {
            covered_files.insert(root_dir.join(tex_rel));
        }

        let rel_dir = dir.strip_prefix(root_dir).unwrap_or(dir);
        let rel_norm = normalize_path(rel_dir);
        let category = infer_rich_category(&pseudo_mesh, root_dir, &AssetKind::Material, &type_map_config);
        let is_default_cat = category == "default";
        let preview_image = find_preview_image(dir, root_dir, &texture_overrides);
        let hdr_props = texture_overrides
            .get("BASE_COLOR")
            .and_then(|rel| probe_image_header(&root_dir.join(rel)))
            .or_else(|| preview_image.as_deref().and_then(|p| probe_image_header(Path::new(p))));

        let item_name = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| name.clone());

        let mut tags = default_tags.clone();
        for t in extract_smart_tags(&rel_norm, &AssetKind::Material, &category) {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }

        let item_id = format!("{}_mat_{}", source_id, sanitize_id(&rel_norm));
        new_items.push(LibraryItem {
            id: item_id.clone(),
            source_id: source_id.clone(),
            name: item_name.clone(),
            kind: AssetKind::Material,
            root_path: root_norm.clone(),
            mesh: rel_norm.clone(),
            relative_path: rel_norm,
            material_type: category,
            tags,
            preview_image,
            texture_overrides,
            pass_config: PassConfig {
                object_id: counter,
                mat_id: counter,
                id_mask_name: format!("{}_id", item_id),
                aovs: vec![
                    "BaseColor".to_string(),
                    "Roughness".to_string(),
                    "Normal".to_string(),
                ],
            },
            favorite: false,
            frame_count: None,
            sequence_frames: Vec::new(),
            pack_name: infer_pack_name(dir, root_dir),
            lod_variants: Vec::new(),
            uproject_path: None,
            uasset_package: None,
            format_ext: None,
            resolution: hdr_props.as_ref().map(|p| p.resolution_label.clone()),
            width: hdr_props.as_ref().map(|p| p.width),
            height: hdr_props.as_ref().map(|p| p.height),
            classification_confidence: Some(if is_default_cat { 0.35 } else { 0.85 }),
            classification_source: Some(if is_default_cat { "fallback" } else { "rules" }.to_string()),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        });
        on_progress(new_items.len(), 0, &item_name);
        counter += 1;
    }

type SeqGroupMap = HashMap<(PathBuf, String, String), Vec<(u64, usize, PathBuf)>>;
    // Pass 3a: Group true animated image sequences (avoiding numbered variants like Brick_01/02 or HDRI_01/02)
    let mut seq_groups: SeqGroupMap = HashMap::new();
    for path in &all_files {
        if covered_files.contains(path) {
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !image_exts.contains(&ext.as_str()) {
            continue;
        }
        // Never group HDRI packs (hdris/, PlusHDRIs/, PlusThumbnails/) or .hdr files as animated sequences
        let path_lower = normalize_path(path).to_lowercase();
        let has_seq_hint = path_lower.contains("anim")
            || path_lower.contains("sequence")
            || path_lower.contains("_seq")
            || path_lower.contains("loop");
        if !has_seq_hint
            && (ext == "hdr"
                || path_lower.contains("hdri")
                || path_lower.contains("plushdris")
                || path_lower.contains("plusthumbnails"))
        {
            continue;
        }
        // Never group PBR texture maps (e.g. Brick_01_basecolor.png)
        if is_pbr_map_filename(&path_lower) {
            continue;
        }

        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if let Some((prefix, frame_num, digit_len)) = split_sequence_stem(&stem) {
            // Skip UDIM tiles (1001..1099) so they aren't grouped as animation sequences
            let is_udim = digit_len == 4 && (1001..=1099).contains(&frame_num);
            // Require explicit animation hint OR 4+ digit zero-padded frames (e.g. _0001)
            if !is_udim && (has_seq_hint || digit_len >= 4) {
                let parent = path.parent().unwrap_or(root_dir).to_path_buf();
                seq_groups
                    .entry((parent, prefix, ext))
                    .or_default()
                    .push((frame_num, digit_len, path.to_path_buf()));
            }
        }
    }

    for ((_dir, prefix, ext), mut frames) in seq_groups {
        let path_hint = normalize_path(&frames[0].2).to_lowercase();
        let has_seq_hint = path_hint.contains("anim")
            || path_hint.contains("sequence")
            || path_hint.contains("_seq")
            || path_hint.contains("loop");
        let min_frames = if has_seq_hint { 2 } else { 8 };
        if frames.len() < min_frames {
            continue;
        }
        frames.sort_by_key(|(num, _, _)| *num);
        let min_f = frames.first().map(|f| f.0).unwrap_or(0);
        let max_f = frames.last().map(|f| f.0).unwrap_or(0);
        // Reject sparse non-contiguous numbers (e.g. variant 001 and 050)
        if max_f.saturating_sub(min_f) > (frames.len() as u64) * 3 {
            continue;
        }

        let first_path = &frames[0].2;
        let rel_first = normalize_path(first_path.strip_prefix(root_dir).unwrap_or(first_path));

        let mut frame_paths = Vec::with_capacity(frames.len());
        for (_, _, fp) in &frames {
            covered_files.insert(fp.clone());
            frame_paths.push(normalize_path(fp));
        }

        let category = infer_rich_category(first_path, root_dir, &AssetKind::Sequence, &type_map_config);
        let mut tags = default_tags.clone();
        for t in extract_smart_tags(&rel_first, &AssetKind::Sequence, &category) {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        if !tags.contains(&"animated".to_string()) {
            tags.push("animated".to_string());
        }

        // Use middle frame as preview to avoid black fade-in frame 0
        let preview_frame = &frame_paths[frame_paths.len() / 2];
        let preview_image = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "exr" | "hdr" | "tif" | "tiff" | "tga") {
            Some(preview_frame.clone())
        } else {
            None
        };

        let mut texture_overrides = HashMap::new();
        texture_overrides.insert("BASE_COLOR".to_string(), rel_first.clone());

        let item_id = format!("{}_seq_{}", source_id, sanitize_id(&rel_first));
        let frame_count = frame_paths.len();
        let item_name = format!("{} ({}f)", prefix, frame_count);
        new_items.push(LibraryItem {
            id: item_id.clone(),
            source_id: source_id.clone(),
            name: item_name.clone(),
            kind: AssetKind::Sequence,
            root_path: root_norm.clone(),
            mesh: rel_first.clone(),
            relative_path: rel_first,
            material_type: category,
            tags,
            preview_image,
            texture_overrides,
            pass_config: PassConfig {
                object_id: counter,
                mat_id: counter,
                id_mask_name: format!("{}_id", item_id),
                aovs: vec!["BaseColor".to_string()],
            },
            favorite: false,
            frame_count: Some(frame_count),
            sequence_frames: frame_paths,
            pack_name: None,
            lod_variants: Vec::new(),
            uproject_path: None,
            uasset_package: None,
            format_ext: Some(ext),
            resolution: None,
            width: None,
            height: None,
            classification_confidence: Some(0.90),
            classification_source: Some("rules".to_string()),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        });
        on_progress(new_items.len(), 0, &item_name);
        counter += 1;
    }

type ImageGroupMap = HashMap<(PathBuf, String), Vec<(u32, String, PathBuf)>>;
    // Pass 3b: Discover HDRIs, Gobos, Decals, and Standalone Textures with companion low-res thumbnail pairing
    let mut image_groups: ImageGroupMap = HashMap::new();
    for path in &all_files {
        if covered_files.contains(path) {
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !image_exts.contains(&ext.as_str()) {
            continue;
        }
        let stem_lower = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if stem_lower.ends_with("_render") {
            continue;
        }

        let parent = path.parent().unwrap_or(root_dir).to_path_buf();
        let parent_name = parent
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let group_dir = if matches!(
            parent_name.as_str(),
            "plusthumbnails" | "thumbs" | "thumbnails" | "previews" | "plushdris"
        ) {
            parent.parent().unwrap_or(&parent).to_path_buf()
        } else {
            parent.clone()
        };

        let (canon, mut rank) = canonical_stem_and_rank(&stem_lower, &ext);
        if matches!(
            parent_name.as_str(),
            "plusthumbnails" | "thumbs" | "thumbnails" | "previews"
        ) {
            rank = 5;
        }
        image_groups
            .entry((group_dir, canon))
            .or_default()
            .push((rank, ext, path.to_path_buf()));
    }

    for ((_group_dir, _canon), mut variants) in image_groups {
        variants.sort_by_key(|(rank, _, _)| *rank);
        let (_, ext, primary_path) = variants.last().unwrap().clone();
        let companion_thumb = if variants.len() > 1 {
            Some(variants.first().unwrap().2.clone())
        } else {
            None
        };

        let rel_path = primary_path.strip_prefix(root_dir).unwrap_or(&primary_path);
        let rel_norm = normalize_path(rel_path);
        let lower = rel_norm.to_lowercase();
        if lower.contains("plusthumbnails") {
            continue;
        }

        let hdr_props = probe_image_header(&primary_path);
        let primary_stem_lower = primary_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if is_non_asset_junk_image(&lower, &primary_stem_lower, hdr_props.as_ref()) {
            continue;
        }
        let in_3d_folder = lower.contains("texture")
            || lower.contains("material")
            || lower.contains("pbr")
            || lower.contains("hdri")
            || lower.contains("gobo")
            || lower.contains("decal")
            || lower.contains("asset")
            || lower.contains("megascans")
            || lower.contains("quixel")
            || lower.contains("pack")
            || lower.contains("kit");
        let (keep_asset, _reject_reason) = crate::classifier::is_likely_artist_asset_3tier(
            &primary_path,
            &primary_stem_lower,
            &ext,
            hdr_props.as_ref(),
            in_3d_folder,
        );
        if !keep_asset {
            continue;
        }
        let is_hdri_folder = lower.contains("hdri")
            || lower.contains("area light")
            || lower.contains("arealight")
            || lower.contains("/env/")
            || lower.contains("/sky/")
            || lower.contains("/skies/")
            || lower.contains("/ibl/");
        let is_gobo = lower.contains("gobo")
            || lower.contains("light_pattern")
            || lower.contains("cookie")
            || (lower.contains("projection") && !lower.contains("triplanar"));
        let is_decal = !is_pbr_map_filename(&lower)
            && (lower.contains("decal")
                || lower.contains("alpha")
                || lower.contains("stencil")
                || lower.contains("graffiti")
                || lower.contains("signage")
                || lower.contains("sticker"));
        let is_equirect_hdr = matches!(ext.as_str(), "hdr" | "exr")
            && hdr_props.as_ref().map(|p| p.is_equirectangular).unwrap_or(false);

        let is_square_tex = hdr_props.as_ref().map(|p| p.is_square).unwrap_or(false);
        let kind = if is_gobo {
            AssetKind::Gobo
        } else if is_equirect_hdr
            || (is_hdri_folder && matches!(ext.as_str(), "hdr" | "exr"))
            || (ext == "hdr" && !is_square_tex)
        {
            AssetKind::Hdri
        } else if is_decal {
            AssetKind::Decal
        } else {
            AssetKind::Texture
        };

        let preview_path_for_item = companion_thumb.as_ref().unwrap_or(&primary_path);
        let (category, conf, clf_source, ai_tags) = classify_with_confidence(
            &primary_path,
            root_dir,
            &kind,
            hdr_props.as_ref(),
            Some(preview_path_for_item.as_path()),
            &type_map_config,
        );

        let item_name = primary_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Texture".to_string());

        let mut tags = default_tags.clone();
        let rel_lower = rel_norm.to_lowercase();
        let rel_tokens = split_tokens(&rel_lower);
        if let Some((_, rule_tags)) = crate::plugins::match_plugin_classification_rule(&rel_tokens, &rel_lower) {
            for t in rule_tags {
                let tl = t.trim().to_lowercase();
                if !tl.is_empty() && !tags.contains(&tl) {
                    tags.push(tl);
                }
            }
        }
        for t in extract_smart_tags(&rel_norm, &kind, &category) {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        for t in ai_tags {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }

        let preview_image = Some(normalize_path(preview_path_for_item));
        let mut texture_overrides = HashMap::new();
        texture_overrides.insert("BASE_COLOR".to_string(), rel_norm.clone());
        if matches!(kind, AssetKind::Decal | AssetKind::Texture)
            && crate::classifier::image_has_non_opaque_alpha(&primary_path)
        {
            texture_overrides.insert("ALPHA".to_string(), rel_norm.clone());
        }

        let item_id = format!("{}_tex_{}", source_id, sanitize_id(&rel_norm));
        new_items.push(LibraryItem {
            id: item_id.clone(),
            source_id: source_id.clone(),
            name: item_name.clone(),
            kind,
            root_path: root_norm.clone(),
            mesh: rel_norm.clone(),
            relative_path: rel_norm,
            material_type: category,
            tags,
            preview_image,
            texture_overrides,
            pass_config: PassConfig {
                object_id: counter,
                mat_id: counter,
                id_mask_name: format!("{}_id", item_id),
                aovs: vec!["BaseColor".to_string()],
            },
            favorite: false,
            frame_count: None,
            sequence_frames: Vec::new(),
            pack_name: infer_pack_name(&primary_path, root_dir),
            lod_variants: Vec::new(),
            uproject_path: None,
            uasset_package: None,
            format_ext: Some(ext),
            resolution: hdr_props.as_ref().map(|p| p.resolution_label.clone()),
            width: hdr_props.as_ref().map(|p| p.width),
            height: hdr_props.as_ref().map(|p| p.height),
            classification_confidence: Some(conf),
            classification_source: Some(clf_source),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        });
        on_progress(new_items.len(), 0, &item_name);
        counter += 1;
    }

    for item in &mut new_items {
        if let Some(locked) = locked_overrides.get(&item.id) {
            item.material_type = locked.material_type.clone();
            item.tags = locked.tags.clone();
            item.favorite = locked.favorite;
            item.user_locked = true;
            item.classification_source = Some("user".to_string());
            item.classification_confidence = Some(1.0);
            if locked.preview_image.is_some() {
                item.preview_image = locked.preview_image.clone();
            }
            if !locked.texture_overrides.is_empty() {
                item.texture_overrides = locked.texture_overrides.clone();
            }
            if !locked.uniform_maps.is_empty() {
                item.uniform_maps = locked.uniform_maps.clone();
            }
            if locked.substance_metadata.is_some() {
                item.substance_metadata = locked.substance_metadata.clone();
            }
        } else if let Some(prev) = custom_previews.get(&item.id) {
            item.preview_image = Some(prev.clone());
        }
    }

    let count = new_items.len();
    store.items.extend(new_items);

    let source = LibrarySource {
        id: source_id.clone(),
        name: if name.trim().is_empty() {
            root_dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Library".to_string())
        } else {
            name
        },
        path: root_norm,
        tags: default_tags,
        item_count: count,
        last_scanned: now_iso_like(),
        online: true,
    };

    if let Some(existing) = store.sources.iter_mut().find(|s| s.id == source_id) {
        *existing = source;
    } else {
        store.sources.push(source);
    }

    save_library(library_path, &store)?;
    Ok(store)
}

pub fn remove_library_source(library_path: &Path, source_id: &str) -> io::Result<LibraryStore> {
    let mut store = load_library(library_path)?;
    store.sources.retain(|s| s.id != source_id);
    store.items.retain(|i| i.source_id != source_id);
    save_library(library_path, &store)?;
    Ok(store)
}

pub fn is_pbr_map_filename(lower_path: &str) -> bool {
    const SINGLE_TOKENS: &[&str] = &[
        "basecolor", "albedo", "diffuse", "roughness", "rough",
        "normal", "nrm", "norm", "normaldx", "normalgl",
        "metallic", "metalness", "ao",
        "orm", "rma", "arm", "maskmap", "occlusionroughnessmetallic",
        "height", "displacement", "disp", "bump", "opacity", "alpha",
        "emissive", "emission", "subsurface", "sss", "transmission", "curvature", "cavity",
    ];
    let file_stem = Path::new(lower_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(lower_path);
    let tokens = split_tokens(file_stem);
    if tokens.iter().any(|tok| SINGLE_TOKENS.contains(&tok.as_str())) {
        return true;
    }
    tokens.windows(2).any(|w| {
        matches!(
            (w[0].as_str(), w[1].as_str()),
            ("base", "color")
                | ("ambient", "occlusion")
                | ("nor", "dx")
                | ("nor", "gl")
                | ("normal", "dx")
                | ("normal", "gl")
        )
    })
}

/// Split a sequence filename stem like `gobo_0001` or `fire.012` into `(prefix, frame_number, digit_len)`.
pub fn split_sequence_stem(stem: &str) -> Option<(String, u64, usize)> {
    let trimmed = stem.trim();
    let digit_start = trimmed
        .rfind(|c: char| !c.is_ascii_digit())
        .map(|idx| idx + trimmed[idx..].chars().next().map(|c| c.len_utf8()).unwrap_or(1))
        .unwrap_or(0);
    let digits = &trimmed[digit_start..];
    // Require 2..=6 trailing digits
    if digits.len() < 2 || digits.len() > 6 {
        return None;
    }
    let frame_num = digits.parse::<u64>().ok()?;
    let prefix = trimmed[..digit_start].trim_end_matches(['_', '-', '.']);
    if prefix.is_empty() {
        return None;
    }
    Some((prefix.to_string(), frame_num, digits.len()))
}

fn rewrite_root_prefix(path: &str, old_root: &str, new_root: &str) -> Option<String> {
    let norm = path.replace('\\', "/");
    if norm == old_root {
        return Some(new_root.to_string());
    }
    if old_root.ends_with('/') {
        if let Some(suffix) = norm.strip_prefix(old_root) {
            let sep = if new_root.ends_with('/') { "" } else { "/" };
            return Some(format!("{new_root}{sep}{suffix}"));
        }
    } else if let Some(rest) = norm.strip_prefix(old_root)
        && rest.starts_with('/')
    {
        let new_trimmed = new_root.trim_end_matches('/');
        return Some(format!("{new_trimmed}{rest}"));
    }
    None
}

/// Remap an existing library source to a new directory path while preserving
/// `source.id`, `item.id`, `user_locked`, `tags`, `favorite`, and `custom_previews`.
pub fn relink_library_source(
    library_path: &Path,
    source_id: &str,
    new_path: &Path,
) -> io::Result<LibraryStore> {
    if !new_path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("New path does not exist or is not a directory: {}", new_path.display()),
        ));
    }

    let mut store = load_library(library_path)?;
    let src_idx = store
        .sources
        .iter()
        .position(|s| s.id == source_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Collection not found"))?;

    let old_root = normalize_root_path(Path::new(&store.sources[src_idx].path));
    let new_root = normalize_root_path(new_path);

    store.sources[src_idx].path = new_root.clone();
    store.sources[src_idx].online = true;

    for item in &mut store.items {
        if item.source_id == source_id {
            item.root_path = new_root.clone();
            if let Some(ref prev) = item.preview_image
                && let Some(rewritten) = rewrite_root_prefix(prev, &old_root, &new_root)
            {
                item.preview_image = Some(rewritten);
            }
            if let Some(ref uproj) = item.uproject_path
                && let Some(rewritten) = rewrite_root_prefix(uproj, &old_root, &new_root)
            {
                item.uproject_path = Some(rewritten);
            }
            for frame in &mut item.sequence_frames {
                if let Some(rewritten) = rewrite_root_prefix(frame, &old_root, &new_root) {
                    *frame = rewritten;
                }
            }
        }
    }

    save_library(library_path, &store)?;
    Ok(store)
}

/// Bulk-update tags, material_type, and/or favorite across multiple items in a single atomic save.
pub fn bulk_update_library_items(
    library_path: &Path,
    item_ids: &[String],
    add_tags: &[String],
    remove_tags: &[String],
    material_type: Option<&str>,
    favorite: Option<bool>,
) -> io::Result<LibraryStore> {
    let mut store = load_library(library_path)?;
    let id_set: HashSet<&str> = item_ids.iter().map(|s| s.as_str()).collect();
    let remove_set: HashSet<String> = remove_tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let normalized_add: Vec<String> = add_tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let next_material = material_type
        .map(|m| m.trim())
        .filter(|m| !m.is_empty());

    for item in &mut store.items {
        if !id_set.contains(item.id.as_str()) {
            continue;
        }
        if !remove_set.is_empty() {
            item.tags
                .retain(|t| !remove_set.contains(&t.to_lowercase()));
        }
        for tag in &normalized_add {
            if !item.tags.iter().any(|existing| existing.eq_ignore_ascii_case(tag)) {
                item.tags.push(tag.clone());
            }
        }
        if let Some(mat) = next_material {
            item.material_type = mat.to_string();
            item.user_locked = true;
            item.classification_source = Some("user".to_string());
            item.classification_confidence = Some(1.0);
        }
        if let Some(fav) = favorite {
            item.favorite = fav;
        }
    }

    save_library(library_path, &store)?;
    Ok(store)
}

pub fn update_library_item(
    library_path: &Path,
    item_id: &str,
    tags: Vec<String>,
    material_type: String,
    texture_overrides: Option<HashMap<String, String>>,
    favorite: Option<bool>,
) -> io::Result<LibraryItem> {
    let mut store = load_library(library_path)?;
    let item = store
        .items
        .iter_mut()
        .find(|i| i.id == item_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Item not found"))?;
    item.tags = tags;
    item.material_type = material_type;
    item.user_locked = true;
    item.classification_source = Some("user".to_string());
    item.classification_confidence = Some(1.0);
    if let Some(overrides) = texture_overrides {
        item.texture_overrides = overrides;
    }
    if let Some(fav) = favorite {
        item.favorite = fav;
    }
    let updated = item.clone();
    save_library(library_path, &store)?;
    Ok(updated)
}

pub fn set_item_preview_image(
    library_path: &Path,
    item_id: &str,
    preview_path: String,
) -> io::Result<LibraryItem> {
    let mut store = load_library(library_path)?;
    let item = store
        .items
        .iter_mut()
        .find(|i| i.id == item_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Item not found"))?;
    item.preview_image = Some(preview_path);
    let updated = item.clone();
    save_library(library_path, &store)?;
    Ok(updated)
}

pub fn export_library_items(
    library_path: &Path,
    item_ids: &[String],
    target: &str,
    output_dir: &Path,
    type_map_path: &Path,
    render_engine: &str,
) -> io::Result<GenerateResult> {
    fs::create_dir_all(output_dir)?;
    let store = load_library_mapped(library_path)?;
    let type_map_config = if type_map_path.exists() {
        load_type_map(type_map_path)?
    } else {
        default_type_map()
    };

    let selected: Vec<&LibraryItem> = store
        .items
        .iter()
        .filter(|i| item_ids.contains(&i.id))
        .collect();

    let mut files = Vec::with_capacity(selected.len());
    for item in selected {
        let base_color_has_alpha = matches!(
            (item.texture_overrides.get("BASE_COLOR"), item.texture_overrides.get("ALPHA")),
            (Some(bc), Some(al)) if bc == al
        );
        let mut uniform_maps = item.uniform_maps.clone();
        for key in ["METALLIC", "ROUGHNESS", "AMBIENT_OCLUSION", "ALPHA"] {
            if uniform_maps.contains_key(key) {
                continue;
            }
            if key == "ALPHA" && base_color_has_alpha {
                continue;
            }
            if let Some(rel) = item.texture_overrides.get(key) {
                let abs = Path::new(&item.root_path).join(rel);
                if abs.is_file()
                    && let Some(val) = detect_uniform_scalar(&abs)
                {
                    uniform_maps.insert(key.to_string(), val);
                }
            }
        }
        let stub = AssetStub {
            mesh: item.mesh.clone(),
            relative_path: item.relative_path.clone(),
            material_type: item.material_type.clone(),
            texture_overrides: item.texture_overrides.clone(),
            pass_config: item.pass_config.clone(),
            kind: Some(format!("{:?}", item.kind).to_lowercase()),
            pack_name: item.pack_name.clone(),
            uproject_path: item.uproject_path.clone(),
            uasset_package: item.uasset_package.clone(),
            sequence_frames: item.sequence_frames.clone(),
            base_color_has_alpha,
            uniform_maps,
        };
        let mat_def = type_map_config
            .material_types
            .get(&item.material_type)
            .or_else(|| {
                type_map_config
                    .material_types
                    .get(&type_map_config.defaults.fallback)
            });

        let (script, ext) = if crate::plugins::plugin_dcc_info(target).is_some() {
            let textures_vec: Vec<(&str, &str)> = stub
                .texture_overrides
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let rendered = crate::plugins::render_plugin_exporter_with_root(
                target,
                &stub,
                &textures_vec,
                render_engine,
                &item.root_path,
            )
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Plugin exporter template missing for {}", target),
                )
            })?;
            let ext = crate::plugins::plugin_script_extension(target)
                .unwrap_or_else(|| "py".to_string());
            (rendered, ext)
        } else {
            let mut s = generate_script_with_engine(&stub, target, mat_def, render_engine);
            s = s.replace(
                "os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")",
                &format!("os.environ.get(\"ASSET_BRIDGE_ROOT\", r\"{}\")", item.root_path),
            );
            (s, "py".to_string())
        };

        let file_name = format!("{}_{}.{}", sanitize_id(&item.name), target, ext);
        fs::write(output_dir.join(&file_name), script)?;
        files.push(file_name);
    }

    Ok(GenerateResult {
        count: files.len(),
        dcc: target.to_string(),
        path: normalize_path(output_dir),
        files,
    })
}

/// 1-Click Send: export directly into the active DCC connector's watched inbox.
pub fn send_to_active_dcc(
    library_path: &Path,
    item_ids: &[String],
    target: &str,
    type_map_path: &Path,
    render_engine: &str,
) -> io::Result<GenerateResult> {
    send_to_active_dcc_with_variant(library_path, item_ids, target, type_map_path, render_engine, None)
}

/// 1-Click Send with optional LOD/variant relative path override.
pub fn send_to_active_dcc_with_variant(
    library_path: &Path,
    item_ids: &[String],
    target: &str,
    type_map_path: &Path,
    render_engine: &str,
    variant_path: Option<&str>,
) -> io::Result<GenerateResult> {
    let mut store = load_library_mapped(library_path)?;
    for item in store.items.iter_mut().filter(|i| item_ids.contains(&i.id)) {
        if !Path::new(&item.root_path).exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Source drive/folder is offline: {}", item.root_path),
            ));
        }
        if item.kind == AssetKind::Uasset && target != "unreal" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Unreal assets (.uasset / .umap) can only be sent to Unreal Engine.",
            ));
        }
        if let Some(vp) = variant_path
            && item_ids.len() == 1
            && !vp.is_empty()
        {
            item.mesh = vp.to_string();
            item.relative_path = vp.to_string();
        }
    }
    let inbox = dcc_inbox_dir(target);
    fs::create_dir_all(&inbox)?;
    let type_map_config = if type_map_path.exists() {
        load_type_map(type_map_path)?
    } else {
        default_type_map()
    };
    let selected: Vec<&LibraryItem> = store
        .items
        .iter()
        .filter(|i| item_ids.contains(&i.id))
        .collect();
    let mut files = Vec::with_capacity(selected.len());
    for item in selected {
        let base_color_has_alpha = matches!(
            (item.texture_overrides.get("BASE_COLOR"), item.texture_overrides.get("ALPHA")),
            (Some(bc), Some(al)) if bc == al
        );
        let mut uniform_maps = item.uniform_maps.clone();
        for key in ["METALLIC", "ROUGHNESS", "AMBIENT_OCLUSION", "ALPHA"] {
            if uniform_maps.contains_key(key) || (key == "ALPHA" && base_color_has_alpha) {
                continue;
            }
            if let Some(rel) = item.texture_overrides.get(key) {
                let abs = Path::new(&item.root_path).join(rel);
                if abs.is_file()
                    && let Some(val) = detect_uniform_scalar(&abs)
                {
                    uniform_maps.insert(key.to_string(), val);
                }
            }
        }
        let stub = AssetStub {
            mesh: item.mesh.clone(),
            relative_path: item.relative_path.clone(),
            material_type: item.material_type.clone(),
            texture_overrides: item.texture_overrides.clone(),
            pass_config: item.pass_config.clone(),
            kind: Some(format!("{:?}", item.kind).to_lowercase()),
            pack_name: item.pack_name.clone(),
            uproject_path: item.uproject_path.clone(),
            uasset_package: item.uasset_package.clone(),
            sequence_frames: item.sequence_frames.clone(),
            base_color_has_alpha,
            uniform_maps,
        };
        let mat_def = type_map_config
            .material_types
            .get(&item.material_type)
            .or_else(|| type_map_config.material_types.get(&type_map_config.defaults.fallback));
        let mut script = if crate::plugins::plugin_dcc_info(target).is_some() {
            let textures: Vec<(&str, &str)> = stub
                .texture_overrides
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            crate::plugins::render_plugin_exporter_with_root(
                target,
                &stub,
                &textures,
                render_engine,
                &item.root_path,
            )
            .unwrap_or_else(|| generate_script_with_engine(&stub, target, mat_def, render_engine))
        } else {
            generate_script_with_engine(&stub, target, mat_def, render_engine)
        };
        script = script.replace(
            "os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")",
            &format!("os.environ.get(\"ASSET_BRIDGE_ROOT\", r\"{}\")", item.root_path),
        );
        let ext = crate::plugins::plugin_script_extension(target).unwrap_or_else(|| "py".to_string());
        let file_name = format!("{}_{}.{}", sanitize_id(&item.name), target, ext);
        fs::write(inbox.join(&file_name), script)?;
        files.push(file_name);
    }
    Ok(GenerateResult {
        count: files.len(),
        dcc: target.to_string(),
        path: normalize_path(&inbox),
        files,
    })
}

/// Analyze an item's scalar texture passes for uniform/constant values and persist to the library JSON.
pub fn analyze_item_uniform_maps(library_path: &Path, item_id: &str) -> io::Result<LibraryItem> {
    let mut store = load_library(library_path)?;
    let item = store
        .items
        .iter_mut()
        .find(|i| i.id == item_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Item not found"))?;
    let base_color_has_alpha = matches!(
        (item.texture_overrides.get("BASE_COLOR"), item.texture_overrides.get("ALPHA")),
        (Some(bc), Some(al)) if bc == al
    );
    item.uniform_maps.clear();
    for key in ["METALLIC", "ROUGHNESS", "AMBIENT_OCLUSION", "ALPHA", "HEIGHT"] {
        if key == "ALPHA" && base_color_has_alpha {
            continue;
        }
        if let Some(rel) = item.texture_overrides.get(key) {
            let abs = Path::new(&item.root_path).join(rel);
            if abs.is_file()
                && let Some(val) = detect_uniform_scalar(&abs)
            {
                item.uniform_maps.insert(key.to_string(), val);
            }
        }
    }
    let updated = item.clone();
    save_library(library_path, &store)?;
    Ok(updated)
}

fn canonicalize_best_effort(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    let mut missing_parts = Vec::new();
    let mut cur = path;
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            missing_parts.push(name.to_os_string());
        } else {
            break;
        }
        match cur.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => cur = parent,
            _ => break,
        }
    }
    let mut base = fs::canonicalize(cur).unwrap_or_else(|_| cur.to_path_buf());
    for part in missing_parts.into_iter().rev() {
        base.push(part);
    }
    base
}

/// Copy or move a collection's files into a single destination directory (`dest_root/<CollectionName>`)
/// and update `source.path` + `item.root_path` in the library.
pub fn consolidate_collection_with_progress<F>(
    library_path: &Path,
    source_id: &str,
    dest_root: &Path,
    move_files: bool,
    mut on_progress: F,
) -> io::Result<usize>
where
    F: FnMut(usize, usize, &str),
{
    let mut store = load_library(library_path)?;
    let src_idx = store
        .sources
        .iter()
        .position(|s| s.id == source_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Collection not found"))?;
    let src_path = PathBuf::from(&store.sources[src_idx].path);
    if !src_path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Source folder is offline: {}", src_path.display()),
        ));
    }
    let col_name = store.sources[src_idx].name.clone();
    let target_col_dir = dest_root.join(&col_name);

    let src_canon = canonicalize_best_effort(&src_path);
    let target_canon = canonicalize_best_effort(&target_col_dir);
    if target_canon == src_canon || target_canon.starts_with(&src_canon) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "Destination '{}' cannot be equal to or inside source '{}'",
                target_col_dir.display(),
                src_path.display()
            ),
        ));
    }

    fs::create_dir_all(&target_col_dir)?;

    let all_files: Vec<PathBuf> = WalkDir::new(&src_path)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.path().to_path_buf())
        .collect();
    let total = all_files.len();
    let mut copied = 0usize;

    for (idx, file) in all_files.iter().enumerate() {
        let rel = file.strip_prefix(&src_path).unwrap_or(file);
        let dst = target_col_dir.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        if move_files {
            if fs::rename(file, &dst).is_err() {
                fs::copy(file, &dst)?;
                let _ = fs::remove_file(file);
            }
        } else if !dst.exists() {
            fs::copy(file, &dst)?;
        }
        copied += 1;
        if idx == 0 || (idx + 1) % 25 == 0 || idx + 1 == total {
            let name = file
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            on_progress(idx + 1, total, &name);
        }
    }

    let old_root = normalize_root_path(&src_path);
    let new_root = normalize_root_path(&target_col_dir);
    let new_source_id = sanitize_id(&new_root);
    store.sources[src_idx].id = new_source_id.clone();
    store.sources[src_idx].path = new_root.clone();
    store.sources[src_idx].online = true;
    for item in &mut store.items {
        if item.source_id == source_id {
            item.source_id = new_source_id.clone();
            item.root_path = new_root.clone();
            if let Some(ref prev) = item.preview_image {
                let prev_norm = prev.replace('\\', "/");
                if prev_norm.starts_with(&old_root) {
                    item.preview_image = Some(prev_norm.replacen(&old_root, &new_root, 1));
                }
            }
            if let Some(ref uproj) = item.uproject_path {
                let uproj_norm = uproj.replace('\\', "/");
                if uproj_norm.starts_with(&old_root) {
                    item.uproject_path = Some(uproj_norm.replacen(&old_root, &new_root, 1));
                }
            }
            for frame in &mut item.sequence_frames {
                let f_norm = frame.replace('\\', "/");
                if f_norm.starts_with(&old_root) {
                    *frame = f_norm.replacen(&old_root, &new_root, 1);
                }
            }
        }
    }
    save_library(library_path, &store)?;
    Ok(copied)
}

pub const WATCHER_INTERVAL_SECS: u64 = 30;

static WATCHER_ENABLED: AtomicBool = AtomicBool::new(true);
static WATCHER_SPAWNED: AtomicBool = AtomicBool::new(false);
static WATCHER_STATE: LazyLock<Mutex<WatcherStatus>> = LazyLock::new(|| {
    Mutex::new(WatcherStatus {
        enabled: true,
        running: false,
        interval_secs: WATCHER_INTERVAL_SECS,
        last_check: None,
        last_change_detected: None,
        changes_detected_total: 0,
        watching_sources: 0,
        last_synced_source: None,
    })
});

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct WatcherStatus {
    pub enabled: bool,
    pub running: bool,
    pub interval_secs: u64,
    pub last_check: Option<String>,
    pub last_change_detected: Option<String>,
    pub changes_detected_total: u64,
    pub watching_sources: usize,
    pub last_synced_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceFingerprint {
    pub file_count: usize,
    pub max_mtime_secs: u64,
    pub total_bytes: u64,
}

fn compute_source_fingerprint(root: &Path) -> SourceFingerprint {
    let mut fp = SourceFingerprint::default();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        fp.file_count += 1;
        if let Ok(meta) = entry.metadata() {
            fp.total_bytes = fp.total_bytes.saturating_add(meta.len());
            if let Ok(mtime) = meta.modified()
                && let Ok(dur) = mtime.duration_since(UNIX_EPOCH)
            {
                fp.max_mtime_secs = fp.max_mtime_secs.max(dur.as_secs());
            }
        }
    }
    fp
}

pub fn get_watcher_status() -> WatcherStatus {
    let enabled = WATCHER_ENABLED.load(Ordering::Relaxed);
    let mut st = WATCHER_STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    st.enabled = enabled;
    st
}

pub fn set_watcher_enabled(enabled: bool) -> WatcherStatus {
    WATCHER_ENABLED.store(enabled, Ordering::Relaxed);
    let mut st = WATCHER_STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.enabled = enabled;
    st.clone()
}

pub fn toggle_watcher() -> WatcherStatus {
    let next = !WATCHER_ENABLED.load(Ordering::Relaxed);
    set_watcher_enabled(next)
}

/// Check all online library sources for new or modified files without blocking `LIBRARY_TX_LOCK`.
/// Returns the IDs of sources that were incrementally rescanned.
pub fn check_sources_for_changes(
    library_path: &Path,
    type_map_path: &Path,
    snapshots: &mut HashMap<String, SourceFingerprint>,
) -> io::Result<Vec<String>> {
    let store = load_library(library_path)?;
    let online_sources: Vec<LibrarySource> = store
        .sources
        .into_iter()
        .filter(|s| s.online && Path::new(&s.path).is_dir())
        .collect();

    {
        let mut st = WATCHER_STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.watching_sources = online_sources.len();
        st.last_check = Some(now_iso_like());
    }

    let mut changed_ids = Vec::new();
    for src in online_sources {
        let root = Path::new(&src.path);
        let fp = compute_source_fingerprint(root);
        match snapshots.get(&src.id) {
            None => {
                snapshots.insert(src.id, fp);
            }
            Some(prev) if prev == &fp => {}
            Some(_) => {
                match LIBRARY_TX_LOCK.try_lock() {
                    Ok(guard) => drop(guard),
                    Err(TryLockError::WouldBlock) => continue,
                    Err(TryLockError::Poisoned(p)) => drop(p.into_inner()),
                }
                if add_or_rescan_source(
                    library_path,
                    src.name.clone(),
                    root,
                    src.tags.clone(),
                    type_map_path,
                )
                .is_ok()
                {
                    snapshots.insert(src.id.clone(), fp);
                    let mut st = WATCHER_STATE.lock().unwrap_or_else(|e| e.into_inner());
                    st.last_change_detected = Some(now_iso_like());
                    st.changes_detected_total += 1;
                    st.last_synced_source = Some(src.name);
                    changed_ids.push(src.id);
                }
            }
        }
    }

    Ok(changed_ids)
}

/// Spawn the lightweight background folder watcher thread (at most once per process).
pub fn spawn_library_watcher<S, F>(
    library_path: PathBuf,
    type_map_path: PathBuf,
    should_skip: S,
    on_rescan: F,
) where
    S: Fn() -> bool + Send + 'static,
    F: Fn(&Path) + Send + 'static,
{
    if WATCHER_SPAWNED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    if let Ok(mut st) = WATCHER_STATE.lock() {
        st.running = true;
    }

    std::thread::spawn(move || {
        let mut snapshots: HashMap<String, SourceFingerprint> = HashMap::new();
        loop {
            for _ in 0..WATCHER_INTERVAL_SECS {
                std::thread::sleep(Duration::from_secs(1));
            }
            if !WATCHER_ENABLED.load(Ordering::Relaxed) || is_studio_read_only() || should_skip() {
                continue;
            }
            if let Ok(changed) =
                check_sources_for_changes(&library_path, &type_map_path, &mut snapshots)
                && !changed.is_empty()
            {
                on_rescan(&library_path);
            }
        }
    });
}

/// Options for headless CLI batch processing.
#[derive(Debug, Clone)]
pub struct BatchOptions {
    pub library_path: PathBuf,
    pub type_map: PathBuf,
    pub thumbnails: bool,
    pub export_stubs_dir: Option<PathBuf>,
    pub dcc: String,
    pub engine: String,
    pub filter: Option<String>,
}

impl Default for BatchOptions {
    fn default() -> Self {
        Self {
            library_path: PathBuf::from(DEFAULT_LIBRARY_FILE),
            type_map: PathBuf::from("material-types.yaml"),
            thumbnails: false,
            export_stubs_dir: None,
            dcc: "unreal".to_string(),
            engine: "redshift".to_string(),
            filter: None,
        }
    }
}

/// Structured summary returned by [`run_batch_pipeline`].
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchSummary {
    pub total_matched: usize,
    pub thumbnails_generated: usize,
    pub stubs_exported: usize,
    pub errors: Vec<String>,
}

fn item_matches_filter(item: &LibraryItem, filter: Option<&str>) -> bool {
    let Some(raw) = filter else {
        return true;
    };
    let needle = raw.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    item.name.to_lowercase().contains(&needle)
        || item.material_type.to_lowercase().contains(&needle)
        || item.tags.iter().any(|t| t.to_lowercase().contains(&needle))
}

fn is_item_online(store: &LibraryStore, item: &LibraryItem) -> bool {
    store
        .sources
        .iter()
        .find(|s| s.id == item.source_id)
        .map(|s| s.online)
        .unwrap_or_else(|| Path::new(&item.root_path).exists())
}

/// Run headless batch operations: pre-render missing 3D/.orbx previews and/or export DCC stubs.
pub fn run_batch_pipeline(opts: &BatchOptions) -> io::Result<BatchSummary> {
    let mut store = load_library(&opts.library_path)?;
    let mut summary = BatchSummary::default();

    let matched_indices: Vec<usize> = store
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item_matches_filter(item, opts.filter.as_deref()))
        .map(|(idx, _)| idx)
        .collect();

    summary.total_matched = matched_indices.len();

    if opts.thumbnails {
        let mut library_modified = false;
        for &idx in &matched_indices {
            let online = is_item_online(&store, &store.items[idx]);
            if !online {
                continue;
            }
            let item = &mut store.items[idx];
            let has_preview = item
                .preview_image
                .as_deref()
                .map(|p| Path::new(p).is_file())
                .unwrap_or(false);
            if has_preview {
                continue;
            }

            let asset_rel = if !item.mesh.is_empty() {
                item.mesh.as_str()
            } else {
                item.relative_path.as_str()
            };
            let asset_path = Path::new(&item.root_path).join(asset_rel);
            let ext = asset_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();

            if ext == "orbx" || item.format_ext.as_deref() == Some("orbx") {
                if !asset_path.is_file() {
                    summary.errors.push(format!(
                        "Missing .orbx file for {}: {}",
                        item.name,
                        asset_path.display()
                    ));
                } else if let Some(preview) = extract_orbx_preview(&asset_path, &item.id) {
                    item.preview_image = Some(preview);
                    summary.thumbnails_generated += 1;
                    library_modified = true;
                } else {
                    summary
                        .errors
                        .push(format!("Failed to extract .orbx preview for {}", item.name));
                }
            } else if matches!(ext.as_str(), "obj" | "stl" | "glb") {
                if !asset_path.is_file() {
                    summary.errors.push(format!(
                        "Missing 3D mesh file for {}: {}",
                        item.name,
                        asset_path.display()
                    ));
                } else if let Some(preview) =
                    crate::model_thumb::ensure_model_preview(&asset_path, &item.id)
                {
                    item.preview_image = Some(preview);
                    summary.thumbnails_generated += 1;
                    library_modified = true;
                } else {
                    summary
                        .errors
                        .push(format!("Failed to render 3D thumbnail for {}", item.name));
                }
            }
        }

        if library_modified {
            save_library(&opts.library_path, &store)?;
        }
    }

    if let Some(ref export_dir) = opts.export_stubs_dir {
        let matched_ids: Vec<String> = matched_indices
            .iter()
            .map(|&idx| store.items[idx].id.clone())
            .collect();
        match export_library_items(
            &opts.library_path,
            &matched_ids,
            &opts.dcc,
            export_dir,
            &opts.type_map,
            &opts.engine,
        ) {
            Ok(res) => summary.stubs_exported = res.count,
            Err(e) => summary.errors.push(format!("Stub export failed: {e}")),
        }
    }

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rich_categorization_and_smart_tags() {
        let cfg = default_type_map();
        let root = Path::new("E:/Assets");
        let model = Path::new("E:/Assets/City_Buildings/GSG_MA020_A001_WalkUp1.fbx");
        let cat = infer_rich_category(model, root, &AssetKind::Model, &cfg);
        assert_eq!(cat, "architecture");
        let tags = extract_smart_tags("City_Buildings/GSG_MA020_A001_WalkUp1.fbx", &AssetKind::Model, &cat);
        assert!(tags.contains(&"city".to_string()));
        assert!(tags.contains(&"buildings".to_string()));
        assert!(tags.contains(&"walk".to_string()));
    }

    #[test]
    fn test_scan_hdri_gobo_and_pass_update() {
        let base = std::env::temp_dir().join(format!("ab_lib_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let assets = base.join("assets");
        fs::create_dir_all(assets.join("hdris")).unwrap();
        fs::create_dir_all(assets.join("gobos")).unwrap();
        fs::write(assets.join("hdris").join("studio_softbox.hdr"), b"hdr").unwrap();
        fs::write(assets.join("gobos").join("window_blinds_gobo.png"), b"png").unwrap();

        let lib_file = base.join("lib.json");
        let store = add_or_rescan_source(
            &lib_file,
            "Studio".to_string(),
            &assets,
            vec![],
            Path::new("material-types.yaml"),
        )
        .unwrap();

        assert!(store.items.iter().any(|i| i.kind == AssetKind::Hdri));
        assert!(store.items.iter().any(|i| i.kind == AssetKind::Gobo));

        let gobo_id = store.items.iter().find(|i| i.kind == AssetKind::Gobo).unwrap().id.clone();
        let mut new_passes = HashMap::new();
        new_passes.insert("ALPHA".to_string(), "gobos/window_blinds_gobo.png".to_string());
        let updated = update_library_item(
            &lib_file,
            &gobo_id,
            vec!["gobo".to_string()],
            "lighting".to_string(),
            Some(new_passes.clone()),
            Some(true),
        )
        .unwrap();
        assert_eq!(updated.texture_overrides, new_passes);
        assert!(updated.favorite);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_image_sequence_grouping() {
        let base = std::env::temp_dir().join(format!("ab_seq_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let gobo_dir = base.join("assets").join("gobos").join("blinds_anim");
        fs::create_dir_all(&gobo_dir).unwrap();
        fs::write(gobo_dir.join("blinds_0001.png"), b"1").unwrap();
        fs::write(gobo_dir.join("blinds_0002.png"), b"2").unwrap();
        fs::write(gobo_dir.join("blinds_0003.png"), b"3").unwrap();

        let lib_file = base.join("lib.json");
        let store = add_or_rescan_source(
            &lib_file,
            "Gobos".to_string(),
            &base.join("assets"),
            vec![],
            Path::new("material-types.yaml"),
        )
        .unwrap();

        let seq_items: Vec<&LibraryItem> = store
            .items
            .iter()
            .filter(|i| i.kind == AssetKind::Sequence)
            .collect();
        assert_eq!(seq_items.len(), 1);
        assert_eq!(seq_items[0].frame_count, Some(3));
        assert_eq!(seq_items[0].sequence_frames.len(), 3);
        assert_eq!(seq_items[0].material_type, "gobo");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_avoid_false_positive_sequences_and_classify_standalone_textures() {
        let base = std::env::temp_dir().join(format!("ab_edge_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let assets = base.join("assets");
        fs::create_dir_all(assets.join("decals")).unwrap();
        fs::create_dir_all(assets.join("masks")).unwrap();
        fs::create_dir_all(assets.join("hdris").join("Ultimate Skies").join("PlusHDRIs")).unwrap();
        fs::create_dir_all(assets.join("hdris").join("Ultimate Skies").join("PlusThumbnails")).unwrap();
        fs::create_dir_all(assets.join("gobos").join("Gobos Windows").join("Textures")).unwrap();
        fs::create_dir_all(assets.join("fabric_pack")).unwrap();
        fs::create_dir_all(assets.join("concrete").join("light grey cast concrete 4k")).unwrap();

        // 2-digit numbered texture variants -> must NOT become a Sequence
        fs::write(assets.join("decals").join("Brick_01.png"), b"1").unwrap();
        fs::write(assets.join("decals").join("Brick_02.png"), b"2").unwrap();
        fs::write(assets.join("masks").join("edge_wear_mask.png"), b"m").unwrap();
        // Numbered .hdr / .exr HDRIs + PlusThumbnails -> 3 HDRIs, 0 sequences, thumbnails skipped
        fs::write(assets.join("hdris").join("Ultimate Skies").join("PlusHDRIs").join("Sky_001.exr"), b"h1").unwrap();
        fs::write(assets.join("hdris").join("Ultimate Skies").join("PlusHDRIs").join("Sky_002.exr"), b"h2").unwrap();
        fs::write(assets.join("hdris").join("Ultimate Skies").join("PlusHDRIs").join("Sky_003.exr"), b"h3").unwrap();
        fs::write(assets.join("hdris").join("Ultimate Skies").join("PlusThumbnails").join("Sky_001.jpg"), b"t1").unwrap();
        // Numbered static gobos -> 3 individual Gobos, NOT a Sequence
        fs::write(assets.join("gobos").join("Gobos Windows").join("Textures").join("Blinds_01.jpg"), b"g1").unwrap();
        fs::write(assets.join("gobos").join("Gobos Windows").join("Textures").join("Blinds_02.jpg"), b"g2").unwrap();
        fs::write(assets.join("gobos").join("Gobos Windows").join("Textures").join("Blinds_03.jpg"), b"g3").unwrap();
        // PBR material with .exr height map -> height.exr must NOT become an HDRI
        fs::write(assets.join("fabric_pack").join("fabric_basecolor.png"), b"b").unwrap();
        fs::write(assets.join("fabric_pack").join("fabric_height.exr"), b"h").unwrap();
        // "light grey" concrete -> concrete, NOT lighting
        fs::write(assets.join("concrete").join("light grey cast concrete 4k").join("c_basecolor.png"), b"b").unwrap();
        fs::write(assets.join("concrete").join("light grey cast concrete 4k").join("c_normal.png"), b"n").unwrap();

        let lib_file = base.join("lib.json");
        let store = add_or_rescan_source(
            &lib_file,
            "EdgeTest".to_string(),
            &assets,
            vec![],
            Path::new("material-types.yaml"),
        )
        .unwrap();

        assert_eq!(store.items.iter().filter(|i| i.kind == AssetKind::Sequence).count(), 0);
        assert_eq!(store.items.iter().filter(|i| i.kind == AssetKind::Hdri).count(), 3);
        assert_eq!(store.items.iter().filter(|i| i.kind == AssetKind::Gobo).count(), 3);
        assert_eq!(store.items.iter().filter(|i| i.kind == AssetKind::Material).count(), 2);
        assert_eq!(store.items.iter().filter(|i| i.kind == AssetKind::Decal).count(), 2);
        assert_eq!(store.items.iter().filter(|i| i.kind == AssetKind::Texture).count(), 1);
        assert!(store.items.iter().any(|i| i.kind == AssetKind::Decal && i.material_type == "decals"));
        assert!(store.items.iter().any(|i| i.kind == AssetKind::Texture && i.material_type == "masks"));
        assert!(store.items.iter().any(|i| i.kind == AssetKind::Material && i.material_type == "concrete"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_lod_kitbash_uasset_and_special_formats() {
        let base = std::env::temp_dir().join(format!("ab_packs_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let assets = base.join("assets");

        // KitBash pack with LOD0/LOD1/LOD2 + sibling Textures/
        let kb_meshes = assets.join("KB3D_Cyberpunk").join("Meshes");
        let kb_tex = assets.join("KB3D_Cyberpunk").join("Textures");
        fs::create_dir_all(&kb_meshes).unwrap();
        fs::create_dir_all(&kb_tex).unwrap();
        fs::write(kb_meshes.join("Tower_LOD0.fbx"), b"fbx0").unwrap();
        fs::write(kb_meshes.join("Tower_LOD1.fbx"), b"fbx1").unwrap();
        fs::write(kb_meshes.join("Tower_LOD2.fbx"), b"fbx2").unwrap();
        fs::write(kb_tex.join("Tower_BaseColor.png"), b"bc").unwrap();
        fs::write(kb_tex.join("Tower_ORM.png"), b"orm").unwrap();

        // Unreal project pack with .uproject + Content/*.uasset
        let ue_proj = assets.join("SciFiPack");
        let ue_content = ue_proj.join("Content").join("Props");
        fs::create_dir_all(&ue_content).unwrap();
        fs::write(ue_proj.join("SciFiPack.uproject"), b"{}").unwrap();
        fs::write(ue_content.join("SM_Crate.uasset"), b"ua").unwrap();
        fs::write(ue_content.join("T_Crate_D.uasset"), b"tex").unwrap();

        // Special formats: VDB sequence, IES profile, SBSAR material
        fs::create_dir_all(assets.join("FX")).unwrap();
        fs::write(assets.join("FX").join("smoke_0001.vdb"), b"v1").unwrap();
        fs::write(assets.join("FX").join("smoke_0002.vdb"), b"v2").unwrap();
        fs::write(assets.join("FX").join("spot_warm.ies"), b"IESNA").unwrap();
        let mut fake_sbsar = b"7z\xbc\xaf'\x1c\x00\x03".to_vec();
        let mut png_buf = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(8, 8, image::Rgb([180, 90, 40]))
            .write_to(&mut png_buf, image::ImageFormat::Png)
            .unwrap();
        fake_sbsar.extend_from_slice(&png_buf.into_inner());
        fs::write(assets.join("FX").join("rusty_metal.sbsar"), fake_sbsar).unwrap();

        fs::create_dir_all(assets.join("FX").join("graph_resources")).unwrap();
        image::RgbImage::from_pixel(8, 8, image::Rgb([90, 140, 200]))
            .save(assets.join("FX").join("graph_resources").join("icon.png"))
            .unwrap();
        fs::write(
            assets.join("FX").join("custom_graph.sbs"),
            r#"<package><content><graph><icon v="graph_resources/icon.png"/></graph></content></package>"#,
        )
        .unwrap();

        let lib_file = base.join("lib.json");
        let store = add_or_rescan_source(
            &lib_file,
            "PacksTest".to_string(),
            &assets,
            vec![],
            Path::new("material-types.yaml"),
        )
        .unwrap();

        let models: Vec<_> = store.items.iter().filter(|i| i.kind == AssetKind::Model).collect();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].lod_variants.len(), 3);
        assert_eq!(models[0].pack_name.as_deref(), Some("KB3D_Cyberpunk"));
        assert!(models[0].texture_overrides.contains_key("ORM"));

        let uassets: Vec<_> = store.items.iter().filter(|i| i.kind == AssetKind::Uasset).collect();
        assert_eq!(uassets.len(), 1);
        assert_eq!(uassets[0].uasset_package.as_deref(), Some("/Game/Props/SM_Crate"));
        assert!(uassets[0].uproject_path.as_ref().unwrap().ends_with("SciFiPack.uproject"));

        let vols: Vec<_> = store.items.iter().filter(|i| i.kind == AssetKind::Volume).collect();
        assert_eq!(vols.len(), 1);
        assert_eq!(vols[0].frame_count, Some(2));

        assert_eq!(store.items.iter().filter(|i| i.kind == AssetKind::LightProfile).count(), 1);
        let sbs_items: Vec<_> = store.items.iter().filter(|i| i.kind == AssetKind::Sbsar).collect();
        assert_eq!(sbs_items.len(), 2);
        assert!(
            sbs_items.iter().all(|i| i
                .preview_image
                .as_ref()
                .map(|p| Path::new(p).is_file())
                .unwrap_or(false)),
            "expected extracted .sbsar and .sbs preview PNGs to exist"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_relink_library_source_preserves_ids_and_user_edits() {
        let base = std::env::temp_dir().join("asset_bridge_relink_test");
        let _ = fs::remove_dir_all(&base);
        let old_dir = base.join("OldDrive").join("Pack");
        let new_dir = base.join("NewDrive").join("Pack");
        fs::create_dir_all(&old_dir).unwrap();
        fs::create_dir_all(&new_dir).unwrap();

        let lib_file = base.join("lib.json");
        let old_root = normalize_root_path(&old_dir);
        let new_root = normalize_root_path(&new_dir);
        let source_id = sanitize_id(&old_root);

        let store = LibraryStore {
            sources: vec![LibrarySource {
                id: source_id.clone(),
                name: "Pack".to_string(),
                path: old_root.clone(),
                tags: vec!["env".to_string()],
                item_count: 2,
                last_scanned: "2026-01-01".to_string(),
                online: false,
            }],
            items: vec![
                LibraryItem {
                    id: "item-1".to_string(),
                    source_id: source_id.clone(),
                    name: "Crate".to_string(),
                    kind: AssetKind::Uasset,
                    root_path: old_root.clone(),
                    mesh: "Content/SM_Crate.uasset".to_string(),
                    relative_path: "Content/SM_Crate.uasset".to_string(),
                    material_type: "metal".to_string(),
                    tags: vec!["locked-tag".to_string()],
                    preview_image: Some(format!("{old_root}/Content/SM_Crate.png")),
                    texture_overrides: HashMap::new(),
                    pass_config: PassConfig::default(),
                    favorite: true,
                    frame_count: Some(2),
                    sequence_frames: vec![
                        format!("{old_root}/seq/f_001.png"),
                        format!("{old_root}/seq/f_002.png"),
                    ],
                    pack_name: None,
                    lod_variants: vec![],
                    uproject_path: Some(format!("{old_root}/Pack.uproject")),
                    uasset_package: None,
                    format_ext: Some("uasset".to_string()),
                    resolution: None,
                    width: None,
                    height: None,
                    classification_confidence: Some(1.0),
                    classification_source: Some("user".to_string()),
                    user_locked: true,
                    uniform_maps: HashMap::new(),
                    substance_metadata: None,
                    engine_version: None,
                    variation_group: None,
                    variation_count: None,
                    variations: Vec::new(),
                },
                LibraryItem {
                    id: "item-2".to_string(),
                    source_id: source_id.clone(),
                    name: "CustomPrev".to_string(),
                    kind: AssetKind::Model,
                    root_path: old_root.clone(),
                    mesh: "mesh.fbx".to_string(),
                    relative_path: "mesh.fbx".to_string(),
                    material_type: "wood".to_string(),
                    tags: vec![],
                    preview_image: Some("C:/Users/Test/.asset_bridge/custom_previews/item-2.png".to_string()),
                    texture_overrides: HashMap::new(),
                    pass_config: PassConfig::default(),
                    favorite: false,
                    frame_count: None,
                    sequence_frames: vec![],
                    pack_name: None,
                    lod_variants: vec![],
                    uproject_path: None,
                    uasset_package: None,
                    format_ext: Some("fbx".to_string()),
                    resolution: None,
                    width: None,
                    height: None,
                    classification_confidence: None,
                    classification_source: None,
                    user_locked: false,
                    uniform_maps: HashMap::new(),
                    substance_metadata: None,
                    engine_version: None,
                    variation_group: None,
                    variation_count: None,
                    variations: Vec::new(),
                },
            ],
        };
        save_library(&lib_file, &store).unwrap();

        let relinked = relink_library_source(&lib_file, &source_id, &new_dir).unwrap();
        assert_eq!(relinked.sources[0].id, source_id);
        assert_eq!(relinked.sources[0].path, new_root);
        assert!(relinked.sources[0].online);

        let it1 = relinked.items.iter().find(|i| i.id == "item-1").unwrap();
        assert_eq!(it1.root_path, new_root);
        assert_eq!(it1.preview_image.as_deref(), Some(format!("{new_root}/Content/SM_Crate.png").as_str()));
        assert_eq!(it1.uproject_path.as_deref(), Some(format!("{new_root}/Pack.uproject").as_str()));
        assert_eq!(it1.sequence_frames[0], format!("{new_root}/seq/f_001.png"));
        assert!(it1.user_locked);
        assert!(it1.favorite);
        assert_eq!(it1.tags, vec!["locked-tag".to_string()]);

        let it2 = relinked.items.iter().find(|i| i.id == "item-2").unwrap();
        assert_eq!(it2.root_path, new_root);
        assert_eq!(
            it2.preview_image.as_deref(),
            Some("C:/Users/Test/.asset_bridge/custom_previews/item-2.png")
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_bulk_update_library_items() {
        let base = std::env::temp_dir().join("asset_bridge_bulk_update_test");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let lib_file = base.join("lib.json");

        let make_item = |id: &str, tags: Vec<&str>, mat: &str, fav: bool| LibraryItem {
            id: id.to_string(),
            source_id: "src-1".to_string(),
            name: id.to_string(),
            kind: AssetKind::Material,
            root_path: "E:/Assets".to_string(),
            mesh: format!("{id}.png"),
            relative_path: format!("{id}.png"),
            material_type: mat.to_string(),
            tags: tags.into_iter().map(String::from).collect(),
            preview_image: None,
            texture_overrides: HashMap::new(),
            pass_config: PassConfig::default(),
            favorite: fav,
            frame_count: None,
            sequence_frames: vec![],
            pack_name: None,
            lod_variants: vec![],
            uproject_path: None,
            uasset_package: None,
            format_ext: None,
            resolution: None,
            width: None,
            height: None,
            classification_confidence: None,
            classification_source: Some("unsure".to_string()),
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: Vec::new(),
        };

        let store = LibraryStore {
            sources: vec![],
            items: vec![
                make_item("a", vec!["old", "keep"], "default", false),
                make_item("b", vec!["OLD"], "wood", false),
                make_item("c", vec!["untouched"], "stone", false),
            ],
        };
        save_library(&lib_file, &store).unwrap();

        let updated = bulk_update_library_items(
            &lib_file,
            &["a".to_string(), "b".to_string()],
            &["PBR".to_string(), "keep".to_string()],
            &["old".to_string()],
            Some("metal"),
            Some(true),
        )
        .unwrap();

        let a = updated.items.iter().find(|i| i.id == "a").unwrap();
        assert_eq!(a.tags, vec!["keep".to_string(), "pbr".to_string()]);
        assert_eq!(a.material_type, "metal");
        assert!(a.user_locked);
        assert_eq!(a.classification_source.as_deref(), Some("user"));
        assert!(a.favorite);

        let b = updated.items.iter().find(|i| i.id == "b").unwrap();
        assert_eq!(b.tags, vec!["pbr".to_string(), "keep".to_string()]);
        assert_eq!(b.material_type, "metal");
        assert!(b.favorite);

        let c = updated.items.iter().find(|i| i.id == "c").unwrap();
        assert_eq!(c.tags, vec!["untouched".to_string()]);
        assert_eq!(c.material_type, "stone");
        assert!(!c.user_locked);
        assert!(!c.favorite);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_group_library_variations_groups_near_duplicates_without_false_merges() {
        let make = |id: &str, name: &str, rel: &str| LibraryItem {
            id: id.to_string(),
            source_id: "src-1".to_string(),
            name: name.to_string(),
            kind: AssetKind::Material,
            root_path: "E:/Assets".to_string(),
            mesh: rel.to_string(),
            relative_path: rel.to_string(),
            material_type: "brick".to_string(),
            tags: vec![],
            preview_image: None,
            texture_overrides: HashMap::new(),
            pass_config: PassConfig::default(),
            favorite: false,
            frame_count: None,
            sequence_frames: vec![],
            pack_name: None,
            lod_variants: vec![],
            uproject_path: None,
            uasset_package: None,
            format_ext: None,
            resolution: Some("4K".to_string()),
            width: None,
            height: None,
            classification_confidence: None,
            classification_source: None,
            user_locked: false,
            uniform_maps: HashMap::new(),
            substance_metadata: None,
            engine_version: None,
            variation_group: None,
            variation_count: None,
            variations: vec![],
        };

        let store = LibraryStore {
            sources: vec![],
            items: vec![
                make("1", "Brick_Wall_v1", "Materials/Brick_Wall_v1"),
                make("2", "Brick_Wall_v2", "Materials/Brick_Wall_v2"),
                make("3", "Brick_Wall_tint", "Materials/Brick_Wall_tint"),
                make("4", "Stone_Wall_v1", "Materials/Stone_Wall_v1"),
                make("5", "Brick_Wall_v1", "OtherPack/Brick_Wall_v1"),
            ],
        };

        let grouped = group_library_variations(&store);
        assert_eq!(grouped.items.len(), 3);

        let brick = grouped
            .items
            .iter()
            .find(|i| i.variation_group.as_deref() == Some("brick_wall"))
            .unwrap();
        assert_eq!(brick.variation_count, Some(3));
        assert_eq!(brick.variations.len(), 3);

        let stone = grouped.items.iter().find(|i| i.id == "4").unwrap();
        assert_eq!(stone.variation_group, None);
        assert_eq!(stone.variation_count, None);
        assert!(stone.variations.is_empty());

        let other_pack = grouped.items.iter().find(|i| i.id == "5").unwrap();
        assert_eq!(other_pack.variation_group, None);
        assert!(other_pack.variations.is_empty());
    }

    fn make_test_png_bytes(r: u8, g: u8, b: u8) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb([r, g, b]));
        let mut cursor = io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    #[test]
    fn test_extract_orbx_preview_prefers_preview_png_and_blocks_zip_slip() {
        use std::io::Write;

        let base = std::env::temp_dir().join(format!("ab_orbx_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let previews_dir = base.join("previews");
        fs::create_dir_all(&base).unwrap();

        let orbx_path = base.join("material.orbx");
        {
            let file = fs::File::create(&orbx_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);

            // Zip Slip entry should be ignored even if named preview.png
            zw.start_file("../evil/preview.png", opts).unwrap();
            zw.write_all(&make_test_png_bytes(255, 0, 0)).unwrap();

            // Generic texture should lose to preview.png
            zw.start_file("textures/albedo.png", opts).unwrap();
            zw.write_all(&make_test_png_bytes(0, 255, 0)).unwrap();

            // Valid preview.png should win
            zw.start_file("preview.png", opts).unwrap();
            let expected_png = make_test_png_bytes(0, 0, 255);
            zw.write_all(&expected_png).unwrap();

            zw.finish().unwrap();
        }

        let extracted = extract_orbx_preview_to(&orbx_path, &previews_dir, "item_orbx_1").unwrap();
        let extracted_path = PathBuf::from(&extracted);
        assert!(extracted_path.is_file());
        assert_eq!(
            extracted_path.file_name().and_then(|s| s.to_str()),
            Some("item_orbx_1.png")
        );
        assert!(!base.join("evil").exists());

        // Non-zip / corrupt file should cleanly return None
        let bad_orbx = base.join("corrupt.orbx");
        fs::write(&bad_orbx, b"not a zip").unwrap();
        assert!(extract_orbx_preview_to(&bad_orbx, &previews_dir, "item_orbx_bad").is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_usd_discovery_and_megascans_kitbash_lod_ergonomics() {
        let base = std::env::temp_dir().join(format!("ab_usd_lod_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // Native USD assets (.usd, .usda, .usdc)
        let usd_dir = base.join("Megascans/3D_Plants/Fern_Atlas");
        fs::create_dir_all(&usd_dir).unwrap();
        fs::write(usd_dir.join("Fern_LOD0.usd"), b"#usda 1.0").unwrap();
        fs::write(usd_dir.join("Fern_LOD1.usd"), b"#usda 1.0").unwrap();
        fs::write(usd_dir.join("Fern_LOD2.usd"), b"#usda 1.0").unwrap();
        fs::write(usd_dir.join("Branch.usda"), b"#usda 1.0").unwrap();
        fs::write(usd_dir.join("Seed.usdc"), b"PXR-USDC").unwrap();

        // KitBash LOD0..LOD5 with _LOD_ and _LOD variants + decal asset
        let kb_dir = base.join("KitBash3D/Decals");
        fs::create_dir_all(&kb_dir).unwrap();
        for lod in 0..=5 {
            fs::write(kb_dir.join(format!("Sign_Decal_LOD_{lod}.fbx")), b"fbx").unwrap();
        }

        let lib_json = base.join("library.json");
        let type_map = base.join("nonexistent_type_map.yaml");
        let store = add_or_rescan_source(&lib_json, "USD_LOD_Test".to_string(), &base, vec![], &type_map).unwrap();

        let fern = store.items.iter().find(|i| i.name == "Fern").unwrap();
        assert_eq!(fern.kind, AssetKind::Model);
        assert_eq!(fern.format_ext.as_deref(), Some("usd"));
        assert_eq!(fern.lod_variants.len(), 3);
        assert!(fern.tags.contains(&"usd".to_string()));
        assert!(fern.tags.contains(&"megascans".to_string()));
        assert!(fern.tags.contains(&"foliage".to_string()));
        assert!(fern.tags.contains(&"atlas".to_string()));
        assert!(fern.tags.contains(&"lod".to_string()));

        let branch = store.items.iter().find(|i| i.name == "Branch").unwrap();
        assert_eq!(branch.kind, AssetKind::Model);
        assert_eq!(branch.format_ext.as_deref(), Some("usda"));
        assert!(branch.tags.contains(&"usd".to_string()));

        let seed = store.items.iter().find(|i| i.name == "Seed").unwrap();
        assert_eq!(seed.kind, AssetKind::Model);
        assert_eq!(seed.format_ext.as_deref(), Some("usdc"));
        assert!(seed.tags.contains(&"usd".to_string()));

        let sign = store.items.iter().find(|i| i.name == "Sign_Decal").unwrap();
        assert_eq!(sign.kind, AssetKind::Model);
        assert_eq!(sign.lod_variants.len(), 6);
        assert!(sign.lod_variants[0].ends_with("Sign_Decal_LOD_0.fbx"));
        assert!(sign.lod_variants[5].ends_with("Sign_Decal_LOD_5.fbx"));
        assert!(sign.tags.contains(&"kitbash".to_string()));
        assert!(sign.tags.contains(&"decal".to_string()));

        let _ = fs::remove_dir_all(&base);
    }
    #[test]
    fn test_watcher_toggle_and_incremental_change_detection() {
        let initial = set_watcher_enabled(false);
        assert!(!initial.enabled);
        let toggled = toggle_watcher();
        assert!(toggled.enabled);
        let toggled_back = toggle_watcher();
        assert!(!toggled_back.enabled);

        let tmp = std::env::temp_dir().join(format!(
            "asset_bridge_watcher_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let src_dir = tmp.join("source");
        fs::create_dir_all(&src_dir).unwrap();
        let lib_path = tmp.join("library.json");
        let tm_path = tmp.join("material-types.yaml");
        fs::write(src_dir.join("cube.obj"), "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();

        let store = add_or_rescan_source(
            &lib_path,
            "TestWatch".to_string(),
            &src_dir,
            vec![],
            &tm_path,
        )
        .unwrap();
        assert_eq!(store.items.len(), 1);

        let mut snapshots = HashMap::new();
        // First pass records baseline without rescanning
        let changed1 = check_sources_for_changes(&lib_path, &tm_path, &mut snapshots).unwrap();
        assert!(changed1.is_empty());
        assert_eq!(snapshots.len(), 1);

        // Second pass with no changes does nothing
        let changed2 = check_sources_for_changes(&lib_path, &tm_path, &mut snapshots).unwrap();
        assert!(changed2.is_empty());

        // Add a new file and verify incremental detection rescans without moving files
        let added_obj = src_dir.join("pyramid.obj");
        fs::write(&added_obj, "v 0 0 0\nv 1 0 0\nv 0 1 1\nf 1 2 3\n").unwrap();
        let mut changed3 = Vec::new();
        for _ in 0..40 {
            changed3 = check_sources_for_changes(&lib_path, &tm_path, &mut snapshots).unwrap();
            if !changed3.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(changed3.len(), 1);
        assert!(added_obj.is_file());

        let updated_store = load_library(&lib_path).unwrap();
        assert_eq!(updated_store.items.len(), 2);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_remap_studio_path_cross_platform_and_case_insensitive() {
        let mappings = vec![
            PathMapping {
                from: r"Z:\Assets\".to_string(),
                to: "/Volumes/Assets/".to_string(),
            },
            PathMapping {
                from: r"Z:\Assets\HDRIs".to_string(),
                to: "/Volumes/StudioHDRIs".to_string(),
            },
            PathMapping {
                from: "/mnt/studio/lib".to_string(),
                to: r"Y:\StudioLib".to_string(),
            },
        ];

        assert_eq!(
            remap_studio_path(r"z:\assets\Models\chair.fbx", &mappings),
            "/Volumes/Assets/Models/chair.fbx"
        );
        assert_eq!(
            remap_studio_path("Z:/Assets/Models/chair.fbx", &mappings),
            "/Volumes/Assets/Models/chair.fbx"
        );
        // Longest prefix wins
        assert_eq!(
            remap_studio_path(r"Z:\Assets\HDRIs\sky.exr", &mappings),
            "/Volumes/StudioHDRIs/sky.exr"
        );
        // Boundary check: Z:\Assets_Backup must not match Z:\Assets
        assert_eq!(
            remap_studio_path(r"Z:\Assets_Backup\chair.fbx", &mappings),
            r"Z:\Assets_Backup\chair.fbx"
        );
        // Vice versa (POSIX -> Windows)
        assert_eq!(
            remap_studio_path("/mnt/studio/lib/Wood/oak.png", &mappings),
            "Y:/StudioLib/Wood/oak.png"
        );
    }

    #[test]
    fn test_studio_config_persistence_and_read_only_override() {
        let tmp = std::env::temp_dir().join(format!("ab_studio_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let cfg_path = tmp.join("studio_config.json");

        let default_cfg = load_studio_config_from(&cfg_path).unwrap();
        assert!(!default_cfg.read_only);
        assert!(default_cfg.path_mappings.is_empty());

        let cfg = StudioConfig {
            read_only: true,
            path_mappings: vec![PathMapping {
                from: r"Z:\Assets".to_string(),
                to: "/Volumes/Assets".to_string(),
            }],
        };
        save_studio_config_to(&cfg_path, &cfg).unwrap();
        let loaded = load_studio_config_from(&cfg_path).unwrap();
        assert_eq!(loaded, cfg);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_run_batch_pipeline_generates_obj_thumbnails_and_exports_stubs() {
        let tmp = std::env::temp_dir().join(format!(
            "asset_bridge_batch_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let src_dir = tmp.join("assets");
        let export_dir = tmp.join("exported_stubs");
        fs::create_dir_all(&src_dir).unwrap();

        let obj_path = src_dir.join("crate_mesh.obj");
        fs::write(
            &obj_path,
            "v -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\nf 1 2 3 4\n",
        )
        .unwrap();

        let item_id = format!("batch_test_obj_{}", std::process::id());
        let expected_preview = crate::connectors::bridge_home_dir()
            .join("previews")
            .join(format!("{item_id}.png"));
        let _ = fs::remove_file(&expected_preview);

        let lib_path = tmp.join("library.json");
        let store = LibraryStore {
            sources: vec![LibrarySource {
                id: "src_batch".to_string(),
                name: "BatchSrc".to_string(),
                path: normalize_path(&src_dir),
                tags: vec![],
                item_count: 2,
                last_scanned: "0".to_string(),
                online: true,
            }],
            items: vec![
                LibraryItem {
                    id: item_id.clone(),
                    source_id: "src_batch".to_string(),
                    name: "CrateMesh".to_string(),
                    kind: AssetKind::Model,
                    root_path: normalize_path(&src_dir),
                    mesh: "crate_mesh.obj".to_string(),
                    relative_path: "crate_mesh.obj".to_string(),
                    material_type: "wood".to_string(),
                    tags: vec!["prop".to_string()],
                    preview_image: None,
                    texture_overrides: HashMap::new(),
                    pass_config: PassConfig::default(),
                    favorite: false,
                    frame_count: None,
                    sequence_frames: vec![],
                    pack_name: None,
                    lod_variants: vec![],
                    uproject_path: None,
                    uasset_package: None,
                    format_ext: Some("obj".to_string()),
                    resolution: None,
                    width: None,
                    height: None,
                    classification_confidence: None,
                    classification_source: None,
                    user_locked: false,
                    uniform_maps: HashMap::new(),
                    substance_metadata: None,
                    engine_version: None,
                    variation_group: None,
                    variation_count: None,
                    variations: vec![],
                },
                LibraryItem {
                    id: format!("batch_test_other_{}", std::process::id()),
                    source_id: "src_batch".to_string(),
                    name: "StoneWall".to_string(),
                    kind: AssetKind::Material,
                    root_path: normalize_path(&src_dir),
                    mesh: "stone.mat".to_string(),
                    relative_path: "stone.mat".to_string(),
                    material_type: "stone".to_string(),
                    tags: vec!["surface".to_string()],
                    preview_image: None,
                    texture_overrides: HashMap::new(),
                    pass_config: PassConfig::default(),
                    favorite: false,
                    frame_count: None,
                    sequence_frames: vec![],
                    pack_name: None,
                    lod_variants: vec![],
                    uproject_path: None,
                    uasset_package: None,
                    format_ext: None,
                    resolution: None,
                    width: None,
                    height: None,
                    classification_confidence: None,
                    classification_source: None,
                    user_locked: false,
                    uniform_maps: HashMap::new(),
                    substance_metadata: None,
                    engine_version: None,
                    variation_group: None,
                    variation_count: None,
                    variations: vec![],
                },
            ],
        };
        save_library(&lib_path, &store).unwrap();

        let opts = BatchOptions {
            library_path: lib_path.clone(),
            type_map: tmp.join("material-types.yaml"),
            thumbnails: true,
            export_stubs_dir: Some(export_dir.clone()),
            dcc: "unreal".to_string(),
            engine: "redshift".to_string(),
            filter: Some("crate".to_string()),
        };

        let summary = run_batch_pipeline(&opts).unwrap();
        assert_eq!(summary.total_matched, 1);
        assert_eq!(summary.thumbnails_generated, 1);
        assert_eq!(summary.stubs_exported, 1);
        assert!(summary.errors.is_empty(), "Unexpected errors: {:?}", summary.errors);

        assert!(expected_preview.is_file());
        let stub_file = export_dir.join("cratemesh_unreal.py");
        assert!(stub_file.is_file());
        assert!(!export_dir.join("stonewall_unreal.py").exists());

        let updated = load_library(&lib_path).unwrap();
        assert!(updated.items[0].preview_image.is_some());

        let _ = fs::remove_file(&expected_preview);
        let _ = fs::remove_dir_all(&tmp);
    }
}

