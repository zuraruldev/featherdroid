#!/usr/bin/env bash
set -euo pipefail
umask 077

# Export the pinned upstream ReDroid Android 12 (64-bit) image into a local raw ext4 rootfs.
# Docker is only used as a one-time image export tool; FeatherDroid never runs Docker at runtime.

DATA_BASE="${XDG_DATA_HOME:-}"
case "$DATA_BASE" in
  /*) ;;
  *) DATA_BASE="$HOME/.local/share" ;;
esac

ARG="${1:-$DATA_BASE/featherdroid}"
if [[ "$ARG" == *.img ]]; then
  IMG_PATH="$ARG"
  OUT_DIR="$(dirname -- "$ARG")"
else
  OUT_DIR="$ARG"
  IMG_PATH="$OUT_DIR/redroid12.img"
fi

REF="redroid/redroid@sha256:a6c464bbedcf1dcb67dbf91f329fbb19bee5b50631f0ca6bda6ed7c41b0e64e2"
LAYER="5c010910096953e774cdbb3687e00a315c8d59101fa240b3789d4274db03fe9b"

for tool in docker tar sha256sum mke2fs; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Missing required tool: $tool" >&2
    exit 1
  fi
done

if [ -e "$IMG_PATH" ] || [ -L "$IMG_PATH" ]; then
  echo "Refusing to overwrite existing path: $IMG_PATH" >&2
  exit 1
fi

mkdir -p -- "$OUT_DIR"
WORK="$(mktemp -d "$OUT_DIR/.prepare.XXXXXX")"
trap 'rm -rf -- "$WORK"' EXIT

echo "Pulling pinned ReDroid 12 image..."
docker pull --platform linux/amd64 "$REF"

echo "Exporting rootfs layer..."
docker image save --platform linux/amd64 "$REF" -o "$WORK/upstream.tar"
tar -xOf "$WORK/upstream.tar" "blobs/sha256/$LAYER" > "$WORK/root.tar.gz"
(cd "$WORK" && printf '%s  root.tar.gz\n' "$LAYER" | sha256sum --check)

echo "Building raw ext4 image at $IMG_PATH..."
mke2fs -q -t ext4 -b 4096 -m 0 -L redroid12 -d "$WORK/root.tar.gz" -- "$WORK/redroid12.img" 4G
chmod 0600 "$WORK/redroid12.img"
mv -n -- "$WORK/redroid12.img" "$IMG_PATH"
if [ ! -f "$IMG_PATH" ] || [ -L "$IMG_PATH" ]; then
  echo "Failed to publish $IMG_PATH cleanly" >&2
  exit 1
fi
echo "Ready: $IMG_PATH"
