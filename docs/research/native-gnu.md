# Native comparison platform for the Rust.js corpus

The first complete ARM64 run at Rust.js a2ccd87 on Grove 2618390
finished 3,242 tests in a guest taking 1,264 seconds including setup.
3,237 passed. io_error_from_raw_os_error.rs compared musl's “No error
information” with Rust.js's Linux “Success” and “Unknown error” messages.
All four stack_overflow cases saw SIGSEGV from the native executable
instead of the expected Rust abort. All 14 controls passed. The guest
was destroyed and the failed run stayed failed.

The project's test/support.ts invokes rustc directly. Cargo settings
alone cannot change these comparisons. test/programs.ts also explicitly
selects wasm32-wasip1 for some directives. Respect that target. Use the
same pinned Rust version and ARM64 instruction set for the other native
programs with the aarch64-unknown-linux-gnu standard library and an
isolated glibc sysroot. Keep the compiler build and JS runtimes on musl.

## Inputs and checks

- Use the Rust 1.100.0 GNU standard library from the same dated Rust
  distribution. Its digest comes from the adjacent .sha256 file.
- Debian trixie's main/binary-arm64/Packages.xz lists libc6, libc6-dev
  and libgcc-s1 with their SHA-256 digests. The dated Debian snapshot
  downloads match those digests. [Grove's pins](../../src/rust-inputs.txt)
  specify the complete URLs and hashes.
- Guest binutils and xz extract only data.tar.xz under /opt/gnu. No
  Debian maintainer scripts run. GNU ld resolves startup objects and
  linker scripts under that sysroot. Pin the ELF interpreter and embed
  a runtime library search path. Check actual loader resolution and run
  a probe. Keep the system loader and global library search path intact.
- ARM64 glibc tests a Linux ABI. It cannot establish parity with every
  Ubuntu x86-64 job or with Darwin. A new build and input set require
  restaging and renewed qualification.
