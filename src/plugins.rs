use crate::connectors::bridge_home_dir;
use crate::exporters::sanitize_dcc_node_name;
use crate::AssetStub;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static PLUGIN_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn default_script_ext() -> String {
    "py".to_string()
}

fn default_kind() -> String {
    "texture".to_string()
}

fn default_category() -> String {
    "default".to_string()
}

fn default_manifest_version() -> String {
    "1.0".to_string()
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PluginDccDef {
    pub id: String,
    pub label: String,
    #[serde(default = "default_script_ext")]
    pub script_ext: String,
    #[serde(default)]
    pub inbox_suffix: String,
    #[serde(default)]
    pub live_mode: String,
    #[serde(default)]
    pub setup_steps: Vec<String>,
    #[serde(default)]
    pub detect_paths: Vec<String>,
    #[serde(default)]
    pub project_markers: Vec<String>,
    #[serde(default)]
    pub install_subpath: String,
    #[serde(default)]
    pub connector_file: String,
    #[serde(default)]
    pub exporter_file: String,
    #[serde(default)]
    pub render_engines: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PluginFormatDef {
    pub extensions: Vec<String>,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PluginClassificationRule {
    pub tokens: Vec<String>,
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PluginVisualizerDef {
    pub file: String,
    pub title: String,
    #[serde(default)]
    pub extensions: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PluginManifest {
    #[serde(default = "default_manifest_version")]
    pub manifest_version: String,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub dcc: Option<PluginDccDef>,
    #[serde(default)]
    pub formats: Vec<PluginFormatDef>,
    #[serde(default)]
    pub classification_rules: Vec<PluginClassificationRule>,
    #[serde(default)]
    pub visualizer: Option<PluginVisualizerDef>,
}

fn has_unsafe_rel_path(rel: &str) -> bool {
    let p = Path::new(rel);
    p.is_absolute()
        || rel.contains("..")
        || rel.contains('\\') && rel.starts_with("\\\\")
}

/// Validate a plugin manifest against the v1 contract.
pub fn validate_plugin_manifest(
    manifest: &PluginManifest,
    plugin_dir: Option<&Path>,
) -> Result<(), String> {
    if !manifest.manifest_version.starts_with('1') {
        return Err(format!(
            "Unsupported manifest_version '{}' (expected v1.x)",
            manifest.manifest_version
        ));
    }
    if manifest.id.is_empty()
        || !manifest
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(format!(
            "Invalid plugin id '{}': must be non-empty lowercase [a-z0-9-_]",
            manifest.id
        ));
    }
    if manifest.name.trim().is_empty() {
        return Err("Plugin name must not be empty".to_string());
    }
    if manifest.version.trim().is_empty() {
        return Err("Plugin version must not be empty".to_string());
    }
    if let Some(dcc) = &manifest.dcc {
        if dcc.id.trim().is_empty() || dcc.label.trim().is_empty() {
            return Err("DCC plugin must define non-empty id and label".to_string());
        }
        for rel in [&dcc.connector_file, &dcc.exporter_file] {
            if rel.trim().is_empty() || has_unsafe_rel_path(rel) {
                return Err(format!("Invalid DCC script path '{}'", rel));
            }
            if let Some(dir) = plugin_dir
                && !dir.join(rel).is_file()
            {
                return Err(format!("Missing DCC file '{}' in {}", rel, dir.display()));
            }
        }
        if !dcc.install_subpath.is_empty() && has_unsafe_rel_path(&dcc.install_subpath) {
            return Err(format!("Invalid install_subpath '{}'", dcc.install_subpath));
        }
    }
    for fmt in &manifest.formats {
        if fmt.extensions.is_empty() {
            return Err("Format entry must list at least one extension".to_string());
        }
        for ext in &fmt.extensions {
            if ext.trim().is_empty() || ext.starts_with('.') || ext.contains(char::is_whitespace) {
                return Err(format!("Invalid format extension '{}'", ext));
            }
        }
    }
    if let Some(vis) = &manifest.visualizer {
        if vis.file.trim().is_empty() || vis.title.trim().is_empty() || has_unsafe_rel_path(&vis.file) {
            return Err(format!("Invalid visualizer definition '{}'", vis.file));
        }
        if let Some(dir) = plugin_dir
            && !dir.join(&vis.file).is_file()
        {
            return Err(format!("Missing visualizer file '{}' in {}", vis.file, dir.display()));
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PluginInfo {
    #[serde(flatten)]
    pub manifest: PluginManifest,
    pub enabled: bool,
    pub bundled: bool,
    pub dir: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
struct PluginsState {
    #[serde(default)]
    disabled: Vec<String>,
}

fn plugins_state_path() -> PathBuf {
    bridge_home_dir().join("plugins_state.json")
}

fn load_disabled_ids_from(path: &Path) -> HashSet<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashSet::new();
    };
    let state: PluginsState = serde_json::from_str(&raw).unwrap_or_default();
    state.disabled.into_iter().collect()
}

fn save_disabled_ids_to(path: &Path, disabled: &HashSet<String>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut list: Vec<String> = disabled.iter().cloned().collect();
    list.sort();
    let json = serde_json::to_string_pretty(&PluginsState { disabled: list })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(path, json)
}

fn plugin_search_dirs() -> Vec<(PathBuf, bool)> {
    let mut dirs: Vec<(PathBuf, bool)> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let mut push_dir = |p: PathBuf, bundled: bool| {
        let key = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if p.is_dir() && seen.insert(key) {
            dirs.push((p, bundled));
        }
    };

    // User plugins take precedence over bundled plugins so updates override bundled copies.
    push_dir(bridge_home_dir().join("plugins"), false);
    push_dir(PathBuf::from("plugins"), true);
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        push_dir(exe_dir.join("plugins"), true);
        #[cfg(target_os = "macos")]
        if let Some(contents_dir) = exe_dir.parent() {
            push_dir(contents_dir.join("Resources").join("plugins"), true);
        }
    }
    #[cfg(target_os = "linux")]
    push_dir(PathBuf::from("/usr/share/asset-bridge/plugins"), true);
    dirs
}

pub fn load_plugins_from_dirs(dirs: &[(PathBuf, bool)], state_path: &Path) -> Vec<PluginInfo> {
    let disabled = load_disabled_ids_from(state_path);
    let mut out = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    for (root, bundled) in dirs {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();

        for dir in subdirs {
            let manifest_path = dir.join("plugin.json");
            if !manifest_path.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_str::<PluginManifest>(&raw) else {
                continue;
            };
            if !seen_ids.insert(manifest.id.clone()) {
                continue;
            }
            let enabled = !disabled.contains(&manifest.id);
            out.push(PluginInfo {
                manifest,
                enabled,
                bundled: *bundled,
                dir: dir.to_string_lossy().replace('\\', "/"),
            });
        }
    }

    out
}

pub fn load_all_plugins() -> Vec<PluginInfo> {
    load_plugins_from_dirs(&plugin_search_dirs(), &plugins_state_path())
}

pub fn load_enabled_plugins() -> Vec<PluginInfo> {
    load_all_plugins()
        .into_iter()
        .filter(|p| p.enabled)
        .collect()
}

pub fn toggle_plugin_at(id: &str, enabled: bool, state_path: &Path) -> io::Result<()> {
    let mut disabled = load_disabled_ids_from(state_path);
    if enabled {
        disabled.remove(id);
    } else {
        disabled.insert(id.to_string());
    }
    save_disabled_ids_to(state_path, &disabled)
}

pub fn toggle_plugin(id: &str, enabled: bool) -> io::Result<Vec<PluginInfo>> {
    toggle_plugin_at(id, enabled, &plugins_state_path())?;
    Ok(load_all_plugins())
}

pub fn expand_detect_path(raw: &str) -> PathBuf {
    let mut out = raw.to_string();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = home.to_string_lossy();
        if out.starts_with("~/") || out.starts_with("~\\") {
            out = format!("{}{}", h, &out[1..]);
        }
        out = out.replace("%USERPROFILE%", &h);
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        out = out.replace("%APPDATA%", &appdata.to_string_lossy());
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        out = out.replace("%LOCALAPPDATA%", &local.to_string_lossy());
    }
    PathBuf::from(out)
}

pub fn plugin_dcc_info(dcc_id: &str) -> Option<(PluginInfo, PluginDccDef)> {
    load_enabled_plugins().into_iter().find_map(|p| {
        let dcc = p.manifest.dcc.clone()?;
        if dcc.id == dcc_id {
            Some((p, dcc))
        } else {
            None
        }
    })
}

pub fn plugin_script_extension(dcc_id: &str) -> Option<String> {
    let (_, dcc) = plugin_dcc_info(dcc_id)?;
    let ext = dcc.script_ext.trim().trim_start_matches('.').to_string();
    if ext.is_empty() {
        Some("py".to_string())
    } else {
        Some(ext)
    }
}

pub fn plugin_connector_script(dcc_id: &str) -> Option<String> {
    let (plugin, dcc) = plugin_dcc_info(dcc_id)?;
    if dcc.connector_file.trim().is_empty() {
        return None;
    }
    let path = Path::new(&plugin.dir).join(&dcc.connector_file);
    fs::read_to_string(path).ok()
}

pub fn render_plugin_exporter_with_root(
    dcc_id: &str,
    stub: &AssetStub,
    textures: &[(&str, &str)],
    render_engine: &str,
    asset_root: &str,
) -> Option<String> {
    let (plugin, dcc) = plugin_dcc_info(dcc_id)?;
    render_exporter_from_dir(
        Path::new(&plugin.dir),
        &dcc,
        stub,
        textures,
        render_engine,
        asset_root,
    )
}

pub fn render_exporter_from_dir(
    plugin_dir: &Path,
    dcc: &PluginDccDef,
    stub: &AssetStub,
    textures: &[(&str, &str)],
    render_engine: &str,
    asset_root: &str,
) -> Option<String> {
    if dcc.exporter_file.trim().is_empty() {
        return None;
    }
    let tpl_path = plugin_dir.join(&dcc.exporter_file);
    let tpl = fs::read_to_string(tpl_path).ok()?;

    let mesh_rel = stub.mesh.replace('\\', "/");
    let mesh_file = mesh_rel.rsplit('/').next().unwrap_or("asset");
    let asset_stem = Path::new(mesh_file)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "asset".to_string());
    let mat_name = sanitize_dcc_node_name(&asset_stem);

    let mut tex_map: HashMap<&str, &str> = HashMap::new();
    for &(k, v) in textures {
        tex_map.insert(k, v);
    }

    let get_tex = |key: &str| -> String {
        tex_map
            .get(key)
            .copied()
            .unwrap_or("")
            .replace('\\', "/")
    };

    let rendered = tpl
        .replace("{{ASSET_ROOT}}", &asset_root.replace('\\', "/"))
        .replace("{{MESH_REL}}", &mesh_rel)
        .replace("{{MAT_NAME}}", &mat_name)
        .replace("{{ENGINE}}", render_engine)
        .replace("{{BASE_COLOR}}", &get_tex("BASE_COLOR"))
        .replace("{{ROUGHNESS}}", &get_tex("ROUGHNESS"))
        .replace("{{NORMAL}}", &get_tex("NORMAL"))
        .replace("{{METALLIC}}", &get_tex("METALLIC"))
        .replace("{{HEIGHT}}", &get_tex("HEIGHT"))
        .replace("{{ALPHA}}", &get_tex("ALPHA"))
        .replace("{{EMISSION}}", &get_tex("EMISSION"));

    Some(rendered)
}

pub fn render_plugin_exporter(
    dcc_id: &str,
    stub: &AssetStub,
    textures: &[(&str, &str)],
    render_engine: &str,
) -> Option<String> {
    render_plugin_exporter_with_root(dcc_id, stub, textures, render_engine, ".")
}

pub fn enabled_plugin_formats() -> Vec<PluginFormatDef> {
    load_enabled_plugins()
        .into_iter()
        .flat_map(|p| p.manifest.formats)
        .collect()
}

pub fn match_plugin_classification_rule(
    tokens: &[String],
    text_lower: &str,
) -> Option<(String, Vec<String>)> {
    for plugin in load_enabled_plugins() {
        for rule in plugin.manifest.classification_rules {
            let matched = rule.tokens.iter().any(|kw| {
                let kw_l = kw.to_lowercase();
                tokens.iter().any(|t| t == &kw_l)
                    || (kw_l.contains('_') && text_lower.contains(&kw_l))
            });
            if matched {
                return Some((rule.category, rule.tags));
            }
        }
    }
    None
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RegistryPluginEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub download_url: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub verified_sha256: Option<String>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
}

#[derive(Deserialize)]
struct RegistryWrapper {
    plugins: Vec<RegistryPluginEntry>,
}

fn parse_version_nums(v: &str) -> Vec<u32> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect()
}

fn is_newer_version(remote: &str, installed: &str) -> bool {
    let r = parse_version_nums(remote);
    let i = parse_version_nums(installed);
    if r.is_empty() || i.is_empty() {
        return remote != installed;
    }
    r > i
}

fn parse_registry_json(raw: &str) -> Vec<RegistryPluginEntry> {
    if let Ok(list) = serde_json::from_str::<Vec<RegistryPluginEntry>>(raw) {
        return list;
    }
    if let Ok(wrapper) = serde_json::from_str::<RegistryWrapper>(raw) {
        return wrapper.plugins;
    }
    Vec::new()
}

pub fn merge_registry_with_installed(
    mut entries: Vec<RegistryPluginEntry>,
    installed_plugins: &[PluginInfo],
) -> Vec<RegistryPluginEntry> {
    let by_id: HashMap<&str, &PluginInfo> = installed_plugins
        .iter()
        .map(|p| (p.manifest.id.as_str(), p))
        .collect();
    for entry in &mut entries {
        entry.verified_sha256 = entry
            .sha256
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        if let Some(inst) = by_id.get(entry.id.as_str()) {
            entry.installed = true;
            entry.installed_version = Some(inst.manifest.version.clone());
            entry.update_available = is_newer_version(&entry.version, &inst.manifest.version);
        } else {
            entry.installed = false;
            entry.installed_version = None;
            entry.update_available = false;
        }
    }
    entries
}

fn curl_bins() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["curl.exe", "curl"]
    }
    #[cfg(not(target_os = "windows"))]
    {
        &["curl"]
    }
}

fn read_registry_raw() -> Option<String> {
    if let Ok(url) = std::env::var("ASSET_BRIDGE_PLUGIN_REGISTRY_URL") {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                for bin in curl_bins() {
                    if let Ok(out) = Command::new(bin).args(["-fsSL", trimmed]).output()
                        && out.status.success()
                    {
                        return String::from_utf8(out.stdout).ok();
                    }
                }
            } else if let Some(local) = strip_file_url(trimmed)
                && let Ok(raw) = fs::read_to_string(local)
            {
                return Some(raw);
            }
        }
    }

    let local_candidates = [
        PathBuf::from("plugins").join("registry.json"),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.join("plugins").join("registry.json")))
            .unwrap_or_default(),
    ];
    for p in local_candidates {
        if p.is_file()
            && let Ok(raw) = fs::read_to_string(&p)
        {
            return Some(raw);
        }
    }
    None
}

pub fn fetch_plugin_registry() -> Vec<RegistryPluginEntry> {
    let Some(raw) = read_registry_raw() else {
        return Vec::new();
    };
    let entries = parse_registry_json(&raw);
    let installed = load_all_plugins();
    merge_registry_with_installed(entries, &installed)
}

fn strip_file_url(raw: &str) -> Option<PathBuf> {
    if let Some(rest) = raw.strip_prefix("file:///") {
        #[cfg(target_os = "windows")]
        {
            return Some(PathBuf::from(rest));
        }
        #[cfg(not(target_os = "windows"))]
        {
            return Some(PathBuf::from(format!("/{rest}")));
        }
    }
    if let Some(rest) = raw.strip_prefix("file://") {
        return Some(PathBuf::from(rest));
    }
    Some(PathBuf::from(raw))
}

fn is_safe_plugin_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains("..")
        && !id.contains('/')
        && !id.contains('\\')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn compute_sha256_hex(file_path: &Path) -> io::Result<String> {
    let bytes = fs::read(file_path)?;
    Ok(sha256_hex(&bytes))
}

fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dest_dir)?;

    #[cfg(target_os = "windows")]
    {
        if let Ok(out) = Command::new("tar")
            .arg("-xf")
            .arg(zip_path)
            .arg("-C")
            .arg(dest_dir)
            .output()
            && out.status.success()
        {
            return Ok(());
        }
        let z = zip_path.to_string_lossy().replace('\'', "''");
        let d = dest_dir.to_string_lossy().replace('\'', "''");
        let cmd = format!("Expand-Archive -LiteralPath '{z}' -DestinationPath '{d}' -Force");
        let out = Command::new("powershell")
            .args(["-NoProfile", "-Command", &cmd])
            .output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(out) = Command::new("unzip")
            .arg("-q")
            .arg(zip_path)
            .arg("-d")
            .arg(dest_dir)
            .output()
            && out.status.success()
        {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        if let Ok(out) = Command::new("ditto")
            .arg("-xk")
            .arg(zip_path)
            .arg(dest_dir)
            .output()
            && out.status.success()
        {
            return Ok(());
        }
        if let Ok(out) = Command::new("python3")
            .args(["-m", "zipfile", "-e"])
            .arg(zip_path)
            .arg(dest_dir)
            .output()
            && out.status.success()
        {
            return Ok(());
        }
        let out = Command::new("tar")
            .arg("-xf")
            .arg(zip_path)
            .arg("-C")
            .arg(dest_dir)
            .output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

fn is_safe_archive_entry_name(name: &str) -> bool {
    let norm = name.replace('\\', "/");
    if norm.is_empty() || norm.starts_with('/') {
        return false;
    }
    // Reject Windows drive prefixes like "C:"
    let bytes = norm.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    !norm.split('/').any(|seg| seg == "..")
}

fn validate_zip_entries_before_extract(zip_path: &Path) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        let zp = zip_path.to_string_lossy().replace('\'', "''");
        let cmd = format!(
            "Add-Type -AssemblyName System.IO.Compression.FileSystem; $z = [System.IO.Compression.ZipFile]::OpenRead('{zp}'); try {{ $z.Entries | ForEach-Object {{ $_.FullName }} }} finally {{ $z.Dispose() }}"
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-Command", &cmd])
            .output()?;
        if !out.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Failed to inspect plugin archive entries",
            ));
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !is_safe_archive_entry_name(trimmed) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Archive contains unsafe path traversal",
                ));
            }
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(out) = Command::new("python3")
            .args(["-c", "import sys, zipfile; z=zipfile.ZipFile(sys.argv[1]); print('\\n'.join(z.namelist()))"])
            .arg(zip_path)
            .output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !is_safe_archive_entry_name(trimmed) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Archive contains unsafe path traversal",
                    ));
                }
            }
            return Ok(());
        }
        if let Ok(out) = Command::new("unzip").args(["-Z1"]).arg(zip_path).output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !is_safe_archive_entry_name(trimmed) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Archive contains unsafe path traversal",
                    ));
                }
            }
            return Ok(());
        }
        Ok(())
    }
}

fn validate_no_traversal(dir: &Path) -> io::Result<()> {
    let base_canon = fs::canonicalize(dir)?;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur)? {
            let entry = entry?;
            let path = entry.path();
            let canon = fs::canonicalize(&path)?;
            if !canon.starts_with(&base_canon) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Archive contains unsafe path traversal",
                ));
            }
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn find_extracted_plugin_root(extracted_dir: &Path) -> Option<PathBuf> {
    if extracted_dir.join("plugin.json").is_file() {
        return Some(extracted_dir.to_path_buf());
    }
    let dirs: Vec<PathBuf> = fs::read_dir(extracted_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    if dirs.len() == 1 && dirs[0].join("plugin.json").is_file() {
        return Some(dirs[0].clone());
    }
    None
}

pub fn install_plugin_from_url_to(
    url: &str,
    id_hint: Option<&str>,
    expected_sha256: Option<&str>,
    user_plugins_dir: &Path,
) -> io::Result<Option<String>> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Plugin URL or path cannot be empty",
        ));
    }

    let seq = PLUGIN_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!(
        "ab_plugin_install_{}_{}",
        std::process::id(),
        seq
    ));
    fs::create_dir_all(&temp_dir)?;

    let res = (|| -> io::Result<Option<String>> {
        let zip_path = temp_dir.join("plugin.zip");
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let mut ok = false;
            for bin in curl_bins() {
                if let Ok(out) = Command::new(bin)
                    .args(["-fsSL", "-o"])
                    .arg(&zip_path)
                    .arg(trimmed)
                    .output()
                    && out.status.success()
                {
                    ok = true;
                    break;
                }
            }
            if !ok {
                return Err(io::Error::other(format!(
                    "Failed to download plugin archive from {trimmed}"
                )));
            }
        } else {
            let src_path = strip_file_url(trimmed).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Invalid plugin file path")
            })?;
            if !src_path.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Plugin archive not found: {}", src_path.display()),
                ));
            }
            fs::copy(&src_path, &zip_path)?;
        }

        let verified_sha256 = if let Some(expected) =
            expected_sha256.map(|s| s.trim()).filter(|s| !s.is_empty())
        {
            let actual = compute_sha256_hex(&zip_path)?;
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("SHA-256 checksum mismatch: expected {expected}, got {actual}"),
                ));
            }
            Some(actual)
        } else {
            None
        };

        let extracted_dir = temp_dir.join("extracted");
        validate_zip_entries_before_extract(&zip_path)?;
        extract_zip_archive(&zip_path, &extracted_dir)?;
        validate_no_traversal(&extracted_dir)?;

        let plugin_root = find_extracted_plugin_root(&extracted_dir).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid plugin archive: missing plugin.json",
            )
        })?;

        let raw_manifest = fs::read_to_string(plugin_root.join("plugin.json"))?;
        let manifest: PluginManifest = serde_json::from_str(&raw_manifest).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid plugin.json: {e}"),
            )
        })?;

        let target_id = id_hint
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(&manifest.id);
        if !is_safe_plugin_id(&manifest.id) || !is_safe_plugin_id(target_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid plugin id in plugin.json",
            ));
        }

        let dest_dir = user_plugins_dir.join(&manifest.id);
        if dest_dir.exists() {
            fs::remove_dir_all(&dest_dir)?;
        }
        copy_dir_recursive(&plugin_root, &dest_dir)?;
        Ok(verified_sha256)
    })();

    let _ = fs::remove_dir_all(&temp_dir);
    res
}

fn resolve_expected_sha256(
    url: &str,
    id_hint: Option<&str>,
    expected_sha256: Option<&str>,
) -> Option<String> {
    if let Some(s) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(s.to_string());
    }
    let registry = fetch_plugin_registry();
    let trimmed_url = url.trim();
    let trimmed_id = id_hint.map(str::trim).filter(|s| !s.is_empty());
    registry
        .into_iter()
        .find(|entry| {
            trimmed_id.is_some_and(|id| entry.id == id) || entry.download_url == trimmed_url
        })
        .and_then(|entry| entry.sha256)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn install_plugin_from_url(
    url: &str,
    id_hint: Option<&str>,
    expected_sha256: Option<&str>,
) -> io::Result<(Vec<PluginInfo>, Option<String>)> {
    let user_dir = bridge_home_dir().join("plugins");
    let effective_sha = resolve_expected_sha256(url, id_hint, expected_sha256);
    let verified = install_plugin_from_url_to(
        url,
        id_hint,
        effective_sha.as_deref(),
        &user_dir,
    )?;
    Ok((load_all_plugins(), verified))
}

pub fn install_plugin_from_zip_to(
    zip_path: &Path,
    id_hint: Option<&str>,
    expected_sha256: Option<&str>,
    user_plugins_dir: &Path,
) -> io::Result<Option<String>> {
    install_plugin_from_url_to(
        &zip_path.to_string_lossy(),
        id_hint,
        expected_sha256,
        user_plugins_dir,
    )
}

pub fn install_plugin_from_zip(
    zip_path: &Path,
    id_hint: Option<&str>,
    expected_sha256: Option<&str>,
) -> io::Result<(Vec<PluginInfo>, Option<String>)> {
    install_plugin_from_url(&zip_path.to_string_lossy(), id_hint, expected_sha256)
}

pub fn uninstall_plugin_from(id: &str, user_plugins_dir: &Path) -> io::Result<()> {
    if !is_safe_plugin_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid plugin id",
        ));
    }
    let target = user_plugins_dir.join(id);
    if target.is_dir() {
        fs::remove_dir_all(&target)?;
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("User-installed plugin '{id}' not found (bundled plugins cannot be uninstalled)"),
    ))
}

pub fn uninstall_plugin(id: &str) -> io::Result<Vec<PluginInfo>> {
    let user_dir = bridge_home_dir().join("plugins");
    uninstall_plugin_from(id, &user_dir)?;
    Ok(load_all_plugins())
}

pub fn resolve_plugin_file_in(plugin_dir: &Path, rel_file: &str) -> Option<PathBuf> {
    let trimmed = rel_file.trim();
    if trimmed.is_empty() || trimmed.contains("..") {
        return None;
    }
    let rel_path = Path::new(trimmed);
    if rel_path.is_absolute() {
        return None;
    }
    let base_canon = fs::canonicalize(plugin_dir).ok()?;
    let target_canon = fs::canonicalize(plugin_dir.join(rel_path)).ok()?;
    if target_canon.is_file() && target_canon.starts_with(&base_canon) {
        Some(target_canon)
    } else {
        None
    }
}

pub fn resolve_plugin_file(plugin_id: &str, rel_file: &str) -> Option<PathBuf> {
    if !is_safe_plugin_id(plugin_id) {
        return None;
    }
    let plugin = load_enabled_plugins()
        .into_iter()
        .find(|p| p.manifest.id == plugin_id)?;
    resolve_plugin_file_in(Path::new(&plugin.dir), rel_file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_manifest_parsing_and_toggle_persistence() {
        let base = std::env::temp_dir().join(format!("ab_plugins_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let plugin_dir = base.join("plugins").join("sample-dcc");
        fs::create_dir_all(&plugin_dir).unwrap();

        let manifest_json = r#"{
            "id": "sample-dcc",
            "name": "Sample DCC",
            "version": "1.0.0",
            "author": "Test",
            "description": "Test plugin",
            "dcc": {
                "id": "sample",
                "label": "Sample",
                "script_ext": "py",
                "inbox_suffix": "_sample",
                "live_mode": "Timer",
                "setup_steps": ["Step 1"],
                "detect_paths": ["~/Sample"],
                "connector_file": "conn.py",
                "exporter_file": "exp.py.tpl",
                "render_engines": ["standard"]
            },
            "formats": [{
                "extensions": ["splat", "spz"],
                "kind": "model",
                "category": "3dgs",
                "tags": ["gaussian"]
            }],
            "classification_rules": [{
                "tokens": ["foley", "sfx"],
                "category": "audio",
                "tags": ["sound"]
            }]
        }"#;
        fs::write(plugin_dir.join("plugin.json"), manifest_json).unwrap();

        let state_path = base.join("plugins_state.json");
        let dirs = vec![(base.join("plugins"), true)];

        let initial = load_plugins_from_dirs(&dirs, &state_path);
        assert_eq!(initial.len(), 1);
        assert!(initial[0].enabled);
        assert!(initial[0].bundled);
        assert_eq!(initial[0].manifest.dcc.as_ref().unwrap().id, "sample");

        toggle_plugin_at("sample-dcc", false, &state_path).unwrap();
        let after_disable = load_plugins_from_dirs(&dirs, &state_path);
        assert!(!after_disable[0].enabled);

        toggle_plugin_at("sample-dcc", true, &state_path).unwrap();
        let after_enable = load_plugins_from_dirs(&dirs, &state_path);
        assert!(after_enable[0].enabled);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_exporter_template_rendering() {
        let base = std::env::temp_dir().join(format!("ab_plugin_tpl_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        fs::write(
            base.join("export.cs.tpl"),
            "root={{ASSET_ROOT}};mesh={{MESH_REL}};mat={{MAT_NAME}};eng={{ENGINE}};bc={{BASE_COLOR}};nrm={{NORMAL}};em={{EMISSION}}",
        )
        .unwrap();

        let dcc = PluginDccDef {
            id: "unity".to_string(),
            label: "Unity".to_string(),
            script_ext: "cs".to_string(),
            inbox_suffix: "_unity".to_string(),
            live_mode: "Editor".to_string(),
            setup_steps: vec![],
            detect_paths: vec![],
            connector_file: String::new(),
            exporter_file: "export.cs.tpl".to_string(),
            render_engines: vec!["urp".to_string()],
            ..Default::default()
        };

        let stub = AssetStub {
            mesh: "props/rusty_barrel.fbx".to_string(),
            relative_path: "props/rusty_barrel.fbx".to_string(),
            material_type: "metal".to_string(),
            ..Default::default()
        };
        let textures = [
            ("BASE_COLOR", "props/tex/bc.png"),
            ("NORMAL", "props/tex/nrm.png"),
        ];

        let out = render_exporter_from_dir(
            &base,
            &dcc,
            &stub,
            &textures,
            "urp",
            "E:/Assets",
        )
        .unwrap();

        assert_eq!(
            out,
            "root=E:/Assets;mesh=props/rusty_barrel.fbx;mat=rusty_barrel;eng=urp;bc=props/tex/bc.png;nrm=props/tex/nrm.png;em="
        );

        let _ = fs::remove_dir_all(&base);
    }

    fn create_test_zip(src_dir: &Path, zip_path: &Path) {
        let tar_res = Command::new("tar")
            .arg("-a")
            .arg("-c")
            .arg("-f")
            .arg(zip_path)
            .arg("-C")
            .arg(src_dir)
            .arg(".")
            .output();
        if let Ok(out) = tar_res
            && out.status.success()
        {
            #[cfg(target_os = "windows")]
            return;
        } else {
            #[cfg(not(target_os = "windows"))]
            panic!("tar failed to create zip archive");
        }
        #[cfg(target_os = "windows")]
        {
            let s = src_dir.to_string_lossy().replace('\'', "''");
            let z = zip_path.to_string_lossy().replace('\'', "''");
            let cmd = format!("Compress-Archive -Path '{s}\\*' -DestinationPath '{z}' -Force");
            let out = Command::new("powershell")
                .args(["-NoProfile", "-Command", &cmd])
                .output()
                .unwrap();
            assert!(out.status.success(), "Compress-Archive failed");
        }
    }

    #[test]
    fn test_registry_merge_installed_and_update_available() {
        let entries = vec![
            RegistryPluginEntry {
                id: "unity-urp-hdrp".to_string(),
                name: "Unity".to_string(),
                version: "1.2.0".to_string(),
                author: "AB".to_string(),
                description: "Unity".to_string(),
                download_url: "https://example.com/u.zip".to_string(),
                sha256: None,
                verified_sha256: None,
                min_app_version: None,
                tags: vec![],
                installed: false,
                installed_version: None,
                update_available: false,
            },
            RegistryPluginEntry {
                id: "godot-4".to_string(),
                name: "Godot".to_string(),
                version: "1.0.0".to_string(),
                author: "AB".to_string(),
                description: "Godot".to_string(),
                download_url: "https://example.com/g.zip".to_string(),
                sha256: None,
                verified_sha256: None,
                min_app_version: None,
                tags: vec![],
                installed: false,
                installed_version: None,
                update_available: false,
            },
        ];

        let installed = vec![PluginInfo {
            manifest: PluginManifest {
                manifest_version: "1.0".to_string(),
                id: "unity-urp-hdrp".to_string(),
                name: "Unity".to_string(),
                version: "1.0.0".to_string(),
                author: "AB".to_string(),
                description: "Unity".to_string(),
                dcc: None,
                formats: vec![],
                classification_rules: vec![],
                visualizer: None,
            },
            enabled: true,
            bundled: true,
            dir: "plugins/unity-urp-hdrp".to_string(),
        }];

        let merged = merge_registry_with_installed(entries, &installed);
        assert!(merged[0].installed);
        assert_eq!(merged[0].installed_version.as_deref(), Some("1.0.0"));
        assert!(merged[0].update_available);

        assert!(!merged[1].installed);
        assert_eq!(merged[1].installed_version, None);
        assert!(!merged[1].update_available);
    }

    #[test]
    fn test_install_and_uninstall_local_zip_plugin() {
        let base = std::env::temp_dir().join(format!("ab_plugin_zip_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src_plugin");
        let user_plugins = base.join("user_plugins");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&user_plugins).unwrap();

        fs::write(
            src.join("plugin.json"),
            r#"{"id":"zip-test-plugin","name":"Zip Test","version":"1.0.0"}"#,
        )
        .unwrap();
        let zip_path = base.join("zip-test-plugin.zip");
        create_test_zip(&src, &zip_path);

        install_plugin_from_url_to(
            &zip_path.to_string_lossy(),
            None,
            None,
            &user_plugins,
        )
        .unwrap();

        let loaded = load_plugins_from_dirs(
            &[(user_plugins.clone(), false)],
            &base.join("state.json"),
        );
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].manifest.id, "zip-test-plugin");

        uninstall_plugin_from("zip-test-plugin", &user_plugins).unwrap();
        let after = load_plugins_from_dirs(
            &[(user_plugins, false)],
            &base.join("state.json"),
        );
        assert!(after.is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_install_rejects_missing_plugin_json() {
        let base = std::env::temp_dir().join(format!("ab_plugin_badzip_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("bad_src");
        let user_plugins = base.join("user_plugins");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&user_plugins).unwrap();

        fs::write(src.join("readme.txt"), "not a plugin").unwrap();
        let zip_path = base.join("bad.zip");
        create_test_zip(&src, &zip_path);

        let err = install_plugin_from_url_to(
            &zip_path.to_string_lossy(),
            None,
            None,
            &user_plugins,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_visualizer_manifest_and_resolve_plugin_file_traversal() {
        let base = std::env::temp_dir().join(format!("ab_vis_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let plugin_dir = base.join("plugins").join("audio-player");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(base.join("secret.txt"), "secret").unwrap();
        fs::write(plugin_dir.join("viewer.html"), "<html>ok</html>").unwrap();
        fs::write(
            plugin_dir.join("plugin.json"),
            r#"{
                "id": "audio-player",
                "name": "Audio Player",
                "version": "1.0.0",
                "visualizer": {
                    "file": "viewer.html",
                    "title": "Audio Waveform Player",
                    "extensions": ["wav", "mp3"]
                }
            }"#,
        )
        .unwrap();

        let loaded = load_plugins_from_dirs(&[(base.join("plugins"), true)], &base.join("state.json"));
        assert_eq!(loaded.len(), 1);
        let vis = loaded[0].manifest.visualizer.as_ref().unwrap();
        assert_eq!(vis.file, "viewer.html");
        assert_eq!(vis.title, "Audio Waveform Player");
        assert_eq!(vis.extensions, vec!["wav".to_string(), "mp3".to_string()]);

        assert!(resolve_plugin_file_in(&plugin_dir, "viewer.html").is_some());
        assert!(resolve_plugin_file_in(&plugin_dir, "../secret.txt").is_none());
        assert!(resolve_plugin_file_in(&plugin_dir, "..\\secret.txt").is_none());
        assert!(resolve_plugin_file_in(&plugin_dir, "").is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_octane_standalone_manifest_and_registry() {
        let manifest_raw = fs::read_to_string("plugins/octane-standalone/plugin.json").unwrap();
        let manifest: PluginManifest = serde_json::from_str(&manifest_raw).unwrap();
        assert_eq!(manifest.id, "octane-standalone");
        assert_eq!(manifest.formats.len(), 1);
        assert_eq!(
            manifest.formats[0].extensions,
            vec!["ocs".to_string(), "orbx".to_string()]
        );
        assert_eq!(manifest.formats[0].category, "octane");
        assert_eq!(
            manifest.formats[0].tags,
            vec!["octane".to_string(), "orbx".to_string(), "ocs".to_string()]
        );
        assert_eq!(manifest.classification_rules.len(), 1);
        assert_eq!(
            manifest.classification_rules[0].tokens,
            vec!["octane".to_string(), "orbx".to_string(), "ocs".to_string()]
        );

        let reg_raw = fs::read_to_string("plugins/registry.json").unwrap();
        let entries = parse_registry_json(&reg_raw);
        let octane = entries.iter().find(|e| e.id == "octane-standalone").unwrap();
        assert!(octane.download_url.starts_with("https://github.com/Medtahersebri/asset-bridge/releases/latest/download/"));
        for entry in &entries {
            assert!(
                !entry.download_url.contains("asset-bridge/asset-bridge-plugins"),
                "placeholder URL still present in {}",
                entry.id
            );
        }
    }

    #[test]
    fn test_sha256_hex() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn test_install_rejects_mismatched_sha256_before_extraction() {
        let base = std::env::temp_dir().join(format!("ab_plugin_sha_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src_plugin");
        let user_plugins = base.join("user_plugins");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&user_plugins).unwrap();

        fs::write(
            src.join("plugin.json"),
            r#"{"id":"sha-test-plugin","name":"SHA Test","version":"1.0.0"}"#,
        )
        .unwrap();
        let zip_path = base.join("sha-test-plugin.zip");
        create_test_zip(&src, &zip_path);

        let wrong_hash = "0000000000000000000000000000000000000000000000000000000000000000";
        let err = install_plugin_from_zip_to(
            &zip_path,
            None,
            Some(wrong_hash),
            &user_plugins,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(
            err.to_string().contains("mismatch"),
            "unexpected error message: {}",
            err
        );
        assert!(
            !user_plugins.join("sha-test-plugin").exists(),
            "plugin directory should not be created on SHA-256 mismatch"
        );

        let actual_hash = sha256_hex(&fs::read(&zip_path).unwrap());
        let verified = install_plugin_from_zip_to(
            &zip_path,
            None,
            Some(&actual_hash.to_uppercase()),
            &user_plugins,
        )
        .unwrap();
        assert_eq!(verified.as_deref(), Some(actual_hash.as_str()));
        assert!(user_plugins.join("sha-test-plugin").join("plugin.json").is_file());

        let _ = fs::remove_dir_all(&base);
    }
}
