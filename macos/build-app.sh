#!/bin/bash
set -euo pipefail

repo_dir=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo_dir"

if [[ $(uname -s) != Darwin ]]; then
    echo "Build Headroom.app on macOS." >&2
    exit 1
fi

host=$(rustc -vV | sed -n 's/^host: //p')
target_dir=${CARGO_TARGET_DIR:-"$repo_dir/target"}
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
cargo build --locked --release --target "$host" --target-dir "$target_dir"

bundle_dir="$target_dir/macos"
bundle="$bundle_dir/Headroom.app"
mkdir -p "$bundle_dir"
stage=$(mktemp -d "$bundle_dir/.headroom.XXXXXX")
trap 'rm -rf "$stage"' EXIT

app="$stage/Headroom.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$target_dir/$host/release/headroom" "$app/Contents/MacOS/headroom"
install -m 644 macos/Info.plist "$app/Contents/Info.plist"
install -m 644 macos/Headroom.icns "$app/Contents/Resources/Headroom.icns"
plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "$version" "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"

rm -rf "$bundle"
mv "$app" "$bundle"
printf '%s\n' "$bundle"
