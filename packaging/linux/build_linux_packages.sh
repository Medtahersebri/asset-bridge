#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

VERSION="${ASSET_BRIDGE_VERSION:-1.0.0}"
ARCH="${ASSET_BRIDGE_ARCH:-amd64}"
STAGE_DIR="$ROOT_DIR/installer_build_linux"
DIST_DIR="$ROOT_DIR/dist"
DEB_ROOT="$STAGE_DIR/deb"
APPDIR="$DIST_DIR/AssetBridge.AppDir"
TAR_ROOT="$STAGE_DIR/tar/AssetBridge-${VERSION}-linux-x86_64"

echo "[1/4] Building frontend (gui/dist)..."
if [ ! -d "$ROOT_DIR/gui/node_modules" ]; then
  npm --prefix "$ROOT_DIR/gui" ci
fi
npm --prefix "$ROOT_DIR/gui" run build

echo "[2/4] Building Rust release binary..."
cargo build --release

echo "[3/4] Staging Linux .deb, .tar.gz, and AppDir..."
rm -rf "$STAGE_DIR" "$APPDIR"
mkdir -p "$DIST_DIR"

# --- .deb package layout ---
mkdir -p "$DEB_ROOT/DEBIAN" \
  "$DEB_ROOT/usr/local/bin" \
  "$DEB_ROOT/usr/share/asset-bridge/gui/dist" \
  "$DEB_ROOT/usr/share/asset-bridge/models" \
  "$DEB_ROOT/usr/share/asset-bridge/plugins" \
  "$DEB_ROOT/usr/share/applications" \
  "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps"

cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: asset-bridge
Version: ${VERSION}
Section: graphics
Priority: optional
Architecture: ${ARCH}
Depends: libwebkit2gtk-4.1-0, libgtk-3-0, xdg-utils, curl
Maintainer: Asset Bridge <maintainers@assetbridge.io>
Description: Local-first 3D asset browser, AI classifier, and DCC bridge
 Zero-copy 3D asset manager for PBR materials, 3D models, HDRIs, VDBs,
 IES light profiles, Substance (.sbs/.sbsar), and Unreal (.uasset) packs.
EOF

cp "$ROOT_DIR/target/release/asset_bridge" "$DEB_ROOT/usr/local/bin/asset_bridge"
chmod 755 "$DEB_ROOT/usr/local/bin/asset_bridge"

cat > "$DEB_ROOT/usr/local/bin/asset-bridge" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
SHARE_DIR="/usr/share/asset-bridge"
LOG_DIR="${HOME}/.asset_bridge/logs"
mkdir -p "$LOG_DIR"

if [ "${1:-}" = "serve" ] || [ "${1:-}" = "scan" ] || [ "${1:-}" = "generate" ]; then
  exec /usr/local/bin/asset_bridge "$@"
fi

if ! curl -fsS "http://127.0.0.1:3456/api/health" >/dev/null 2>&1; then
  cd "$SHARE_DIR"
  mkdir -p "$HOME/.asset_bridge"
  nohup /usr/local/bin/asset_bridge serve \
    --port 3456 \
    --dist "$SHARE_DIR/gui/dist" \
    --library "$HOME/.asset_bridge/asset_bridge_library.json" \
    --type-map "$SHARE_DIR/material-types.yaml" \
    >"$LOG_DIR/server.log" 2>&1 &
  for _ in $(seq 1 40); do
    if curl -fsS "http://127.0.0.1:3456/api/health" >/dev/null 2>&1; then
      break
    fi
    sleep 0.15
  done
fi

if command -v xdg-open >/dev/null 2>&1; then
  xdg-open "http://127.0.0.1:3456/" >/dev/null 2>&1 &
fi
EOF
chmod 755 "$DEB_ROOT/usr/local/bin/asset-bridge"

cp -R "$ROOT_DIR/gui/dist/." "$DEB_ROOT/usr/share/asset-bridge/gui/dist/"
cp "$ROOT_DIR/material-types.yaml" "$DEB_ROOT/usr/share/asset-bridge/material-types.yaml"
if [ -f "$ROOT_DIR/models/vision_model_quantized.onnx" ]; then
  cp "$ROOT_DIR/models/vision_model_quantized.onnx" "$DEB_ROOT/usr/share/asset-bridge/models/"
fi
if [ -d "$ROOT_DIR/plugins" ]; then
  cp -R "$ROOT_DIR/plugins/." "$DEB_ROOT/usr/share/asset-bridge/plugins/"
fi
cp "$ROOT_DIR/packaging/linux/asset-bridge.desktop" "$DEB_ROOT/usr/share/applications/asset-bridge.desktop"
if [ -f "$ROOT_DIR/assets/logo.svg" ]; then
  cp "$ROOT_DIR/assets/logo.svg" "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps/asset-bridge.svg"
fi

DEB_OUT="$DIST_DIR/asset-bridge_${VERSION}_${ARCH}.deb"
dpkg-deb --build "$DEB_ROOT" "$DEB_OUT"

# --- Portable .tar.gz ---
mkdir -p "$TAR_ROOT/gui/dist" "$TAR_ROOT/models" "$TAR_ROOT/plugins"
cp "$ROOT_DIR/target/release/asset_bridge" "$TAR_ROOT/asset_bridge"
chmod 755 "$TAR_ROOT/asset_bridge"
cp -R "$ROOT_DIR/gui/dist/." "$TAR_ROOT/gui/dist/"
cp "$ROOT_DIR/material-types.yaml" "$TAR_ROOT/material-types.yaml"
if [ -f "$ROOT_DIR/models/vision_model_quantized.onnx" ]; then
  cp "$ROOT_DIR/models/vision_model_quantized.onnx" "$TAR_ROOT/models/"
fi
if [ -d "$ROOT_DIR/plugins" ]; then
  cp -R "$ROOT_DIR/plugins/." "$TAR_ROOT/plugins/"
fi

TAR_OUT="$DIST_DIR/AssetBridge-${VERSION}-linux-x86_64.tar.gz"
tar -C "$(dirname "$TAR_ROOT")" -czf "$TAR_OUT" "$(basename "$TAR_ROOT")"

# --- AppDir layout (for AppImageTool) ---
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/asset-bridge/gui/dist" "$APPDIR/usr/share/asset-bridge/models" "$APPDIR/usr/share/asset-bridge/plugins"
cp "$ROOT_DIR/target/release/asset_bridge" "$APPDIR/usr/bin/asset_bridge"
chmod 755 "$APPDIR/usr/bin/asset_bridge"
cp -R "$ROOT_DIR/gui/dist/." "$APPDIR/usr/share/asset-bridge/gui/dist/"
cp "$ROOT_DIR/material-types.yaml" "$APPDIR/usr/share/asset-bridge/material-types.yaml"
if [ -f "$ROOT_DIR/models/vision_model_quantized.onnx" ]; then
  cp "$ROOT_DIR/models/vision_model_quantized.onnx" "$APPDIR/usr/share/asset-bridge/models/"
fi
if [ -d "$ROOT_DIR/plugins" ]; then
  cp -R "$ROOT_DIR/plugins/." "$APPDIR/usr/share/asset-bridge/plugins/"
fi
cp "$ROOT_DIR/packaging/linux/asset-bridge.desktop" "$APPDIR/asset-bridge.desktop"
if [ -f "$ROOT_DIR/assets/logo.svg" ]; then
  cp "$ROOT_DIR/assets/logo.svg" "$APPDIR/asset-bridge.svg"
fi
cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE/usr/share/asset-bridge"
mkdir -p "$HOME/.asset_bridge"
exec "$HERE/usr/bin/asset_bridge" serve \
  --port 3456 \
  --dist "$HERE/usr/share/asset-bridge/gui/dist" \
  --library "$HOME/.asset_bridge/asset_bridge_library.json" \
  --type-map "$HERE/usr/share/asset-bridge/material-types.yaml"
EOF
chmod 755 "$APPDIR/AppRun"

echo "[4/4] Built Linux packages:"
echo "  DEB:    $DEB_OUT"
echo "  TAR.GZ: $TAR_OUT"
echo "  AppDir: $APPDIR"
