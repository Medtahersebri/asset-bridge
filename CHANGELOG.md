# Changelog

All notable changes to Asset Bridge are documented here.

## [v0.3.0] — 2027-01-02 (Early Preview)

### Added
- **Shared Read-Only Studio Index & NAS Path Mapping:** Added `StudioConfig` (`~/.asset_bridge/studio_config.json`), `--read-only` / `ASSET_BRIDGE_READ_ONLY` flag, cross-platform `remap_studio_path`, `GET`/`POST /api/studio/config`, `403` mutation guards, and a **Studio / NAS Mode** editor in Settings.
- **SHA-256 Verified Community Plugin Installer:** Added pure-Rust `sha2` checksum verification (`sha256_hex`) before ZIP extraction on plugin installs, plus `SHA-256 Verified` / `Unverified` badges and optional checksum input in Settings.
- **Headless CLI Batch Pipelines (`asset_bridge batch`):** Added headless thumbnail pre-rendering (`--thumbnails`) and DCC stub export (`--export-stubs <dir>`) with `--filter` and `--json` summary output.
- **Stable Plugin Manifest v1 Contract & E2E Matrix:** Added `manifest_version` (`1.0`), `validate_plugin_manifest`, `docs/plugin.schema.json`, and `tests/bundled_plugins_matrix_tests.rs` verifying all 8 bundled plugins and 5 core DCCs.

## [v0.2.0] — 2026-12-29 (Early Preview)

### Added
- **Octane Standalone Plugin (`.ocs` / `.orbx`):** Added `plugins/octane-standalone/plugin.json` for `.ocs` / `.orbx` discovery and Zip-Slip-safe embedded `.orbx` preview extraction (`extract_orbx_preview`), plus updated `plugins/registry.json` URLs.
- **Native USD Support:** Discovers `.usd`, `.usda`, and `.usdc` assets with `"usd"` smart tags and generates USD import scripts for Blender, Cinema 4D, Maya, Houdini, and Unreal Engine.
- **Megascans / KitBash Ergonomics:** Added `_lod_`/`-lod-` `LOD0..LOD5` sibling grouping and smart tags for `megascans`, `kitbash`, `atlas`, `foliage`, and `decal`.
- **Offscreen 3D Model Thumbnails:** Pure-Rust 256×256 isometric shaded thumbnail renderer (`src/model_thumb.rs`) for `.obj`, `.stl` (binary & ASCII), and `.glb` models missing a preview image.
- **Incremental Background Folder Watcher:** Periodic non-blocking source polling (`GET /api/watcher/status`, `POST /api/watcher/toggle`) with Auto-Watch toggles in Collections and Settings.
- **Open-Source Community & Security:** Added `CODE_OF_CONDUCT.md`, `SECURITY.md`, `.github/dependabot.yml`, `.github/FUNDING.yml`, `.github/ISSUE_TEMPLATE/config.yml`, and `CONTRIBUTING.md` scope/SLA sections.

## [v0.1.2] — 2026-12-28 (Early Preview)

### Added
- **In-App Update Check:** `GET /api/update-check` checks GitHub Releases (including pre-releases) against the running version, with a **Check for Updates** card in Settings and a non-blocking update pill in the title bar.
- **Connector Diagnostics:** Added **Test** (`POST /api/connectors/test`) on connector cards to verify installed scripts/startup hooks, inbox writability, and queue counts, plus an expandable **`_failed/` Logs** viewer (`GET /api/connectors/failed`, `POST /api/connectors/failed/clear`) in Settings.
- **Material Variation Grouping:** Added `canonical_variation_key` and `group_library_variations` (`group_variations=true` on `/api/library` & `/api/assets`) with a **Group Variations** toolbar toggle, `{N} vars` card badges, and an inspector variation switcher.

## [v0.1.1] — 2026-12-26 (Early Preview)

### Fixed
- Borderless desktop window drag, minimize, maximize, and close now execute on the `tao` UI thread via `wry` IPC (`window.drag_window()`), plus system-browser handling for external links and `CREATE_NO_WINDOW` for the Windows folder picker.
- **Add Folder to Library**, **Relink**, and **Consolidate** now open the native Windows Explorer folder picker directly.
- UTF-8 slicing panics in `split_sequence_stem` and `split_lod_stem` on non-ASCII filenames.
- `relink_library_source` + rescan `source_id` preservation and `LIBRARY_TX_LOCK` transaction safety.
- Security hardening: pre-extract Zip Slip validation, `POST` `Origin` CSRF checks, path scoping on `/api/stubs` & `/api/material-types`, `validate_dcc_id`, and `sandbox="allow-scripts"` on plugin visualizers.
- Packaged launchers now pass `--library` pointing to `~/.asset_bridge/asset_bridge_library.json` so user libraries are preserved across uninstalls and read-only installs.
- Plugin updates now override bundled plugins; plugin DCC `render_engines` are preserved in toolbar and Settings.
- Unreal `.uasset` cross-platform `UnrealEditor-Cmd` paths + `UseEmissiveMap` reset, Cinema 4D Redshift IES light & Arnold alpha extraction, Unity duplicate-class cleanup, Substance Painter `startup` path, and Linux `.deb` dependencies.

## [v0.1] — 2026-12-23 (Early Preview)

### Added
- Native borderless desktop window (`asset_bridge desktop`) powered by `tao` + `wry` with integrated dark titlebar and Win32 window controls.
- Zero-copy local folder indexing with offline drive awareness, 1-click relinking, and collection consolidation.
- 3-tier junk gatekeeper and bundled quantized MobileCLIP2-S0 ONNX vision classifier.
- Constant/uniform map detection (`uniform_maps`) wiring scalar parameters in DCC shaders instead of redundant textures.
- WebGL2 2D/3D previews: PBR material sphere (with DirectX normal Y-flip), 3D mesh viewer (`.obj`, `.glb`, `.gltf`, `.stl`), 360° HDRI skybox, and image sequence scrubber.
- Substance `.sbs` / `.sbsar` metadata parsing and Adobe Substance Designer CLI cooking/rendering.
- Unreal Engine `.uasset` / `.umap` / `.uproject` discovery and bounded header preview extraction.
- Live DCC connectors for Unreal Engine, Cinema 4D, Blender, Maya, and Houdini, plus bundled plugins for Unity URP/HDRP, Godot 4, 3ds Max, Substance Painter, Creator Formats, Audio Player, and Video Player.
- Connector folder/project validation, plugin `project_markers` / `install_subpath` support, and 1-click connector uninstall (`POST /api/connectors/uninstall`).
- Cross-platform installers/packages for Windows (`.exe`), macOS (`.dmg` / `.pkg`), and Linux (`.deb` / `.tar.gz`), plus GitHub Pages documentation site.
