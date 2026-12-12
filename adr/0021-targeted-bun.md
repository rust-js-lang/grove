# ADR 0021 — Run explicitly selected Bun files with the Rust.js compiler

Accepted · 2026-12-13

## Context

A developer changing Rust.js diagnostics or emission needs to run the
corresponding test files. [The compiler suite](../docs/research/targeted-bun.md)
uses project setup and a second locked Rust workspace.

## Alternatives

A single Bun invocation shares counts across files. A guest per file
rebuilds the compiler repeatedly. Running scripts/test.ts without the
complete set of browser and timing inputs would imply broader coverage
than the targeted check provides.

## Decision

Accept explicit top-level .test.ts paths, resolve unique regular files
in the same committed archive and store the sorted list in the manifest.
Run each file in a separate Bun process with the project preload, in one
fresh workspace guest. Require a successful exit and verify each file's
evidence at the coordinator. Stream output to the bounded guest console
so excessive logs terminate the attempt even while a file is running.
Require lo to be the only interface
and enable it inside this guest for tests that use a localhost server. Named placement requires workspace eligibility.

Stage the optional serde workspace alongside the root and standard
library using Cargo vendor --locked. Bind its lockfile and manifest
to a new shared vendor key. Retain the existing bundle integrity and
workspace qualification rules.

## Consequences

Restage Rust inputs after upgrading. Shared guest state can affect files
within a single selection. Every later run starts clean. No browser or
additional services are installed. A file with skipped tests cannot pass
this profile. The job is subject to the large guest time and console
limits. [Workspace checks](../DESIGN.md#workspace-verification) and
selection still cover only part of CI.
