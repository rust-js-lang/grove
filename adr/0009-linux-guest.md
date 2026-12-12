# ADR 0009 — Run trusted M1 jobs in disposable ARM64 Linux guests

Accepted · Recorded 2026-12-12

## Context

One Apple Silicon Mac needs to run real Rust.js checks offline after input
preparation. Each attempt owns all writable state and must prove cleanup.

## Alternatives

A native Bun baseline was fast but global writes and detached children outlive
a temporary HOME. A full macOS VM needs a restore image and a bootable disk.
[Apple Container](https://github.com/apple/container) offers lightweight Linux
VMs and OCI support with a separately installed system service. [Cilicon and
RunnerVM](../docs/research/self-hosted-git.md) illustrate per-job VMs.
We verified a smaller guest boot and four Rust.js tests locally before choosing.

## Decision

Use [Virtualization.framework](https://developer.apple.com/documentation/virtualization)
directly through a small linked Objective-C bridge. Launch one process per
attempt with no NIC, shared directories or block devices. Package source and
tools in [initramfs](https://docs.kernel.org/filesystems/ramfs-rootfs-initramfs.html).
Verify inputs against SHA-256 pins in source. Kill or reap the helper before deleting the per-attempt boot files.

## Consequences

M1 requires an entitled binary on Apple Silicon and supports a bounded Linux
ARM64 workload. It cannot certify macOS or Ubuntu x86 parity. Measure boot
and preparation separately before adding other execution backends.

[Execution boundary](../DESIGN.md#execution-boundary)
