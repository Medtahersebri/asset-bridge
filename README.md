<p align="center">
  <img src="assets/logo.svg" alt="Asset Bridge" width="64" height="64" />
</p>

# Asset Bridge

**Asset Bridge** is an offline-first 3D asset browser, classifier, and DCC bridge written in **Rust** and **React/TypeScript**. Point it at any local folder, external drive, or asset pack—without moving or renaming your files—and send PBR materials, 3D models, HDRIs, gobos, image sequences, OpenVDB volumes, IES light profiles, Substance materials (`.sbs` / `.sbsar`), and Unreal Engine packs (`.uasset` / `.umap` / `.uproject`) straight into your active 3D application.

**[Website](https://medtahersebri.github.io/asset-bridge/)** &middot; **[Documentation](https://medtahersebri.github.io/asset-bridge/docs.html)** &middot; **[Releases (v0.2.0)](https://github.com/Medtahersebri/asset-bridge/releases/tag/v0.2.0)** &middot; **[Discord](https://discord.gg/v24VpbXdRg)** &middot; **[Roadmap](ROADMAP.md)** &middot; **[Changelog](CHANGELOG.md)** &middot; **[Contributing](CONTRIBUTING.md)**

> **Early Preview (`v0.2.0`):** Asset Bridge is in active early development and built in the open. Expect rough edges, unverified edge cases on some asset packs, and evolving DCC connectors (especially on macOS and Linux). It never modifies or moves your source files unless you explicitly use Consolidate, and every bug report or `_failed/` log in [GitHub Issues](https://github.com/Medtahersebri/asset-bridge/issues) or [Discord](https://discord.gg/v24VpbXdRg) directly shapes the next release.

<p align="center">
  <img src="assets/screenshot.jpg" alt="Asset Bridge — Local-First 3D Asset Browser, WebGL2 PBR Previewer &amp; DCC Bridge" width="100%" />
</p>

---

## Why Local-First?

- **Zero-copy, offline-first**: Indexes existing Megascans, KitBash, and external drives in place without cloud accounts or copying files into a proprietary vault.
- **Cross-platform & open source (MIT)**: Runs on Windows, macOS, and Linux, and bridges one library to Unreal Engine, Cinema 4D, Blender, Maya, Houdini, Unity, and Godot.

---

## Key Features

- **Zero-Copy Indexing & Offline Drive Awareness**: Indexes assets in place across multiple drives, keeps cached thumbnails available when external drives are disconnected, and highlights offline collections.
- **3-Tier Junk Gatekeeper & ONNX Vision Classification**: Combines fast header/pixel-signal checks (`is_power_of_two`, `flat_ui_ratio`, `tileability_score`) with a bundled quantized **MobileCLIP2-S0** ONNX vision model (`models/vision_model_quantized.onnx` + `onnxruntime.dll`) and embedded category embeddings to filter screenshots, documents, and UI clutter while categorizing real 3D assets.
- **Constant / Uniform Map Optimization**: Detects solid/constant grayscale maps (e.g., solid-black Metallic or solid-white Ambient Occlusion) and wires scalar parameters directly in Unreal Engine, Blender, Cinema 4D, Maya, and Houdini instead of loading redundant 4K textures.
- **Resolution & LOD Variant Grouping**: Groups `4K` / `8K` material variants into a single card with an Inspector resolution switcher, and supports per-asset **LOD Level** selection on send.
- **Custom WebGL2 2D / 3D Interactive Previews**:
  - **PBR Material Sphere** (`MaterialPreview3D`): Custom WebGL2 PBR shader with studio IBL lighting, DirectX (`_dx`) normal Y-flip handling, scalar `uniform_maps` fallbacks, alpha/emission support, and scroll-to-zoom / double-click reset.
  - **3D Model Inspector** (`ModelPreview3D`): Interactive WebGL2 mesh viewer supporting `.obj`, `.glb`, `.gltf` (embedded data-URI or sibling `.bin`), and `.stl` (ASCII & binary).
  - **360° HDRI Skybox Viewer** (`HdriSkybox3D`): Equirectangular `.hdr` / `.exr` skybox inspector.
  - **Animated Image Sequence Scrubber**: Frame-by-frame playback for texture sequences.
- **Substance `.sbs` / `.sbsar` Integration**:
  - Parses `.sbs` XML and `.sbsar` metadata (graphs, outputs, parameters).
  - Integrates with **Adobe Substance 3D Designer CLI** (`sbscooker` & `sbsrender`, auto-detected or via `SUBSTANCE_DESIGNER_DIR`) to cook `.sbs` files to `~/.asset_bridge/sbs_cache/<id>/cooked.sbsar` and render PBR texture maps (`BASE_COLOR`, `NORMAL`, `ROUGHNESS`, `METALLIC`, `HEIGHT`, `AMBIENT_OCLUSION`) for 3D WebGL2 previews and universal DCC fallback wiring.
- **Unreal Engine Pack Workflows**:
  - Discovers `.uasset` / `.umap` assets inside `<Project>/Content/...` or standalone asset packs, parses `.uproject` metadata (`EngineAssociation` and enabled plugins), and performs bounded header scans for embedded previews without loading multi-hundred-megabyte files into RAM.
- **Collection Consolidation**: Copy a scattered collection into a unified destination folder with live progress, rewritten sequence/item paths, and automatic library index updates.
- **Extensible Plugin System**: Drop-in folder plugins under `plugins/` or `~/.asset_bridge/plugins/` add new DCC targets (bundled **Unity URP/HDRP** and **Substance 3D Painter**), file formats (**Creator Formats Pack**: audio/SFX, CAD/3D-print, terrain/3DGS), and classification rules—see [docs/PLUGINS.md](docs/PLUGINS.md).

---

## Supported DCCs & Render Engines

All five DCC connectors use an inbox protocol under `~/.asset_bridge/`:
- **Queued scripts**: `~/.asset_bridge/inbox/<dcc>/*.py` (failed scripts are moved to `_failed/`)
- **Status heartbeats**: `~/.asset_bridge/status/<dcc>.json` (`last_sync`, `last_asset`, `last_error`, `imported_total`)
- **Headless / standalone execution**: Generated scripts honor `ASSET_BRIDGE_ROOT` (falling back to the indexed asset root path), so they run both via live connector timers and directly from CLI (`blender --background --python ...`, `c4dpy ...`, `hython ...`, `UnrealEditor-Cmd.exe ...`).

| DCC | Supported Engines / Workflows | Connector Mode |
|---|---|---|
| **Unreal Engine** | Master Materials (`M_AB_Master_Opaque` / `Masked` / `Glass` with ORM & `Normal_Intensity`) + Material Instances, `.uasset`/`.uproject` migration, `.sbsar` / PBR fallback | `init_unreal.py` + Slate Tick (and headless `UnrealEditor-Cmd.exe`) |
| **Blender** | Principled BSDF (Non-Color data maps, AO mix, DirectX/OpenGL normal auto-flip, embedded alpha, `.vdb` volumes, `.ies` lights, `.sbsar` / PBR fallback) | Live N-Panel + `bpy.app.timers` |
| **Cinema 4D** | Redshift, Arnold, Octane, Standard (Maxon Nodes API, `uniform_maps`, `.vdb`, `.ies`, `.sbsar` / PBR fallback) | User Script + `.pyp` Live Watcher (`c4dpy` compatible) |
| **Maya** | Arnold (`aiStandardSurface`), Redshift (`RedshiftMaterial`), `standardSurface` (ORM channel split, alpha, `.vdb`, `.ies`, PBR fallback) | `userSetup.py` + `QTimer` Watcher |
| **Houdini** | Karma / MaterialX (`mtlxstandard_surface`), Redshift (`redshift::StandardMaterial`), `.vdb` File SOP, `.ies` lights, PBR fallback | `QTimer` Watcher + headless `sync_now()` (`hython` compatible) |

---

## CLI Usage

Asset Bridge provides four subcommands: `desktop`, `serve`, `scan`, and `generate`.

```powershell
# Launch the borderless desktop app (starts the local server if needed)
asset_bridge.exe desktop --port 3456 --dist gui/dist

# Launch the local web UI & HTTP API server in headless/browser mode
asset_bridge.exe serve --port 3456 --dist gui/dist --library asset_bridge_library.json --type-map material-types.yaml

# Scan a root folder and emit JSON stubs using material-types.yaml
asset_bridge.exe scan --root D:\Assets --output stubs --type-map material-types.yaml

# Generate standalone DCC import scripts from scanned stubs
asset_bridge.exe generate --stubs-dir stubs --target blender --output generated_scripts --type-map material-types.yaml
```

### `serve` Options
- `--port <PORT>`: HTTP port to bind on `127.0.0.1` (default: `3456`).
- `--dist <DIR>`: Built frontend directory containing `index.html` (default: `gui/dist`).
- `--library <PATH>`: Path to the library JSON store (also configurable via the `ASSET_BRIDGE_LIBRARY` environment variable; default: `asset_bridge_library.json`).
- `--type-map <PATH>`: Path to the material type configuration YAML (default: `material-types.yaml`).

---

## Runtime Configuration & Dependencies

- **`material-types.yaml`**: Maps material categories (`default`, `metal`, `glass`, `wood`, `cloth`, etc.) to target shader inputs (`$BASE_COLOR`, `$ROUGHNESS`, `$NORMAL`, `$METALLIC`, `$AO`, `$TRANSMISSION`). Editable from the UI or directly on disk.
- **ONNX Vision Classifier (Optional / Bundled)**: Place `onnxruntime.dll`, `onnxruntime_providers_shared.dll`, and `models/vision_model_quantized.onnx` beside `asset_bridge.exe` (or run from the repository root) to enable Smart Classify. The `ort` crate loads `onnxruntime.dll` dynamically; category embeddings are compiled in from `models/category_embeddings.json`.
- **Adobe Substance 3D Designer CLI (Optional)**: If `sbscooker.exe` and `sbsrender.exe` are installed (e.g., `C:\Program Files\Adobe\Adobe Substance 3D Designer`, on `PATH`, or via `SUBSTANCE_DESIGNER_DIR`), Asset Bridge automatically cooks `.sbs` graphs (with `resources/packages` includes) and renders PBR textures for `.sbs` / `.sbsar` assets.
- **Thumbnail Transcoding**: Uses `magick` (ImageMagick) or `ffmpeg` when available for WebP/HDR/EXR previews, with a built-in pure-Rust `image` fallback.

---

## Building from Source

### Prerequisites
- **Rust** 1.85+ (uses `edition = "2024"`)
- **Node.js** 20+ & `npm`
- **Windows .NET Framework 4.x `csc.exe`** (for `build_installer.ps1`)

### Build, Lint & Test
```powershell
# 1. Install frontend dependencies and build gui/dist
npm --prefix gui ci
npm --prefix gui run build

# 2. Lint and run the Rust test suite
cargo clippy --all-targets -- -D warnings
cargo test

# 3. Build the release binary
cargo build --release

# 4. Run the local server
.\target\release\asset_bridge.exe serve --port 3456 --dist gui/dist
```

### Windows Installer
Build the frontend and release binary first, then package `dist\AssetBridge-Setup-1.0.0.exe`:
```powershell
.\build_installer.ps1
```
The installer supports `/silent`, `/dir="<path>"`, `/noshortcuts`, and `/noregister` flags for unattended or isolated deployments.

### macOS Installer (`.dmg` & `.pkg`)
Run on macOS to build `gui/dist`, `cargo build --release`, `Asset Bridge.app`, `dist/AssetBridge-1.0.0-macOS.dmg`, and `dist/AssetBridge-1.0.0-macOS.pkg`:
```bash
chmod +x packaging/macos/build_macos_pkg.sh
./packaging/macos/build_macos_pkg.sh
```

### Linux Packages (`.deb`, `.tar.gz`, & `AppDir`)
Run on Linux (`dpkg-deb` required for `.deb`) to build `dist/asset-bridge_1.0.0_amd64.deb`, `dist/AssetBridge-1.0.0-linux-x86_64.tar.gz`, and `dist/AssetBridge.AppDir`:
```bash
chmod +x packaging/linux/build_linux_packages.sh
./packaging/linux/build_linux_packages.sh
sudo dpkg -i dist/asset-bridge_1.0.0_amd64.deb
```

---

## License

MIT — see [LICENSE](LICENSE).
