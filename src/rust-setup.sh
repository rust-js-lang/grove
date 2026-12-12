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
# Keep glibc and its startup objects isolated from the musl build toolchain.
mkdir -p /opt/gnu /grove/native
for f in /*.deb; do
    /usr/bin/ar p "$f" data.tar.xz | /usr/bin/xz -dc >/tmp/package.tar
    tar xf /tmp/package.tar -C /opt/gnu
    rm "$f"
done
rm /tmp/package.tar
ln -s usr/lib /opt/gnu/lib
ln -s libgcc_s.so.1 /opt/gnu/usr/lib/aarch64-linux-gnu/libgcc_s.so
cat >/grove/native/gnu-ld <<'LD'
#!/bin/sh
lib=/opt/gnu/usr/lib/aarch64-linux-gnu
exec /usr/bin/ld --sysroot=/opt/gnu -L"$lib" -dynamic-linker "$lib/ld-linux-aarch64.so.1" \
    -rpath "$lib" "$lib/Scrt1.o" "$lib/crti.o" "$@" "$lib/crtn.o"
LD
cat >/grove/native/rustc <<'RUSTC'
#!/bin/sh
for arg in "$@"; do
    case "$arg" in --target|--target=*) exec /grove/bin/rustc "$@" ;; esac
done
exec /grove/bin/rustc "$@" --target=aarch64-unknown-linux-gnu -Clinker-flavor=ld -Clinker=/grove/native/gnu-ld
RUSTC
chmod +x /grove/native/gnu-ld /grove/native/rustc
# Prove the native execution environment before any project build.
(
    export PATH=/grove/native:$PATH LC_ALL=C
    lib=/opt/gnu/usr/lib/aarch64-linux-gnu
    test "$(rustc +1.100.0 --version)" = "$(rustc --version)"
    if rustc +nightly --version 2>/dev/null; then exit 1; fi
    rustc --target wasm32-wasip1 --print cfg | grep -Fx 'target_arch="wasm32"'
    rustc --target=wasm32-wasip1 --print cfg | grep -Fx 'target_os="wasi"'
    echo 'fn main() { assert!(cfg!(all(target_arch="aarch64",target_env="gnu"))); }' >/tmp/oracle.rs
    rustc /tmp/oracle.rs -o /tmp/oracle
    readelf -l /tmp/oracle | grep -F "Requesting program interpreter: $lib/ld-linux-aarch64.so.1]"
    "$lib/ld-linux-aarch64.so.1" --list /tmp/oracle >/tmp/libs
    grep -F "libc.so.6 => $lib/libc.so.6 " /tmp/libs
    grep -F "libgcc_s.so.1 => $lib/libgcc_s.so.1 " /tmp/libs
    /tmp/oracle
    rm /tmp/oracle /tmp/oracle.rs /tmp/libs
    echo 'Verified ARM64 GNU native execution'
)
