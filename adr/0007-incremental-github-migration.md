# ADR 0007 — Migrate GitHub Actions incrementally

Accepted · Recorded 2026-12-12

## Context

Rust.js already defines its verification in GitHub Actions. Local scripts
also read those YAML files. Rewriting them while changing runners and Git
hosting would make differences in coverage difficult to diagnose.

## Alternatives

- Register the Macs as GitHub runners. This preserves workflow syntax and
  GitHub orchestration, but leaves private development dependent on GitHub.
- Generate a second permanent set of Grove files. That simplifies the first
  translation but creates two definitions that can drift.
- Read a documented subset of GitHub syntax into Grove's own plan. This
  requires compatibility tests but keeps one editable source during migration.

## Decision

Choose the third approach. Start with a read-only audit, replay trusted
revisions, compare results and migrate one workflow at a time. Keep the
existing developer commands. Treat the move of Git hosting as a separate
decision after CI parity. A later switch to native Grove files is optional.

This extends [ADR 0006](0006-reusable-actions-and-workflows.md). Grove's
native schema stays small. A separate reader translates supported constructs
without requiring GitHub's runner software or unrestricted third-party actions.

## Consequences

The first read-only trial requires no tracked edits. Full migration requires
local equivalents for GitHub-dependent tools and evidence of platform parity.
Unsupported required behavior blocks a switch. The maintenance cost is a
versioned compatibility suite against pinned Rust.js revisions.

[Current design](../DESIGN.md#migration-from-github-actions)
