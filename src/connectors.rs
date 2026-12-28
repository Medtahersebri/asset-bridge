use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ConnectorStatus {
    pub last_sync: Option<String>,
    pub last_asset: Option<String>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub imported_total: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ConnectorInfo {
    pub dcc: String,
    pub label: String,
    pub detected_path: Option<String>,
    pub installed: bool,
    pub inbox_path: String,
    pub queued_count: usize,
    pub failed_count: usize,
    pub last_sync: Option<String>,
    pub last_asset: Option<String>,
    pub last_error: Option<String>,
    pub live_mode: String,
    pub setup_steps: Vec<String>,
}

/// Base directory for Asset Bridge runtime data (`~/.asset_bridge`).
pub fn bridge_home_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(".asset_bridge")
}

/// Watched inbox directory for a given DCC (`~/.asset_bridge/inbox/<dcc>`).
pub fn dcc_inbox_dir(dcc: &str) -> PathBuf {
    bridge_home_dir().join("inbox").join(dcc)
}

/// Status directory for connector heartbeats (`~/.asset_bridge/status`).
pub fn dcc_status_file(dcc: &str) -> PathBuf {
    bridge_home_dir()
        .join("status")
        .join(format!("{}.json", dcc))
}

fn count_inbox_files(dir: &Path, ext: &str) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            let p = e.path();
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case(ext))
                    .unwrap_or(false)
        })
        .count()
}

fn read_connector_status(dcc: &str) -> ConnectorStatus {
    let path = dcc_status_file(dcc);
    let Ok(raw) = fs::read_to_string(path) else {
        return ConnectorStatus::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn validate_dcc_id(dcc: &str) -> io::Result<()> {
    let trimmed = dcc.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid DCC identifier",
        ));
    }
    Ok(())
}

/// Clear queued and failed scripts for a given DCC inbox and reset any stored error.
pub fn clear_dcc_queue(dcc: &str) -> io::Result<()> {
    validate_dcc_id(dcc)?;
    let inbox = dcc_inbox_dir(dcc);
    if inbox.is_dir() {
        for entry in fs::read_dir(&inbox)?.flatten() {
            let p = entry.path();
            if p.is_file() {
                let _ = fs::remove_file(p);
            }
        }
        let failed = inbox.join("_failed");
        if failed.is_dir() {
            let _ = fs::remove_dir_all(failed);
        }
    }
    let status_path = dcc_status_file(dcc);
    if status_path.exists() {
        let mut st = read_connector_status(dcc);
        st.last_error = None;
        if let Ok(json) = serde_json::to_string_pretty(&st) {
            let _ = fs::write(status_path, json);
        }
    }
    Ok(())
}

/// Detect default script/addon installation directories and live status for Blender, Unreal, and Cinema 4D.
pub fn detect_dcc_paths() -> Vec<ConnectorInfo> {
    let mut list = Vec::new();

    // 1. Blender: %APPDATA%\Blender Foundation\Blender\<highest_ver>\scripts\addons
    let blender_path = detect_blender_addons_dir();
    let blender_installed = blender_path
        .as_ref()
        .map(|p| p.join("asset_bridge_connector.py").exists())
        .unwrap_or(false);
    list.push(build_connector_info(
        "blender",
        "Blender",
        blender_path,
        blender_installed,
        "Live N-Panel + 1s Timer",
        vec![
            "Click Install (or Browse your Blender folder) to place the addon automatically.".to_string(),
            "In Blender, open Edit > Preferences > Add-ons and enable 'Asset Bridge Connector'.".to_string(),
            "Open View3D > Sidebar (N) > Asset Bridge to toggle Auto-Sync or click Sync Now.".to_string(),
        ],
    ));

    // 2. Unreal Engine: %USERPROFILE%\Documents\UnrealEngine\Python
    let unreal_path = detect_unreal_python_dir();
    let unreal_installed = unreal_path
        .as_ref()
        .map(|p| p.join("asset_bridge_connector.py").exists())
        .unwrap_or(false);
    list.push(build_connector_info(
        "unreal",
        "Unreal Engine",
        unreal_path,
        unreal_installed,
        "Auto-Startup (init_unreal.py) + Slate Tick",
        vec![
            "Click Install to write asset_bridge_connector.py and init_unreal.py into Documents/UnrealEngine/Python.".to_string(),
            "Enable 'Python Editor Script Plugin' in Unreal Editor (Edit > Plugins) and restart Unreal once.".to_string(),
            "Unreal will automatically watch the inbox and build Master Materials + Material Instances on send.".to_string(),
        ],
    ));

    // 3. Cinema 4D: %APPDATA%\Maxon\<latest>\library\scripts (+ plugins/AssetBridge/*.pyp)
    let c4d_path = detect_c4d_scripts_dir();
    let c4d_installed = c4d_path
        .as_ref()
        .map(|p| {
            p.join("asset_bridge_connector.py").exists()
                || p.parent()
                    .and_then(|lib| lib.parent())
                    .map(|root| {
                        root.join("plugins")
                            .join("AssetBridge")
                            .join("asset_bridge_live.pyp")
                            .exists()
                    })
                    .unwrap_or(false)
        })
        .unwrap_or(false);
    list.push(build_connector_info(
        "cinema4d",
        "Cinema 4D",
        c4d_path,
        c4d_installed,
        "Live Watcher Dialog + .pyp Plugin",
        vec![
            "Click Install to add the User Script and the AssetBridge Live .pyp plugin.".to_string(),
            "In Cinema 4D, open Extensions > Asset Bridge Live (or Extensions > User Scripts > asset_bridge_connector).".to_string(),
            "Keep the small Asset Bridge Live panel docked to auto-import assets using your selected render engine.".to_string(),
        ],
    ));

    // 4. Maya: %USERPROFILE%\Documents\maya\<ver>\scripts
    let maya_path = detect_maya_scripts_dir();
    let maya_installed = maya_path
        .as_ref()
        .map(|p| p.join("asset_bridge_connector.py").exists())
        .unwrap_or(false);
    list.push(build_connector_info(
        "maya",
        "Maya",
        maya_path,
        maya_installed,
        "userSetup.py + QTimer Live Watcher",
        vec![
            "Click Install to write asset_bridge_connector.py and userSetup.py into Documents/maya/scripts.".to_string(),
            "Restart Maya once (or run `import asset_bridge_connector; asset_bridge_connector.start_watcher()` in Script Editor).".to_string(),
            "Send assets from Asset Bridge using Arnold, Redshift, or StandardSurface.".to_string(),
        ],
    ));

    // 5. Houdini: %USERPROFILE%\Documents\houdini<ver>\scripts
    let houdini_path = detect_houdini_scripts_dir();
    let houdini_installed = houdini_path
        .as_ref()
        .map(|p| p.join("asset_bridge_connector.py").exists())
        .unwrap_or(false);
    list.push(build_connector_info(
        "houdini",
        "Houdini",
        houdini_path,
        houdini_installed,
        "QTimer Live Watcher (MaterialX / Redshift)",
        vec![
            "Click Install to write asset_bridge_connector.py into Documents/houdini/scripts.".to_string(),
            "In Houdini Python Shell or Shelf tool, run `import asset_bridge_connector; asset_bridge_connector.start_watcher()`.".to_string(),
            "Send assets from Asset Bridge to build MaterialX (Karma) or Redshift shaders in /mat.".to_string(),
        ],
    ));

    // 6. Enabled Plugin DCCs
    for (_plugin, dcc) in crate::plugins::load_enabled_plugins()
        .into_iter()
        .filter_map(|p| p.manifest.dcc.clone().map(|d| (p, d)))
    {
        let connector_filename = Path::new(&dcc.connector_file)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("asset_bridge_connector.py")
            .to_string();
        let detected = dcc
            .detect_paths
            .iter()
            .map(|raw| crate::plugins::expand_detect_path(raw))
            .find(|p| p.exists())
            .or_else(|| {
                dcc.detect_paths
                    .first()
                    .map(|raw| crate::plugins::expand_detect_path(raw))
            });
        let installed = detected
            .as_ref()
            .map(|p| p.join(&connector_filename).exists())
            .unwrap_or(false)
            || bridge_home_dir()
                .join("connectors")
                .join(&dcc.id)
                .join(&connector_filename)
                .exists();
        let live_mode = if dcc.live_mode.is_empty() {
            "Plugin Inbox Watcher".to_string()
        } else {
            dcc.live_mode.clone()
        };
        list.push(build_connector_info(
            &dcc.id,
            &dcc.label,
            detected,
            installed,
            &live_mode,
            dcc.setup_steps.clone(),
        ));
    }

    list
}

fn build_connector_info(
    dcc: &str,
    label: &str,
    detected_path: Option<PathBuf>,
    installed: bool,
    live_mode: &str,
    setup_steps: Vec<String>,
) -> ConnectorInfo {
    let inbox = dcc_inbox_dir(dcc);
    let status = read_connector_status(dcc);
    let ext = crate::plugins::plugin_script_extension(dcc).unwrap_or_else(|| "py".to_string());
    ConnectorInfo {
        dcc: dcc.to_string(),
        label: label.to_string(),
        detected_path: detected_path.map(|p| p.to_string_lossy().replace('\\', "/")),
        installed,
        inbox_path: inbox.to_string_lossy().replace('\\', "/"),
        queued_count: count_inbox_files(&inbox, &ext),
        failed_count: count_inbox_files(&inbox.join("_failed"), &ext),
        last_sync: status.last_sync,
        last_asset: status.last_asset,
        last_error: status.last_error,
        live_mode: live_mode.to_string(),
        setup_steps,
    }
}

fn parse_version_tuple(name: &str) -> Vec<u32> {
    name.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect()
}

fn find_latest_versioned_subdir(root: &Path) -> Option<PathBuf> {
    if !root.is_dir() {
        return None;
    }
    let entries = fs::read_dir(root).ok()?;
    let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_dir() {
                return None;
            }
            let name = p.file_name()?.to_string_lossy().to_string();
            let tup = parse_version_tuple(&name);
            if tup.is_empty() {
                None
            } else {
                Some((tup, p))
            }
        })
        .collect();
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    versions.into_iter().last().map(|(_, p)| p)
}

fn detect_blender_addons_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let root = PathBuf::from(appdata).join("Blender Foundation").join("Blender");
            if let Some(latest) = find_latest_versioned_subdir(&root) {
                return Some(latest.join("scripts").join("addons"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let root = PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Blender");
            if let Some(latest) = find_latest_versioned_subdir(&root) {
                return Some(latest.join("scripts").join("addons"));
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let root = PathBuf::from(home).join(".config").join("blender");
            if let Some(latest) = find_latest_versioned_subdir(&root) {
                return Some(latest.join("scripts").join("addons"));
            }
        }
    }
    None
}

fn detect_unreal_python_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    Some(home.join("Documents").join("UnrealEngine").join("Python"))
}

#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
fn parse_c4d_version_key(name: &str) -> (u32, bool) {
    let is_gui_prefs = !name.ends_with("_p");
    let after = name.split("Cinema 4D").nth(1).unwrap_or(name);
    let year = after
        .split(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    (year, is_gui_prefs)
}

#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
fn detect_latest_c4d_prefs_in(maxon_root: &Path) -> Option<PathBuf> {
    if !maxon_root.is_dir() {
        return None;
    }
    let entries = fs::read_dir(maxon_root).ok()?;
    let mut candidates: Vec<((u32, bool, std::time::SystemTime), PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let p = entry.path();
            let name = p.file_name()?.to_string_lossy().to_string();
            if p.is_dir() && name.contains("Cinema 4D") {
                let (year, is_gui) = parse_c4d_version_key(&name);
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                Some(((year, is_gui, mtime), p))
            } else {
                None
            }
        })
        .collect();
    candidates.sort_by_key(|c| c.0);
    candidates
        .into_iter()
        .last()
        .map(|(_, latest)| latest.join("library").join("scripts"))
}

fn detect_c4d_scripts_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let maxon = PathBuf::from(appdata).join("Maxon");
            if let Some(scripts) = detect_latest_c4d_prefs_in(&maxon) {
                return Some(scripts);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let maxon = PathBuf::from(home)
                .join("Library")
                .join("Preferences")
                .join("Maxon");
            if let Some(scripts) = detect_latest_c4d_prefs_in(&maxon) {
                return Some(scripts);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let maxon = PathBuf::from(home).join(".config").join("Maxon");
            if let Some(scripts) = detect_latest_c4d_prefs_in(&maxon) {
                return Some(scripts);
            }
        }
    }
    None
}

fn detect_maya_scripts_in(maya_root: &Path) -> Option<PathBuf> {
    if !maya_root.is_dir() {
        return None;
    }
    if let Ok(entries) = fs::read_dir(maya_root) {
        let mut versions: Vec<(u32, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let name = p.file_name()?.to_string_lossy().to_string();
                if p.is_dir()
                    && let Ok(yr) = name.parse::<u32>()
                {
                    return Some((yr, p.join("scripts")));
                }
                None
            })
            .collect();
        versions.sort_by_key(|v| v.0);
        if let Some((_, scripts)) = versions.last() {
            return Some(scripts.clone());
        }
    }
    Some(maya_root.join("scripts"))
}

fn detect_maya_scripts_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        detect_maya_scripts_in(&PathBuf::from(home).join("Documents").join("maya"))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        let maya_root = PathBuf::from(home)
            .join("Library")
            .join("Preferences")
            .join("Autodesk")
            .join("maya");
        detect_maya_scripts_in(&maya_root)
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")?;
        detect_maya_scripts_in(&PathBuf::from(home).join("maya"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    None
}

#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
fn detect_houdini_prefixed_in(parent: &Path) -> Option<PathBuf> {
    if !parent.is_dir() {
        return None;
    }
    let entries = fs::read_dir(parent).ok()?;
    let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_string_lossy().to_lowercase();
            if p.is_dir() && name.starts_with("houdini") {
                let ver_str = name.trim_start_matches("houdini");
                let tup = parse_version_tuple(ver_str);
                if !tup.is_empty() {
                    return Some((tup, p.join("scripts")));
                }
            }
            None
        })
        .collect();
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    versions.into_iter().last().map(|(_, s)| s)
}

fn detect_houdini_scripts_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        detect_houdini_prefixed_in(&PathBuf::from(home).join("Documents"))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        let root = PathBuf::from(home)
            .join("Library")
            .join("Preferences")
            .join("houdini");
        find_latest_versioned_subdir(&root).map(|p| p.join("scripts"))
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")?;
        detect_houdini_prefixed_in(&PathBuf::from(home))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    None
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct InstallConnectorResult {
    #[serde(rename = "installedPath")]
    pub installed_path: String,
    pub fallback: bool,
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UninstallConnectorResult {
    #[serde(rename = "removedPaths")]
    pub removed_paths: Vec<String>,
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ConnectorTestResult {
    pub ok: bool,
    pub dcc: String,
    pub installed: bool,
    pub installed_paths: Vec<String>,
    pub inbox_dir: String,
    pub inbox_writable: bool,
    pub pending_count: usize,
    pub failed_count: usize,
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FailedLogEntry {
    pub dcc: String,
    pub filename: String,
    pub modified_ms: u64,
    pub size: u64,
    pub preview: String,
}

/// Generate the connector Python script for a given DCC.
pub fn connector_script_for_dcc(dcc: &str) -> io::Result<String> {
    let inbox = dcc_inbox_dir(dcc).to_string_lossy().replace('\\', "/");
    let status = dcc_status_file(dcc).to_string_lossy().replace('\\', "/");
    match dcc {
        "blender" => Ok(blender_connector_script(&inbox, &status)),
        "unreal" => Ok(unreal_connector_script(&inbox, &status)),
        "cinema4d" => Ok(c4d_connector_script(&inbox, &status)),
        "maya" => Ok(maya_connector_script(&inbox, &status)),
        "houdini" => Ok(houdini_connector_script(&inbox, &status)),
        _ => crate::plugins::plugin_connector_script(dcc).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Unsupported DCC: {}", dcc),
            )
        }),
    }
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn user_documents_dir() -> Option<PathBuf> {
    user_home_dir().map(|h| h.join("Documents"))
}

fn is_under_program_files(path: &Path) -> bool {
    let lower = path.to_string_lossy().replace('\\', "/").to_lowercase();
    lower.contains("/program files/")
        || lower.contains("/program files (x86)/")
        || lower.ends_with("/program files")
        || lower.ends_with("/program files (x86)")
        || lower.starts_with("/applications/")
        || lower.starts_with("/opt/")
        || lower.starts_with("/usr/")
}

fn extract_major_minor_ver(raw: &str) -> Option<String> {
    for part in raw.split(|c: char| !c.is_ascii_digit() && c != '.') {
        let trimmed = part.trim_matches('.');
        let segs: Vec<&str> = trimmed.split('.').collect();
        if segs.len() >= 2
            && !segs[0].is_empty()
            && !segs[1].is_empty()
            && segs[0].chars().all(|c| c.is_ascii_digit())
            && segs[1].chars().all(|c| c.is_ascii_digit())
        {
            return Some(format!("{}.{}", segs[0], segs[1]));
        }
    }
    None
}

fn extract_year_ver(raw: &str) -> Option<String> {
    for part in raw.split(|c: char| !c.is_ascii_digit()) {
        if part.len() == 4 && (part.starts_with("20") || part.starts_with("19")) {
            return Some(part.to_string());
        }
    }
    None
}

fn blender_user_addons_for_ver(ver: &str) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(|a| {
            PathBuf::from(a)
                .join("Blender Foundation")
                .join("Blender")
                .join(ver)
                .join("scripts")
                .join("addons")
        })
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("Blender")
                .join(ver)
                .join("scripts")
                .join("addons")
        })
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("blender")
                .join(ver)
                .join("scripts")
                .join("addons")
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = ver;
        None
    }
}

fn has_uproject_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        e.path()
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("uproject"))
            .unwrap_or(false)
    })
}

/// Resolve a user-selected DCC root or project folder into the actual writable
/// scripts/addons/plugins directory for that DCC.
pub fn resolve_dcc_install_dir(dcc: &str, selected_dir: &Path) -> PathBuf {
    let norm = selected_dir.to_string_lossy().replace('\\', "/");
    let lower = norm.trim_end_matches('/').to_lowercase();
    let is_pf = is_under_program_files(selected_dir);

    match dcc {
        "blender" => {
            if lower.ends_with("/scripts/addons") {
                return selected_dir.to_path_buf();
            }
            if lower.ends_with("/scripts") {
                return selected_dir.join("addons");
            }
            if lower.contains("blender")
                || (is_pf && lower.contains("blender"))
            {
                if let Some(ver) = extract_major_minor_ver(&norm)
                    && let Some(p) = blender_user_addons_for_ver(&ver)
                {
                    return p;
                }
                if let Some(p) = detect_blender_addons_dir() {
                    return p;
                }
            }
            selected_dir.to_path_buf()
        }
        "cinema4d" => {
            if lower.ends_with("/library/scripts") && !is_pf {
                return selected_dir.to_path_buf();
            }
            if !is_pf && selected_dir.join("library").join("scripts").is_dir() {
                return selected_dir.join("library").join("scripts");
            }
            if (lower.contains("cinema 4d") || lower.contains("maxon"))
                && let Some(p) = detect_c4d_scripts_dir()
            {
                return p;
            }
            selected_dir.to_path_buf()
        }
        "maya" => {
            if lower.ends_with("/scripts") && !is_pf {
                return selected_dir.to_path_buf();
            }
            if !is_pf && lower.contains("documents/maya") {
                return selected_dir.join("scripts");
            }
            if lower.contains("maya") {
                if let Some(yr) = extract_year_ver(&norm) {
                    #[cfg(target_os = "windows")]
                    if let Some(docs) = user_documents_dir() {
                        return docs.join("maya").join(yr).join("scripts");
                    }
                    #[cfg(target_os = "macos")]
                    if let Some(home) = user_home_dir() {
                        return home
                            .join("Library")
                            .join("Preferences")
                            .join("Autodesk")
                            .join("maya")
                            .join(yr)
                            .join("scripts");
                    }
                    #[cfg(target_os = "linux")]
                    if let Some(home) = user_home_dir() {
                        return home.join("maya").join(yr).join("scripts");
                    }
                }
                if let Some(p) = detect_maya_scripts_dir() {
                    return p;
                }
            }
            selected_dir.to_path_buf()
        }
        "houdini" => {
            if lower.ends_with("/scripts") && !is_pf {
                return selected_dir.to_path_buf();
            }
            if !is_pf && lower.contains("documents") && lower.contains("houdini") {
                return selected_dir.join("scripts");
            }
            if lower.contains("houdini") || lower.contains("sidefx") {
                if let Some(ver) = extract_major_minor_ver(&norm) {
                    #[cfg(target_os = "windows")]
                    if let Some(docs) = user_documents_dir() {
                        return docs.join(format!("houdini{ver}")).join("scripts");
                    }
                    #[cfg(target_os = "macos")]
                    if let Some(home) = user_home_dir() {
                        return home
                            .join("Library")
                            .join("Preferences")
                            .join("houdini")
                            .join(ver)
                            .join("scripts");
                    }
                    #[cfg(target_os = "linux")]
                    if let Some(home) = user_home_dir() {
                        return home.join(format!("houdini{ver}")).join("scripts");
                    }
                }
                if let Some(p) = detect_houdini_scripts_dir() {
                    return p;
                }
            }
            selected_dir.to_path_buf()
        }
        "unreal" => {
            if lower.ends_with("/content/python") || lower.ends_with("/unrealengine/python") {
                return selected_dir.to_path_buf();
            }
            if selected_dir.join("Content").is_dir() || has_uproject_file(selected_dir) {
                return selected_dir.join("Content").join("Python");
            }
            if ((is_pf && lower.contains("unreal"))
                || lower.contains("epic games")
                || lower.contains("ue_"))
                && let Some(p) = detect_unreal_python_dir()
            {
                return p;
            }
            selected_dir.to_path_buf()
        }
        "unity" => {
            if lower.ends_with("/assets/editor") {
                return selected_dir.to_path_buf();
            }
            if selected_dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.eq_ignore_ascii_case("Assets"))
                .unwrap_or(false)
            {
                return selected_dir.join("Editor");
            }
            if selected_dir.join("Assets").is_dir() || selected_dir.join("ProjectSettings").is_dir()
            {
                return selected_dir.join("Assets").join("Editor");
            }
            selected_dir.to_path_buf()
        }
        "godot" => {
            if lower.ends_with("/addons/asset_bridge") {
                return selected_dir.to_path_buf();
            }
            if selected_dir.join("project.godot").is_file() {
                return selected_dir.join("addons").join("asset_bridge");
            }
            selected_dir.to_path_buf()
        }
        "substance_painter" => {
            if is_pf
                && lower.contains("substance")
                && let Some(docs) = user_documents_dir()
            {
                return docs
                    .join("Adobe")
                    .join("Adobe Substance 3D Painter")
                    .join("python")
                    .join("startup");
            }
            selected_dir.to_path_buf()
        }
        "3dsmax" => {
            if is_pf && (lower.contains("3ds") || lower.contains("autodesk")) {
                if let Some(yr) = extract_year_ver(&norm)
                    && let Some(local) = std::env::var_os("LOCALAPPDATA")
                {
                    return PathBuf::from(local)
                        .join("Autodesk")
                        .join("3dsMax")
                        .join(format!("{yr} - 64bit"))
                        .join("ENU")
                        .join("scripts")
                        .join("startup");
                }
                if let Some(docs) = user_documents_dir() {
                    return docs.join("3dsMax").join("scripts");
                }
            }
            selected_dir.to_path_buf()
        }
        _ => {
            if let Some((_, d)) = crate::plugins::plugin_dcc_info(dcc) {
                let sub = d.install_subpath.trim().trim_matches(['/', '\\']);
                if !sub.is_empty() {
                    let sub_norm = sub.replace('\\', "/").to_lowercase();
                    if !lower.ends_with(&format!("/{}", sub_norm))
                        && (d.project_markers.is_empty()
                            || d.project_markers
                                .iter()
                                .any(|m| selected_dir.join(m).exists()))
                    {
                        return selected_dir.join(sub);
                    }
                }
            }
            selected_dir.to_path_buf()
        }
    }
}

fn dcc_display_name(dcc: &str) -> &str {
    match dcc {
        "blender" => "Blender",
        "unreal" => "Unreal Engine",
        "cinema4d" => "Cinema 4D",
        "maya" => "Maya",
        "houdini" => "Houdini",
        "unity" => "Unity",
        "godot" => "Godot",
        "3dsmax" => "3ds Max",
        "substance_painter" => "Substance Painter",
        other => other,
    }
}

fn validate_dcc_target_dir(dcc: &str, selected_dir: &Path) -> io::Result<()> {
    let lower = selected_dir
        .to_string_lossy()
        .replace('\\', "/")
        .to_lowercase();
    let other_dcc = if dcc != "cinema4d"
        && (lower.contains("cinema 4d") || lower.contains("maxon"))
    {
        Some("Cinema 4D")
    } else if dcc != "blender" && lower.contains("blender") {
        Some("Blender")
    } else if dcc != "maya" && lower.contains("/maya") {
        Some("Maya")
    } else if dcc != "houdini" && (lower.contains("houdini") || lower.contains("sidefx")) {
        Some("Houdini")
    } else if dcc != "unreal"
        && (lower.contains("unreal") || lower.contains("epic games") || lower.contains("/ue_"))
    {
        Some("Unreal Engine")
    } else if dcc != "substance_painter" && lower.contains("substance") {
        Some("Substance Painter")
    } else if dcc != "3dsmax" && (lower.contains("3ds max") || lower.contains("3dsmax")) {
        Some("3ds Max")
    } else if dcc != "godot" && lower.contains("godot") {
        Some("Godot")
    } else {
        None
    };

    if let Some(other) = other_dcc {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "Selected folder looks like a {} folder, not {}.",
                other,
                dcc_display_name(dcc)
            ),
        ));
    }

    let is_pf = is_under_program_files(selected_dir);
    match dcc {
        "unreal" => {
            let valid = lower.ends_with("/content/python")
                || lower.ends_with("/unrealengine/python")
                || lower.contains("unrealpython")
                || selected_dir.join("Content").is_dir()
                || has_uproject_file(selected_dir)
                || (is_pf
                    && (lower.contains("epic games")
                        || lower.contains("unreal")
                        || lower.contains("ue_")))
                || lower.contains("epic games")
                || lower.contains("ue_");
            if !valid {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "No Unreal Engine project (.uproject) or Content/Python folder found in the selected directory.",
                ));
            }
        }
        "unity" => {
            let is_assets_dir = selected_dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.eq_ignore_ascii_case("Assets"))
                .unwrap_or(false);
            let valid = lower.ends_with("/assets/editor")
                || is_assets_dir
                || selected_dir.join("Assets").is_dir()
                || selected_dir.join("ProjectSettings").is_dir();
            if !valid {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "No Unity project (Assets or ProjectSettings folder) found in the selected directory.",
                ));
            }
        }
        "godot" => {
            let valid = lower.ends_with("/addons/asset_bridge")
                || selected_dir.join("project.godot").is_file();
            if !valid {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "No Godot project (project.godot) found in the selected directory.",
                ));
            }
        }
        "cinema4d" => {
            let valid = lower.contains("cinema 4d")
                || lower.contains("maxon")
                || lower.ends_with("/library/scripts")
                || selected_dir.join("library").join("scripts").is_dir();
            if !valid && selected_dir.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Could not find a Cinema 4D installation or library/scripts folder in the selected directory.",
                ));
            }
        }
        "blender" => {
            let valid = lower.contains("blender")
                || lower.ends_with("/scripts/addons")
                || lower.ends_with("/scripts")
                || selected_dir.join("scripts").join("addons").is_dir();
            if !valid && selected_dir.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Could not find a Blender installation or scripts/addons folder in the selected directory.",
                ));
            }
        }
        "maya" => {
            let valid = lower.contains("maya")
                || lower.ends_with("/scripts")
                || selected_dir.join("scripts").is_dir();
            if !valid && selected_dir.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Could not find a Maya installation or scripts folder in the selected directory.",
                ));
            }
        }
        "houdini" => {
            let valid = lower.contains("houdini")
                || lower.contains("sidefx")
                || lower.ends_with("/scripts")
                || selected_dir.join("scripts").is_dir();
            if !valid && selected_dir.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Could not find a Houdini installation or scripts folder in the selected directory.",
                ));
            }
        }
        _ => {
            if let Some((_, d)) = crate::plugins::plugin_dcc_info(dcc)
                && !d.project_markers.is_empty()
            {
                let sub_norm = d
                    .install_subpath
                    .trim()
                    .trim_matches(['/', '\\'])
                    .replace('\\', "/")
                    .to_lowercase();
                let at_subpath = !sub_norm.is_empty()
                    && lower.ends_with(&format!("/{}", sub_norm));
                let has_marker = d
                    .project_markers
                    .iter()
                    .any(|m| selected_dir.join(m).exists());
                if !at_subpath && !has_marker {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "No {} project ({}) found in the selected directory.",
                            d.label,
                            d.project_markers.join(", ")
                        ),
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Install the Asset Bridge live connector script/addon into the target DCC directory.
/// Resolves DCC install roots (e.g. under Program Files) or project roots (Unity/Godot/Unreal)
/// to the appropriate writable user/project scripts folder automatically.
pub fn install_connector(dcc: &str, target_dir: &Path) -> io::Result<InstallConnectorResult> {
    validate_dcc_id(dcc)?;
    validate_dcc_target_dir(dcc, target_dir)?;
    let resolved_dir = resolve_dcc_install_dir(dcc, target_dir);
    let inbox = dcc_inbox_dir(dcc);
    fs::create_dir_all(&inbox)?;
    if let Some(status_parent) = dcc_status_file(dcc).parent() {
        fs::create_dir_all(status_parent)?;
    }

    let script = connector_script_for_dcc(dcc)?;
    let connector_filename = crate::plugins::plugin_dcc_info(dcc)
        .and_then(|(_, d)| {
            Path::new(&d.connector_file)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "asset_bridge_connector.py".to_string());

    let try_write = || -> io::Result<(PathBuf, Option<String>)> {
        fs::create_dir_all(&resolved_dir)?;
        let dest = resolved_dir.join(&connector_filename);
        fs::write(&dest, &script)?;

        let mut extra_note = None;
        if dcc == "unreal" {
            install_unreal_init_hook(&resolved_dir)?;
            extra_note = Some(" + init_unreal.py auto-start".to_string());
        } else if dcc == "maya" {
            let user_setup = resolved_dir.join("userSetup.py");
            let hook = "\n# Asset Bridge auto-start\ntry:\n    import maya.utils as _ab_mu\n    import asset_bridge_connector as _ab_conn\n    _ab_mu.executeDeferred(_ab_conn.start_watcher)\nexcept Exception as _ab_e:\n    print('Asset Bridge userSetup:', _ab_e)\n";
            let existing = fs::read_to_string(&user_setup).unwrap_or_default();
            if !existing.contains("asset_bridge_connector") {
                fs::write(&user_setup, format!("{}{}", existing, hook))?;
            }
            extra_note = Some(" + userSetup.py auto-start".to_string());
        } else if dcc == "houdini" {
            let startup = resolved_dir.join("456.py");
            let hook = "\n# Asset Bridge auto-start\ntry:\n    import hdefereval\n    import asset_bridge_connector as _ab_conn\n    hdefereval.executeDeferred(_ab_conn.start_watcher)\nexcept Exception as _ab_e:\n    print('Asset Bridge 456.py:', _ab_e)\n";
            let existing = fs::read_to_string(&startup).unwrap_or_default();
            if !existing.contains("asset_bridge_connector") {
                fs::write(&startup, format!("{}{}", existing, hook))?;
            }
            extra_note = Some(" + 456.py auto-start".to_string());
        } else if dcc == "cinema4d"
            && let Some(c4d_root) = infer_c4d_root_from_scripts(&resolved_dir)
            && let Ok(pyp_path) = install_c4d_pyp_plugin(&c4d_root)
        {
            extra_note = Some(format!(
                " + plugin {}",
                pyp_path.to_string_lossy().replace('\\', "/")
            ));
        }
        Ok((dest, extra_note))
    };

    match try_write() {
        Ok((dest, extra_note)) => {
            let p = dest.to_string_lossy().replace('\\', "/");
            Ok(InstallConnectorResult {
                installed_path: p.clone(),
                fallback: false,
                message: format!("Installed to {}{}", p, extra_note.unwrap_or_default()),
            })
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let fallback_dir = bridge_home_dir().join("connectors").join(dcc);
            fs::create_dir_all(&fallback_dir)?;
            let dest = fallback_dir.join(&connector_filename);
            fs::write(&dest, &script)?;
            let p = dest.to_string_lossy().replace('\\', "/");
            Ok(InstallConnectorResult {
                installed_path: p.clone(),
                fallback: true,
                message: format!("Target folder requires admin rights. Saved fallback copy to {}", p),
            })
        }
        Err(e) => Err(e),
    }
}

fn detect_dcc_default_dir(dcc: &str) -> Option<PathBuf> {
    match dcc {
        "blender" => detect_blender_addons_dir(),
        "unreal" => detect_unreal_python_dir(),
        "cinema4d" => detect_c4d_scripts_dir(),
        "maya" => detect_maya_scripts_dir(),
        "houdini" => detect_houdini_scripts_dir(),
        _ => crate::plugins::plugin_dcc_info(dcc).and_then(|(_, d)| {
            d.detect_paths
                .iter()
                .map(|raw| crate::plugins::expand_detect_path(raw))
                .find(|p| p.exists())
                .or_else(|| {
                    d.detect_paths
                        .first()
                        .map(|raw| crate::plugins::expand_detect_path(raw))
                })
        }),
    }
}

fn strip_hook_block(file_path: &Path, marker: &str) -> io::Result<bool> {
    if !file_path.is_file() {
        return Ok(false);
    }
    let content = fs::read_to_string(file_path)?;
    if !content.contains("asset_bridge_connector") {
        return Ok(false);
    }
    if let Some(idx) = content.find(marker) {
        let before = content[..idx].trim_end();
        if before.is_empty() {
            fs::remove_file(file_path)?;
        } else {
            fs::write(file_path, format!("{}\n", before))?;
        }
        return Ok(true);
    }
    // If file only contains our snippet without the marker, remove if small/auto-generated.
    if content.trim().lines().all(|l| {
        let t = l.trim();
        t.is_empty()
            || t.starts_with('#')
            || t.contains("asset_bridge_connector")
            || t.contains("_ab_")
            || t == "try:"
            || t.starts_with("import ")
            || t.starts_with("except ")
            || t.starts_with("print(")
    }) {
        fs::remove_file(file_path)?;
        return Ok(true);
    }
    Ok(false)
}

fn connector_filename_for_dcc(dcc: &str) -> String {
    crate::plugins::plugin_dcc_info(dcc)
        .and_then(|(_, d)| {
            Path::new(&d.connector_file)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "asset_bridge_connector.py".to_string())
}

fn candidate_connector_dirs(dcc: &str, target_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = target_dir.filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(dir.to_path_buf());
        let resolved = resolve_dcc_install_dir(dcc, dir);
        if resolved != dir {
            dirs.push(resolved);
        }
    }
    if let Some(def_dir) = detect_dcc_default_dir(dcc)
        && !dirs.contains(&def_dir)
    {
        dirs.push(def_dir);
    }
    let fallback_dir = bridge_home_dir().join("connectors").join(dcc);
    if !dirs.contains(&fallback_dir) {
        dirs.push(fallback_dir);
    }
    dirs
}

fn collect_installed_connector_paths(dcc: &str, dirs: &[PathBuf]) -> Vec<String> {
    let connector_filename = connector_filename_for_dcc(dcc);
    let mut paths: Vec<String> = Vec::new();
    let mut push_unique = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if !paths.contains(&s) {
            paths.push(s);
        }
    };

    for dir in dirs {
        let script_path = dir.join(&connector_filename);
        if script_path.is_file() {
            push_unique(&script_path);
        }

        if dcc == "unreal" {
            let init_path = dir.join("init_unreal.py");
            if init_path.is_file()
                && fs::read_to_string(&init_path)
                    .map(|c| c.contains("asset_bridge_connector"))
                    .unwrap_or(false)
            {
                push_unique(&init_path);
            }
        } else if dcc == "maya" {
            let us_path = dir.join("userSetup.py");
            if us_path.is_file()
                && fs::read_to_string(&us_path)
                    .map(|c| c.contains("asset_bridge_connector"))
                    .unwrap_or(false)
            {
                push_unique(&us_path);
            }
        } else if dcc == "houdini" {
            let startup = dir.join("456.py");
            if startup.is_file()
                && fs::read_to_string(&startup)
                    .map(|c| c.contains("asset_bridge_connector"))
                    .unwrap_or(false)
            {
                push_unique(&startup);
            }
        } else if dcc == "cinema4d"
            && let Some(c4d_root) = infer_c4d_root_from_scripts(dir)
        {
            let pyp_path = c4d_root
                .join("plugins")
                .join("AssetBridge")
                .join("asset_bridge_live.pyp");
            if pyp_path.is_file() {
                push_unique(&pyp_path);
            }
        }
    }
    paths
}

fn check_dir_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    if fs::read_dir(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".ab_ping_{}.tmp", std::process::id()));
    if fs::write(&probe, b"ping").is_err() {
        return false;
    }
    let _ = fs::remove_file(&probe);
    true
}

fn count_all_files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| e.path().is_file())
        .count()
}

fn all_known_dcc_ids() -> Vec<String> {
    let mut ids: Vec<String> = vec![
        "blender".to_string(),
        "unreal".to_string(),
        "cinema4d".to_string(),
        "maya".to_string(),
        "houdini".to_string(),
    ];
    for plugin in crate::plugins::load_enabled_plugins() {
        if let Some(dcc) = plugin.manifest.dcc
            && !ids.contains(&dcc.id)
        {
            ids.push(dcc.id);
        }
    }
    ids
}

/// Test connector installation files and inbox readability/writability for a DCC.
pub fn test_connector_with_dirs(
    dcc: &str,
    target_dir: Option<&Path>,
    inbox: &Path,
) -> io::Result<ConnectorTestResult> {
    validate_dcc_id(dcc)?;
    let dirs = candidate_connector_dirs(dcc, target_dir);
    let installed_paths = collect_installed_connector_paths(dcc, &dirs);
    let installed = !installed_paths.is_empty();
    let inbox_writable = check_dir_writable(inbox);
    let ext = crate::plugins::plugin_script_extension(dcc).unwrap_or_else(|| "py".to_string());
    let pending_count = count_inbox_files(inbox, &ext);
    let failed_count = count_all_files(&inbox.join("_failed"));
    let inbox_dir = inbox.to_string_lossy().replace('\\', "/");
    let ok = installed && inbox_writable;
    let label = dcc_display_name(dcc);
    let message = match (installed, inbox_writable) {
        (true, true) => format!(
            "{} connector is installed ({} file{}) and inbox is writable ({} pending, {} failed).",
            label,
            installed_paths.len(),
            if installed_paths.len() == 1 { "" } else { "s" },
            pending_count,
            failed_count
        ),
        (false, true) => format!(
            "{} connector script not found, but inbox is writable ({} pending, {} failed).",
            label, pending_count, failed_count
        ),
        (true, false) => format!(
            "{} connector is installed, but inbox directory is not writable: {}",
            label, inbox_dir
        ),
        (false, false) => format!(
            "{} connector script not found and inbox directory is not writable: {}",
            label, inbox_dir
        ),
    };

    Ok(ConnectorTestResult {
        ok,
        dcc: dcc.to_string(),
        installed,
        installed_paths,
        inbox_dir,
        inbox_writable,
        pending_count,
        failed_count,
        message,
    })
}

/// Test connector installation and inbox health for the given DCC.
pub fn test_connector(dcc: &str, target_path: Option<&Path>) -> io::Result<ConnectorTestResult> {
    validate_dcc_id(dcc)?;
    test_connector_with_dirs(dcc, target_path, &dcc_inbox_dir(dcc))
}

fn read_preview_snippet(path: &Path, max_bytes: usize, max_chars: usize) -> String {
    use std::io::Read;
    let Ok(file) = fs::File::open(path) else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = file.take(max_bytes as u64).read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let truncated: String = trimmed.chars().take(max_chars).collect();
        format!("{}...", truncated.trim_end())
    }
}

/// List failed payload entries in a specific `_failed/` directory, newest first.
pub fn list_failed_entries_in(
    dcc: &str,
    failed_dir: &Path,
    limit: usize,
) -> Vec<FailedLogEntry> {
    if !failed_dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(failed_dir) else {
        return Vec::new();
    };
    let mut items: Vec<FailedLogEntry> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let filename = path.file_name()?.to_string_lossy().to_string();
            let meta = fs::metadata(&path).ok()?;
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let preview = read_preview_snippet(&path, 4096, 400);
            Some(FailedLogEntry {
                dcc: dcc.to_string(),
                filename,
                modified_ms,
                size: meta.len(),
                preview,
            })
        })
        .collect();

    items.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| a.filename.cmp(&b.filename))
    });
    if limit > 0 && items.len() > limit {
        items.truncate(limit);
    }
    items
}

/// List recent `_failed/` entries for a specific DCC or across all known DCCs.
pub fn list_failed_connector_logs(
    dcc: Option<&str>,
    limit: usize,
) -> io::Result<Vec<FailedLogEntry>> {
    let cap = if limit == 0 { 50 } else { limit };
    if let Some(d) = dcc.map(str::trim).filter(|s| !s.is_empty()) {
        validate_dcc_id(d)?;
        let failed_dir = dcc_inbox_dir(d).join("_failed");
        return Ok(list_failed_entries_in(d, &failed_dir, cap));
    }

    let mut all = Vec::new();
    for id in all_known_dcc_ids() {
        let failed_dir = dcc_inbox_dir(&id).join("_failed");
        all.extend(list_failed_entries_in(&id, &failed_dir, cap));
    }
    all.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| a.filename.cmp(&b.filename))
    });
    if all.len() > cap {
        all.truncate(cap);
    }
    Ok(all)
}

/// Remove all files inside a `_failed/` directory and return the count removed.
pub fn clear_failed_in(failed_dir: &Path) -> io::Result<usize> {
    if !failed_dir.is_dir() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in fs::read_dir(failed_dir)?.flatten() {
        let p = entry.path();
        if p.is_file() {
            fs::remove_file(&p)?;
            removed += 1;
        } else if p.is_dir() {
            fs::remove_dir_all(&p)?;
            removed += 1;
        }
    }
    let _ = fs::remove_dir(failed_dir);
    Ok(removed)
}

/// Clear `_failed/` logs for a specific DCC or across all known DCCs.
pub fn clear_failed_connector_logs(dcc: Option<&str>) -> io::Result<usize> {
    let reset_status_error = |id: &str| {
        let status_path = dcc_status_file(id);
        if status_path.exists() {
            let mut st = read_connector_status(id);
            if st.last_error.is_some() {
                st.last_error = None;
                if let Ok(json) = serde_json::to_string_pretty(&st) {
                    let _ = fs::write(status_path, json);
                }
            }
        }
    };

    if let Some(d) = dcc.map(str::trim).filter(|s| !s.is_empty()) {
        validate_dcc_id(d)?;
        let count = clear_failed_in(&dcc_inbox_dir(d).join("_failed"))?;
        reset_status_error(d);
        return Ok(count);
    }

    let mut total = 0usize;
    for id in all_known_dcc_ids() {
        total += clear_failed_in(&dcc_inbox_dir(&id).join("_failed"))?;
        reset_status_error(&id);
    }
    Ok(total)
}

/// Uninstall an installed Asset Bridge connector script/addon and its startup hooks.
pub fn uninstall_connector(
    dcc: &str,
    target_dir: Option<&Path>,
) -> io::Result<UninstallConnectorResult> {
    validate_dcc_id(dcc)?;
    let connector_filename = connector_filename_for_dcc(dcc);
    let dirs = candidate_connector_dirs(dcc, target_dir);

    let mut removed_paths: Vec<String> = Vec::new();
    for dir in dirs {
        let script_path = dir.join(&connector_filename);
        if script_path.is_file() {
            fs::remove_file(&script_path)?;
            removed_paths.push(script_path.to_string_lossy().replace('\\', "/"));
        }

        if dcc == "unreal" {
            let init_path = dir.join("init_unreal.py");
            if strip_hook_block(&init_path, "# Asset Bridge auto-start")? {
                removed_paths.push(init_path.to_string_lossy().replace('\\', "/"));
            }
        } else if dcc == "maya" {
            let us_path = dir.join("userSetup.py");
            if strip_hook_block(&us_path, "# Asset Bridge auto-start")? {
                removed_paths.push(us_path.to_string_lossy().replace('\\', "/"));
            }
        } else if dcc == "houdini" {
            let startup = dir.join("456.py");
            if strip_hook_block(&startup, "# Asset Bridge auto-start")? {
                removed_paths.push(startup.to_string_lossy().replace('\\', "/"));
            }
        } else if dcc == "cinema4d"
            && let Some(c4d_root) = infer_c4d_root_from_scripts(&dir)
        {
            let pyp_dir = c4d_root.join("plugins").join("AssetBridge");
            if pyp_dir.is_dir() {
                fs::remove_dir_all(&pyp_dir)?;
                removed_paths.push(pyp_dir.to_string_lossy().replace('\\', "/"));
            }
        }
    }

    let status_file = dcc_status_file(dcc);
    if status_file.is_file() {
        let _ = fs::remove_file(&status_file);
    }

    let message = if removed_paths.is_empty() {
        format!("Uninstalled {} connector.", dcc_display_name(dcc))
    } else {
        format!(
            "Uninstalled {} (removed {})",
            dcc_display_name(dcc),
            removed_paths.join(", ")
        )
    };

    Ok(UninstallConnectorResult {
        removed_paths,
        message,
    })
}

fn infer_c4d_root_from_scripts(scripts_dir: &Path) -> Option<PathBuf> {
    let lib = scripts_dir.parent()?;
    if lib.file_name().and_then(|n| n.to_str()) == Some("library") {
        return lib.parent().map(Path::to_path_buf);
    }
    None
}

fn install_unreal_init_hook(python_dir: &Path) -> io::Result<()> {
    let init_path = python_dir.join("init_unreal.py");
    let marker = "# Asset Bridge auto-start";
    let snippet = format!(
        "\n{marker}\ntry:\n    import asset_bridge_connector\n    asset_bridge_connector.start_watcher()\nexcept Exception as _ab_err:\n    print('Asset Bridge startup warning:', _ab_err)\n"
    );

    if init_path.exists() {
        let existing = fs::read_to_string(&init_path)?;
        if existing.contains(marker) {
            return Ok(());
        }
        let updated = format!("{}\n{}", existing.trim_end(), snippet);
        fs::write(&init_path, updated)?;
    } else {
        fs::write(&init_path, snippet.trim_start())?;
    }
    Ok(())
}

fn install_c4d_pyp_plugin(c4d_root: &Path) -> io::Result<PathBuf> {
    let inbox = dcc_inbox_dir("cinema4d").to_string_lossy().replace('\\', "/");
    let status = dcc_status_file("cinema4d").to_string_lossy().replace('\\', "/");
    let plugin_dir = c4d_root.join("plugins").join("AssetBridge");
    fs::create_dir_all(&plugin_dir)?;
    let pyp_path = plugin_dir.join("asset_bridge_live.pyp");
    fs::write(&pyp_path, c4d_pyp_plugin_script(&inbox, &status))?;
    Ok(pyp_path)
}

fn python_inbox_helper(inbox: &str, status_file: &str) -> String {
    format!(
        r#"INBOX_DIR = r"{inbox}"
STATUS_FILE = r"{status_file}"

def _read_status():
    if os.path.isfile(STATUS_FILE):
        try:
            with open(STATUS_FILE, "r", encoding="utf-8") as f:
                return json.load(f)
        except Exception:
            pass
    return {{"last_sync": None, "last_asset": None, "last_error": None, "imported_total": 0}}

def _write_status(data):
    try:
        os.makedirs(os.path.dirname(STATUS_FILE), exist_ok=True)
        with open(STATUS_FILE, "w", encoding="utf-8") as f:
            json.dump(data, f, indent=2)
    except Exception:
        pass

def _list_queued():
    if not os.path.isdir(INBOX_DIR):
        return []
    return [n for n in sorted(os.listdir(INBOX_DIR)) if n.endswith(".py")]

def _list_failed():
    failed_dir = os.path.join(INBOX_DIR, "_failed")
    if not os.path.isdir(failed_dir):
        return []
    return [n for n in sorted(os.listdir(failed_dir)) if n.endswith(".py")]

def retry_failed_scripts():
    failed_dir = os.path.join(INBOX_DIR, "_failed")
    if not os.path.isdir(failed_dir):
        return 0
    moved = 0
    for name in sorted(os.listdir(failed_dir)):
        if name.endswith(".py"):
            src = os.path.join(failed_dir, name)
            dst = os.path.join(INBOX_DIR, name)
            try:
                shutil.move(src, dst)
                moved += 1
            except Exception:
                pass
    st = _read_status()
    st["last_error"] = None
    _write_status(st)
    return moved"#
    )
}

fn blender_connector_script(inbox: &str, status_file: &str) -> String {
    let helper = python_inbox_helper(inbox, status_file);
    format!(
        r#"bl_info = {{
    "name": "Asset Bridge Connector",
    "author": "Asset Bridge",
    "version": (1, 1, 0),
    "blender": (3, 6, 0),
    "location": "View3D > Sidebar > Asset Bridge",
    "category": "Import-Export",
}}

import datetime
import json
import os
import runpy
import shutil
import traceback
import bpy

{helper}

def process_inbox():
    files = _list_queued()
    if not files:
        return 0
    done = 0
    st = _read_status()
    for name in files:
        path = os.path.join(INBOX_DIR, name)
        try:
            runpy.run_path(path, run_name="__main__")
            try:
                os.remove(path)
            except OSError:
                pass
            done += 1
            st["last_sync"] = datetime.datetime.now().isoformat(timespec="seconds")
            st["last_asset"] = name.replace("_blender.py", "")
            st["last_error"] = None
            st["imported_total"] = int(st.get("imported_total", 0)) + 1
            _write_status(st)
        except Exception as exc:
            failed_dir = os.path.join(INBOX_DIR, "_failed")
            os.makedirs(failed_dir, exist_ok=True)
            try:
                shutil.move(path, os.path.join(failed_dir, name))
            except Exception:
                pass
            st["last_sync"] = datetime.datetime.now().isoformat(timespec="seconds")
            st["last_error"] = f"{{name}}: {{exc}}"
            _write_status(st)
            traceback.print_exc()
    return done

def _timer_tick():
    wm = getattr(bpy.context, "window_manager", None)
    if wm is None or getattr(wm, "asset_bridge_auto_sync", True):
        process_inbox()
    return 1.0

class ASSETBRIDGE_OT_sync(bpy.types.Operator):
    bl_idname = "asset_bridge.sync_inbox"
    bl_label = "Sync Now"
    def execute(self, context):
        n = process_inbox()
        self.report({{'INFO'}}, f"Asset Bridge: imported {{n}} asset(s)")
        return {{'FINISHED'}}

class ASSETBRIDGE_OT_retry_failed(bpy.types.Operator):
    bl_idname = "asset_bridge.retry_failed"
    bl_label = "Retry Failed"
    def execute(self, context):
        moved = retry_failed_scripts()
        n = process_inbox() if moved else 0
        self.report({{'INFO'}}, f"Asset Bridge: retried {{moved}}, imported {{n}}")
        return {{'FINISHED'}}

class ASSETBRIDGE_OT_open_inbox(bpy.types.Operator):
    bl_idname = "asset_bridge.open_inbox"
    bl_label = "Open Inbox"
    def execute(self, context):
        os.makedirs(INBOX_DIR, exist_ok=True)
        bpy.ops.wm.path_open(filepath=INBOX_DIR)
        return {{'FINISHED'}}

class ASSETBRIDGE_PT_panel(bpy.types.Panel):
    bl_label = "Asset Bridge"
    bl_idname = "ASSETBRIDGE_PT_panel"
    bl_space_type = 'VIEW_3D'
    bl_region_type = 'UI'
    bl_category = 'Asset Bridge'

    def draw(self, context):
        layout = self.layout
        wm = context.window_manager
        layout.prop(wm, "asset_bridge_auto_sync", text="Live Auto-Sync")
        row = layout.row(align=True)
        row.operator("asset_bridge.sync_inbox", icon='IMPORT')
        row.operator("asset_bridge.open_inbox", text="", icon='FILE_FOLDER')

        queued = len(_list_queued())
        failed = len(_list_failed())
        st = _read_status()
        box = layout.box()
        box.label(text=f"Queued: {{queued}}  |  Failed: {{failed}}")
        if st.get("last_asset"):
            box.label(text=f"Last: {{st['last_asset']}}")
        if st.get("last_error"):
            box.label(text="Error: " + str(st["last_error"])[:48], icon='ERROR')
        if failed > 0:
            layout.operator("asset_bridge.retry_failed", icon='FILE_REFRESH')

def register():
    bpy.types.WindowManager.asset_bridge_auto_sync = bpy.props.BoolProperty(
        name="Auto-Sync Inbox",
        default=True,
    )
    bpy.utils.register_class(ASSETBRIDGE_OT_sync)
    bpy.utils.register_class(ASSETBRIDGE_OT_retry_failed)
    bpy.utils.register_class(ASSETBRIDGE_OT_open_inbox)
    bpy.utils.register_class(ASSETBRIDGE_PT_panel)
    if not bpy.app.timers.is_registered(_timer_tick):
        bpy.app.timers.register(_timer_tick, first_interval=1.0)

def unregister():
    if bpy.app.timers.is_registered(_timer_tick):
        bpy.app.timers.unregister(_timer_tick)
    bpy.utils.unregister_class(ASSETBRIDGE_PT_panel)
    bpy.utils.unregister_class(ASSETBRIDGE_OT_open_inbox)
    bpy.utils.unregister_class(ASSETBRIDGE_OT_retry_failed)
    bpy.utils.unregister_class(ASSETBRIDGE_OT_sync)
    if hasattr(bpy.types.WindowManager, "asset_bridge_auto_sync"):
        del bpy.types.WindowManager.asset_bridge_auto_sync

if __name__ == "__main__":
    register()
"#
    )
}

fn unreal_connector_script(inbox: &str, status_file: &str) -> String {
    let helper = python_inbox_helper(inbox, status_file);
    format!(
        r#"# Asset Bridge Live Connector for Unreal Engine (auto-loaded by init_unreal.py)
import datetime
import json
import os
import runpy
import shutil
import time
import traceback
import unreal

{helper}

_TICK_HANDLE = None
_LAST_POLL = 0.0

def sync_inbox():
    files = _list_queued()
    if not files:
        return 0
    count = 0
    st = _read_status()
    for name in files:
        path = os.path.join(INBOX_DIR, name)
        try:
            runpy.run_path(path, run_name="__main__")
            try:
                os.remove(path)
            except OSError:
                pass
            count += 1
            st["last_sync"] = datetime.datetime.now().isoformat(timespec="seconds")
            st["last_asset"] = name.replace("_unreal.py", "")
            st["last_error"] = None
            st["imported_total"] = int(st.get("imported_total", 0)) + 1
            _write_status(st)
        except Exception as exc:
            failed_dir = os.path.join(INBOX_DIR, "_failed")
            os.makedirs(failed_dir, exist_ok=True)
            try:
                shutil.move(path, os.path.join(failed_dir, name))
            except Exception:
                pass
            st["last_sync"] = datetime.datetime.now().isoformat(timespec="seconds")
            st["last_error"] = f"{{name}}: {{exc}}"
            _write_status(st)
            unreal.log_error(f"Asset Bridge failed {{name}}: {{traceback.format_exc()}}")
    if count:
        unreal.log(f"Asset Bridge: imported {{count}} queued asset(s)")
    return count

def _on_slate_tick(delta_seconds):
    global _LAST_POLL
    now = time.monotonic()
    if now - _LAST_POLL < 1.0:
        return
    _LAST_POLL = now
    sync_inbox()

def start_watcher():
    global _TICK_HANDLE
    os.makedirs(INBOX_DIR, exist_ok=True)
    if _TICK_HANDLE is None:
        _TICK_HANDLE = unreal.register_slate_post_tick_callback(_on_slate_tick)
        unreal.log(f"Asset Bridge live watcher active: {{INBOX_DIR}}")
    return _TICK_HANDLE

def stop_watcher():
    global _TICK_HANDLE
    if _TICK_HANDLE is not None:
        unreal.unregister_slate_post_tick_callback(_TICK_HANDLE)
        _TICK_HANDLE = None
        unreal.log("Asset Bridge live watcher stopped")

if __name__ == "__main__":
    start_watcher()
    sync_inbox()
"#
    )
}

fn c4d_dialog_body() -> &'static str {
    r#"def sync_inbox():
    files = _list_queued()
    if not files:
        return 0
    count = 0
    st = _read_status()
    for name in files:
        path = os.path.join(INBOX_DIR, name)
        try:
            runpy.run_path(path, run_name="__main__")
            try:
                os.remove(path)
            except OSError:
                pass
            count += 1
            st["last_sync"] = datetime.datetime.now().isoformat(timespec="seconds")
            st["last_asset"] = name.replace("_cinema4d.py", "")
            st["last_error"] = None
            st["imported_total"] = int(st.get("imported_total", 0)) + 1
            _write_status(st)
        except Exception as exc:
            failed_dir = os.path.join(INBOX_DIR, "_failed")
            os.makedirs(failed_dir, exist_ok=True)
            try:
                shutil.move(path, os.path.join(failed_dir, name))
            except Exception:
                pass
            st["last_sync"] = datetime.datetime.now().isoformat(timespec="seconds")
            st["last_error"] = f"{name}: {exc}"
            _write_status(st)
            traceback.print_exc()
    if count:
        c4d.EventAdd()
    return count

class AssetBridgeDialog(c4d.gui.GeDialog):
    ID_AUTO = 1001
    ID_SYNC = 1002
    ID_RETRY = 1003
    ID_STATUS = 1004

    def CreateLayout(self):
        self.SetTitle("Asset Bridge Live")
        self.GroupBegin(0, c4d.BFH_SCALEFIT, 1, 0, "")
        self.GroupBorderSpace(8, 8, 8, 8)
        self.AddCheckbox(self.ID_AUTO, c4d.BFH_LEFT, 0, 0, "Auto-Sync Inbox (1s)")
        self.AddStaticText(self.ID_STATUS, c4d.BFH_SCALEFIT, 260, 0, "Ready", 0)
        self.GroupBegin(0, c4d.BFH_SCALEFIT, 2, 0, "")
        self.AddButton(self.ID_SYNC, c4d.BFH_SCALEFIT, 0, 0, "Sync Now")
        self.AddButton(self.ID_RETRY, c4d.BFH_SCALEFIT, 0, 0, "Retry Failed")
        self.GroupEnd()
        self.GroupEnd()
        return True

    def InitValues(self):
        self.SetBool(self.ID_AUTO, True)
        self.SetTimer(1000)
        self._refresh_label()
        return True

    def _refresh_label(self):
        st = _read_status()
        q = len(_list_queued())
        f = len(_list_failed())
        last = st.get("last_asset") or "None"
        err = st.get("last_error")
        if err:
            self.SetString(self.ID_STATUS, f"Q:{q} F:{f} | Error: {str(err)[:36]}")
        else:
            self.SetString(self.ID_STATUS, f"Q:{q} F:{f} | Last: {last}")

    def Timer(self, msg):
        if self.GetBool(self.ID_AUTO):
            sync_inbox()
        self._refresh_label()

    def Command(self, id, msg):
        if id == self.ID_SYNC:
            sync_inbox()
            self._refresh_label()
        elif id == self.ID_RETRY:
            retry_failed_scripts()
            sync_inbox()
            self._refresh_label()
        return True
"#
}

fn c4d_connector_script(inbox: &str, status_file: &str) -> String {
    let helper = python_inbox_helper(inbox, status_file);
    let body = c4d_dialog_body();
    format!(
        r#"# Asset Bridge Live Connector for Cinema 4D (User Script)
import datetime
import json
import os
import runpy
import shutil
import traceback
import c4d

{helper}

{body}

_AB_DIALOG = None

def main():
    global _AB_DIALOG
    os.makedirs(INBOX_DIR, exist_ok=True)
    sync_inbox()
    if _AB_DIALOG is None:
        _AB_DIALOG = AssetBridgeDialog()
    _AB_DIALOG.Open(c4d.DLG_TYPE_ASYNC, defaultw=300, defaulth=110)

if __name__ == "__main__":
    main()
"#
    )
}

fn c4d_pyp_plugin_script(inbox: &str, status_file: &str) -> String {
    let helper = python_inbox_helper(inbox, status_file);
    let body = c4d_dialog_body();
    format!(
        r#"# Asset Bridge Live Plugin for Cinema 4D (.pyp)
import datetime
import json
import os
import runpy
import shutil
import traceback
import c4d

PLUGIN_ID = 1063981

{helper}

{body}

class AssetBridgeCommand(c4d.plugins.CommandData):
    _dlg = None

    def Execute(self, doc):
        if self._dlg is None:
            self._dlg = AssetBridgeDialog()
        return self._dlg.Open(c4d.DLG_TYPE_ASYNC, pluginid=PLUGIN_ID, defaultw=300, defaulth=110)

    def RestoreLayout(self, sec_ref):
        if self._dlg is None:
            self._dlg = AssetBridgeDialog()
        return self._dlg.Restore(pluginid=PLUGIN_ID, secret=sec_ref)

if __name__ == "__main__":
    os.makedirs(INBOX_DIR, exist_ok=True)
    c4d.plugins.RegisterCommandPlugin(
        id=PLUGIN_ID,
        str="Asset Bridge Live",
        info=0,
        icon=None,
        help="Open Asset Bridge Live Inbox Watcher",
        dat=AssetBridgeCommand(),
    )
"#
    )
}

fn maya_connector_script(inbox_dir: &str, status_file: &str) -> String {
    format!(
        r#"# Asset Bridge - Maya Live Connector (QTimer Inbox Watcher + Status)
import os, json, time, traceback, shutil

INBOX = r"{inbox_dir}"
STATUS_FILE = r"{status_file}"
_TIMER = None

def _write_status(last_asset=None, err=None, inc=0):
    try:
        os.makedirs(os.path.dirname(STATUS_FILE), exist_ok=True)
        prev_total = 0
        if os.path.isfile(STATUS_FILE):
            with open(STATUS_FILE, "r", encoding="utf-8") as rf:
                prev_total = int(json.load(rf).get("imported_total", 0))
        st = {{
            "last_sync": time.strftime("%Y-%m-%d %H:%M:%S"),
            "last_asset": last_asset,
            "last_error": err,
            "imported_total": prev_total + inc,
        }}
        with open(STATUS_FILE, "w", encoding="utf-8") as f:
            json.dump(st, f, indent=2)
    except Exception:
        pass

def sync_now():
    if not os.path.isdir(INBOX):
        return 0
    files = sorted(f for f in os.listdir(INBOX) if f.endswith("_maya.py"))
    if not files:
        return 0
    import maya.cmds as cmds
    count = 0
    for name in files:
        p = os.path.join(INBOX, name)
        try:
            cmds.undoInfo(openChunk=True)
            with open(p, "r", encoding="utf-8") as f:
                exec(compile(f.read(), p, "exec"), {{"__name__": "__main__"}})
            os.remove(p)
            _write_status(last_asset=name.replace("_maya.py", ""), inc=1)
            count += 1
        except Exception as e:
            failed = os.path.join(INBOX, "_failed")
            os.makedirs(failed, exist_ok=True)
            shutil.move(p, os.path.join(failed, name))
            _write_status(err=str(e))
            traceback.print_exc()
        finally:
            try:
                cmds.undoInfo(closeChunk=True)
            except Exception:
                pass
    return count

def start_watcher():
    global _TIMER
    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    if _TIMER is not None:
        return
    _TIMER = QtCore.QTimer()
    _TIMER.timeout.connect(sync_now)
    _TIMER.start(1000)
    print("Asset Bridge: Maya live inbox watcher started.")
"#,
        inbox_dir = inbox_dir,
        status_file = status_file
    )
}

fn houdini_connector_script(inbox_dir: &str, status_file: &str) -> String {
    format!(
        r#"# Asset Bridge - Houdini Live Connector (QTimer Inbox Watcher + Status)
import os, json, time, traceback, shutil

INBOX = r"{inbox_dir}"
STATUS_FILE = r"{status_file}"
_TIMER = None

def _write_status(last_asset=None, err=None, inc=0):
    try:
        os.makedirs(os.path.dirname(STATUS_FILE), exist_ok=True)
        prev_total = 0
        if os.path.isfile(STATUS_FILE):
            with open(STATUS_FILE, "r", encoding="utf-8") as rf:
                prev_total = int(json.load(rf).get("imported_total", 0))
        st = {{
            "last_sync": time.strftime("%Y-%m-%d %H:%M:%S"),
            "last_asset": last_asset,
            "last_error": err,
            "imported_total": prev_total + inc,
        }}
        with open(STATUS_FILE, "w", encoding="utf-8") as f:
            json.dump(st, f, indent=2)
    except Exception:
        pass

def sync_now():
    if not os.path.isdir(INBOX):
        return 0
    files = sorted(f for f in os.listdir(INBOX) if f.endswith("_houdini.py"))
    if not files:
        return 0
    count = 0
    for name in files:
        p = os.path.join(INBOX, name)
        try:
            with open(p, "r", encoding="utf-8") as f:
                exec(compile(f.read(), p, "exec"), {{"__name__": "__main__"}})
            os.remove(p)
            _write_status(last_asset=name.replace("_houdini.py", ""), inc=1)
            count += 1
        except Exception as e:
            failed = os.path.join(INBOX, "_failed")
            os.makedirs(failed, exist_ok=True)
            shutil.move(p, os.path.join(failed, name))
            _write_status(err=str(e))
            traceback.print_exc()
    return count

def start_watcher():
    global _TIMER
    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    if _TIMER is not None:
        return
    _TIMER = QtCore.QTimer()
    _TIMER.timeout.connect(sync_now)
    _TIMER.start(1000)
    print("Asset Bridge: Houdini live inbox watcher started.")
"#,
        inbox_dir = inbox_dir,
        status_file = status_file
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_tuple_sorting() {
        let mut v = vec!["3.6", "3.10", "4.2", "4.10"];
        v.sort_by_key(|a| parse_version_tuple(a));
        assert_eq!(v, vec!["3.6", "3.10", "4.2", "4.10"]);
        assert!(parse_version_tuple("BLENDER_VERSION").is_empty());

        assert!(
            parse_c4d_version_key("Maxon Cinema 4D 2027_C7F976AA")
                > parse_c4d_version_key("Maxon Cinema 4D 2027_C7F976AA_p")
        );
        assert!(
            parse_c4d_version_key("Maxon Cinema 4D 2027_C7F976AA_p")
                > parse_c4d_version_key("Maxon Cinema 4D 2026_1ABCDC12")
        );
    }

    #[test]
    fn test_connector_scripts_contain_live_watchers() {
        let bl = connector_script_for_dcc("blender").unwrap();
        assert!(bl.contains("bpy.app.timers.register"));
        assert!(bl.contains("asset_bridge_auto_sync"));

        let ue = connector_script_for_dcc("unreal").unwrap();
        assert!(ue.contains("register_slate_post_tick_callback"));
        assert!(ue.contains("start_watcher"));

        let c4d = connector_script_for_dcc("cinema4d").unwrap();
        assert!(c4d.contains("AssetBridgeDialog"));
        assert!(c4d.contains("SetTimer(1000)"));

        let maya = connector_script_for_dcc("maya").unwrap();
        assert!(maya.contains("start_watcher"));
        assert!(maya.contains("sync_now"));

        let hou = connector_script_for_dcc("houdini").unwrap();
        assert!(hou.contains("start_watcher"));
        assert!(hou.contains("sync_now"));
    }

    #[test]
    fn test_unreal_and_c4d_install_create_helpers() {
        let base = std::env::temp_dir().join(format!("ab_conn_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let ue_dir = base.join("UnrealPython");
        let res_ue = install_connector("unreal", &ue_dir).unwrap();
        assert!(!res_ue.fallback);
        assert!(ue_dir.join("asset_bridge_connector.py").exists());
        assert!(ue_dir.join("init_unreal.py").exists());

        let c4d_scripts = base.join("Cinema4D").join("library").join("scripts");
        let res_c4d = install_connector("cinema4d", &c4d_scripts).unwrap();
        assert!(!res_c4d.fallback);
        assert!(c4d_scripts.join("asset_bridge_connector.py").exists());
        assert!(base
            .join("Cinema4D")
            .join("plugins")
            .join("AssetBridge")
            .join("asset_bridge_live.pyp")
            .exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_houdini_install_creates_456_startup_hook() {
        let base = std::env::temp_dir().join(format!("ab_hou_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let hou_dir = base.join("houdini20.5").join("scripts");
        let res = install_connector("houdini", &hou_dir).unwrap();
        assert!(!res.fallback);
        assert!(res.message.contains("456.py"));

        let conn_path = hou_dir.join("asset_bridge_connector.py");
        let startup_path = hou_dir.join("456.py");
        assert!(conn_path.exists());
        assert!(startup_path.exists());

        let startup_content = fs::read_to_string(&startup_path).unwrap();
        assert!(startup_content.contains("asset_bridge_connector"));
        assert!(startup_content.contains("start_watcher"));

        // Re-installing should not duplicate the auto-start hook.
        install_connector("houdini", &hou_dir).unwrap();
        let startup_content_again = fs::read_to_string(&startup_path).unwrap();
        assert_eq!(
            startup_content_again.matches("asset_bridge_connector").count(),
            1
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_resolve_dcc_install_dir_roots_and_projects() {
        let base = std::env::temp_dir().join(format!("ab_resolve_dir_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // Unity project root -> <project>/Assets/Editor
        let unity_proj = base.join("MyUnityGame");
        fs::create_dir_all(unity_proj.join("Assets")).unwrap();
        assert_eq!(
            resolve_dcc_install_dir("unity", &unity_proj),
            unity_proj.join("Assets").join("Editor")
        );

        // Godot project root -> <project>/addons/asset_bridge
        let godot_proj = base.join("MyGodotGame");
        fs::create_dir_all(&godot_proj).unwrap();
        fs::write(godot_proj.join("project.godot"), "[gd_resource]\n").unwrap();
        assert_eq!(
            resolve_dcc_install_dir("godot", &godot_proj),
            godot_proj.join("addons").join("asset_bridge")
        );

        // Unreal project root -> <project>/Content/Python
        let ue_proj = base.join("MyUnrealGame");
        fs::create_dir_all(ue_proj.join("Content")).unwrap();
        assert_eq!(
            resolve_dcc_install_dir("unreal", &ue_proj),
            ue_proj.join("Content").join("Python")
        );

        // Program Files roots should never resolve back inside Program Files
        let blender_pf = Path::new("C:/Program Files/Blender Foundation/Blender 4.2");
        let resolved_blender = resolve_dcc_install_dir("blender", blender_pf);
        assert!(
            !is_under_program_files(&resolved_blender),
            "blender resolved to Program Files: {}",
            resolved_blender.display()
        );
        assert!(
            resolved_blender
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("/4.2/scripts/addons")
        );

        let maya_pf = Path::new("C:/Program Files/Autodesk/Maya2025");
        let resolved_maya = resolve_dcc_install_dir("maya", maya_pf);
        assert!(!is_under_program_files(&resolved_maya));
        assert!(
            resolved_maya
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("/maya/2025/scripts")
        );

        let hou_pf = Path::new("C:/Program Files/Side Effects Software/Houdini 20.5.332");
        let resolved_hou = resolve_dcc_install_dir("houdini", hou_pf);
        assert!(!is_under_program_files(&resolved_hou));
        assert!(
            resolved_hou
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("/houdini20.5/scripts")
        );

        let c4d_pf = Path::new("C:/Program Files/Maxon Cinema 4D 2025");
        let resolved_c4d = resolve_dcc_install_dir("cinema4d", c4d_pf);
        if detect_c4d_scripts_dir().is_some() {
            assert!(!is_under_program_files(&resolved_c4d));
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_reject_mismatched_dcc_install_dir() {
        let err = install_connector("unreal", Path::new("C:/Program Files/Maxon Cinema 4D 2027"))
            .expect_err("expected mismatched DCC path to be rejected");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("Cinema 4D"));
        assert!(err.to_string().contains("Unreal Engine"));

        let random_dir = std::env::temp_dir();
        let err_unreal = install_connector("unreal", &random_dir)
            .expect_err("expected non-project folder to be rejected for Unreal");
        assert_eq!(err_unreal.kind(), io::ErrorKind::InvalidInput);
        assert!(err_unreal.to_string().contains(".uproject"));

        let err_godot = install_connector("godot", &random_dir)
            .expect_err("expected non-project folder to be rejected for Godot");
        assert_eq!(err_godot.kind(), io::ErrorKind::InvalidInput);
        assert!(err_godot.to_string().contains("project.godot"));
    }

    #[test]
    fn test_uninstall_connector_cleans_scripts_and_preserves_custom_hooks() {
        let base = std::env::temp_dir().join(format!("ab_uninst_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // 1. Unreal: custom init_unreal.py lines should be preserved, our hook & script removed
        let ue_dir = base.join("UnrealPython");
        fs::create_dir_all(&ue_dir).unwrap();
        let custom_init = "import unreal\nunreal.log('custom studio startup')\n";
        fs::write(ue_dir.join("init_unreal.py"), custom_init).unwrap();
        install_connector("unreal", &ue_dir).unwrap();
        assert!(ue_dir.join("asset_bridge_connector.py").exists());

        let res_ue = uninstall_connector("unreal", Some(&ue_dir)).unwrap();
        assert!(!ue_dir.join("asset_bridge_connector.py").exists());
        assert!(ue_dir.join("init_unreal.py").exists());
        let after_init = fs::read_to_string(ue_dir.join("init_unreal.py")).unwrap();
        assert!(after_init.contains("custom studio startup"));
        assert!(!after_init.contains("asset_bridge_connector"));
        assert!(!res_ue.removed_paths.is_empty());

        // 2. Cinema 4D: script + .pyp plugin folder removed
        let c4d_scripts = base.join("Cinema4D").join("library").join("scripts");
        install_connector("cinema4d", &c4d_scripts).unwrap();
        let pyp_dir = base.join("Cinema4D").join("plugins").join("AssetBridge");
        assert!(c4d_scripts.join("asset_bridge_connector.py").exists());
        assert!(pyp_dir.is_dir());

        uninstall_connector("cinema4d", Some(&c4d_scripts)).unwrap();
        assert!(!c4d_scripts.join("asset_bridge_connector.py").exists());
        assert!(!pyp_dir.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_connector_diagnostics_checks_install_and_inbox() {
        let base = std::env::temp_dir().join(format!("ab_diag_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let ue_dir = base.join("UnrealPython");
        let inbox = base.join("inbox_unreal");
        fs::create_dir_all(&inbox).unwrap();

        // Not installed yet, inbox writable, 0 pending/failed
        let before = test_connector_with_dirs("unreal", Some(&ue_dir), &inbox).unwrap();
        assert!(!before.installed);
        assert!(before.inbox_writable);
        assert!(!before.ok);
        assert_eq!(before.pending_count, 0);
        assert_eq!(before.failed_count, 0);

        // Install connector and seed pending + failed payloads
        install_connector("unreal", &ue_dir).unwrap();
        fs::write(inbox.join("asset_a.py"), "print('pending')").unwrap();
        fs::create_dir_all(inbox.join("_failed")).unwrap();
        fs::write(inbox.join("_failed").join("bad.py"), "raise RuntimeError('boom')").unwrap();

        let after = test_connector_with_dirs("unreal", Some(&ue_dir), &inbox).unwrap();
        assert!(after.installed);
        assert!(after.inbox_writable);
        assert!(after.ok);
        assert!(!after.installed_paths.is_empty());
        assert_eq!(after.pending_count, 1);
        assert_eq!(after.failed_count, 1);
        assert!(after.message.contains("writable"));

        // Ensure ping probe left no .tmp files behind
        let tmp_leftovers: Vec<_> = fs::read_dir(&inbox)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".ab_ping_"))
            .collect();
        assert!(tmp_leftovers.is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_failed_logs_list_and_clear() {
        let base = std::env::temp_dir().join(format!("ab_failed_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let failed_dir = base.join("_failed");
        fs::create_dir_all(&failed_dir).unwrap();

        let long_payload = "x".repeat(500);
        fs::write(failed_dir.join("first.py"), "import bpy\nraise ValueError('bad mat')").unwrap();
        fs::write(failed_dir.join("long.py"), &long_payload).unwrap();

        let entries = list_failed_entries_in("blender", &failed_dir, 10);
        assert_eq!(entries.len(), 2);
        let first = entries.iter().find(|e| e.filename == "first.py").unwrap();
        assert_eq!(first.dcc, "blender");
        assert!(first.preview.contains("bad mat"));
        assert!(first.size > 0);

        let long_entry = entries.iter().find(|e| e.filename == "long.py").unwrap();
        assert!(long_entry.preview.ends_with("..."));
        assert!(long_entry.preview.len() <= 403);

        let cleared = clear_failed_in(&failed_dir).unwrap();
        assert_eq!(cleared, 2);
        assert!(list_failed_entries_in("blender", &failed_dir, 10).is_empty());
        assert_eq!(clear_failed_in(&failed_dir).unwrap(), 0);

        let _ = fs::remove_dir_all(&base);
    }
}
