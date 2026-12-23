#!/usr/bin/env python3
r"""
End-to-end headless Chromium + WebGL2 browser verification for Asset Bridge.

Strictly isolated:
- Never touches d:\AI\assets portal\asset_bridge_library.json, stubs/, or the user's ~/.asset_bridge/.
- Uses an isolated temp directory for USERPROFILE/HOME, --library <temp_lib.json>, and reproducible fixtures.
"""

from __future__ import annotations

import json
import os
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zlib
from pathlib import Path

from playwright.sync_api import sync_playwright

REPO_ROOT = Path(__file__).resolve().parent.parent


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def make_png_bytes(width: int, height: int, pixel_fn) -> bytes:
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # filter type 0
        for x in range(width):
            r, g, b, a = pixel_fn(x, y)
            raw.extend((r & 0xFF, g & 0xFF, b & 0xFF, a & 0xFF))

    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", idat)
        + chunk(b"IEND", b"")
    )


def write_png(path: Path, width: int, height: int, pixel_fn) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(make_png_bytes(width, height, pixel_fn))


def write_hdr(path: Path, width: int = 64, height: int = 32) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    header = f"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n".encode("ascii")
    pixels = bytearray()
    for y in range(height):
        t = y / max(1, height - 1)
        for x in range(width):
            u = x / max(1, width - 1)
            # Keep r != 2 or g != 2 so standard Radiance reader treats scanlines as raw RGBE
            r = int(110 + 100 * (1.0 - t))
            g = int(140 + 70 * (1.0 - t))
            b = int(170 + 60 * u)
            e = 128
            pixels.extend((r, g, b, e))
    path.write_bytes(header + bytes(pixels))


def write_obj_cube(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    obj = "\n".join([
        "o TestCrate",
        "v -0.5 -0.5 -0.5",
        "v  0.5 -0.5 -0.5",
        "v  0.5  0.5 -0.5",
        "v -0.5  0.5 -0.5",
        "v -0.5 -0.5  0.5",
        "v  0.5 -0.5  0.5",
        "v  0.5  0.5  0.5",
        "v -0.5  0.5  0.5",
        "f 1 2 3", "f 1 3 4",
        "f 5 7 6", "f 5 8 7",
        "f 1 5 6", "f 1 6 2",
        "f 2 6 7", "f 2 7 3",
        "f 3 7 8", "f 3 8 4",
        "f 4 8 5", "f 4 5 1",
    ])
    path.write_text(obj + "\n", encoding="utf-8")


def write_stl_prism(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tris = [
        ((0, 0, -1), ((0, 0, 0), (1, 0, 0), (0, 1, 0))),
        ((0, -1, 0), ((0, 0, 0), (0, 0, 1), (1, 0, 0))),
        ((-1, 0, 0), ((0, 0, 0), (0, 1, 0), (0, 0, 1))),
        ((1, 1, 1), ((1, 0, 0), (0, 0, 1), (0, 1, 0))),
    ]
    lines = ["solid prism"]
    for n, (a, b, c) in tris:
        lines.append(f"  facet normal {n[0]} {n[1]} {n[2]}")
        lines.append("    outer loop")
        for v in (a, b, c):
            lines.append(f"      vertex {v[0]} {v[1]} {v[2]}")
        lines.append("    endloop")
        lines.append("  endfacet")
    lines.append("endsolid prism")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def build_pyramid_gltf_and_glb() -> tuple[dict, bytes]:
    positions = [
        -0.5, 0.0, -0.5,
         0.5, 0.0, -0.5,
         0.5, 0.0,  0.5,
        -0.5, 0.0,  0.5,
         0.0, 0.9,  0.0,
    ]
    normals = [
        -0.4, 0.3, -0.4,
         0.4, 0.3, -0.4,
         0.4, 0.3,  0.4,
        -0.4, 0.3,  0.4,
         0.0, 1.0,  0.0,
    ]
    indices = [
        0, 2, 1,  0, 3, 2,
        0, 1, 4,  1, 2, 4,
        2, 3, 4,  3, 0, 4,
    ]
    pos_bytes = struct.pack("<" + "f" * len(positions), *positions)
    norm_bytes = struct.pack("<" + "f" * len(normals), *normals)
    idx_bytes = struct.pack("<" + "H" * len(indices), *indices)
    bin_blob = pos_bytes + norm_bytes + idx_bytes
    while len(bin_blob) % 4 != 0:
        bin_blob += b"\x00"

    gltf = {
        "asset": {"version": "2.0", "generator": "asset-bridge-e2e"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": "TestMesh"}],
        "meshes": [{
            "primitives": [{
                "attributes": {"POSITION": 0, "NORMAL": 1},
                "indices": 2,
            }]
        }],
        "buffers": [{"byteLength": len(bin_blob)}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": len(pos_bytes), "target": 34962},
            {"buffer": 0, "byteOffset": len(pos_bytes), "byteLength": len(norm_bytes), "target": 34962},
            {"buffer": 0, "byteOffset": len(pos_bytes) + len(norm_bytes), "byteLength": len(idx_bytes), "target": 34963},
        ],
        "accessors": [
            {
                "bufferView": 0, "componentType": 5126, "count": 5, "type": "VEC3",
                "min": [-0.5, 0.0, -0.5], "max": [0.5, 0.9, 0.5],
            },
            {"bufferView": 1, "componentType": 5126, "count": 5, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5123, "count": len(indices), "type": "SCALAR"},
        ],
    }
    return gltf, bin_blob


def write_gltf_and_glb(gltf_path: Path, glb_path: Path) -> None:
    gltf, bin_blob = build_pyramid_gltf_and_glb()
    bin_path = gltf_path.with_suffix(".bin")
    gltf_external = json.loads(json.dumps(gltf))
    gltf_external["buffers"][0]["uri"] = bin_path.name
    gltf_path.parent.mkdir(parents=True, exist_ok=True)
    bin_path.write_bytes(bin_blob)
    gltf_path.write_text(json.dumps(gltf_external, indent=2), encoding="utf-8")

    json_bytes = json.dumps(gltf, separators=(",", ":")).encode("utf-8")
    while len(json_bytes) % 4 != 0:
        json_bytes += b" "
    total_len = 12 + 8 + len(json_bytes) + 8 + len(bin_blob)
    glb = (
        struct.pack("<III", 0x46546C67, 2, total_len)
        + struct.pack("<II", len(json_bytes), 0x4E4F534A)
        + json_bytes
        + struct.pack("<II", len(bin_blob), 0x004E4942)
        + bin_blob
    )
    glb_path.write_bytes(glb)


def create_fixtures(fixtures_dir: Path) -> None:
    # 1. PBR Material with _dx normal + uniform roughness & metallic
    mat_dir = fixtures_dir / "Materials" / "Wood_Oak_DX"
    write_png(mat_dir / "Wood_Oak_DX_BaseColor.png", 128, 128, lambda x, y: (
        140 + ((x * 3 + y) % 50), 90 + ((x + y) % 30), 50, 255
    ))
    write_png(mat_dir / "Wood_Oak_DX_Normal_DX.png", 128, 128, lambda x, y: (
        128 + (15 if (x // 16) % 2 == 0 else -15),
        128 + (15 if (y // 16) % 2 == 0 else -15),
        250,
        255,
    ))
    write_png(mat_dir / "Wood_Oak_DX_Roughness.png", 64, 64, lambda _x, _y: (180, 180, 180, 255))
    write_png(mat_dir / "Wood_Oak_DX_Metallic.png", 64, 64, lambda _x, _y: (0, 0, 0, 255))

    # 2. Resolution variants to test Group 4K/8K toggle
    var4 = fixtures_dir / "Variants" / "Brick_Wall_4K"
    var2 = fixtures_dir / "Variants" / "Brick_Wall_2K"
    write_png(var4 / "Brick_Wall_4K_BaseColor.png", 64, 64, lambda x, y: (170, 75, 60, 255))
    write_png(var2 / "Brick_Wall_2K_BaseColor.png", 64, 64, lambda x, y: (165, 70, 55, 255))

    # 3. 3D Models (.obj, .glb, .gltf, .stl)
    models_dir = fixtures_dir / "Models"
    write_obj_cube(models_dir / "prop_crate.obj")
    write_stl_prism(models_dir / "prop_prism.stl")
    write_gltf_and_glb(models_dir / "prop_pyramid.gltf", models_dir / "prop_box.glb")

    # 4. HDRI Skybox
    write_hdr(fixtures_dir / "HDRIs" / "Studio_Sky_2K.hdr", 64, 32)

    # 5. Substance (.sbs)
    sbs_dir = fixtures_dir / "Substance"
    sbs_dir.mkdir(parents=True, exist_ok=True)
    sample_sbs = Path(r"C:\Program Files\Adobe\Adobe Substance 3D Designer\resources\packages\materials\pbr\bricks_001.sbs")
    if sample_sbs.is_file():
        shutil.copy2(sample_sbs, sbs_dir / "bricks_001.sbs")
    else:
        (sbs_dir / "procedural_copper.sbs").write_text(
            '<?xml version="1.0" encoding="UTF-8"?>\n'
            '<package><content><graph><identifier v="procedural_copper"/>'
            '<graphOutputs><graphoutput><identifier v="basecolor"/></graphoutput></graphOutputs>'
            '</graph></content></package>\n',
            encoding="utf-8",
        )

    # 6. Unreal Pack (.uproject + .uasset with embedded PNG preview)
    ue_dir = fixtures_dir / "UnrealPacks" / "DemoPack"
    (ue_dir / "Content" / "Props").mkdir(parents=True, exist_ok=True)
    (ue_dir / "DemoPack.uproject").write_text(
        json.dumps({"FileVersion": 3, "EngineAssociation": "5.8", "Category": "Props"}),
        encoding="utf-8",
    )
    embedded_png = make_png_bytes(32, 32, lambda x, y: (40, 140 + (x % 60), 220, 255))
    (ue_dir / "Content" / "Props" / "SM_TestCrate.uasset").write_bytes(
        b"UASSET_HEADER_FIXTURE\x00\x00" + embedded_png + b"\x00\x00END"
    )


def resolve_server_binary() -> Path:
    env_bin = os.environ.get("ASSET_BRIDGE_BIN")
    if env_bin and Path(env_bin).is_file():
        return Path(env_bin)
    for rel in ("target/debug/asset_bridge.exe", "target/release/asset_bridge.exe"):
        cand = REPO_ROOT / rel
        if cand.is_file():
            return cand
    raise FileNotFoundError(
        "Could not find target/debug/asset_bridge.exe or target/release/asset_bridge.exe. Run `cargo build` first."
    )


def http_json(url: str, payload: dict | None = None) -> dict | list:
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {"Content-Type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read().decode("utf-8"))


def wait_for_health(base_url: str, timeout_s: float = 20.0) -> None:
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        try:
            res = http_json(f"{base_url}/api/health")
            if isinstance(res, dict) and res.get("ok") is True:
                return
        except (urllib.error.URLError, ConnectionError, TimeoutError, json.JSONDecodeError):
            pass
        time.sleep(0.2)
    raise RuntimeError(f"Server did not become healthy at {base_url}")


def assert_canvas_rendered(page, timeout_ms: int = 12000) -> None:
    canvas = page.locator("aside canvas").first
    canvas.wait_for(state="visible", timeout=timeout_ms)
    # Wait until WebGL2 canvas has non-zero dimensions and no loading overlay remains
    deadline = time.time() + (timeout_ms / 1000.0)
    last_info = None
    while time.time() < deadline:
        info = page.evaluate("""() => {
            const canvas = document.querySelector('aside canvas');
            if (!canvas) return { ok: false, reason: 'no canvas' };
            const aside = canvas.closest('aside');
            const text = aside ? (aside.innerText || '') : '';
            if (text.includes('Loading 3D mesh...') || text.includes('Rendering PBR...') || text.includes('Loading 360')) {
                return { ok: false, reason: 'still loading: ' + text.slice(0, 120) };
            }
            if (text.includes('Failed to load') || text.includes('3D preview available for') || text.includes('WebGL')) {
                return { ok: false, reason: 'error overlay: ' + text.slice(0, 160) };
            }
            const rect = canvas.getBoundingClientRect();
            const gl = canvas.getContext('webgl2');
            return {
                ok: rect.width > 50 && rect.height > 50 && canvas.width > 0 && canvas.height > 0 && !!gl,
                w: canvas.width,
                h: canvas.height,
                rw: rect.width,
                rh: rect.height,
                hasGl: !!gl,
            };
        }""")
        last_info = info
        if info.get("ok"):
            return
        if "error overlay:" in str(info.get("reason", "")):
            raise AssertionError(f"WebGL preview showed error overlay: {info}")
        time.sleep(0.2)
    raise AssertionError(f"Timed out waiting for WebGL2 canvas to finish rendering: {last_info}")


def main() -> int:
    dist_dir = REPO_ROOT / "gui" / "dist"
    if not (dist_dir / "index.html").is_file():
        raise FileNotFoundError(f"Built GUI missing at {dist_dir}. Run `npm --prefix gui run build` first.")

    server_bin = resolve_server_binary()
    port = find_free_port()
    base_url = f"http://127.0.0.1:{port}"

    with tempfile.TemporaryDirectory(prefix="ab_ui_e2e_") as tmp_str:
        tmp_dir = Path(tmp_str)
        user_home = tmp_dir / "user_home"
        user_home.mkdir(parents=True, exist_ok=True)
        fixtures_dir = tmp_dir / "fixtures"
        create_fixtures(fixtures_dir)
        temp_lib = tmp_dir / "temp_library.json"

        env = os.environ.copy()
        env["USERPROFILE"] = str(user_home)
        env["HOME"] = str(user_home)
        env["APPDATA"] = str(user_home / "AppData" / "Roaming")

        proc = subprocess.Popen(
            [
                str(server_bin),
                "serve",
                "--port",
                str(port),
                "--dist",
                str(dist_dir),
                "--library",
                str(temp_lib),
                "--type-map",
                str(REPO_ROOT / "material-types.yaml"),
            ],
            cwd=str(REPO_ROOT),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

        try:
            wait_for_health(base_url)

            # Seed temp_library.json via HTTP API scan
            http_json(
                f"{base_url}/api/library/add",
                {"name": "E2E Fixtures", "path": str(fixtures_dir), "tags": ["e2e"]},
            )
            deadline = time.time() + 45.0
            while time.time() < deadline:
                job = http_json(f"{base_url}/api/library/job")
                if not job.get("active"):
                    assert job.get("phase") == "done", f"Scan job failed: {job}"
                    break
                time.sleep(0.2)
            else:
                raise RuntimeError("Timed out waiting for library scan job")

            lib = http_json(f"{base_url}/api/library")
            items = lib["items"]
            names = {it["name"]: it for it in items}
            for required in ("Wood_Oak_DX", "prop_crate", "prop_box", "prop_pyramid", "prop_prism", "Studio_Sky_2K", "SM_TestCrate"):
                assert required in names, f"Expected fixture '{required}' in scanned items: {sorted(names.keys())}"

            # Analyze uniform maps on Wood_Oak_DX so Inspector displays Constant badge
            oak_updated = http_json(
                f"{base_url}/api/library/analyze-uniform",
                {"id": names["Wood_Oak_DX"]["id"]},
            )
            assert "METALLIC" in oak_updated.get("uniform_maps", {}), f"Expected METALLIC uniform map: {oak_updated}"

            # Verify Unreal pack metadata extracted from DemoPack.uproject
            assert names["SM_TestCrate"].get("engine_version") == "5.8", names["SM_TestCrate"]

            # Run headless Chromium Playwright E2E
            console_errors: list[str] = []
            page_errors: list[str] = []
            bad_responses: list[str] = []

            with sync_playwright() as p:
                browser = p.chromium.launch(
                    headless=True,
                    args=[
                        "--use-gl=angle",
                        "--use-angle=swiftshader",
                        "--enable-webgl",
                        "--ignore-gpu-blocklist",
                    ],
                )
                context = browser.new_context(viewport={"width": 1440, "height": 900})
                page = context.new_page()

                def on_console(msg):
                    if msg.type == "error":
                        console_errors.append(msg.text)

                def on_pageerror(err):
                    page_errors.append(str(err))

                def on_response(resp):
                    if resp.status >= 400:
                        bad_responses.append(f"{resp.status} {resp.url}")

                page.on("console", on_console)
                page.on("pageerror", on_pageerror)
                page.on("response", on_response)

                page.goto(base_url, wait_until="networkidle")
                page.get_by_text("E2E Fixtures", exact=True).wait_for(timeout=10000)

                # 1. Group 4K/8K toggle changes displayed item count
                count_badge = page.locator("header span", has_text="assets").first
                grouped_text = count_badge.inner_text()
                page.get_by_role("button", name="Group 4K/8K").click()
                ungrouped_text = count_badge.inner_text()
                assert grouped_text != ungrouped_text, f"Group 4K/8K toggle should change count ({grouped_text} vs {ungrouped_text})"
                page.get_by_role("button", name="Group 4K/8K").click()

                # 2. Search & Clear filter
                search_box = page.get_by_placeholder("Search assets, tags, categories...")
                search_box.fill("Wood_Oak_DX")
                page.get_by_text("Wood_Oak_DX", exact=True).wait_for(timeout=5000)
                page.locator("header").get_by_role("button", name="Clear").click()

                # 3. MaterialPreview3D WebGL2 + Constant scalar badge
                inspector = page.locator("aside").filter(has=page.get_by_role("button", name="Close inspector"))
                page.get_by_text("Wood_Oak_DX", exact=True).first.click()
                inspector.get_by_text("Constant 0.00").wait_for(timeout=5000)
                inspector.get_by_role("button", name="3D", exact=True).click()
                assert_canvas_rendered(page)

                # 4. ModelPreview3D WebGL2 for .obj, .glb, .gltf, .stl
                for model_name in ("prop_crate", "prop_box", "prop_pyramid", "prop_prism"):
                    page.get_by_text(model_name, exact=True).first.click()
                    btn_3d = inspector.get_by_role("button", name="3D", exact=True)
                    btn_3d.wait_for(state="visible", timeout=5000)
                    btn_3d.click()
                    assert_canvas_rendered(page)

                # 5. HdriSkybox3D WebGL2 + Exposure slider
                page.get_by_text("Studio_Sky_2K", exact=True).first.click()
                btn_360 = inspector.get_by_role("button", name="360°", exact=True)
                btn_360.wait_for(state="visible", timeout=5000)
                btn_360.click()
                assert_canvas_rendered(page)
                slider = page.get_by_label("Skybox Exposure")
                slider.wait_for(state="visible", timeout=5000)

                # 6. Unreal Pack Inspector metadata (UE 5.8)
                page.get_by_text("SM_TestCrate", exact=True).first.click()
                inspector.get_by_text("UE 5.8").wait_for(timeout=5000)

                # 7. Substance Inspector (live render if Substance CLI installed, else XML fallback)
                sbs_name = "bricks_001" if "bricks_001" in names else "procedural_copper"
                page.get_by_text(sbs_name, exact=True).first.click()
                inspector.wait_for(state="visible", timeout=5000)
                # Wait briefly if live sbscooker/sbsrender started automatically
                time.sleep(1.5)

                # 8. Close inspector & verify batch Send N toast when Inspector is closed
                page.get_by_role("button", name="Close inspector").click()
                inspector.wait_for(state="detached", timeout=5000)

                # Ctrl+click two items to multi-select without opening inspector
                page.get_by_text("prop_crate", exact=True).first.click(modifiers=["Control"])
                page.get_by_text("prop_prism", exact=True).first.click(modifiers=["Control"])
                send_btn = page.get_by_role("button", name="Send 2")
                send_btn.wait_for(state="visible", timeout=5000)
                send_btn.click()
                banner = page.get_by_test_id("export-status-banner")
                banner.wait_for(state="visible", timeout=5000)
                assert "Sent 2 to" in banner.inner_text(), banner.inner_text()

                # 9. Rescan collection via sidebar
                src_row = page.locator("aside div.group", has_text="E2E Fixtures").first
                src_row.hover()
                src_row.locator("button[title='Rescan']").click()
                page.get_by_text("E2E Fixtures ready").wait_for(timeout=30000)

                # 10. Navigate to Material Categories (/presets), Preferences (/settings), Help (/help)
                page.locator("nav a[href='/presets']").click()
                page.get_by_role("heading", name="Material Categories").wait_for(timeout=5000)

                page.locator("nav a[href='/settings']").click()
                page.get_by_role("heading", name="Preferences").wait_for(timeout=5000)

                page.locator("nav a[href='/help']").click()
                page.get_by_role("heading", name="How Asset Bridge Works").wait_for(timeout=5000)

                browser.close()

            assert not console_errors, f"Console errors detected: {console_errors}"
            assert not page_errors, f"Uncaught page errors detected: {page_errors}"
            assert not bad_responses, f"HTTP >=400 responses detected: {bad_responses}"
            print("PLAYWRIGHT UI + WEBGL2 E2E PASSED (0 console/page/HTTP errors)")
            return 0
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()


if __name__ == "__main__":
    sys.exit(main())
