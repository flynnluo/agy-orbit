#!/usr/bin/env sh
set -eu

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
PLUGIN_ID="agy-nudge"
DEST="${AGY_PLUGIN_DIR:-$HOME/.gemini/config/plugins/$PLUGIN_ID}"
FORCE=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --force) FORCE=1 ;;
    --dest)
      shift
      [ "$#" -gt 0 ] || { echo "error: --dest requires a path" >&2; exit 2; }
      DEST="$1"
      ;;
    -h|--help)
      echo "usage: ./install.sh [--force] [--dest <dir>]"
      echo "  --force        Overwrite existing user-owned settings.json"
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
if [ -z "$CARGO_VER" ] || [ "$CARGO_VER" != "$MANIFEST_VER" ]; then
  echo "error: version mismatch: Cargo.toml ($CARGO_VER) != plugin/plugin.json ($MANIFEST_VER)" >&2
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

if [ -f "$ROOT/plugin/settings.json" ]; then
  if [ "$FORCE" -eq 1 ] || [ ! -e "$DEST/settings.json" ]; then
    cp "$ROOT/plugin/settings.json" "$DEST/settings.json"
  else
    echo "preserved existing $DEST/settings.json"
  fi
fi

for d in assets rules skills; do
  if [ -d "$ROOT/plugin/$d" ]; then
    rm -rf "$DEST/$d"
    cp -R "$ROOT/plugin/$d" "$DEST/$d"
    find "$DEST/$d" -name ".DS_Store" -delete 2>/dev/null || true
  fi
done

BIN_SRC="$ROOT/target/release/$PLUGIN_ID"
BIN_TMP="$DEST/bin/$PLUGIN_ID.tmp.$$"
cp "$BIN_SRC" "$BIN_TMP"
chmod 755 "$BIN_TMP"
mv -f "$BIN_TMP" "$DEST/bin/$PLUGIN_ID"

SIZE_BYTES="$(wc -c < "$DEST/bin/$PLUGIN_ID" | tr -d ' ')"
SIZE_KIB="$(awk -v b="$SIZE_BYTES" 'BEGIN { printf "%.1f", b / 1024 }')"
echo "installed $PLUGIN_ID v$CARGO_VER -> $DEST ($SIZE_KIB KiB)"
