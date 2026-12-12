#!/bin/sh
export PATH=/bin:/usr/bin:/sbin HOME=/root TMPDIR=/tmp NO_COLOR=1 CI=true
/bin/busybox mount -t devtmpfs devtmpfs /dev || exit 1
exec >/dev/hvc0 2>&1 </dev/null
/bin/busybox --install -s /bin
(
    set -eu
    mount -t proc proc /proc
    mount -t sysfs sys /sys
    mkdir -p /work /tmp /root /dev/shm /grove
    cd /work
    tar xf /source.tar
    uname -sm
    /bin/sh -eu /grove-job
)
status=$?
printf '\n@RESULT@=%d\n' "$status"
/bin/busybox poweroff -f
