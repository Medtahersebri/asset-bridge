use asset_bridge::classifier::{is_likely_artist_asset_3tier, probe_image_header};
use asset_bridge::library::{save_library, LibrarySource, LibraryStore};
use asset_bridge::server::{
    generate_webp_with_rust_fallback, invalidate_source_roots_cache, is_allowed_asset_path_for,
    serve_listener, url_decode,
};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ab_m4_{}_{}_{}",
            prefix,
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn send_raw_http(port: u16, req: &str) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to test server");
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();

    let split_idx = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("valid HTTP response");
    let header_str = String::from_utf8_lossy(&raw[..split_idx]).to_string();
    let body = raw[split_idx + 4..].to_vec();
    let status_line = header_str.lines().next().unwrap_or("");
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status_code, header_str, body)
}

fn spawn_test_server(lib_path: &Path, dist_dir: &Path) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = listener.local_addr().unwrap().port();
    let dist = dist_dir.to_path_buf();
    let lib = lib_path.to_path_buf();
    let tm = PathBuf::from("material-types.yaml");
    std::thread::spawn(move || {
        let _ = serve_listener(listener, dist, lib, tm);
    });
    port
}

fn make_flat_ui_png(path: &Path) {
    let mut ui = image::RgbImage::from_pixel(320, 180, image::Rgb([24, 26, 30]));
    for y in 20..150 {
        for x in 40..280 {
            if y % 24 < 6 {
                ui.put_pixel(x, y, image::Rgb([190, 195, 205]));
            }
        }
    }
    ui.save(path).unwrap();
}

#[test]
fn test_classifier_3tier_token_boundaries() {
    let tmp = TempDirGuard::new("classifier_tokens");
    let ui_hollywood = tmp.path().join("hollywood.png");
    let ui_milestone = tmp.path().join("milestone.png");
    let ui_wood = tmp.path().join("oak_wood_01.png");
    let ui_base_color = tmp.path().join("brick_base_color.png");

    make_flat_ui_png(&ui_hollywood);
    make_flat_ui_png(&ui_milestone);
    make_flat_ui_png(&ui_wood);
    make_flat_ui_png(&ui_base_color);

    let hdr_h = probe_image_header(&ui_hollywood);
    let (keep_h, reason_h) =
        is_likely_artist_asset_3tier(&ui_hollywood, "hollywood", "png", hdr_h.as_ref(), false);
    assert!(
        !keep_h,
        "hollywood must not false-match 'wood' and should be rejected by Tier 2"
    );
    assert!(reason_h.is_some());

    let hdr_m = probe_image_header(&ui_milestone);
    let (keep_m, reason_m) =
        is_likely_artist_asset_3tier(&ui_milestone, "milestone", "png", hdr_m.as_ref(), false);
    assert!(
        !keep_m,
        "milestone must not false-match 'stone' and should be rejected by Tier 2"
    );
    assert!(reason_m.is_some());

    let hdr_w = probe_image_header(&ui_wood);
    let (keep_w, _) =
        is_likely_artist_asset_3tier(&ui_wood, "oak_wood_01", "png", hdr_w.as_ref(), false);
    assert!(keep_w, "oak_wood_01 should match token 'wood'");

    let hdr_bc = probe_image_header(&ui_base_color);
    let (keep_bc, _) = is_likely_artist_asset_3tier(
        &ui_base_color,
        "brick_base_color",
        "png",
        hdr_bc.as_ref(),
        false,
    );
    assert!(keep_bc, "brick_base_color should match 'base_color' tokens");
}

#[test]
fn test_url_decode_preserves_plus_and_serves_plus_filename() {
    assert_eq!(
        url_decode("C%3A%2FPlus+HDRI%2FSky%2B01%204K.exr"),
        "C:/Plus+HDRI/Sky+01 4K.exr"
    );

    let tmp = TempDirGuard::new("url_plus");
    let src_dir = tmp.path().join("Plus+Assets");
    let dist_dir = tmp.path().join("dist");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&dist_dir).unwrap();
    fs::write(dist_dir.join("index.html"), "<html>ok</html>").unwrap();

    let img_path = src_dir.join("Sky+Light.png");
    image::RgbImage::from_pixel(16, 16, image::Rgb([120, 180, 220]))
        .save(&img_path)
        .unwrap();

    let lib_path = tmp.path().join("library.json");
    let store = LibraryStore {
        sources: vec![LibrarySource {
            id: "plus_src".to_string(),
            name: "Plus".to_string(),
            path: src_dir.to_string_lossy().replace('\\', "/"),
            tags: vec![],
            item_count: 0,
            last_scanned: "0".to_string(),
            online: true,
        }],
        items: vec![],
    };
    save_library(&lib_path, &store).unwrap();

    let port = spawn_test_server(&lib_path, &dist_dir);
    let encoded = img_path
        .to_string_lossy()
        .replace('\\', "/")
        .replace(':', "%3A")
        .replace('/', "%2F")
        .replace(' ', "%20");
    let req = format!(
        "GET /api/asset-file?path={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        encoded, port
    );
    let (code, headers, body) = send_raw_http(port, &req);
    assert_eq!(code, 200, "headers: {headers}");
    assert!(headers.to_ascii_lowercase().contains("content-type: image/png"));
    assert!(!body.is_empty());
}

#[test]
fn test_server_api_404_dynamic_cors_and_413_payload_limit() {
    let tmp = TempDirGuard::new("server_guards");
    let dist_dir = tmp.path().join("dist");
    fs::create_dir_all(&dist_dir).unwrap();
    fs::write(dist_dir.join("index.html"), "<html>fallback</html>").unwrap();
    let lib_path = tmp.path().join("library.json");
    save_library(&lib_path, &LibraryStore::default()).unwrap();

    let port = spawn_test_server(&lib_path, &dist_dir);

    let health_req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://localhost:{port}\r\nConnection: close\r\n\r\n"
    );
    let (code, headers, body) = send_raw_http(port, &health_req);
    assert_eq!(code, 200);
    assert!(
        headers.contains(&format!("Access-Control-Allow-Origin: http://localhost:{port}")),
        "expected dynamic localhost CORS origin, got:\n{headers}"
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["ok"],
        serde_json::json!(true)
    );

    let missing_api_req = format!(
        "GET /api/nonexistent/route HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let (code_404, headers_404, body_404) = send_raw_http(port, &missing_api_req);
    assert_eq!(code_404, 404, "unknown /api/* route must return 404, not index.html");
    assert!(headers_404.contains("application/json"));
    assert!(headers_404.contains(&format!("Access-Control-Allow-Origin: http://127.0.0.1:{port}")));
    let parsed: serde_json::Value = serde_json::from_slice(&body_404).unwrap();
    assert!(parsed.get("error").is_some());

    let oversized_len = (64 * 1024 * 1024) + 1;
    let huge_req = format!(
        "POST /api/library/update-item HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {oversized_len}\r\nConnection: close\r\n\r\n"
    );
    let (code_413, _, body_413) = send_raw_http(port, &huge_req);
    assert_eq!(code_413, 413);
    let parsed_413: serde_json::Value = serde_json::from_slice(&body_413).unwrap();
    assert!(parsed_413["error"].as_str().unwrap().contains("64 MiB"));
}

#[test]
fn test_server_mesh_stl_gltf_and_traversal_403() {
    let tmp = TempDirGuard::new("mesh_serving");
    let src_dir = tmp.path().join("allowed_src");
    let outside_dir = tmp.path().join("outside_secret");
    let dist_dir = tmp.path().join("dist");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&outside_dir).unwrap();
    fs::create_dir_all(&dist_dir).unwrap();

    let stl_path = src_dir.join("tri.stl");
    fs::write(
        &stl_path,
        "solid tri\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid tri\n",
    )
    .unwrap();
    let gltf_path = src_dir.join("tri.gltf");
    fs::write(&gltf_path, r#"{"asset":{"version":"2.0"}}"#).unwrap();
    let bin_path = src_dir.join("mesh.bin");
    let bin_bytes = [1u8, 2, 3, 4, 5, 6, 7, 8];
    fs::write(&bin_path, bin_bytes).unwrap();
    let exe_path = src_dir.join("bad.exe");
    fs::write(&exe_path, b"MZ").unwrap();
    let secret_mesh = outside_dir.join("secret.obj");
    fs::write(&secret_mesh, "v 0 0 0\n").unwrap();
    let secret_bin = outside_dir.join("secret.bin");
    fs::write(&secret_bin, b"SECRET_BIN").unwrap();

    let lib_path = tmp.path().join("library.json");
    let store = LibraryStore {
        sources: vec![LibrarySource {
            id: "mesh_src".to_string(),
            name: "Meshes".to_string(),
            path: src_dir.to_string_lossy().replace('\\', "/"),
            tags: vec![],
            item_count: 0,
            last_scanned: "0".to_string(),
            online: true,
        }],
        items: vec![],
    };
    save_library(&lib_path, &store).unwrap();
    let port = spawn_test_server(&lib_path, &dist_dir);

    let enc = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "/")
            .replace(':', "%3A")
            .replace('/', "%2F")
    };

    let (code_stl, hdr_stl, body_stl) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            enc(&stl_path)
        ),
    );
    assert_eq!(code_stl, 200);
    assert!(hdr_stl.to_ascii_lowercase().contains("content-type: model/stl"));
    assert!(String::from_utf8_lossy(&body_stl).contains("solid tri"));

    let (code_gltf, hdr_gltf, _) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            enc(&gltf_path)
        ),
    );
    assert_eq!(code_gltf, 200);
    assert!(hdr_gltf.to_ascii_lowercase().contains("content-type: model/gltf+json"));

    let (code_bin, hdr_bin, body_bin) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            enc(&bin_path)
        ),
    );
    assert_eq!(code_bin, 200);
    assert!(hdr_bin.to_ascii_lowercase().contains("content-type: application/octet-stream"));
    assert_eq!(body_bin, bin_bytes);

    let (code_secret_bin, _, _) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            enc(&secret_bin)
        ),
    );
    assert_eq!(code_secret_bin, 403);

    let missing_stl = src_dir.join("missing.stl");
    let (code_missing, _, _) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            enc(&missing_stl)
        ),
    );
    assert_eq!(code_missing, 404);

    let (code_bad_ext, _, _) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            enc(&exe_path)
        ),
    );
    assert_eq!(code_bad_ext, 403);

    let (code_outside, _, _) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            enc(&secret_mesh)
        ),
    );
    assert_eq!(code_outside, 403);

    let traversal_path = format!(
        "{}/../outside_secret/secret.obj",
        src_dir.to_string_lossy().replace('\\', "/")
    );
    let (code_trav, _, _) = send_raw_http(
        port,
        &format!(
            "GET /api/asset-mesh?path={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
            traversal_path.replace(':', "%3A").replace('/', "%2F")
        ),
    );
    assert_eq!(code_trav, 403);
}

#[test]
fn test_cached_source_roots_speed_and_invalidation() {
    let tmp = TempDirGuard::new("cached_roots");
    let root1 = tmp.path().join("root1");
    let root2 = tmp.path().join("root2");
    fs::create_dir_all(&root1).unwrap();
    fs::create_dir_all(&root2).unwrap();
    let file1 = root1.join("a.png");
    let file2 = root2.join("b.png");
    fs::write(&file1, b"png1").unwrap();
    fs::write(&file2, b"png2").unwrap();

    let lib_path = tmp.path().join("library.json");
    let mut store = LibraryStore {
        sources: vec![LibrarySource {
            id: "r1".to_string(),
            name: "R1".to_string(),
            path: root1.to_string_lossy().replace('\\', "/"),
            tags: vec![],
            item_count: 0,
            last_scanned: "0".to_string(),
            online: true,
        }],
        items: vec![],
    };
    save_library(&lib_path, &store).unwrap();
    invalidate_source_roots_cache(&lib_path);

    assert!(is_allowed_asset_path_for(&file1, &lib_path));
    assert!(!is_allowed_asset_path_for(&file2, &lib_path));

    let t0 = Instant::now();
    for _ in 0..300 {
        assert!(is_allowed_asset_path_for(&file1, &lib_path));
    }
    assert!(
        t0.elapsed().as_millis() < 2000,
        "cached source-root lookup took too long: {:?}",
        t0.elapsed()
    );

    store.sources.push(LibrarySource {
        id: "r2".to_string(),
        name: "R2".to_string(),
        path: root2.to_string_lossy().replace('\\', "/"),
        tags: vec![],
        item_count: 0,
        last_scanned: "0".to_string(),
        online: true,
    });
    save_library(&lib_path, &store).unwrap();
    invalidate_source_roots_cache(&lib_path);

    assert!(
        is_allowed_asset_path_for(&file2, &lib_path),
        "cache invalidation should permit newly added source root"
    );
}

#[test]
fn test_generate_webp_with_rust_fallback_sdr_and_hdr() {
    let tmp = TempDirGuard::new("webp_fallback");
    let sdr_src = tmp.path().join("albedo.png");
    let sdr_dest = tmp.path().join("out/albedo_128.webp");
    image::RgbImage::from_fn(300, 150, |x, y| {
        image::Rgb([(x % 255) as u8, (y % 255) as u8, 128])
    })
    .save(&sdr_src)
    .unwrap();

    assert!(generate_webp_with_rust_fallback(&sdr_src, &sdr_dest, 128, false));
    assert!(sdr_dest.is_file());
    let decoded = image::open(&sdr_dest).expect("valid webp output");
    assert!(decoded.width() <= 128 && decoded.height() <= 128);

    let hdr_src = tmp.path().join("sky.hdr");
    let hdr_dest = tmp.path().join("out/sky_128.webp");
    let hdr_img = image::Rgb32FImage::from_pixel(64, 32, image::Rgb([3.5, 1.8, 0.4]));
    image::DynamicImage::ImageRgb32F(hdr_img)
        .save(&hdr_src)
        .unwrap();

    assert!(generate_webp_with_rust_fallback(&hdr_src, &hdr_dest, 128, true));
    assert!(hdr_dest.is_file());
    let decoded_hdr = image::open(&hdr_dest).expect("valid tone-mapped webp output");
    assert!(decoded_hdr.width() == 64 && decoded_hdr.height() == 32);
}

#[test]
fn test_server_watcher_status_and_toggle() {
    let tmp = TempDirGuard::new("watcher_api");
    let dist_dir = tmp.path().join("dist");
    fs::create_dir_all(&dist_dir).unwrap();
    let lib_path = tmp.path().join("library.json");
    save_library(&lib_path, &LibraryStore::default()).unwrap();

    let port = spawn_test_server(&lib_path, &dist_dir);

    let (code_get, _, body_get) = send_raw_http(
        port,
        &format!("GET /api/watcher/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
    );
    assert_eq!(code_get, 200);
    let st: serde_json::Value = serde_json::from_slice(&body_get).unwrap();
    assert_eq!(st["interval_secs"].as_u64(), Some(30));

    let payload = r#"{"enabled":false}"#;
    let (code_post1, _, body_post1) = send_raw_http(
        port,
        &format!(
            "POST /api/watcher/toggle HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        ),
    );
    assert_eq!(code_post1, 200);
    let st1: serde_json::Value = serde_json::from_slice(&body_post1).unwrap();
    assert_eq!(st1["enabled"].as_bool(), Some(false));

    let (code_post2, _, body_post2) = send_raw_http(
        port,
        &format!(
            "POST /api/watcher/toggle HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
    );
    assert_eq!(code_post2, 200);
    let st2: serde_json::Value = serde_json::from_slice(&body_post2).unwrap();
    assert_eq!(st2["enabled"].as_bool(), Some(true));
}
