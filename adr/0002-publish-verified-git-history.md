# ADR 0002 — Publish verified Git history to GitHub

Accepted · Recorded 2026-12-12 · [Design revision 3e59131](https://github.com/rust-js-lang/grove/commit/3e59131)

## Context

Rust.js needs uninterrupted private development and periodic public updates with stable commit IDs.

## Alternatives

Pushing every change immediately would publish work in progress. Weekly squash commits would lose shared ancestry.

## Decision

Keep a local Git main and publish an approved, verified prefix to public main by fast-forward. Prepare a weekly preview. Exclude other refs and stop on divergence.

## Consequences

Every ancestor becomes public and needs review. A full mirror could leak unrelated refs. Squashing would change commit IDs. The cluster needs independent recovery copies between publications.

[Current design](../DESIGN.md#github-publication)
