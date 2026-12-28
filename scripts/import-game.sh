#!/usr/bin/env bash
set -euo pipefail
umask 077
export LC_ALL=C

die() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && -n $2 ]] || die "Usage: $0 PACKAGE NEW_OUTPUT_DIR"
package=$1
out=${2%/}
case "$package" in
  com.mobilechess.gp|com.netmarble.skiagb) ;;
  *) die 'Choose com.mobilechess.gp or com.netmarble.skiagb.' ;;
esac
[[ -n $out && ! -e $out && ! -L $out ]] || die 'Choose a new output directory.'
command -v adb >/dev/null || die 'Install Android platform-tools (adb) first.'
[[ $(adb -d get-state) == device ]] || die 'Connect one USB phone you own and authorize USB debugging on it.'
paths=$(adb -d shell pm path "$package") || die 'Cannot read package paths from the phone.'
[[ -n $paths ]] || die 'Game not installed on this phone.'

parent=$(dirname -- "$out")
mkdir -p -- "$parent"
work=$(mktemp -d -- "$parent/.import-game.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
count=0
total=0
max_file=$((512 * 1024 * 1024))
max_set=$((1536 * 1024 * 1024))
while IFS= read -r line; do
  line=${line%$'\r'}
  [[ $line == package:/data/app/* ]] || die 'Unexpected package location.'
  remote=${line#package:}
  name=${remote##*/}
  dir=${remote%/*}
  [[ $dir =~ ^/data/app/([a-zA-Z0-9_~=+-]+/)?[a-zA-Z0-9_.+=-]+$ ]] || die 'Unexpected game directory.'
  [[ ${dir##*/} == "$package"-?* ]] || die 'Unexpected package name.'
  [[ $name == base.apk || $name =~ ^split_[a-zA-Z0-9_.-]+\.apk$ ]] || die 'Unexpected APK name.'
  [[ ! -e $work/$name && ! -L $work/$name ]] || die 'Duplicate APK name.'
  (( ++count <= 64 )) || die 'Too many APK files.'
  # A byte stream cannot recurse into a directory. Read one extra byte to detect overflow.
  remaining=$((max_set - total))
  limit=$((remaining < max_file ? remaining : max_file))
  adb -d exec-out cat "$remote" </dev/null | head -c "$((limit + 1))" > "$work/$name" ||
    die "Cannot read $name within the APK size limits."
  [[ -f $work/$name && ! -L $work/$name ]] || die 'Expected a regular APK file.'
  size=$(stat -c '%s' -- "$work/$name")
  (( size >= 5 && size <= max_file )) || die 'APK size out of range.'
  (( (total += size) <= max_set )) || die 'APK set exceeds 1536 MiB.'
  [[ $(head -c 4 -- "$work/$name") == $'PK\003\004' ]] || die 'Invalid APK header.'
  chmod 0600 -- "$work/$name"
done <<< "$paths"
[[ -f $work/base.apk ]] || die 'Missing base.apk.'
mv -nT -- "$work" "$out"
[[ ! -e $work ]] || die 'Cannot publish APKs without replacing existing files.'
trap - EXIT
printf 'Copied %d APKs. Start FeatherDroid with --apk %q\n' "$count" "$out"
