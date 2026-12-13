# Architecture decision records

[DESIGN.md](../DESIGN.md) describes the current system design. Each record
here explains one choice, what prompted it and its consequences. Accepted
means adopted in the design. Implementation status is tracked separately.

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](0001-reuse-the-existing-cluster-stack.md) | Reuse the existing cluster stack | Superseded |
| [0002](0002-publish-verified-git-history.md) | Publish verified Git history to GitHub | Accepted |
| [0003](0003-standalone-grove.md) | Build Grove as a standalone Rust platform | Accepted |
| [0004](0004-two-enrollment-paths.md) | Support local and remote runner enrollment | Accepted |
| [0005](0005-disposable-execution.md) | Make execution disposable and persistence optional | Accepted |
| [0006](0006-reusable-actions-and-workflows.md) | Separate step reuse from workflow reuse | Accepted |
| [0007](0007-incremental-github-migration.md) | Migrate GitHub Actions incrementally | Accepted |
| [0008](0008-single-mac-first.md) | Start on one Mac and add capacity by joining runners | Accepted |
| [0009](0009-linux-guest.md) | Dispose of Linux ARM64 guests per attempt | Accepted |
| [0010](0010-local-coordination.md) | Local durable coordination and reusable plans | Accepted |
| [0011](0011-attempt-receipts.md) | Fence cleanup and results by delivery | Accepted |
| [0012](0012-offline-compiler.md) | Provision frozen Rust compiler builds | Accepted |
| [0013](0013-workspace-inputs.md) | Prepare Linux workspace dependencies and a shallow guest repository | Accepted |
| [0014](0014-runner-link.md) | Delegate one plan over a mutually authenticated connection | Accepted |
| [0015](0015-compiler-qualification.md) | Bind a named runner to its own verified compiler proof | Accepted |
| [0016](0016-runner-pairing.md) | Pair a foreground worker with a one-use invitation | Accepted |
| [0017](0017-parallel-standalone.md) | Dispatch independent standalone files across selected runners | Accepted |
| [0018](0018-corpus-selection.md) | Record and verify exact Rust.js corpus membership | Accepted |
| [0019](0019-workflow-inventory.md) | Inspect committed GitHub Actions definitions before shadow runs | Accepted |
| [0020](0020-commit-replay.md) | Replay a full local commit without switching branches | Accepted |
| [0021](0021-targeted-bun.md) | Verify explicitly selected Rust.js Bun files in a workspace guest | Accepted |
| [0022](0022-corpus-controls.md) | Verify corpus controls and exact case coverage together | Accepted |
| [0023](0023-gnu-native.md) | Use ARM64 GNU Linux for native corpus comparisons | Accepted |
| [0024](0024-corpus-pool.md) | Divide a corpus selection among workspace runners | Accepted |
| [0025](0025-hosted-verification.md) | Test Grove against public Rust.js on hosted runners | Accepted |
| [0026](0026-grove-and-forge.md) | Keep Grove and Forge independently usable | Accepted |
| [0027](0027-host-budget.md) | Schedule host checks with CPU and RAM reservations | Accepted |

## Recording a decision

1. For an architectural choice, copy [the template](template.md) to the next
   four-digit number and a short descriptive filename. Never reuse a number.
2. Describe the problem, alternatives, decision and consequences. Link the
   relevant section of DESIGN.md and any research. Add a row above.
3. When accepting a decision, update DESIGN.md in the same change. Keep
   proposals out of the current design until they are accepted.
4. To reverse a decision, add a new record. Mark the old one superseded and
   link both directions. Preserve its original reasoning and date.

The first six records reconstruct the design history from the linked commits.
