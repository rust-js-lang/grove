mkdir -p /usr/bin
test -e /usr/bin/env || ln -s /bin/env /usr/bin/env
# Native modules detect musl by inspecting the system ldd script.
test -x /lib/ld-musl-aarch64.so.1
cat >/usr/bin/ldd <<'LDD'
#!/bin/sh
exec /lib/ld-musl-aarch64.so.1 --list "$@"
LDD
chmod +x /usr/bin/ldd
mkdir -p /opt/node
for f in /node-*.apk; do
    gzip -dc "$f" >/tmp/node.tar
    tar xf /tmp/node.tar -C /opt/node
    rm "$f"
done
rm /tmp/node.tar
# Execute the guest copy of Node directly so process.execPath works for
# fork and child processes without overriding their loader environment.
/opt/node/lib/ld-musl-aarch64.so.1 --library-path /opt/node/lib:/opt/node/usr/lib /opt/node/usr/bin/patchelf \
    --set-interpreter /opt/node/lib/ld-musl-aarch64.so.1 \
    --set-rpath /opt/node/lib:/opt/node/usr/lib /opt/node/usr/bin/node
cat >/bin/node <<'NODE'
#!/bin/sh
export NODE_ICU_DATA=/opt/node/usr/share/icu/78.1
exec /opt/node/usr/bin/node "$@"
NODE
chmod +x /bin/node
node --version
test "$(node --version)" = v26.13.1
tar xzf /modules.tgz
rm /modules.tgz
