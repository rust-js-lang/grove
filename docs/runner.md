# First milestone — one mini, one Rust.js result

[GitHub Actions is the usability baseline](research/runner-onboarding.md).
Support two entry points for the first milestone.

- **Fresh Mac.** On the controller, choose Add runner (CLI equivalent
  `grove runner add`). Paste the generated installer command into Terminal
  on the mini and confirm the code on the controller.
  No Remote Login, preinstalled Grove CLI or inventory required.
- **Managed Mac.** Run `grove join machine-11.local` on the MacBook using
  existing trusted SSH access.

Show **connected** as soon as registration succeeds. Show preparation
progress and eligible checks separately.
Success means the named mini returned a verified Rust.js result through
Grove's normal job path and proved [cleanup](execution.md). Another idle
Mac cannot satisfy this check.

## Starting conditions

The coordinator on 04 holds a trusted Rust.js snapshot, a signed runner
release and a prepared dependency bundle for the target Mac. The MacBook
has a Grove administrator identity. The mini has completed macOS setup
and has either local Terminal access or trusted SSH access. Report any required macOS consent or
administrator prompt separately. Measure hands-on time and download time
independently.

## Join protocol

1. **Inspect.** For remote join verify the SSH host key. For local join
   generate a command containing the coordinator address, key pin and an
   expiring request ID. Keep credentials out of shell history. Verify the
   bootstrap download against the pin before execution. Both paths detect OS,
   architecture, memory, CPU and free disk. Test access from the mini to the
   pinned Grove endpoint. A failed preflight leaves the mini unchanged.
2. **Install.** Transfer the verified binary over pinned HTTPS or SSH and install
   a launchd service running as a restricted account. Limit changes to
   Grove's service, identity and owned storage. Leave global Git settings,
   agent logins, FileVault, auto-login and power policy alone.
3. **Enroll.** Generate a key on the mini. For local join,
   confirm the matching short code on the controller, bound to the cluster,
   request and runner public key. Expire unused requests after ten minutes.
   For SSH join use the authenticated controller session directly. In either case,
   authorize one short-lived enrollment bound to that public key and cluster.
   The runner connects outbound over TLS, verifies the coordinator identity
   and proves possession of its key. Issue a revocable machine credential
   with access to assigned inputs and results only. No GitHub token, AI
   account, publisher key or permanent controller SSH session is required.
4. **Prepare.** Start a disposable qualification guest with caches off.
   Resolve Rust components and targets from the pinned
   rust-toolchain.toml and dependencies from lockfiles. Use Grove's verified
   artifacts. Report missing prerequisites explicitly. Capture the environment
   digest. Browser capability can become ready later.
5. **Prove.** Allow only a Grove qualification job on this runner. Fetch
   the trusted revision, build Rust.js, run test/corpus/adapter_drops.rs
   through native Rust and generated JavaScript, compare observable behavior
   and return the exact case, revision, environment and result. A mismatch
   leaves the runner ineligible. Destroy the guest on every exit. Grant
   the tested capability only after verified cleanup. Record the proven
   environment digest on the coordinator. Each future job prepares its
   declared tools afresh.
6. **Report.** Print the machine name, eligible work, proof ID, timing and
   any remaining action. The coordinator owns progress if the MacBook
   disconnects after enrollment. Repeating join resumes the same identity.

## Recovery and lifecycle

| Situation | Grove behavior |
| --- | --- |
| Installation interrupted | Revalidate completed stages and resume. Avoid duplicate services or records. |
| Same name with a different key | Stop and require explicit replacement. Never transfer trust by name. |
| Worker cannot reach 04 after launch | Show the failed endpoint, service log and next diagnostic in `grove doctor`. Check macOS Local Network permission. |
| Toolchain or runner version changes | Invalidate affected capabilities and qualify again before dispatch. |
| MacBook on battery or asleep | Stop taking new work. Expired jobs return to the queue. |
| Retiring a mini | Drain work, revoke credentials, reject late receipts and remove only Grove-owned installation files when requested. |

## Acceptance tests

- Start on a clean SSH-ready mini with no fleet tools, manual inventory,
  developer accounts or public network. After staging prerequisites on 04,
  one join command produces a valid result on that exact machine.
- Repeat with Remote Login disabled using the local command. Reject an
  expired request, a mismatched code and reuse of an approved request.
- Repeat join, interrupt installation, reboot the mini and reconnect. Verify
  one identity, one service and a fresh heartbeat. Record any OS unlock step.
- Inject a wrong result, a duplicate name, an expired enrollment and a missed
  heartbeat. None can create an eligible runner or a false pass.
- Remove the browser bundle. Corpus work stays available and browser jobs
  wait. Restore the bundle and qualify browser work separately.
- Disconnect the MacBook after enrollment. Verify completion on 04.
- Record time to first verified case, manual interventions, transferred bytes
  and disk consumed for fresh and repeat joins. Check that no project
  toolchain, checkout or mutable job state survived qualification.
