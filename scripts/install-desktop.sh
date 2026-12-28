#!/usr/bin/env bash
set -euo pipefail
umask 077
export LC_ALL=C
[[ $# -le 1 ]] || { echo "Usage: $0 [SOURCE_IMAGE]" >&2; exit 1; }
[[ $HOME =~ ^/[a-zA-Z0-9_./\ -]+$ ]] || { echo "Unsupported home path for desktop launcher" >&2; exit 1; }
source_image=""
if [[ $# -ge 1 ]]; then
    if [[ $1 == /* ]]; then
        source_image=$1
    else
        source_image="$PWD/$1"
    fi
fi
cd -- "$(dirname -- "$0")/.."
base=${XDG_DATA_HOME:-$HOME/.local/share}
[[ $base == /* ]] || base="$HOME/.local/share"
data="$base/featherdroid"
image="$data/redroid12.img"
source_image=${source_image:-target/android/redroid12.img}
[[ -x target/release/featherdroid ]] || { echo 'Run cargo build --release --locked first.' >&2; exit 1; }
mkdir -p -- "$data" "$base/applications" "$base/icons/hicolor/512x512/apps" "$HOME/.local/bin"
if [[ ! -e $image && ! -L $image ]]; then
    [[ -f $source_image && ! -L $source_image ]] || { echo 'Prepare a trusted ReDroid image first.' >&2; exit 1; }
    tmp=$(mktemp -- "$data/.image.XXXXXXXX")
    trap 'rm -f -- "$tmp"' EXIT
    cp --reflink=auto --sparse=always -- "$source_image" "$tmp"
    ln -T -- "$tmp" "$image"
fi
[[ -f $image && ! -L $image ]] || { echo 'Invalid Android image path.' >&2; exit 1; }
install -m 755 target/release/featherdroid "$HOME/.local/bin/featherdroid"
install -m 644 packaging/featherdroid.png "$base/icons/hicolor/512x512/apps/featherdroid.png"
escape_desktop_exec() {
    local s=$1
    s=${s//\\/\\\\}
    s=${s//\"/\\\"}
    s=${s//\`/\\\`}
    s=${s//\$/\\\$}
    s=${s//%/%%}
    printf '%s' "$s"
}
exec_bin=$(escape_desktop_exec "$HOME/.local/bin/featherdroid")
for edition in general lite; do
    desktop-file-install --dir="$base/applications" --set-key=Exec \
        --set-value="\"$exec_bin\" --$edition --player" "packaging/featherdroid-$edition.desktop"
done
printf 'Installed FeatherDroid General and Lite in your applications menu.\n'
