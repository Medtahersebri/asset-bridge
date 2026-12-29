# Asset Bridge Roadmap

Asset Bridge follows a weekly release cadence during early preview (`v0.1.x`) while iterating on community feedback.

## `v0.1.x` — Stability, Connector Polish & Cross-Platform Verification
- [x] Borderless WebView2/WebKit desktop window (`desktop` subcommand)
- [x] Connector folder/project validation and 1-click uninstall
- [x] GitHub Pages site and documentation hub
- [x] In-app update check against GitHub Releases
- [x] Connector diagnostics ("Ping / Test DCC" + `_failed/` log viewer in Settings)
- [ ] Real-world macOS & Linux desktop window / file-picker verification
- [x] Duplicate and near-duplicate material variation grouping

## `v0.2` — Asset Workflows & Scale
- [x] Megascans / Fab / KitBash smart importers (LOD selector, foliage/decal presets)
- [x] Offscreen 3D model thumbnail generation (`.obj`, `.stl`, `.glb`; `.gltf`/`.fbx` follow-up)
- [x] Native USD (`.usd`, `.usda`, `.usdc`) indexing, preview, and DCC export
- [x] Octane Standalone plugin (`.ocs` / `.orbx` discovery & preview extraction; launch bridge in `#4`)
- [x] Incremental background folder watcher (auto-rescan newly added files)

## `v0.3` — Studio & Community Ecosystem
- [ ] Shared read-only studio index mode for NAS / network libraries with per-user path mapping
- [ ] In-app community plugin installer with SHA-256 verification
- [ ] Headless CLI batch pipelines for thumbnail pre-rendering and stub export

## `v1.0` — Production Release
- [ ] Code-signed Windows & macOS installers
- [ ] Stable plugin manifest v1 contract
- [ ] Full end-to-end test matrix across core DCCs and bundled plugins
