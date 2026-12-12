set -eo pipefail
cd /
mkdir -p /opt/rust /root/.cargo
for f in /*.apk; do
    gzip -dc "$f" >/tmp/package.tar
    tar xf /tmp/package.tar
done
for f in /*.tar.xz; do
    /usr/bin/xz -dc "$f" >/tmp/package.tar
    tar xf /tmp/package.tar -C /opt/rust --strip-components=2
done
rm /tmp/package.tar
tar xf /vendor.tar
cp /vendor/config.toml /root/.cargo/config.toml
cat >/grove/rust-env <<'ENV'
export PATH=/opt/rust/bin:/usr/bin:/bin:/sbin
export LD_LIBRARY_PATH=/opt/rust/lib
export RUSTFLAGS=-Ctarget-feature=-crt-static CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true
ENV
. /grove/rust-env
rustc -vV
cargo --version
