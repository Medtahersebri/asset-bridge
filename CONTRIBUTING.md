# Contributing to Asset Bridge

Thank you for your interest in contributing to Asset Bridge.

## Project Layout

- `src/` — Rust backend (`server.rs`, `library.rs`, `connectors.rs`, `exporters.rs`, `classifier.rs`, `plugins.rs`, `desktop.rs`, `substance.rs`, `unreal_pack.rs`)
- `gui/` — React + TypeScript + Vite frontend (`gui/src/`)
- `plugins/` — Bundled DCC, format, and visualizer plugins
- `tests/` — Rust integration tests (`dcc_connector_e2e.rs`, `server_classifier_tests.rs`, `substance_unreal_tests.rs`)

## Local Development

### Prerequisites

- Rust 1.85+ (`edition = "2024"`)
- Node.js 20+ and `npm`
- On Linux: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libsoup-3.0-dev`

### Running Locally

```bash
# 1. Install frontend dependencies and build gui/dist
npm --prefix gui ci
npm --prefix gui run build

# 2. Run the backend + UI server
cargo run -- serve --port 3456 --dist gui/dist
```

For frontend hot-reload during UI work, run `npm --prefix gui run dev` alongside `cargo run -- serve --port 3456 --dist gui/dist`.

### Checks Before Opening a PR

```bash
npm --prefix gui run build
cargo clippy --all-targets -- -D warnings
cargo test
```

## Adding a New DCC Connector or Format Plugin

You can add support for a new 3D application, file format, or previewer without modifying core Rust or React code. See [docs/PLUGINS.md](docs/PLUGINS.md) for the `plugin.json` manifest schema, `project_markers` / `install_subpath` options, and exporter template placeholders.
