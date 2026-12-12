#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --release --locked
codesign --force --sign - --entitlements grove.entitlements target/release/grove
codesign --verify target/release/grove
