# ADR 0026 — Keep Grove and Forge independently usable

Accepted · 2026-12-13

## Context

Grove aims to replace GitHub for a team's development workflow. Forge
speeds up builds and tests for developers using any CI provider. Rust.js
already ships a [Forge scheduler](https://github.com/rust-js-lang/rust-js/blob/a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b/scripts/forge.ts)
that can balance work inside a fixed corpus partition.

## Alternatives

Requiring Forge for every Grove job would tie unrelated projects to one
build tool. Moving Forge into Grove would make its local and GitHub Actions
users depend on the hosting platform. Reimplementing its optimizations in
Grove would give Rust.js two build schedulers to maintain.

## Decision

Keep the standalone platform boundary in [ADR 0003](0003-standalone-grove.md).
Grove owns repositories, collaboration, workflow orchestration, runner
placement, isolation, verification and publication. Projects may invoke
Forge through ordinary workflow steps for build acceleration, test selection,
parallel execution, caching and profiling. Forge remains usable without
Grove. Rust.js defines its own correctness rules.

## Consequences

The integration boundary is a declared command with explicit inputs,
resource limits and results. A project can change build tools without
changing its repository host or runner enrollment. Each integration must
preserve the project's required coverage and Grove's cleanup guarantees.

For Rust.js, compare direct and Forge-assisted runs at the same revision.
Require the same cases, control titles and verdicts, including on a known
failure. Verify that Grove still runs a workflow without Forge and that
Forge still runs on a developer machine or GitHub Actions without Grove.

[Product vision](../DESIGN.md#product-vision) · [Ownership](../DESIGN.md#ownership)

## Building Grove with Forge

In the other direction, Grove is a client of Forge's general host task
runner. Its tracked manifest defines a short edit loop, signed verification
and opt-in VM suites. Keep signing, fixture selection, staged input checks
and guest recovery in Grove. Host tasks run trusted code directly. A host
task result cannot substitute for a guest receipt or authorize publication.
Keep direct CI commands independently usable and test their agreement with
the local check graph. This adds a small maintenance cost when checks change.
