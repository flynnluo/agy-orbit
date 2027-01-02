#!/usr/bin/env sh
set -eu

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
PLUGIN_ID="colab-slide"
DEST="${AGY_PLUGIN_DIR:-$HOME/.gemini/config/plugins/$PLUGIN_ID}"
SKIP_UI=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --skip-ui) SKIP_UI=1 ;;
    --force) ;;
    --dest)
      shift
      [ "$#" -gt 0 ] || { echo "error: --dest requires a path" >&2; exit 2; }
      DEST="$1"
      ;;
    -h|--help)
      echo "usage: ./install.sh [--skip-ui] [--dest <dir>]"
      echo "  --skip-ui      Skip npm run build (requires existing dist/app.html)"
      echo "  --dest <dir>   Override install directory (default: ~/.gemini/config/plugins/$PLUGIN_ID)"
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      exit 2
      ;;
  esac
  shift
done

read_cargo_ver() {
  awk '
    /^\[package\]/ { in_pkg=1; next }
    /^\[/ { in_pkg=0 }
    in_pkg && /^version[[:space:]]*=/ {
      sub(/^[^"]*"/, ""); sub(/".*$/, ""); print; exit
    }
  ' "$ROOT/Cargo.toml"
}

read_json_ver() {
  sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$1" | head -n 1
}

CARGO_VER="$(read_cargo_ver)"
MANIFEST_VER="$(read_json_ver "$ROOT/plugin/plugin.json")"
UI_VER="$(read_json_ver "$ROOT/ui/package.json")"
if [ -z "$CARGO_VER" ] || [ "$CARGO_VER" != "$MANIFEST_VER" ] || [ "$CARGO_VER" != "$UI_VER" ]; then
  echo "error: version mismatch: Cargo.toml ($CARGO_VER), plugin/plugin.json ($MANIFEST_VER), ui/package.json ($UI_VER)" >&2
  exit 1
fi

if [ "$SKIP_UI" -eq 0 ]; then
  npm --prefix "$ROOT/ui" run build
elif [ ! -f "$ROOT/dist/app.html" ]; then
  echo "error: --skip-ui specified but $ROOT/dist/app.html is missing" >&2
  exit 1
fi

cargo build --release --manifest-path "$ROOT/Cargo.toml"

if [ -L "$DEST" ]; then
  rm "$DEST"
fi
mkdir -p "$DEST/bin"

for f in plugin.json hooks.json mcp_config.json; do
  [ -f "$ROOT/plugin/$f" ] && cp "$ROOT/plugin/$f" "$DEST/$f"
done

for d in assets rules skills; do
  if [ -d "$ROOT/plugin/$d" ]; then
    rm -rf "$DEST/$d"
    cp -R "$ROOT/plugin/$d" "$DEST/$d"
    find "$DEST/$d" -name ".DS_Store" -delete 2>/dev/null || true
  fi
done

if [ -d "$ROOT/worker" ]; then
  rm -rf "$DEST/worker"
  cp -R "$ROOT/worker" "$DEST/worker"
  find "$DEST/worker" \( -name "__pycache__" -o -name "*.pyc" -o -name "*.pyo" -o -name ".DS_Store" \) -exec rm -rf {} + 2>/dev/null || true
fi

BIN_SRC="$ROOT/target/release/$PLUGIN_ID"
BIN_TMP="$DEST/bin/$PLUGIN_ID.tmp.$$"
cp "$BIN_SRC" "$BIN_TMP"
chmod 755 "$BIN_TMP"
mv -f "$BIN_TMP" "$DEST/bin/$PLUGIN_ID"

SIZE_BYTES="$(wc -c < "$DEST/bin/$PLUGIN_ID" | tr -d ' ')"
SIZE_KIB="$(awk -v b="$SIZE_BYTES" 'BEGIN { printf "%.1f", b / 1024 }')"
echo "installed $PLUGIN_ID v$CARGO_VER -> $DEST ($SIZE_KIB KiB)"
