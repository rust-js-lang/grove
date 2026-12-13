#!/bin/sh
set -eu
cd "$(dirname "$0")"
# Bind signing to this build's native output even with custom Cargo defaults.
host=$(rustc -vV | sed -n 's/^host: //p')
test "$host" = aarch64-apple-darwin
cargo build --release --locked --target "$host" --target-dir "$PWD/target"
mkdir -p target/release
tmp=$(mktemp target/release/grove.XXXXXXXX)
trap 'unlink "$tmp" 2>/dev/null || true' EXIT
cp "target/$host/release/grove" "$tmp"
chmod 755 "$tmp"
codesign --force --identifier grove --sign - --entitlements grove.entitlements "$tmp"
codesign --verify "$tmp"
mv -f "$tmp" target/release/grove
