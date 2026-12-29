pub mod classifier;
pub mod connectors;
pub mod desktop;
pub mod exporters;
pub mod library;
pub mod model_thumb;
pub mod plugins;
pub mod server;
pub mod substance;
pub mod unreal_pack;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;
use walkdir::WalkDir;

/// Deserialized material-type definition (YAML map with shader, inputs, notes).
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct MaterialTypeDef {
    pub shader: String,
    pub inputs: HashMap<String, String>,
    pub notes: Option<String>,
}

/// Deserialized type-map config (YAML with `defaults` and `material_types` sections).
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct TypeMapConfig {
    pub defaults: DefaultsSection,
    pub material_types: HashMap<String, MaterialTypeDef>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct DefaultsSection {
    pub fallback: String,
}

/// A per-asset stub that gets written out as JSON.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct AssetStub {
    pub mesh: String,
    pub relative_path: String,
    pub material_type: String,
    #[serde(default)]
    pub texture_overrides: HashMap<String, String>,
    pub pass_config: PassConfig,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub pack_name: Option<String>,
    #[serde(default)]
    pub uproject_path: Option<String>,
    #[serde(default)]
    pub uasset_package: Option<String>,
    #[serde(default)]
    pub sequence_frames: Vec<String>,
    #[serde(default)]
    pub base_color_has_alpha: bool,
    #[serde(default)]
    pub uniform_maps: HashMap<String, f32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PassConfig {
    pub object_id: u32,
    pub mat_id: u32,
    pub id_mask_name: String,
    pub aovs: Vec<String>,
}

/// Options for scanning an asset directory.
#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub root: PathBuf,
    pub output: PathBuf,
    pub type_map: PathBuf,
    pub include_blend: bool,
    pub include_gltf: bool,
    pub include_hidden: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            root: PathBuf::new(),
            output: PathBuf::from("stubs"),
            type_map: PathBuf::from("material-types.yaml"),
            include_blend: true,
            include_gltf: true,
            include_hidden: false,
        }
    }
}

/// Result returned by a scan operation.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ScanResult {
    pub name: String,
    pub path: String,
    pub count: usize,
    pub duration: f64,
    pub status: String,
}

/// Result returned by a generate operation.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct GenerateResult {
    pub count: usize,
    pub dcc: String,
    pub path: String,
    pub files: Vec<String>,
}

/// Normalize path separators to forward slashes for cross-platform stubs & scripts.
pub fn normalize_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Escape a string for safe inclusion inside a Python single- or double-quoted literal.
fn py_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Build the default material-types configuration when no YAML file is provided.
pub fn default_type_map() -> TypeMapConfig {
    let mut defaults = HashMap::new();
    defaults.insert("BASE_COLOR".to_string(), "$BASE_COLOR".to_string());
    defaults.insert("ROUGHNESS".to_string(), "$ROUGHNESS".to_string());
    defaults.insert("NORMAL".to_string(), "$NORMAL".to_string());
    defaults.insert("METALLIC".to_string(), "$METALLIC".to_string());

    TypeMapConfig {
        defaults: DefaultsSection {
            fallback: "default".to_string(),
        },
        material_types: [(
            "default".to_string(),
            MaterialTypeDef {
                shader: "principled_bsdf".to_string(),
                inputs: defaults,
                notes: Some("Default PBR material".to_string()),
            },
        )]
        .into_iter()
        .collect(),
    }
}

/// Load the material types YAML config.
pub fn load_type_map(path: &Path) -> io::Result<TypeMapConfig> {
    let content = fs::read_to_string(path)?;
    serde_yaml::from_str(&content).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Save a material types YAML config.
pub fn save_type_map(path: &Path, config: &TypeMapConfig) -> io::Result<()> {
    let yaml = serde_yaml::to_string(config)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(path, yaml)
}

/// Infer material type from folder path segments (walking up from parent to root) and known aliases.
pub fn infer_material_type(mesh_path: &Path, root: &Path, config: &TypeMapConfig) -> String {
    let rel = mesh_path.strip_prefix(root).unwrap_or(mesh_path);
    let mut candidates: Vec<String> = rel
        .parent()
        .map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                .collect()
        })
        .unwrap_or_default();
    candidates.reverse(); // Check closest folder first

    for folder in &candidates {
        // Direct match against configured material types
        if config.material_types.contains_key(folder.as_str()) {
            return folder.clone();
        }
        // Substring match against configured material types (excluding "default")
        for key in config.material_types.keys() {
            if key != "default" && folder.contains(key.as_str()) {
                return key.clone();
            }
        }
        // Common industry aliases
        let alias = if folder.contains("steel")
            || folder.contains("copper")
            || folder.contains("iron")
            || folder.contains("brass")
            || folder.contains("aluminum")
            || folder.contains("gold")
            || folder.contains("chrome")
        {
            Some("metal")
        } else if folder.contains("fabric") || folder.contains("textile") {
            Some("cloth")
        } else if folder.contains("timber") || folder.contains("oak") || folder.contains("walnut") {
            Some("wood")
        } else if folder.contains("crystal") {
            Some("glass")
        } else {
            None
        };
        if let Some(a) = alias
            && config.material_types.contains_key(a)
        {
            return a.to_string();
        }
    }

    if config
        .material_types
        .contains_key(&config.defaults.fallback)
    {
        config.defaults.fallback.clone()
    } else {
        "default".to_string()
    }
}

/// Semantic PBR texture map patterns: (token_variants, logical_key).
const TEXTURE_PATTERNS: &[(&[&str], &str)] = &[
    (&["basecolor", "base_color", "albedo", "diffuse", "color", "col"], "BASE_COLOR"),
    (&["orm", "rma", "arm", "occlusionroughnessmetallic", "maskmap"], "ORM"),
    (&["roughness", "rough"], "ROUGHNESS"),
    (&["normal_dx", "nor_dx", "normaldx", "normal_gl", "nor_gl", "normalgl", "normal", "nrm", "norm"], "NORMAL"),
    (&["metallic", "metalness", "metal"], "METALLIC"),
    (&["ambient_occlusion", "ao", "occlusion"], "AMBIENT_OCLUSION"),
    (&["displacement", "disp"], "DISPLACEMENT"),
    (&["height", "bump"], "HEIGHT"),
    (&["subsurface", "sss"], "SUBSURFACE_COLOR"),
    (&["transmission", "trans"], "TRANSMISSION_WEIGHT"),
    (&["opacity", "alpha"], "ALPHA"),
    (&["emissive", "emission"], "EMISSION"),
];

/// Detect normal map orientation from filename (`"dx"`, `"gl"`, or `"auto"`).
pub fn detect_normal_format(rel_path: &str) -> &'static str {
    let lower = rel_path.to_lowercase();
    if lower.contains("_dx") || lower.contains("normaldx") || lower.contains("nor_dx") {
        "dx"
    } else if lower.contains("_gl") || lower.contains("normalgl") || lower.contains("nor_gl") {
        "gl"
    } else {
        "auto"
    }
}

const TEXTURE_EXTS: &[&str] = &["png", "jpg", "jpeg", "tif", "tiff", "exr", "tga"];

/// Match a filename stem (lowercased) to a logical PBR texture key.
fn match_texture_key(file_stem_lower: &str, mesh_stem_lower: &str, folder_lower: &str) -> Option<&'static str> {
    // Strip optional resolution suffix like " 4k", "_4k", " 2k", "_2k", " 8k", etc.
    let trimmed = strip_res_suffix(file_stem_lower);

    for (tokens, key) in TEXTURE_PATTERNS {
        for token in *tokens {
            // 1. Exact token match (e.g. "basecolor.png", "Base_Color.png")
            if trimmed == *token {
                return Some(key);
            }
            // 2. "{mesh_stem}_{token}" or "{mesh_stem} {token}"
            if trimmed == format!("{}_{}", mesh_stem_lower, token)
                || trimmed == format!("{} {}", mesh_stem_lower, token)
            {
                return Some(key);
            }
            // 3. "{folder_name}_{token}" or "{folder_name} {token}" (e.g. grid_pattern_BASE_COLOR.png)
            if !folder_lower.is_empty()
                && (trimmed == format!("{}_{}", folder_lower, token)
                    || trimmed == format!("{} {}", folder_lower, token))
            {
                return Some(key);
            }
            // 4. General suffix match: ends with "_{token}" or " {token}"
            if trimmed.ends_with(&format!("_{}", token))
                || trimmed.ends_with(&format!(" {}", token))
            {
                return Some(key);
            }
        }
    }
    None
}

fn strip_res_suffix(s: &str) -> &str {
    for res in [" 16k", "_16k", " 8k", "_8k", " 4k", "_4k", " 2k", "_2k", " 1k", "_1k"] {
        if let Some(stripped) = s.strip_suffix(res) {
            return stripped;
        }
    }
    s
}

/// Discover texture maps for a given mesh based on folder name and file name conventions.
pub fn discover_textures(mesh_path: &Path, base_root: &Path) -> HashMap<String, String> {
    let mut overrides = HashMap::new();
    let mesh_stem_lower = mesh_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let sibling_dir = mesh_path.parent().unwrap_or(mesh_path);
    let folder_lower = sibling_dir
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let mut search_dirs = vec![sibling_dir.to_path_buf()];
    if matches!(folder_lower.as_str(), "meshes" | "models" | "geometry" | "fbx" | "obj")
        && let Some(pack_root) = sibling_dir.parent()
    {
        for tex_dir_name in ["Textures", "textures", "Maps", "maps", "Tex", "tex"] {
            let candidate = pack_root.join(tex_dir_name);
            if candidate.is_dir() {
                search_dirs.push(candidate);
            }
        }
    }

    for search_dir in search_dirs {
        let dir_lower = search_dir
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        for entry in WalkDir::new(&search_dir)
            .max_depth(3)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !TEXTURE_EXTS.contains(&ext.as_str()) {
                continue;
            }
            let stem_lower = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            if let Some(key) = match_texture_key(&stem_lower, &mesh_stem_lower, &dir_lower)
                && let Ok(rel) = path.strip_prefix(base_root)
            {
                overrides
                    .entry(key.to_string())
                    .or_insert_with(|| normalize_path(rel));
            }
        }
    }

    if let Some(bc_rel) = overrides.get("BASE_COLOR").cloned()
        && !overrides.contains_key("ALPHA")
    {
        let bc_abs = base_root.join(&bc_rel);
        if crate::classifier::image_has_non_opaque_alpha(&bc_abs) {
            overrides.insert("ALPHA".to_string(), bc_rel);
        }
    }

    overrides
}

fn is_hidden(entry: &walkdir::DirEntry) -> bool {
    entry
        .file_name()
        .to_str()
        .map(|s| s.starts_with('.'))
        .unwrap_or(false)
}

/// Scan a root directory for meshes and create JSON stubs.
pub fn scan_assets(options: &ScanOptions) -> io::Result<ScanResult> {
    let start = Instant::now();
    fs::create_dir_all(&options.output)?;

    let type_map_config = if options.type_map.exists() {
        load_type_map(&options.type_map)?
    } else {
        default_type_map()
    };

    let mut allowed_exts = vec!["fbx", "obj"];
    if options.include_gltf {
        allowed_exts.push("gltf");
        allowed_exts.push("glb");
    }
    if options.include_blend {
        allowed_exts.push("blend");
    }

    let mut stub_count: usize = 0;

    let walker = WalkDir::new(&options.root).into_iter().filter_entry(|e| {
        if options.include_hidden {
            true
        } else {
            e.depth() == 0 || !is_hidden(e)
        }
    });

    for entry in walker.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext_str = match path.extension() {
            Some(ext) => ext.to_string_lossy().to_lowercase(),
            None => continue,
        };
        if !allowed_exts.contains(&ext_str.as_str()) {
            continue;
        }

        let rel_path = path.strip_prefix(&options.root).unwrap_or(path);
        let rel_norm = normalize_path(rel_path);
        let material_type = infer_material_type(path, &options.root, &type_map_config);
        let texture_overrides = discover_textures(path, &options.root);

        let sanitized_id = rel_path
            .with_extension("")
            .to_string_lossy()
            .replace(['/', '\\', ' '], "_");

        let stub = AssetStub {
            mesh: rel_norm.clone(),
            relative_path: rel_norm,
            material_type,
            texture_overrides,
            pass_config: PassConfig {
                object_id: stub_count as u32 + 1,
                mat_id: stub_count as u32 + 1,
                id_mask_name: format!("{}_id", sanitized_id),
                aovs: vec![
                    "BaseColor".to_string(),
                    "Roughness".to_string(),
                    "Normal".to_string(),
                ],
            },
            ..Default::default()
        };

        let stub_path = options.output.join(format!("{}.json", sanitized_id));
        let json = serde_json::to_string_pretty(&stub)?;
        fs::write(stub_path, json)?;

        stub_count += 1;
    }

    let root_name = options
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Assets".to_string());

    Ok(ScanResult {
        name: root_name,
        path: normalize_path(&options.root),
        count: stub_count,
        duration: start.elapsed().as_secs_f64(),
        status: "success".to_string(),
    })
}

/// Generate DCC scripts from stubs.
pub fn generate_scripts(
    stubs_dir: &Path,
    target: &str,
    output: &Path,
    type_map_path: &Path,
) -> io::Result<GenerateResult> {
    fs::create_dir_all(output)?;

    let type_map_config = if type_map_path.exists() {
        load_type_map(type_map_path)?
    } else {
        default_type_map()
    };

    let files: Vec<_> = fs::read_dir(stubs_dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|ext| ext == "json").unwrap_or(false))
        .collect();

    let mut generated_files = Vec::with_capacity(files.len());

    for file in &files {
        let content = fs::read_to_string(file.path())?;
        let stub: AssetStub = serde_json::from_str(&content)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        let mat_def = type_map_config
            .material_types
            .get(&stub.material_type)
            .or_else(|| type_map_config.material_types.get(&type_map_config.defaults.fallback));

        let script = generate_script(&stub, target, mat_def);
        let out_name = stub.mesh.replace(['/', '\\'], "_");
        let ext = plugins::plugin_script_extension(target).unwrap_or_else(|| "py".to_string());
        let file_name = format!("{}_{}.{}", out_name, target, ext);
        let out_path = output.join(&file_name);
        fs::write(&out_path, script)?;
        generated_files.push(file_name);
    }

    let is_py_target = matches!(target, "unreal" | "cinema4d" | "blender" | "maya" | "houdini")
        || plugins::plugin_script_extension(target).as_deref() == Some("py");
    if !generated_files.is_empty() && is_py_target {
        let batch_name = format!("import_all_{}.py", target);
        let mut batch = String::new();
        batch.push_str(&format!(
            "# Auto-generated batch import script for {}\n",
            target
        ));
        batch.push_str("import os\nimport runpy\n\n");
        batch.push_str("HERE = os.path.dirname(os.path.abspath(__file__))\n");
        batch.push_str("SCRIPTS = [\n");
        for f in &generated_files {
            batch.push_str(&format!("    \"{}\",\n", py_escape(f)));
        }
        batch.push_str("]\n\n");
        batch.push_str("for script_name in SCRIPTS:\n");
        batch.push_str("    path = os.path.join(HERE, script_name)\n");
        batch.push_str("    print(f'Asset Bridge: running {script_name}')\n");
        batch.push_str("    runpy.run_path(path, run_name='__main__')\n");
        fs::write(output.join(&batch_name), batch)?;
        generated_files.push(batch_name);
    }

    Ok(GenerateResult {
        count: generated_files.len(),
        dcc: target.to_string(),
        path: normalize_path(output),
        files: generated_files,
    })
}

/// Generate DCC-specific script content (mesh import + material setup + pass metadata).
pub fn generate_script(stub: &AssetStub, target: &str, mat_def: Option<&MaterialTypeDef>) -> String {
    exporters::generate_script_with_engine(stub, target, mat_def, "standard")
}

/// Generate DCC-specific script content with an explicit render engine (e.g. redshift, arnold, octane, standard).
pub fn generate_script_with_engine(
    stub: &AssetStub,
    target: &str,
    mat_def: Option<&MaterialTypeDef>,
    render_engine: &str,
) -> String {
    exporters::generate_script_with_engine(stub, target, mat_def, render_engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_discover_textures_grid_pattern() {
        let root = Path::new("test_assets");
        let mesh = Path::new("test_assets/grid_pattern/mesh.fbx");
        if mesh.exists() {
            let textures = discover_textures(mesh, root);
            assert_eq!(
                textures.get("BASE_COLOR").map(String::as_str),
                Some("grid_pattern/Textures/grid_pattern_BASE_COLOR.png")
            );
        }
    }

    #[test]
    fn test_match_texture_key_conventions() {
        assert_eq!(
            match_texture_key("aged cast copper metal basecolor 4k", "mesh", "aged_cast_copper_4k"),
            Some("BASE_COLOR")
        );
        assert_eq!(
            match_texture_key("aged_cast_copper_roughness 4k", "mesh", "aged_cast_copper_4k"),
            Some("ROUGHNESS")
        );
        assert_eq!(
            match_texture_key("grid_pattern_base_color", "mesh", "grid_pattern"),
            Some("BASE_COLOR")
        );
        assert_eq!(
            match_texture_key("robot_normal", "robot", "props"),
            Some("NORMAL")
        );
    }

    #[test]
    fn test_infer_material_type_ancestors() {
        let cfg = load_type_map(Path::new("material-types.yaml")).unwrap_or_else(|_| default_type_map());
        let root = Path::new("E:/Assets/superellipse");
        let mesh = Path::new("E:/Assets/superellipse/metal/aged_cast_copper_4k/mesh.fbx");
        assert_eq!(infer_material_type(mesh, root, &cfg), "metal");
    }

    #[test]
    fn test_generate_blender_script_has_non_color_and_normal_map() {
        let mut overrides = HashMap::new();
        overrides.insert("BASE_COLOR".to_string(), "tex/base.png".to_string());
        overrides.insert("NORMAL".to_string(), "tex/nrm.png".to_string());
        let stub = AssetStub {
            mesh: "props/robot.fbx".to_string(),
            relative_path: "props/robot.fbx".to_string(),
            material_type: "metal".to_string(),
            texture_overrides: overrides,
            pass_config: PassConfig {
                object_id: 1,
                mat_id: 1,
                id_mask_name: "props_robot_id".to_string(),
                aovs: vec!["BaseColor".to_string()],
            },
            ..Default::default()
        };
        let py = generate_script(&stub, "blender", None);
        assert!(py.contains("bpy.ops.import_scene.fbx"));
        assert!(py.contains("ShaderNodeNormalMap"));
        assert!(py.contains("colorspace_settings.name = 'Non-Color'"));
    }

    #[test]
    fn test_scan_and_generate_end_to_end() {
        let base = std::env::temp_dir().join(format!("asset_bridge_e2e_{}", std::process::id()));
        let assets_dir = base.join("assets").join("wood").join("oak_table");
        let tex_dir = assets_dir.join("Textures");
        let stubs_dir = base.join("stubs");
        let out_dir = base.join("out");

        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&tex_dir).unwrap();
        fs::write(assets_dir.join("oak_table.fbx"), b"dummy fbx").unwrap();
        fs::write(tex_dir.join("oak_table_basecolor 4k.png"), b"png").unwrap();
        fs::write(tex_dir.join("oak_table_roughness 4k.png"), b"png").unwrap();
        fs::write(tex_dir.join("oak_table_normal 4k.png"), b"png").unwrap();

        let scan_res = scan_assets(&ScanOptions {
            root: base.join("assets"),
            output: stubs_dir.clone(),
            type_map: PathBuf::from("material-types.yaml"),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(scan_res.count, 1);

        for target in ["blender", "unreal", "cinema4d", "maya", "houdini"] {
            let gen_res = generate_scripts(
                &stubs_dir,
                target,
                &out_dir.join(target),
                Path::new("material-types.yaml"),
            )
            .unwrap();
            assert_eq!(gen_res.count, 2); // asset script + import_all_<target>.py
            assert!(gen_res.files.contains(&format!("import_all_{}.py", target)));
        }

        let _ = fs::remove_dir_all(&base);
    }
}
