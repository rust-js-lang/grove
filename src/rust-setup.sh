set -eo pipefail
cd /
mkdir -p /opt/rust /root/.cargo
for f in /*.apk; do
    case "$f" in /node-*) continue ;; esac
    gzip -dc "$f" >/tmp/package.tar
    tar xf /tmp/package.tar
    rm "$f"
done
for f in /*.tar.xz; do
    /usr/bin/xz -dc "$f" >/tmp/package.tar
    tar xf /tmp/package.tar -C /opt/rust --strip-components=2
    rm "$f"
done
rm /tmp/package.tar
tar xf /vendor.tar
rm /vendor.tar
# Rust.js canonicalizes dependency locations from std MIR using Rust's
# library/vendor layout. Preserve that path for the merged offline sources.
mkdir -p /library
mv /vendor/crates /library/vendor
sed 's|/vendor/crates|/library/vendor|g' /vendor/config.toml >/root/.cargo/config.toml
# Project tooling invokes Cargo and rustc with rustup-style selectors.
# Only the one installed, checksum-pinned toolchain may be selected.
mkdir -p /grove/bin
cat >/grove/bin/cargo <<'SH'
#!/bin/sh
case "${1-}" in
    +1.100.0) shift ;;
    +*) echo "Unsupported Rust toolchain $1" >&2; exit 1 ;;
esac
exec "/opt/rust/bin/${0##*/}" "$@"
SH
chmod +x /grove/bin/cargo
ln -s cargo /grove/bin/rustc
cat >/grove/rust-env <<'ENV'
export PATH=/grove/bin:/opt/rust/bin:/usr/bin:/bin:/sbin
export LD_LIBRARY_PATH=/opt/rust/lib
export RUSTFLAGS=-Ctarget-feature=-crt-static CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true
ENV
. /grove/rust-env
rustc -vV
cargo --version
test "$(cargo +1.100.0 --version)" = "$(cargo --version)"
test "$(rustc +1.100.0 --version)" = "$(rustc --version)"
if cargo +nightly --version 2>/dev/null; then exit 1; fi
