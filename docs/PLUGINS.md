# Asset Bridge Plugin System

Asset Bridge supports lightweight, folder-based plugins that extend **DCC targets**, **file format discovery**, and **smart classification rules**—without recompiling the Rust binary or React UI.

---

## Plugin Discovery Locations

Plugins are discovered automatically at startup from two locations:

1. **Bundled Plugins**: `./plugins/<plugin-id>/plugin.json` (or `<exe_dir>/plugins/<plugin-id>/plugin.json` in installed builds)
2. **User / Community Plugins**: `~/.asset_bridge/plugins/<plugin-id>/plugin.json`

Enabled/disabled state is persisted in `~/.asset_bridge/plugins_state.json` and can be toggled in **Settings > Plugins**.

---

## `plugin.json` Schema

Each plugin lives in its own folder containing a `plugin.json` manifest:

```json
{
  "id": "my-custom-dcc",
  "name": "My Custom DCC",
  "version": "1.0.0",
  "author": "Your Name",
  "description": "Adds live inbox sync and material export for My DCC.",
  "dcc": {
    "id": "my_dcc",
    "label": "My DCC",
    "script_ext": "py",
    "inbox_suffix": "_my_dcc.py",
    "live_mode": "QTimer Inbox Watcher",
    "setup_steps": [
      "Click Install to copy the connector script into My DCC's scripts folder.",
      "Restart My DCC to start the live inbox watcher."
    ],
    "detect_paths": [
      "~/Documents/MyDCC/scripts"
    ],
    "project_markers": ["project.mydcc"],
    "install_subpath": "addons/asset_bridge",
    "connector_file": "my_dcc_connector.py",
    "exporter_file": "my_dcc_export.py.tpl",
    "render_engines": ["default", "redshift"]
  },
  "formats": [
    {
      "extensions": ["myfmt"],
      "kind": "model",
      "category": "props",
      "tags": ["custom"]
    }
  ],
  "classification_rules": [
    {
      "tokens": ["hero", "prop"],
      "category": "props",
      "tags": ["hero-asset"]
    }
  ]
}
```

### Field Reference

- **Top-level**: `id` (unique slug), `name`, `version`, `author`, `description`.
- **`dcc` (optional)**: Registers a new DCC target in Settings, the Library toolbar, and the Send pipeline.
  - `id`: Target identifier (e.g., `unity`, `substance_painter`).
  - `script_ext` / `inbox_suffix`: Extension and filename suffix written to `~/.asset_bridge/inbox/<dcc.id>/`.
  - `detect_paths`: Candidate directories (supports `~` home expansion) used to auto-detect where to install `connector_file`.
  - `connector_file`: Script copied by **Install** in Settings.
  - `exporter_file`: Template file rendered when sending an asset.
  - `render_engines`: List of supported engine IDs shown in the UI.
- **`formats` (optional)**: Array of `{ extensions, kind, category, tags }` registered during library scans.
  - `kind` must be a valid `AssetKind` (`model`, `material`, `hdri`, `gobo`, `texture`, `sequence`, `uasset`, `volume`, `lightprofile`, `decal`, `sbsar`, `audio`, `video`).
- **`classification_rules` (optional)**: Array of `{ tokens, category, tags }` evaluated during smart categorization.
- **`visualizer` (optional)**: Registers a custom HTML5/WebGL/WebAudio viewer embedded inside the Asset Bridge Inspector & Lightbox for matching file extensions:
  ```json
  "visualizer": {
    "file": "viewer.html",
    "title": "Audio Waveform Player",
    "extensions": ["wav", "mp3", "ogg", "flac", "aiff"]
  }
  ```
  - `viewer.html` is loaded in an iframe via `/api/plugins/file?id=<plugin-id>&file=viewer.html&media=<encoded-asset-url>&name=<encoded-asset-name>`.
  - Read `new URLSearchParams(window.location.search).get("media")` and `get("name")` to load the raw asset stream.

---

## Exporter Template Placeholders

When `exporter_file` is rendered for an asset, Asset Bridge substitutes the following placeholders (with paths escaped for script literals; missing maps resolve to `""`):

| Placeholder | Value |
|---|---|
| `{{ASSET_ROOT}}` | Root folder of the indexed library source |
| `{{MESH_REL}}` | Relative path to the primary mesh/asset file |
| `{{MAT_NAME}}` | Sanitized material/asset name |
| `{{ENGINE}}` | Selected render engine ID |
| `{{BASE_COLOR}}` | Relative path to `BASE_COLOR` map |
| `{{ROUGHNESS}}` | Relative path to `ROUGHNESS` map |
| `{{NORMAL}}` | Relative path to `NORMAL` map |
| `{{METALLIC}}` | Relative path to `METALLIC` map |
| `{{HEIGHT}}` | Relative path to `HEIGHT` (or `DISPLACEMENT`) map |
| `{{ALPHA}}` | Relative path to `ALPHA` map |
| `{{EMISSION}}` | Relative path to `EMISSION` map |

---

## DCC Connector Contract

To support **1-Click Send** and **Live Sync**, your `connector_file` should:

1. Poll `~/.asset_bridge/inbox/<dcc.id>/` for files ending with `dcc.inbox_suffix`.
2. Execute each queued script in alphabetical order and delete it on success.
3. On error, move the failing script into `~/.asset_bridge/inbox/<dcc.id>/_failed/`.
4. Write a heartbeat JSON to `~/.asset_bridge/status/<dcc.id>.json`:

```json
{
  "last_sync": "2026-12-23T16:40:00",
  "last_asset": "brick_wall",
  "last_error": null,
  "imported_total": 12
}
```

---

## Testing Locally

1. Create a folder at `~/.asset_bridge/plugins/my-plugin/` with `plugin.json` and your template/connector files.
2. Restart `asset_bridge.exe` (or reload Settings > Plugins).
3. Verify your plugin appears under **Settings > Plugins**, toggle it on, and test **Install** + **Send** from the Library.

See the bundled plugins in `plugins/` (`unity-urp-hdrp`, `substance-painter`, `creator-formats-pack`, `godot-4`, `3dsmax`) for complete working examples.

---

## Publishing to `registry.json` & Installing from URL

Asset Bridge can browse and 1-click install community plugins from `plugins/registry.json` (or a custom URL set via `ASSET_BRIDGE_PLUGIN_REGISTRY_URL`), as well as install any `.zip` directly from a GitHub Release or local path.

### Packaging Your Plugin ZIP
1. Put `plugin.json` and its connector/template files inside a folder (e.g. `my-plugin/plugin.json`) or at the root of the `.zip`.
2. Create a `.zip` archive (e.g., `my-plugin-1.0.0.zip`) and compute its SHA-256 checksum (`Get-FileHash my-plugin-1.0.0.zip -Algorithm SHA256`).
3. Upload the `.zip` as a GitHub Release asset.

### `registry.json` Entry Schema
Add an entry to `plugins/registry.json`:

```json
{
  "id": "my-plugin",
  "name": "My Plugin",
  "version": "1.0.0",
  "author": "Your Name",
  "description": "Short summary of what the plugin adds.",
  "download_url": "https://github.com/your-org/my-plugin/releases/download/v1.0.0/my-plugin-1.0.0.zip",
  "sha256": "<optional-64-char-hex-sha256>",
  "min_app_version": "1.0.0",
  "tags": ["dcc", "my-engine"]
}
```

### Installing from URL in the UI
In **Settings > Plugins > Plugin Registry / Install from URL**, paste any GitHub Release `.zip` URL (or click **Install** on a registry card). Asset Bridge downloads the archive, verifies `sha256` (if specified), rejects any path-traversal entries (`..`), validates `plugin.json`, and installs it into `~/.asset_bridge/plugins/<id>/`.
