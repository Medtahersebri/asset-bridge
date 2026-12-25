#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

VERSION="${ASSET_BRIDGE_VERSION:-1.0.0}"
STAGE_DIR="$ROOT_DIR/installer_build_macos"
DIST_DIR="$ROOT_DIR/dist"
APP_BUNDLE="$STAGE_DIR/Asset Bridge.app"
DMG_OUT="$DIST_DIR/AssetBridge-${VERSION}-macOS.dmg"
PKG_OUT="$DIST_DIR/AssetBridge-${VERSION}-macOS.pkg"

echo "[1/4] Building frontend (gui/dist)..."
if [ ! -d "$ROOT_DIR/gui/node_modules" ]; then
  npm --prefix "$ROOT_DIR/gui" ci
fi
npm --prefix "$ROOT_DIR/gui" run build

echo "[2/4] Building Rust release binary..."
cargo build --release

echo "[3/4] Assembling Asset Bridge.app..."
rm -rf "$STAGE_DIR"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources/gui/dist" "$APP_BUNDLE/Contents/Resources/models" "$APP_BUNDLE/Contents/Resources/plugins" "$DIST_DIR"

cp "$ROOT_DIR/packaging/macos/Info.plist" "$APP_BUNDLE/Contents/Info.plist"
cp "$ROOT_DIR/target/release/asset_bridge" "$APP_BUNDLE/Contents/MacOS/asset_bridge"
chmod +x "$APP_BUNDLE/Contents/MacOS/asset_bridge"

cat > "$APP_BUNDLE/Contents/MacOS/asset-bridge-launcher" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
MACOS_DIR="$(cd "$(dirname "$0")" && pwd)"
RES_DIR="$(cd "$MACOS_DIR/../Resources" && pwd)"
LOG_DIR="$HOME/.asset_bridge/logs"
mkdir -p "$LOG_DIR"

if ! curl -fsS "http://127.0.0.1:3456/api/health" >/dev/null 2>&1; then
  cd "$RES_DIR"
  mkdir -p "$HOME/.asset_bridge"
  nohup "$MACOS_DIR/asset_bridge" serve \
    --port 3456 \
    --dist "$RES_DIR/gui/dist" \
    --library "$HOME/.asset_bridge/asset_bridge_library.json" \
    --type-map "$RES_DIR/material-types.yaml" \
    >"$LOG_DIR/server.log" 2>&1 &
  for _ in $(seq 1 40); do
    if curl -fsS "http://127.0.0.1:3456/api/health" >/dev/null 2>&1; then
      break
    fi
    sleep 0.15
  done
fi

open "http://127.0.0.1:3456/"
EOF
chmod +x "$APP_BUNDLE/Contents/MacOS/asset-bridge-launcher"

cp -R "$ROOT_DIR/gui/dist/." "$APP_BUNDLE/Contents/Resources/gui/dist/"
cp "$ROOT_DIR/material-types.yaml" "$APP_BUNDLE/Contents/Resources/material-types.yaml"
if [ -f "$ROOT_DIR/models/vision_model_quantized.onnx" ]; then
  cp "$ROOT_DIR/models/vision_model_quantized.onnx" "$APP_BUNDLE/Contents/Resources/models/"
fi
if [ -d "$ROOT_DIR/plugins" ]; then
  cp -R "$ROOT_DIR/plugins/." "$APP_BUNDLE/Contents/Resources/plugins/"
fi
if [ -f "$ROOT_DIR/assets/logo.svg" ]; then
  cp "$ROOT_DIR/assets/logo.svg" "$APP_BUNDLE/Contents/Resources/logo.svg"
fi

echo "[4/4] Creating .dmg and .pkg..."
rm -f "$DMG_OUT" "$PKG_OUT"
DMG_SRC="$STAGE_DIR/dmg_root"
mkdir -p "$DMG_SRC"
cp -R "$APP_BUNDLE" "$DMG_SRC/"
ln -s /Applications "$DMG_SRC/Applications"

hdiutil create -volname "Asset Bridge" -srcfolder "$DMG_SRC" -ov -format UDZO "$DMG_OUT"
pkgbuild --component "$APP_BUNDLE" --install-location "/Applications" --version "$VERSION" "$PKG_OUT"

echo "Built macOS packages:"
echo "  DMG: $DMG_OUT"
echo "  PKG: $PKG_OUT"
