# ADR 0012 — Stage the compiler and dependency sources separately

Accepted · 2026-12-12

## Context

Rust.js uses rustc internals, Git dependencies, local patches and Wasm
targets. The small guest cannot compile it. A real compiler proof has to
build from the same revision as the case and generated standard library.

## Alternatives

Copying a host target directory would import Darwin binaries and invisible
prior build state. A networked guest running rustup and Cargo would have to
resolve dependencies repeatedly. [Cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html)
can prepare registry and Git sources together. [Source replacement](https://doc.rust-lang.org/cargo/reference/source-replacement.html)
lets a frozen build consume them without editing project manifests. A
prototype using a clean Cargo home built the compiler in Alpine and ran
the adapter case with matching output.

## Decision

Use a separate explicit provisioning command. Pin the host Cargo and
rustc used for dependency resolution, the Linux musl distribution including
rustc-dev, both Wasm targets, the linker and its libraries. Record SHA-256
pins in the binary. Require the reviewed Rust.js toolchain manifest and
use Cargo.lock to locate a content-addressed source bundle. Check the bundle
and guest packages before boot. Include their identities in the plan digest.

The assignment carries the vendored sources. The runner supplies the pinned
guest packages through the existing private initramfs. Use six virtual CPUs
and 14 GiB RAM for Rust. Keep the smaller guest for shell and Bun jobs.
Use dynamic linking for Cargo builds that load rustc internals on musl.

## Consequences

Provisioning uses the network and a temporary empty Cargo home. The job
has no network access, host mounts, incremental artifacts or previous
compiler. The compiler profile compares successful native and JS execution
of one case. Its verdict cannot qualify the full test suite. Toolchain
updates require new pins. A lockfile change needs another stage.

[Current design](../DESIGN.md#compiler-verification)

### Recovery amendment

TempDir deletion alone misses SIGKILL. Record a random scratch identifier
and process group before allocation. Put downloads, the archive checkout,
host tools and Cargo home inside that reservation. On success wait for
all tools and remove scratch before releasing the slot. On an ordinary error verify that only the group leader remains and clean before returning the original error. After a crash or
interruption reconcile on the next admission or explicit recovery. Probe
group existence without sending a terminating signal. A live or uncertain
group keeps the runner quarantined. Never infer ownership from a directory
prefix. Test by killing the group leader while Cargo still runs.
