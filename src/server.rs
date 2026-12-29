use crate::connectors::{
    bridge_home_dir, clear_dcc_queue, clear_failed_connector_logs, connector_script_for_dcc,
    detect_dcc_paths, install_connector, list_failed_connector_logs, test_connector,
    uninstall_connector,
};
use crate::library::{
    add_or_rescan_source_with_progress, analyze_item_uniform_maps,
    batch_render_sbs_with_progress, bulk_update_library_items, consolidate_collection_with_progress,
    export_library_items, get_watcher_status, group_library_resolutions, group_library_variations,
    is_studio_read_only, is_studio_read_only_override, load_library, load_library_mapped,
    load_studio_config, relink_library_source, remap_studio_path, remove_library_source,
    render_sbs_preview_item, save_studio_config, send_to_active_dcc_with_variant,
    set_item_preview_image, set_watcher_enabled, smart_classify_library_with_progress,
    spawn_library_watcher, toggle_watcher, update_library_item, StudioConfig, DEFAULT_LIBRARY_FILE,
};
use crate::plugins::{
    fetch_plugin_registry, install_plugin_from_url, load_all_plugins, resolve_plugin_file,
    toggle_plugin, uninstall_plugin,
};
use crate::{
    default_type_map, generate_scripts, load_type_map, save_type_map, scan_assets, AssetStub,
    ScanOptions, TypeMapConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const SOCKET_TIMEOUT_SECS: u64 = 30;

static THUMB_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
struct ServerConfig {
    dist_dir: PathBuf,
    library_path: PathBuf,
    type_map_path: PathBuf,
    port: u16,
}

#[derive(Clone)]
struct CachedSourceRoots {
    mtime: Option<SystemTime>,
    len: u64,
    roots: Vec<PathBuf>,
}

fn source_roots_cache() -> &'static Mutex<HashMap<PathBuf, CachedSourceRoots>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedSourceRoots>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn library_locks_map() -> &'static Mutex<HashMap<PathBuf, Arc<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_cache_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

fn library_lock(library_path: &Path) -> Arc<Mutex<()>> {
    let key = normalize_cache_key(library_path);
    let mut map = library_locks_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

pub fn invalidate_source_roots_cache(library_path: &Path) {
    let key = normalize_cache_key(library_path);
    if let Ok(mut cache) = source_roots_cache().lock() {
        cache.remove(&key);
        cache.remove(library_path);
    }
}

fn get_cached_source_roots(library_path: &Path) -> Vec<PathBuf> {
    let key = normalize_cache_key(library_path);
    let meta = fs::metadata(library_path).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);

    if let Ok(cache) = source_roots_cache().lock()
        && let Some(entry) = cache.get(&key)
        && entry.mtime == mtime
        && entry.len == len
    {
        return entry.roots.clone();
    }

    let roots = load_library_mapped(library_path)
        .map(|store| {
            store
                .sources
                .into_iter()
                .filter_map(|src| fs::canonicalize(&src.path).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    if let Ok(mut cache) = source_roots_cache().lock() {
        cache.insert(
            key,
            CachedSourceRoots {
                mtime,
                len,
                roots: roots.clone(),
            },
        );
    }
    roots
}

#[derive(Serialize, Clone, Default)]
struct JobStatus {
    active: bool,
    source_id: String,
    phase: String,
    label: String,
    detail: String,
    processed: usize,
    total: usize,
    status: String,
}

fn job_state() -> &'static Mutex<JobStatus> {
    static JOB: OnceLock<Mutex<JobStatus>> = OnceLock::new();
    JOB.get_or_init(|| Mutex::new(JobStatus::default()))
}

fn update_job<F: FnOnce(&mut JobStatus)>(f: F) {
    if let Ok(mut guard) = job_state().lock() {
        f(&mut guard);
    }
}

#[derive(Deserialize)]
struct ScanRequest {
    root: String,
    output: String,
    #[serde(rename = "typeMap")]
    type_map: String,
    #[serde(rename = "includeBlend")]
    include_blend: Option<bool>,
    #[serde(rename = "includeGltf")]
    include_gltf: Option<bool>,
    #[serde(rename = "includeHidden")]
    include_hidden: Option<bool>,
}

#[derive(Deserialize)]
struct GenerateRequest {
    #[serde(rename = "stubsDir")]
    stubs_dir: String,
    target: String,
    output: String,
    #[serde(rename = "typeMap")]
    type_map: Option<String>,
}

#[derive(Deserialize)]
struct SaveMaterialTypesRequest {
    #[serde(rename = "typeMapPath")]
    type_map_path: String,
    config: TypeMapConfig,
}

#[derive(Deserialize)]
struct AddLibraryRequest {
    name: String,
    path: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(rename = "typeMap")]
    type_map: Option<String>,
}

#[derive(Deserialize)]
struct RescanLibraryRequest {
    #[serde(rename = "sourceId")]
    source_id: String,
    #[serde(rename = "typeMap")]
    type_map: Option<String>,
}

#[derive(Deserialize)]
struct RemoveSourceRequest {
    #[serde(rename = "sourceId")]
    source_id: String,
}

#[derive(Deserialize)]
struct RelinkSourceRequest {
    #[serde(rename = "sourceId")]
    source_id: String,
    #[serde(rename = "newPath")]
    new_path: String,
}

#[derive(Deserialize)]
struct BulkUpdateItemsRequest {
    #[serde(rename = "itemIds")]
    item_ids: Vec<String>,
    #[serde(rename = "addTags", default)]
    add_tags: Vec<String>,
    #[serde(rename = "removeTags", default)]
    remove_tags: Vec<String>,
    #[serde(rename = "materialType")]
    material_type: Option<String>,
    favorite: Option<bool>,
}

#[derive(Deserialize)]
struct UpdateItemRequest {
    id: String,
    tags: Vec<String>,
    #[serde(rename = "materialType")]
    material_type: String,
    #[serde(rename = "textureOverrides")]
    texture_overrides: Option<HashMap<String, String>>,
    favorite: Option<bool>,
}

#[derive(Deserialize)]
struct OpenFolderRequest {
    path: String,
}

#[derive(Deserialize)]
struct SavePreviewRequest {
    id: String,
    #[serde(rename = "dataUrl")]
    data_url: String,
}

#[derive(Deserialize)]
struct InstallConnectorRequest {
    dcc: String,
    path: String,
}

#[derive(Deserialize)]
struct UninstallConnectorRequest {
    dcc: String,
    #[serde(default)]
    path: String,
}

#[derive(Deserialize)]
struct TogglePluginRequest {
    id: String,
    enabled: bool,
}

#[derive(Deserialize)]
struct InstallPluginRequest {
    url: String,
    id: Option<String>,
    sha256: Option<String>,
}

#[derive(Serialize)]
struct InstallPluginResponse {
    plugins: Vec<crate::plugins::PluginInfo>,
    verified_sha256: Option<String>,
}

#[derive(Deserialize, Default)]
struct PickFolderRequest {
    #[serde(rename = "initialPath")]
    initial_path: Option<String>,
}

#[derive(Deserialize)]
struct UninstallPluginRequest {
    id: String,
}

#[derive(Deserialize)]
struct ClearQueueRequest {
    dcc: String,
}

#[derive(Deserialize)]
struct TestConnectorRequest {
    dcc: String,
    #[serde(default)]
    target_path: Option<String>,
}

#[derive(Deserialize, Default)]
struct ClearFailedLogsRequest {
    #[serde(default)]
    dcc: Option<String>,
}

#[derive(Deserialize)]
struct SendToDccRequest {
    #[serde(rename = "itemIds")]
    item_ids: Vec<String>,
    target: String,
    #[serde(rename = "typeMap")]
    type_map: Option<String>,
    #[serde(rename = "renderEngine")]
    render_engine: Option<String>,
    #[serde(rename = "variantPath")]
    variant_path: Option<String>,
}

#[derive(Deserialize)]
struct AnalyzeUniformRequest {
    id: String,
}

#[derive(Deserialize)]
struct ConsolidateRequest {
    #[serde(rename = "sourceId")]
    source_id: String,
    #[serde(rename = "destDir")]
    dest_dir: String,
    #[serde(rename = "moveFiles", default)]
    move_files: bool,
}

#[derive(Deserialize)]
struct ExportLibraryRequest {
    #[serde(rename = "itemIds")]
    item_ids: Vec<String>,
    target: String,
    output: String,
    #[serde(rename = "typeMap")]
    type_map: Option<String>,
    #[serde(rename = "renderEngine")]
    render_engine: Option<String>,
}

/// Start a local HTTP server serving `dist_dir` (e.g. `gui/dist`) and JSON API endpoints.
pub fn serve(port: u16, dist_dir: PathBuf) -> std::io::Result<()> {
    let library_path = std::env::var_os("ASSET_BRIDGE_LIBRARY")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_LIBRARY_FILE));
    serve_with_options(port, dist_dir, library_path, PathBuf::from("material-types.yaml"))
}

/// Start a local HTTP server with explicit library and type-map paths.
pub fn serve_with_options(
    port: u16,
    dist_dir: PathBuf,
    library_path: PathBuf,
    type_map_path: PathBuf,
) -> std::io::Result<()> {
    let addr = format!("127.0.0.1:{}", port);
    let listener = TcpListener::bind(&addr)?;
    let bound_port = listener.local_addr()?.port();
    println!("Asset Bridge UI server listening on http://127.0.0.1:{}", bound_port);
    serve_listener(listener, dist_dir, library_path, type_map_path)
}

/// Serve requests on an already-bound `TcpListener`.
pub fn serve_listener(
    listener: TcpListener,
    dist_dir: PathBuf,
    library_path: PathBuf,
    type_map_path: PathBuf,
) -> std::io::Result<()> {
    let port = listener.local_addr()?.port();
    let config = Arc::new(ServerConfig {
        dist_dir,
        library_path,
        type_map_path,
        port,
    });

    spawn_library_watcher(
        config.library_path.clone(),
        config.type_map_path.clone(),
        || job_state().lock().map(|j| j.active).unwrap_or(false),
        invalidate_source_roots_cache,
    );

    for stream in listener.incoming().flatten() {
        let cfg = Arc::clone(&config);
        std::thread::spawn(move || {
            let _ = handle_connection(stream, &cfg);
        });
    }
    Ok(())
}

fn is_allowed_post_origin(origin_header: Option<&str>, port: u16) -> bool {
    let Some(origin) = origin_header else {
        return true;
    };
    let o = origin.trim();
    o == format!("http://127.0.0.1:{}", port)
        || o == format!("http://localhost:{}", port)
        || o == "http://127.0.0.1:5173"
        || o == "http://localhost:5173"
}

fn resolve_cors_origin(origin_header: Option<&str>, port: u16) -> String {
    let default_origin = format!("http://127.0.0.1:{}", port);
    let localhost_origin = format!("http://localhost:{}", port);
    match origin_header {
        Some(origin) if origin == default_origin || origin == localhost_origin => {
            origin.to_string()
        }
        _ => default_origin,
    }
}

fn handle_connection(mut stream: TcpStream, config: &Arc<ServerConfig>) -> std::io::Result<()> {
    let timeout = Some(Duration::from_secs(SOCKET_TIMEOUT_SECS));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let raw_target = parts[1];
    let (path, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));

    let mut content_length: usize = 0;
    let mut bad_content_length = false;
    let mut origin_header: Option<String> = None;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let trimmed = header.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                match v.trim().parse::<usize>() {
                    Ok(n) => content_length = n,
                    Err(_) => bad_content_length = true,
                }
            } else if k.eq_ignore_ascii_case("origin") {
                origin_header = Some(v.trim().to_string());
            }
        }
    }

    let cors = resolve_cors_origin(origin_header.as_deref(), config.port);

    if bad_content_length {
        return send_json(
            &mut stream,
            "400 Bad Request",
            &serde_json::json!({ "error": "Invalid Content-Length header" }),
            &cors,
        );
    }

    if content_length > MAX_BODY_BYTES {
        return send_json(
            &mut stream,
            "413 Payload Too Large",
            &serde_json::json!({ "error": "Request body exceeds 64 MiB limit" }),
            &cors,
        );
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }

    if method == "OPTIONS" {
        return send_response(&mut stream, "204 No Content", "text/plain", b"", &cors);
    }

    if method == "POST" && !is_allowed_post_origin(origin_header.as_deref(), config.port) {
        return send_json(
            &mut stream,
            "403 Forbidden",
            &serde_json::json!({ "error": "Forbidden cross-origin POST request" }),
            &cors,
        );
    }

    match (method, path) {
        ("GET", "/api/health") => {
            send_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors)
        }
        ("GET", "/api/watcher/status") => {
            let status = get_watcher_status();
            send_json(&mut stream, "200 OK", &status, &cors)
        }
        ("POST", "/api/watcher/toggle") => {
            #[derive(Deserialize, Default)]
            struct WatcherToggleRequest {
                enabled: Option<bool>,
            }
            let req: WatcherToggleRequest = if body.is_empty() {
                WatcherToggleRequest::default()
            } else {
                serde_json::from_slice(&body).unwrap_or_default()
            };
            let status = match req.enabled {
                Some(en) => set_watcher_enabled(en),
                None => toggle_watcher(),
            };
            send_json(&mut stream, "200 OK", &status, &cors)
        }
        ("GET", "/api/update-check") => {
            let res = check_for_updates();
            send_json(&mut stream, "200 OK", &res, &cors)
        }
        ("POST", "/api/scan") => {
            let req: ScanRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let opts = ScanOptions {
                root: PathBuf::from(req.root),
                output: PathBuf::from(req.output),
                type_map: PathBuf::from(req.type_map),
                include_blend: req.include_blend.unwrap_or(true),
                include_gltf: req.include_gltf.unwrap_or(true),
                include_hidden: req.include_hidden.unwrap_or(false),
            };
            match scan_assets(&opts) {
                Ok(res) => send_json(&mut stream, "200 OK", &res, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/generate") => {
            let req: GenerateRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let type_map = req
                .type_map
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| config.type_map_path.clone());
            match generate_scripts(
                &PathBuf::from(req.stubs_dir),
                &req.target,
                &PathBuf::from(req.output),
                &type_map,
            ) {
                Ok(res) => send_json(&mut stream, "200 OK", &res, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("GET", "/api/material-types") => {
            let p = query_param(query, "path")
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| config.type_map_path.clone());
            let res = if p.exists() {
                load_type_map(&p)
            } else {
                Ok(default_type_map())
            };
            match res {
                Ok(cfg) => send_json(&mut stream, "200 OK", &cfg, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/material-types") => {
            let req: SaveMaterialTypesRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let target_path = if req.type_map_path.trim().is_empty()
                || req.type_map_path.trim() == "material-types.yaml"
            {
                config.type_map_path.clone()
            } else {
                let candidate = PathBuf::from(req.type_map_path.trim());
                let is_same_file = fs::canonicalize(&candidate)
                    .ok()
                    .zip(fs::canonicalize(&config.type_map_path).ok())
                    .map(|(a, b)| a == b)
                    .unwrap_or(false);
                if !is_same_file {
                    return send_json(
                        &mut stream,
                        "403 Forbidden",
                        &serde_json::json!({ "error": "Refusing to write material-types outside configured file" }),
                        &cors,
                    );
                }
                candidate
            };
            match save_type_map(&target_path, &req.config) {
                Ok(()) => send_json(&mut stream, "200 OK", &serde_json::json!({ "saved": true }), &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("GET", "/api/stubs") => {
            let dir_param = query_param(query, "dir").unwrap_or_else(|| "stubs".into());
            let dir = PathBuf::from(&dir_param);
            let has_parent_escape = dir
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir));
            let in_allowed_root = if let (Ok(cwd), Ok(canon)) = (std::env::current_dir(), fs::canonicalize(&dir)) {
                let home = bridge_home_dir();
                canon.starts_with(&cwd) || canon.starts_with(&home)
            } else {
                !dir.is_absolute() && !has_parent_escape
            };
            if has_parent_escape || !in_allowed_root {
                return send_json(
                    &mut stream,
                    "403 Forbidden",
                    &serde_json::json!({ "error": "Stubs directory outside workspace" }),
                    &cors,
                );
            }
            let mut stubs = Vec::new();
            if dir.exists()
                && let Ok(entries) = fs::read_dir(&dir)
            {
                for entry in entries.flatten() {
                    if entry.path().extension().map(|e| e == "json").unwrap_or(false)
                        && let Ok(text) = fs::read_to_string(entry.path())
                        && let Ok(stub) = serde_json::from_str::<AssetStub>(&text)
                    {
                        stubs.push(stub);
                    }
                }
            }
            send_json(&mut stream, "200 OK", &stubs, &cors)
        }
        ("POST", "/api/pick-folder") | ("POST", "/api/browse-folder") => {
            let req: PickFolderRequest = serde_json::from_slice(&body).unwrap_or_default();
            let selected = pick_folder_native(req.initial_path.as_deref());
            send_json(&mut stream, "200 OK", &serde_json::json!({ "path": selected }), &cors)
        }
        ("POST", "/api/window/action") => {
            let req: WindowActionRequest = serde_json::from_slice(&body).unwrap_or_default();
            perform_window_action(&req.action);
            send_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors)
        }
        ("GET", "/api/list-dirs") => {
            let path_param = query_param(query, "path").unwrap_or_default();
            let res = list_directories(&path_param);
            send_json(&mut stream, "200 OK", &res, &cors)
        }
        ("GET", "/api/studio/config") => {
            let mut cfg = load_studio_config();
            cfg.read_only = cfg.read_only || is_studio_read_only_override();
            send_json(&mut stream, "200 OK", &cfg, &cors)
        }
        ("POST", "/api/studio/config") => {
            let mut cfg: StudioConfig = match serde_json::from_slice(&body) {
                Ok(c) => c,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            if let Err(e) = save_studio_config(&cfg) {
                return send_error(&mut stream, &e.to_string(), &cors);
            }
            invalidate_source_roots_cache(&config.library_path);
            cfg.read_only = cfg.read_only || is_studio_read_only_override();
            send_json(&mut stream, "200 OK", &cfg, &cors)
        }
        ("GET", "/api/library") | ("GET", "/api/assets") => match load_library_mapped(&config.library_path) {
            Ok(mut store) => {
                if query_param(query, "group_resolutions").as_deref() == Some("true") {
                    store = group_library_resolutions(&store);
                }
                if query_param(query, "group_variations").as_deref() == Some("true") {
                    store = group_library_variations(&store);
                }
                send_json(&mut stream, "200 OK", &store, &cors)
            }
            Err(e) => send_error(&mut stream, &e.to_string(), &cors),
        },
        ("GET", "/api/library/job") => {
            let snapshot = job_state().lock().map(|g| g.clone()).unwrap_or_default();
            send_json(&mut stream, "200 OK", &snapshot, &cors)
        }
        ("POST", "/api/library/add") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: AddLibraryRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            if job_state().lock().map(|j| j.active).unwrap_or(false) {
                return send_error(&mut stream, "A background task is already running.", &cors);
            }
            let tm = req
                .type_map
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| config.type_map_path.clone());
            let label = format!("Scanning {}", req.name);
            let source_key = req
                .path
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_lowercase();
            start_scan_job(
                config.library_path.clone(),
                req.name,
                PathBuf::from(req.path),
                req.tags,
                tm,
                label,
                source_key,
            );
            let snapshot = job_state().lock().map(|g| g.clone()).unwrap_or_default();
            send_json(&mut stream, "200 OK", &snapshot, &cors)
        }
        ("POST", "/api/library/rescan") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: RescanLibraryRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            if job_state().lock().map(|j| j.active).unwrap_or(false) {
                return send_error(&mut stream, "A background task is already running.", &cors);
            }
            let store = match load_library(&config.library_path) {
                Ok(s) => s,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let source = match store.sources.iter().find(|s| s.id == req.source_id) {
                Some(s) => s.clone(),
                None => return send_error(&mut stream, "Library source not found", &cors),
            };
            let tm = req
                .type_map
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| config.type_map_path.clone());
            let label = format!("Rescanning {}", source.name);
            start_scan_job(
                config.library_path.clone(),
                source.name,
                PathBuf::from(source.path),
                source.tags,
                tm,
                label,
                source.id,
            );
            let snapshot = job_state().lock().map(|g| g.clone()).unwrap_or_default();
            send_json(&mut stream, "200 OK", &snapshot, &cors)
        }
        ("POST", "/api/library/remove-source") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: RemoveSourceRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            update_job(|j| {
                j.active = true;
                j.source_id = req.source_id.clone();
                j.phase = "deleting".to_string();
                j.label = "Removing collection...".to_string();
                j.detail = String::new();
                j.processed = 0;
                j.total = 0;
                j.status = "running".to_string();
            });
            let lock = library_lock(&config.library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let res = remove_library_source(&config.library_path, &req.source_id);
            invalidate_source_roots_cache(&config.library_path);
            match res {
                Ok(store) => {
                    update_job(|j| {
                        j.active = false;
                        j.phase = "done".to_string();
                        j.label = "Collection removed".to_string();
                        j.detail = format!("{} items remaining", store.items.len());
                        j.processed = 1;
                        j.total = 1;
                        j.status = "done".to_string();
                    });
                    send_json(&mut stream, "200 OK", &store, &cors)
                }
                Err(e) => {
                    update_job(|j| {
                        j.active = false;
                        j.phase = "error".to_string();
                        j.label = "Remove failed".to_string();
                        j.detail = e.to_string();
                        j.status = "error".to_string();
                    });
                    send_error(&mut stream, &e.to_string(), &cors)
                }
            }
        }
        ("POST", "/api/library/update-item") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: UpdateItemRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let lock = library_lock(&config.library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let res = update_library_item(
                &config.library_path,
                &req.id,
                req.tags,
                req.material_type,
                req.texture_overrides,
                req.favorite,
            );
            invalidate_source_roots_cache(&config.library_path);
            match res {
                Ok(item) => send_json(&mut stream, "200 OK", &item, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/library/relink-source") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: RelinkSourceRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let lock = library_lock(&config.library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let res = relink_library_source(
                &config.library_path,
                &req.source_id,
                Path::new(&req.new_path),
            );
            invalidate_source_roots_cache(&config.library_path);
            match res {
                Ok(store) => send_json(&mut stream, "200 OK", &store, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/library/bulk-update") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: BulkUpdateItemsRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let lock = library_lock(&config.library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let res = bulk_update_library_items(
                &config.library_path,
                &req.item_ids,
                &req.add_tags,
                &req.remove_tags,
                req.material_type.as_deref(),
                req.favorite,
            );
            invalidate_source_roots_cache(&config.library_path);
            match res {
                Ok(store) => send_json(&mut stream, "200 OK", &store, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/library/save-preview") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: SavePreviewRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let b64 = req
                .data_url
                .split_once(',')
                .map(|(_, b)| b)
                .unwrap_or(&req.data_url);
            let bytes = match decode_base64(b64) {
                Some(b) => b,
                None => return send_error(&mut stream, "Invalid base64 image data", &cors),
            };
            let dir = bridge_home_dir().join("custom_previews");
            if let Err(e) = fs::create_dir_all(&dir) {
                return send_error(&mut stream, &e.to_string(), &cors);
            }
            let safe_id: String = req
                .id
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
                .collect();
            let dest = dir.join(format!("{}.png", safe_id));
            if let Err(e) = fs::write(&dest, bytes) {
                return send_error(&mut stream, &e.to_string(), &cors);
            }
            let dest_str = dest.to_string_lossy().replace('\\', "/");
            let lock = library_lock(&config.library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let res = set_item_preview_image(&config.library_path, &req.id, dest_str);
            invalidate_source_roots_cache(&config.library_path);
            match res {
                Ok(item) => send_json(&mut stream, "200 OK", &item, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/open-folder") => {
            let req: OpenFolderRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let mapped_path = remap_studio_path(&req.path, &load_studio_config().path_mappings);
            #[cfg(target_os = "windows")]
            {
                let p = mapped_path.replace('/', "\\");
                let _ = Command::new("explorer").arg(p).spawn();
            }
            #[cfg(target_os = "macos")]
            {
                let _ = Command::new("open").arg(&mapped_path).spawn();
            }
            #[cfg(target_os = "linux")]
            {
                let _ = Command::new("xdg-open").arg(&mapped_path).spawn();
            }
            send_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors)
        }
        ("POST", "/api/library/smart-classify") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            if job_state().lock().map(|j| j.active).unwrap_or(false) {
                return send_error(&mut stream, "A background task is already running.", &cors);
            }
            start_smart_classify_job(config.library_path.clone());
            let snapshot = job_state().lock().map(|g| g.clone()).unwrap_or_default();
            send_json(&mut stream, "200 OK", &snapshot, &cors)
        }
        ("POST", "/api/library/send") => {
            let req: SendToDccRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let tm = req
                .type_map
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| config.type_map_path.clone());
            match send_to_active_dcc_with_variant(
                &config.library_path,
                &req.item_ids,
                &req.target,
                &tm,
                req.render_engine.as_deref().unwrap_or("standard"),
                req.variant_path.as_deref(),
            ) {
                Ok(res) => send_json(&mut stream, "200 OK", &res, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/library/analyze-uniform") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: AnalyzeUniformRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let lock = library_lock(&config.library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let res = analyze_item_uniform_maps(&config.library_path, &req.id);
            invalidate_source_roots_cache(&config.library_path);
            match res {
                Ok(item) => send_json(&mut stream, "200 OK", &item, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/library/consolidate") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: ConsolidateRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            if job_state().lock().map(|j| j.active).unwrap_or(false) {
                return send_error(&mut stream, "A background task is already running.", &cors);
            }
            start_consolidate_job(
                config.library_path.clone(),
                req.source_id,
                req.dest_dir,
                req.move_files,
            );
            let st = job_state().lock().map(|g| g.clone()).unwrap_or_default();
            send_json(&mut stream, "200 OK", &st, &cors)
        }
        ("POST", "/api/library/render-sbs") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            let req: AnalyzeUniformRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let lock = library_lock(&config.library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let res = render_sbs_preview_item(&config.library_path, &req.id);
            invalidate_source_roots_cache(&config.library_path);
            match res {
                Ok(item) => send_json(&mut stream, "200 OK", &item, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/library/render-sbs-batch") => {
            if is_studio_read_only() {
                return send_read_only_forbidden(&mut stream, &cors);
            }
            if job_state().lock().map(|j| j.active).unwrap_or(false) {
                return send_error(&mut stream, "A background task is already running.", &cors);
            }
            start_render_sbs_job(config.library_path.clone());
            let st = job_state().lock().map(|g| g.clone()).unwrap_or_default();
            send_json(&mut stream, "200 OK", &st, &cors)
        }
        ("GET", "/api/connectors") => {
            let list = detect_dcc_paths();
            send_json(&mut stream, "200 OK", &list, &cors)
        }
        ("GET", "/api/plugins") => {
            let list = load_all_plugins();
            send_json(&mut stream, "200 OK", &list, &cors)
        }
        ("POST", "/api/plugins/toggle") => {
            let req: TogglePluginRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            match toggle_plugin(&req.id, req.enabled) {
                Ok(list) => send_json(&mut stream, "200 OK", &list, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("GET", "/api/plugins/registry") => {
            let list = fetch_plugin_registry();
            send_json(&mut stream, "200 OK", &list, &cors)
        }
        ("POST", "/api/plugins/install") | ("POST", "/api/plugins/install-url") => {
            let req: InstallPluginRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            match install_plugin_from_url(
                &req.url,
                req.id.as_deref(),
                req.sha256.as_deref(),
            ) {
                Ok((plugins, verified_sha256)) => send_json(
                    &mut stream,
                    "200 OK",
                    &InstallPluginResponse {
                        plugins,
                        verified_sha256,
                    },
                    &cors,
                ),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/plugins/uninstall") => {
            let req: UninstallPluginRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            match uninstall_plugin(&req.id) {
                Ok(list) => send_json(&mut stream, "200 OK", &list, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("GET", "/api/plugins/file") => {
            let plugin_id = query_param(query, "id").unwrap_or_default();
            let rel_file = query_param(query, "file").unwrap_or_default();
            let Some(path) = resolve_plugin_file(&plugin_id, &rel_file) else {
                return send_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    b"Plugin file not found",
                    &cors,
                );
            };
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            let mime = match ext.as_str() {
                "html" | "htm" => "text/html; charset=utf-8",
                "js" | "mjs" => "application/javascript; charset=utf-8",
                "css" => "text/css; charset=utf-8",
                "svg" => "image/svg+xml",
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "json" => "application/json",
                _ => "application/octet-stream",
            };
            match fs::read(&path) {
                Ok(bytes) => send_response(&mut stream, "200 OK", mime, &bytes, &cors),
                Err(_) => send_response(
                    &mut stream,
                    "500 Internal Server Error",
                    "text/plain",
                    b"Failed to read plugin file",
                    &cors,
                ),
            }
        }
        ("POST", "/api/connectors/install") => {
            let req: InstallConnectorRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            match install_connector(&req.dcc, Path::new(&req.path)) {
                Ok(res) => send_json(&mut stream, "200 OK", &res, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/connectors/uninstall") => {
            let req: UninstallConnectorRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let target = (!req.path.trim().is_empty()).then(|| Path::new(req.path.trim()));
            match uninstall_connector(&req.dcc, target) {
                Ok(res) => send_json(&mut stream, "200 OK", &res, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/connectors/clear-queue") => {
            let req: ClearQueueRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            match clear_dcc_queue(&req.dcc) {
                Ok(()) => send_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }), &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/connectors/test") => {
            let req: TestConnectorRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let target = req
                .target_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Path::new);
            match test_connector(&req.dcc, target) {
                Ok(res) => send_json(&mut stream, "200 OK", &res, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("GET", "/api/connectors/failed") => {
            let dcc = query_param(query, "dcc");
            let limit = query_param(query, "limit")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(50);
            match list_failed_connector_logs(dcc.as_deref(), limit) {
                Ok(entries) => send_json(&mut stream, "200 OK", &entries, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/connectors/failed/clear") => {
            let req: ClearFailedLogsRequest = if body.is_empty() {
                ClearFailedLogsRequest::default()
            } else {
                match serde_json::from_slice(&body) {
                    Ok(r) => r,
                    Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
                }
            };
            match clear_failed_connector_logs(req.dcc.as_deref()) {
                Ok(cleared) => send_json(
                    &mut stream,
                    "200 OK",
                    &serde_json::json!({ "ok": true, "cleared": cleared }),
                    &cors,
                ),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("GET", "/api/connectors/script") => {
            let dcc = query_param(query, "dcc").unwrap_or_else(|| "blender".into());
            match connector_script_for_dcc(&dcc) {
                Ok(script) => {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/x-python; charset=utf-8\r\nContent-Disposition: attachment; filename=\"asset_bridge_connector.py\"\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: {}\r\nConnection: close\r\n\r\n",
                        script.len(),
                        cors
                    );
                    stream.write_all(header.as_bytes())?;
                    stream.write_all(script.as_bytes())?;
                    stream.flush()
                }
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("POST", "/api/library/export") => {
            let req: ExportLibraryRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_error(&mut stream, &e.to_string(), &cors),
            };
            let tm = req
                .type_map
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| config.type_map_path.clone());
            match export_library_items(
                &config.library_path,
                &req.item_ids,
                &req.target,
                Path::new(&req.output),
                &tm,
                req.render_engine.as_deref().unwrap_or("standard"),
            ) {
                Ok(res) => send_json(&mut stream, "200 OK", &res, &cors),
                Err(e) => send_error(&mut stream, &e.to_string(), &cors),
            }
        }
        ("GET", "/api/asset-file") => {
            let file_param = query_param(query, "path").unwrap_or_default();
            let is_thumb = query_param(query, "thumb")
                .map(|v| v == "1" || v == "true")
                .unwrap_or(false);
            let mapped = remap_studio_path(&file_param, &load_studio_config().path_mappings);
            let target = Path::new(&mapped);
            if !is_allowed_asset_path_for(target, &config.library_path) {
                return send_response(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain",
                    b"Path outside registered library",
                    &cors,
                );
            }
            serve_asset_image(&mut stream, target, is_thumb, &cors)
        }
        ("GET", "/api/asset-mesh") => {
            let file_param = query_param(query, "path").unwrap_or_default();
            let mapped = remap_studio_path(&file_param, &load_studio_config().path_mappings);
            let target = Path::new(&mapped);
            if !is_allowed_asset_path_for(target, &config.library_path) {
                return send_response(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain",
                    b"Path outside registered library",
                    &cors,
                );
            }
            serve_asset_mesh(&mut stream, target, &cors)
        }
        ("GET", p) if p == "/api" || p.starts_with("/api/") => send_json(
            &mut stream,
            "404 Not Found",
            &serde_json::json!({ "error": format!("API endpoint not found: {p}") }),
            &cors,
        ),
        ("GET", _) => serve_static(&mut stream, &config.dist_dir, path, &cors),
        _ => send_json(
            &mut stream,
            "404 Not Found",
            &serde_json::json!({ "error": "Not Found" }),
            &cors,
        ),
    }
}

#[derive(Deserialize, Default)]
struct WindowActionRequest {
    #[serde(default)]
    action: String,
}

fn perform_window_action(action: &str) {
    if crate::desktop::dispatch_window_action(action) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetForegroundWindow() -> isize;
            fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
            fn IsZoomed(hwnd: isize) -> i32;
            fn ReleaseCapture() -> i32;
            fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
            fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        }
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd == 0 {
                return;
            }
            match action {
                "minimize" => {
                    ShowWindow(hwnd, 6); // SW_MINIMIZE
                }
                "maximize" => {
                    let cmd = if IsZoomed(hwnd) != 0 { 9 } else { 3 }; // SW_RESTORE : SW_MAXIMIZE
                    ShowWindow(hwnd, cmd);
                }
                "close" => {
                    PostMessageW(hwnd, 0x0010, 0, 0); // WM_CLOSE
                }
                "drag" => {
                    ReleaseCapture();
                    SendMessageW(hwnd, 0x00A1, 2, 0); // WM_NCLBUTTONDOWN, HTCAPTION
                }
                _ => {}
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = action;
}

fn pick_folder_native(initial_path: Option<&str>) -> Option<String> {
    let valid_initial = initial_path
        .map(str::trim)
        .filter(|p| !p.is_empty() && Path::new(p).exists());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let selected_clause = match valid_initial {
            Some(p) => {
                let escaped = p.replace('\'', "''");
                format!("$f.SelectedPath = '{escaped}'; ")
            }
            None => String::new(),
        };
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $owner = New-Object System.Windows.Forms.Form; $owner.TopMost = $true; $f = New-Object System.Windows.Forms.FolderBrowserDialog; $f.ShowNewFolderButton = $true; {selected_clause}if ($f.ShowDialog($owner) -eq 'OK') {{ $f.SelectedPath }}; $owner.Dispose()"
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let osa_script = match valid_initial {
            Some(p) => {
                let escaped = p.replace('\\', "\\\\").replace('"', "\\\"");
                format!("POSIX path of (choose folder default location (POSIX file \"{escaped}\"))")
            }
            None => "POSIX path of (choose folder)".to_string(),
        };
        if let Ok(out) = Command::new("osascript").args(["-e", &osa_script]).output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        let mut zenity = Command::new("zenity");
        zenity.args(["--file-selection", "--directory"]);
        if let Some(p) = valid_initial {
            zenity.arg(format!("--filename={}/", p.trim_end_matches('/')));
        }
        if let Ok(out) = zenity.output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }

        let mut kdialog = Command::new("kdialog");
        kdialog.arg("--getexistingdirectory");
        kdialog.arg(valid_initial.unwrap_or("."));
        if let Ok(out) = kdialog.output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let _ = valid_initial;

    None
}

#[derive(serde::Serialize)]
struct DirEntryInfo {
    name: String,
    path: String,
}

#[derive(serde::Serialize)]
struct ListDirsResponse {
    current: String,
    parent: Option<String>,
    dirs: Vec<DirEntryInfo>,
}

fn list_directories(raw_path: &str) -> ListDirsResponse {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        #[cfg(target_os = "windows")]
        {
            let mut dirs = Vec::new();
            for letter in b'A'..=b'Z' {
                let drive = format!("{}:/", letter as char);
                if Path::new(&drive).exists() {
                    dirs.push(DirEntryInfo {
                        name: format!("{}:", letter as char),
                        path: drive,
                    });
                }
            }
            return ListDirsResponse {
                current: String::new(),
                parent: None,
                dirs,
            };
        }
        #[cfg(not(target_os = "windows"))]
        {
            return list_directories("/");
        }
    }

    let p = PathBuf::from(trimmed);
    let parent = p
        .parent()
        .map(|pp| pp.to_string_lossy().replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .or({
            #[cfg(target_os = "windows")]
            {
                Some(String::new())
            }
            #[cfg(not(target_os = "windows"))]
            {
                None
            }
        });

    let mut dirs = Vec::new();
    if let Ok(entries) = fs::read_dir(&p) {
        for entry in entries.flatten() {
            if let Ok(ft) = entry.file_type()
                && ft.is_dir()
            {
                let name = entry.file_name().to_string_lossy().to_string();
                let full = entry.path().to_string_lossy().replace('\\', "/");
                dirs.push(DirEntryInfo { name, path: full });
            }
        }
    }
    dirs.sort_by_key(|a| a.name.to_lowercase());

    ListDirsResponse {
        current: p.to_string_lossy().replace('\\', "/"),
        parent,
        dirs,
    }
}

fn start_consolidate_job(
    library_path: PathBuf,
    source_id: String,
    dest_dir: String,
    move_files: bool,
) {
    let verb = if move_files { "Moving" } else { "Copying" };
    update_job(|j| {
        j.active = true;
        j.source_id = source_id.clone();
        j.phase = "consolidating".to_string();
        j.label = format!("{verb} collection...");
        j.detail = format!("Target: {dest_dir}");
        j.processed = 0;
        j.total = 0;
        j.status = "running".to_string();
    });

    std::thread::spawn(move || {
        let lock = library_lock(&library_path);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let res = consolidate_collection_with_progress(
            &library_path,
            &source_id,
            Path::new(&dest_dir),
            move_files,
            |processed, total, current| {
                update_job(|j| {
                    j.processed = processed;
                    j.total = total;
                    j.detail = format!("{} / {} · {}", processed, total, current);
                });
            },
        );
        invalidate_source_roots_cache(&library_path);
        let dest_label = dest_dir.clone();
        match res {
            Ok(files_processed) => {
                update_job(|j| {
                    j.active = false;
                    j.phase = "done".to_string();
                    j.status = "done".to_string();
                    j.label = format!("Consolidated {} file(s)", files_processed);
                    j.detail = format!("Library updated -> {}", dest_label);
                });
            }
            Err(e) => {
                update_job(|j| {
                    j.active = false;
                    j.phase = "error".to_string();
                    j.status = "error".to_string();
                    j.label = "Consolidation failed".to_string();
                    j.detail = e.to_string();
                });
            }
        }
    });
}

fn start_render_sbs_job(library_path: PathBuf) {
    update_job(|j| {
        j.active = true;
        j.source_id = "render_sbs".to_string();
        j.phase = "rendering".to_string();
        j.label = "Rendering .sbs previews...".to_string();
        j.detail = "Running sbscooker + sbsrender".to_string();
        j.processed = 0;
        j.total = 0;
        j.status = "running".to_string();
    });

    std::thread::spawn(move || {
        let lock = library_lock(&library_path);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let res = batch_render_sbs_with_progress(&library_path, |processed, total, rendered, current| {
            update_job(|j| {
                j.processed = processed;
                j.total = total;
                j.detail = format!("{} / {} · {} rendered ({})", processed, total, rendered, current);
            });
        });
        invalidate_source_roots_cache(&library_path);
        match res {
            Ok(rendered) => {
                update_job(|j| {
                    j.active = false;
                    j.phase = "done".to_string();
                    j.status = "done".to_string();
                    j.label = format!("Rendered {} .sbs preview(s)", rendered);
                    j.detail = "Substance previews cached".to_string();
                });
            }
            Err(e) => {
                update_job(|j| {
                    j.active = false;
                    j.phase = "error".to_string();
                    j.status = "error".to_string();
                    j.label = "SBS render failed".to_string();
                    j.detail = e.to_string();
                });
            }
        }
    });
}

fn start_smart_classify_job(library_path: PathBuf) {
    update_job(|j| {
        j.active = true;
        j.source_id = "smart_classify".to_string();
        j.phase = "classifying".to_string();
        j.label = "AI Classifying assets...".to_string();
        j.detail = "Loading MobileCLIP2-S0 model...".to_string();
        j.processed = 0;
        j.total = 0;
        j.status = "running".to_string();
    });

    std::thread::spawn(move || {
        let lock = library_lock(&library_path);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let res = smart_classify_library_with_progress(
            &library_path,
            |processed, total, updated, current| {
                update_job(|j| {
                    j.processed = processed;
                    j.total = total;
                    j.detail = format!("{} / {} · {} updated ({})", processed, total, updated, current);
                });
            },
        );
        invalidate_source_roots_cache(&library_path);
        match res {
            Ok(updated) => {
                update_job(|j| {
                    j.active = false;
                    j.phase = "done".to_string();
                    j.status = "done".to_string();
                    j.label = format!("AI Classify updated {} asset(s)", updated);
                    j.detail = if updated == 0 {
                        "No online uncategorized previews needed updates".to_string()
                    } else {
                        "Library categories & tags updated".to_string()
                    };
                });
            }
            Err(e) => {
                update_job(|j| {
                    j.active = false;
                    j.phase = "error".to_string();
                    j.status = "error".to_string();
                    j.label = "AI Classify failed".to_string();
                    j.detail = e.to_string();
                });
            }
        }
    });
}

fn start_scan_job(
    library_path: PathBuf,
    name: String,
    root_dir: PathBuf,
    tags: Vec<String>,
    type_map: PathBuf,
    label: String,
    source_id: String,
) {
    update_job(|j| {
        j.active = true;
        j.source_id = source_id.clone();
        j.phase = "scanning".to_string();
        j.label = label.clone();
        j.detail = "Walking folders...".to_string();
        j.processed = 0;
        j.total = 0;
        j.status = "running".to_string();
    });

    std::thread::spawn(move || {
        let res = {
            let lock = library_lock(&library_path);
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let r = add_or_rescan_source_with_progress(
                &library_path,
                name.clone(),
                &root_dir,
                tags,
                &type_map,
                |count, _total, current| {
                    if count == 1 || count % 15 == 0 {
                        update_job(|j| {
                            j.processed = count;
                            j.detail = format!("{} items · {}", count, current);
                        });
                    }
                },
            );
            invalidate_source_roots_cache(&library_path);
            r
        };

        match res {
            Ok(store) => {
                let norm_root = root_dir
                    .to_string_lossy()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_string();
                let targets: Vec<(String, bool)> = store
                    .items
                    .iter()
                    .filter(|i| {
                        i.source_id == source_id
                            || i.root_path.trim_end_matches('/') == norm_root
                    })
                    .filter_map(|i| {
                        i.preview_image.as_ref().map(|p| {
                            let lower = p.to_lowercase();
                            (p.clone(), lower.ends_with(".exr") || lower.ends_with(".hdr"))
                        })
                    })
                    .collect();

                let total = targets.len();
                update_job(|j| {
                    j.phase = "thumbnails".to_string();
                    j.label = format!("Creating thumbnails for {}", name);
                    j.processed = 0;
                    j.total = total;
                    j.detail = format!("0 / {}", total);
                });

                for (idx, (p, is_hdr)) in targets.iter().enumerate() {
                    let fp = Path::new(p);
                    if fp.is_file() {
                        let key = format!(
                            "{}|{}|{}",
                            fp.to_string_lossy(),
                            256,
                            fs::metadata(fp).map(|m| m.len()).unwrap_or(0)
                        );
                        let thumb_path = bridge_home_dir()
                            .join("thumbs")
                            .join(format!("{}_256_v5.webp", fnv1a_hex(&key)));
                        if !thumb_path.is_file() {
                            let _ = generate_cached_webp(fp, &thumb_path, 256, *is_hdr);
                        }
                    }
                    if idx % 5 == 0 || idx + 1 == total {
                        update_job(|j| {
                            j.processed = idx + 1;
                            j.detail = format!("{} / {} thumbnails", idx + 1, total);
                        });
                    }
                }

                update_job(|j| {
                    j.active = false;
                    j.phase = "done".to_string();
                    j.label = format!("{} ready", name);
                    j.detail = format!("{} assets indexed", total);
                    j.processed = total;
                    j.total = total;
                    j.status = "done".to_string();
                });
            }
            Err(e) => {
                update_job(|j| {
                    j.active = false;
                    j.phase = "error".to_string();
                    j.label = format!("Scan failed: {}", name);
                    j.detail = e.to_string();
                    j.status = "error".to_string();
                });
            }
        }
    });
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn fnv1a_hex(s: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", hash)
}

struct ThumbSlotGuard;

impl Drop for ThumbSlotGuard {
    fn drop(&mut self) {
        THUMB_ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

fn acquire_thumb_slot() -> ThumbSlotGuard {
    loop {
        let cur = THUMB_ACTIVE.load(Ordering::Acquire);
        if cur < 4
            && THUMB_ACTIVE
                .compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            return ThumbSlotGuard;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn finalize_temp_webp(tmp_dest: &Path, dest: &Path) -> bool {
    if !tmp_dest.is_file() {
        return false;
    }
    if fs::rename(tmp_dest, dest).is_ok() || dest.is_file() {
        let _ = fs::remove_file(tmp_dest);
        return true;
    }
    let _ = fs::remove_file(tmp_dest);
    false
}

/// Pure-Rust `image`-crate WebP thumbnail fallback when `magick` and `ffmpeg` are unavailable or fail.
pub fn generate_webp_with_rust_fallback(src: &Path, dest: &Path, max_dim: u32, is_hdr: bool) -> bool {
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(img) = image::open(src) else {
        return false;
    };
    let max_dim = max_dim.max(1);
    let resized = if img.width() > max_dim || img.height() > max_dim {
        img.thumbnail(max_dim, max_dim)
    } else {
        img
    };
    let dyn_out = if is_hdr {
        let rgb32f = resized.to_rgb32f();
        let (w, h) = rgb32f.dimensions();
        let mut out = image::RgbImage::new(w, h);
        for (x, y, px) in rgb32f.enumerate_pixels() {
            let tm = |c: f32| -> u8 {
                let c = c.max(0.0);
                let mapped = c / (1.0 + c);
                let srgb = mapped.powf(1.0 / 2.2).clamp(0.0, 1.0);
                (srgb * 255.0).round() as u8
            };
            out.put_pixel(x, y, image::Rgb([tm(px[0]), tm(px[1]), tm(px[2])]));
        }
        image::DynamicImage::ImageRgb8(out)
    } else {
        resized
    };
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dest = dest.with_extension(format!("{}.{}.tmp.webp", std::process::id(), seq));
    if dyn_out
        .save_with_format(&tmp_dest, image::ImageFormat::WebP)
        .is_ok()
    {
        return finalize_temp_webp(&tmp_dest, dest);
    }
    let _ = fs::remove_file(&tmp_dest);
    false
}

fn generate_cached_webp(src: &Path, dest: &Path, max_dim: u32, is_hdr: bool) -> bool {
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _slot = acquire_thumb_slot();
    let resize_arg = format!("{}x{}>", max_dim, max_dim);
    let src_str = src.to_string_lossy().to_string();
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dest = dest.with_extension(format!("{}.{}.tmp.webp", std::process::id(), seq));
    let tmp_dest_str = tmp_dest.to_string_lossy().to_string();

    let is_custom = src_str.contains("custom_previews");
    let mut args = vec![src_str.as_str(), "-auto-orient"];
    if is_hdr {
        args.extend_from_slice(&["-colorspace", "sRGB", "-gamma", "1.4"]);
    }
    args.extend_from_slice(&["-thumbnail", &resize_arg]);
    if !is_custom && !is_hdr {
        args.extend_from_slice(&[
            "-channel",
            "A",
            "-morphology",
            "Erode",
            "Disk:2",
            "-blur",
            "0x0.7",
            "-level",
            "20%,100%",
            "+channel",
            "-background",
            "#0c0d10",
            "-alpha",
            "remove",
            "-alpha",
            "off",
        ]);
    }
    args.extend_from_slice(&["-quality", "88", &tmp_dest_str]);

    let ok = Command::new("magick")
        .args(&args)
        .output()
        .map(|o| o.status.success() && finalize_temp_webp(&tmp_dest, dest))
        .unwrap_or(false);

    if ok {
        return true;
    }
    let _ = fs::remove_file(&tmp_dest);

    let vf = format!(
        "scale='min({},iw)':'min({},ih)':force_original_aspect_ratio=decrease",
        max_dim, max_dim
    );
    let ffmpeg_ok = Command::new("ffmpeg")
        .args(["-y", "-i", &src_str, "-vf", &vf, "-frames:v", "1", &tmp_dest_str])
        .output()
        .map(|o| o.status.success() && finalize_temp_webp(&tmp_dest, dest))
        .unwrap_or(false);

    if ffmpeg_ok {
        return true;
    }
    let _ = fs::remove_file(&tmp_dest);

    generate_webp_with_rust_fallback(src, dest, max_dim, is_hdr)
}

/// Check if `file_path` resides under `~/.asset_bridge/` or a registered library source root.
/// Uses an in-memory mtime+size-cached lookup of `library_path` to avoid re-parsing large JSON per request.
pub fn is_allowed_asset_path_for(file_path: &Path, library_path: &Path) -> bool {
    if file_path.as_os_str().is_empty() {
        return false;
    }
    let canon = match fs::canonicalize(file_path) {
        Ok(c) => c,
        Err(_) => {
            if file_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return false;
            }
            let mut cur = file_path.parent();
            let mut ancestor_canon = None;
            while let Some(p) = cur {
                if p.as_os_str().is_empty() {
                    break;
                }
                if let Ok(c) = fs::canonicalize(p) {
                    ancestor_canon = Some(c);
                    break;
                }
                cur = p.parent();
            }
            match ancestor_canon {
                Some(c) => c,
                None => return false,
            }
        }
    };

    if let Ok(home_canon) = fs::canonicalize(bridge_home_dir())
        && canon.starts_with(&home_canon)
    {
        return true;
    }

    let roots = get_cached_source_roots(library_path);
    roots.iter().any(|src_canon| canon.starts_with(src_canon))
}

fn send_cached_response(
    stream: &mut TcpStream,
    content_type: &str,
    body: &[u8],
    cors_origin: &str,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: public, max-age=31536000, immutable\r\nAccess-Control-Allow-Origin: {cors_origin}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn serve_asset_image(
    stream: &mut TcpStream,
    file_path: &Path,
    is_thumb: bool,
    cors_origin: &str,
) -> std::io::Result<()> {
    if !file_path.is_file() {
        return send_response(stream, "404 Not Found", "text/plain", b"Image not found", cors_origin);
    }
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    let media_mime = match ext.as_str() {
        "wav" => Some("audio/wav"),
        "mp3" => Some("audio/mpeg"),
        "ogg" => Some("audio/ogg"),
        "flac" => Some("audio/flac"),
        "aiff" | "aif" => Some("audio/aiff"),
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        _ => None,
    };
    if let Some(mime) = media_mime {
        let bytes = fs::read(file_path)?;
        return send_cached_response(stream, mime, &bytes, cors_origin);
    }

    let is_hdr = matches!(ext.as_str(), "exr" | "hdr");
    let needs_transcode = matches!(ext.as_str(), "tif" | "tiff" | "exr" | "hdr" | "tga");
    let native_mime = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        _ => None,
    };

    if is_thumb || needs_transcode {
        let max_dim = if is_thumb { 256 } else { 1280 };
        let key = format!(
            "{}|{}|{}",
            file_path.to_string_lossy(),
            max_dim,
            fs::metadata(file_path).map(|m| m.len()).unwrap_or(0)
        );
        let thumb_path = bridge_home_dir()
            .join("thumbs")
            .join(format!("{}_{}_v5.webp", fnv1a_hex(&key), max_dim));

        if !thumb_path.is_file() {
            let _ = generate_cached_webp(file_path, &thumb_path, max_dim, is_hdr);
        }
        if thumb_path.is_file()
            && let Ok(bytes) = fs::read(&thumb_path)
        {
            return send_cached_response(stream, "image/webp", &bytes, cors_origin);
        }
    }

    if let Some(mime) = native_mime {
        let bytes = fs::read(file_path)?;
        return send_cached_response(stream, mime, &bytes, cors_origin);
    }

    send_response(
        stream,
        "403 Forbidden",
        "text/plain",
        b"Unsupported preview format",
        cors_origin,
    )
}

fn serve_asset_mesh(
    stream: &mut TcpStream,
    file_path: &Path,
    cors_origin: &str,
) -> std::io::Result<()> {
    if !file_path.is_file() {
        return send_response(stream, "404 Not Found", "text/plain", b"Mesh not found", cors_origin);
    }
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "obj" => "text/plain; charset=utf-8",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "stl" => "model/stl",
        "bin" => "application/octet-stream",
        _ => {
            return send_response(
                stream,
                "403 Forbidden",
                "text/plain",
                b"Unsupported mesh preview format",
                cors_origin,
            )
        }
    };
    let bytes = fs::read(file_path)?;
    send_cached_response(stream, mime, &bytes, cors_origin)
}

fn serve_static(
    stream: &mut TcpStream,
    dist_dir: &Path,
    req_path: &str,
    cors_origin: &str,
) -> std::io::Result<()> {
    let rel = req_path.trim_start_matches('/');
    let candidate = if rel.is_empty() {
        dist_dir.join("index.html")
    } else {
        dist_dir.join(rel)
    };
    let canon_dist = fs::canonicalize(dist_dir).unwrap_or_else(|_| dist_dir.to_path_buf());
    let target = match fs::canonicalize(&candidate) {
        Ok(c) if c.starts_with(&canon_dist) && c.is_file() => c,
        _ => dist_dir.join("index.html"),
    };
    if !target.is_file() {
        return send_response(
            stream,
            "404 Not Found",
            "text/plain",
            b"UI not built. Run `npm run build` in gui/.",
            cors_origin,
        );
    }
    let bytes = fs::read(&target)?;
    let mime = match target.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "json" => "application/json",
        _ => "application/octet-stream",
    };
    send_response(stream, "200 OK", mime, &bytes, cors_origin)
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(url_decode(v));
        }
    }
    None
}

/// Percent-decode a URL query value while preserving literal `+` characters.
pub fn url_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn send_json<T: serde::Serialize>(
    stream: &mut TcpStream,
    status: &str,
    value: &T,
    cors_origin: &str,
) -> std::io::Result<()> {
    let json = serde_json::to_vec(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    send_response(stream, status, "application/json", &json, cors_origin)
}

fn send_error(stream: &mut TcpStream, msg: &str, cors_origin: &str) -> std::io::Result<()> {
    send_json(
        stream,
        "400 Bad Request",
        &serde_json::json!({ "error": msg }),
        cors_origin,
    )
}

fn send_read_only_forbidden(stream: &mut TcpStream, cors_origin: &str) -> std::io::Result<()> {
    send_json(
        stream,
        "403 Forbidden",
        &serde_json::json!({ "error": "Library is in read-only studio mode" }),
        cors_origin,
    )
}

fn send_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    cors_origin: &str,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: {cors_origin}\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

const GITHUB_RELEASES_URL: &str =
    "https://api.github.com/repos/Medtahersebri/asset-bridge/releases?per_page=5";

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
struct UpdateCheckResponse {
    current_version: String,
    latest_version: Option<String>,
    update_available: bool,
    release_url: Option<String>,
    release_name: Option<String>,
    published_at: Option<String>,
    notes: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize, Debug)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => compare_prerelease(a, b),
        }
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut a_parts = a.split('.');
    let mut b_parts = b.split('.');
    loop {
        match (a_parts.next(), b_parts.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ap), Some(bp)) => {
                let ord = match (ap.parse::<u64>(), bp.parse::<u64>()) {
                    (Ok(an), Ok(bn)) => an.cmp(&bn),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => ap.cmp(bp),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn parse_semver_tag(tag: &str) -> Option<SemVer> {
    let trimmed = tag.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
        Some((c, _)) => (c, None),
        None => (without_build, None),
    };
    let mut nums = core.split('.');
    let major = nums.next()?.parse::<u64>().ok()?;
    let minor = nums.next()?.parse::<u64>().ok()?;
    let patch = match nums.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if nums.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver_tag(current), parse_semver_tag(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn fetch_github_releases_json() -> Result<String, String> {
    let curl_bins: &[&str] = if cfg!(target_os = "windows") {
        &["curl.exe", "curl"]
    } else {
        &["curl"]
    };

    let mut last_err = String::from("curl not available");
    for bin in curl_bins {
        match Command::new(bin)
            .args([
                "-fsSL",
                "--max-time",
                "5",
                "-H",
                "User-Agent: AssetBridge",
                "-H",
                "Accept: application/vnd.github+json",
                GITHUB_RELEASES_URL,
            ])
            .output()
        {
            Ok(out) if out.status.success() => {
                return String::from_utf8(out.stdout)
                    .map_err(|e| format!("Invalid UTF-8 in GitHub response: {e}"));
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                last_err = if stderr.is_empty() {
                    format!("GitHub request failed with status {}", out.status)
                } else {
                    stderr
                };
            }
            Err(e) => {
                last_err = format!("Failed to run {bin}: {e}");
            }
        }
    }
    Err(last_err)
}

fn parse_github_releases_json(raw: &str, current_version: &str) -> UpdateCheckResponse {
    let releases: Vec<GithubRelease> = match serde_json::from_str(raw) {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckResponse {
                current_version: current_version.to_string(),
                latest_version: None,
                update_available: false,
                release_url: None,
                release_name: None,
                published_at: None,
                notes: None,
                error: Some(format!("Failed to parse GitHub releases JSON: {e}")),
            };
        }
    };

    let Some(newest) = releases.into_iter().find(|r| !r.draft) else {
        return UpdateCheckResponse {
            current_version: current_version.to_string(),
            latest_version: None,
            update_available: false,
            release_url: None,
            release_name: None,
            published_at: None,
            notes: None,
            error: None,
        };
    };

    let update_available = is_newer_version(current_version, &newest.tag_name);
    let release_name = newest
        .name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| Some(newest.tag_name.clone()));

    UpdateCheckResponse {
        current_version: current_version.to_string(),
        latest_version: Some(newest.tag_name),
        update_available,
        release_url: newest.html_url,
        release_name,
        published_at: newest.published_at,
        notes: newest.body,
        error: None,
    }
}

fn check_for_updates() -> UpdateCheckResponse {
    let current_version = env!("CARGO_PKG_VERSION");
    match fetch_github_releases_json() {
        Ok(raw) => parse_github_releases_json(&raw, current_version),
        Err(err) => UpdateCheckResponse {
            current_version: current_version.to_string(),
            latest_version: None,
            update_available: false,
            release_url: None,
            release_name: None,
            published_at: None,
            notes: None,
            error: Some(err),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_tag_parsing_and_comparison() {
        assert!(is_newer_version("0.1.1", "0.1.2"));
        assert!(is_newer_version("0.1.1", "v0.1.2"));
        assert!(is_newer_version("0.1.1", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "v0.1.1"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.0", "v1.1.0"));
        assert!(is_newer_version("1.0.0", "v2.0.0"));

        // Pre-release handling
        assert!(is_newer_version("1.0.0", "v1.0.1-beta.1"));
        assert!(!is_newer_version("1.0.0", "v1.0.0-rc.1"));
        assert!(is_newer_version("1.0.0-rc.1", "v1.0.0"));
        assert!(is_newer_version("1.0.0-alpha.1", "v1.0.0-alpha.2"));
        assert!(is_newer_version("1.0.0-alpha.1", "v1.0.0-beta.1"));

        // Invalid tags never report an update
        assert!(!is_newer_version("1.0.0", "not-a-version"));
        assert!(!is_newer_version("invalid", "1.0.0"));
    }

    #[test]
    fn github_releases_parsing_handles_prerelease_and_drafts() {
        let json = r#"[
            {
                "tag_name": "v1.2.0-draft",
                "name": "Draft",
                "html_url": "https://example.com/draft",
                "draft": true
            },
            {
                "tag_name": "v1.1.0-rc.1",
                "name": "Asset Bridge 1.1.0 RC1",
                "html_url": "https://github.com/Medtahersebri/asset-bridge/releases/tag/v1.1.0-rc.1",
                "published_at": "2026-01-02T00:00:00Z",
                "body": "Release notes here",
                "draft": false
            }
        ]"#;

        let res = parse_github_releases_json(json, "1.0.0");
        assert!(res.error.is_none());
        assert_eq!(res.current_version, "1.0.0");
        assert_eq!(res.latest_version.as_deref(), Some("v1.1.0-rc.1"));
        assert!(res.update_available);
        assert_eq!(
            res.release_url.as_deref(),
            Some("https://github.com/Medtahersebri/asset-bridge/releases/tag/v1.1.0-rc.1")
        );
        assert_eq!(res.release_name.as_deref(), Some("Asset Bridge 1.1.0 RC1"));
        assert_eq!(res.published_at.as_deref(), Some("2026-01-02T00:00:00Z"));
        assert_eq!(res.notes.as_deref(), Some("Release notes here"));

        let older = parse_github_releases_json(json, "1.1.0");
        assert!(!older.update_available);
    }

    #[test]
    fn github_releases_parsing_handles_invalid_json_gracefully() {
        let res = parse_github_releases_json("not json", "1.0.0");
        assert!(!res.update_available);
        assert!(res.error.is_some());
    }
}
