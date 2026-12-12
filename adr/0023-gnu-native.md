# ADR 0023 — Compare Rust.js corpus programs against ARM64 GNU Linux

Accepted · 2026-12-13

## Context

The first complete run exposed [five platform differences](../docs/research/native-gnu.md)
in native programs on Alpine. Linux error messages and stack overflow
behavior are observable parts of the comparison.

## Alternatives

Changing expected output or dropping cases would invalidate the comparison.
Replacing every guest tool with a GNU build would also change the compiler,
Cargo, Node, Bun and installed modules under test.

## Decision

Keep the Alpine build environment. Use an isolated, pinned ARM64 glibc
sysroot and the same Rust release's GNU standard library for native
executables in the standalone compiler comparison and corpus harness.
Scope the rustc driver to those invocations. Explicit targets such as
WASI pass through unchanged. Use the existing GNU linker from binutils.
Verify the resulting ELF interpreter, loaded libc and unwind library and
execution in the guest. Preserve Rust.js case outcomes verbatim.

## Consequences

The additional downloads are part of the Rust tool inventory, vendor
recipe, dispatch manifest and worker build check. Restage and requalify.
The guest still builds Rust.js with a musl host compiler. Cargo builds,
other test files and Node's native modules retain their current platform.
No native build cache crosses guests. Revisit target-specific cache keys
before enabling any persistent reuse.
