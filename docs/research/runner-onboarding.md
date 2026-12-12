# How easy is it to add one more Mac?

December 12, 2026 · Design research. GitHub Actions is the primary usability
baseline. These observations come from published instructions and source
inspection. No timed installations have been performed. Grove is a proposal.

## What the operator actually does

Assume an existing controller or hosted account and an Apple Silicon mini
that has completed macOS setup. Include all preparation specific to each
runner. Compare default documented paths separately from custom automation.

| System | Start and authorize | Know it worked | Keep it running |
| --- | --- | --- | --- |
| GitHub Actions | In repo or org Settings → Actions → Runners, choose New self-hosted runner, macOS and ARM64. Paste the generated download and extraction commands, run config.sh with URL and one-hour token, then run.sh. No SSH setup. | Terminal reports it is listening. The runner appears in Settings. Default labels describe OS and architecture. | For a persistent Mac, stop foreground execution and use svc.sh install and svc.sh start. |
| Takt | From a controller, run takt join HOST over trusted SSH. Alternatively install locally, discover a coordinator and approve the displayed code. | Remote join waits for an online worker and reports capabilities. The local wizard can run a small echo job. | Installer handles the worker service. Check whether the selected mode requires login. |
| GitLab Runner | Download the matching binary, register with a runner authentication token and choose an executor. | Verify the runner in GitLab and exercise a matching pipeline. | Install and start the LaunchAgent from a local GUI session. Account for user login after restart. |
| Current Mac cluster | Configure SSH and host inventory, provision the host, select its pool profile and verify the runner. | Check the pool and run an eligible task. | Existing provisioning maintains the service. Full agent onboarding includes unrelated work, so exclude that time. |
| Grove target | Select Add runner and paste one generated command on the mini and confirm the code on the controller, or run grove join HOST from the MacBook when SSH is already trusted. | Show connected immediately. Independently report preparedness and proof for each Rust.js capability. | Install persistence in the same flow. Test actual reboot recovery and report OS prompts. |

### Evidence

- GitHub documents [registration](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/add-runners),
  [macOS service setup](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/configure-the-application),
  [labels](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/use-in-a-workflow)
  and [network requirements](https://docs.github.com/en/actions/reference/runners/self-hosted-runners).
  GitHub also offers [runner APIs](https://docs.github.com/en/rest/actions/self-hosted-runners)
  for teams that automate setup. Record any existing automation in the comparison.
- Takt at dd6c69e — [SSH join](https://github.com/crmne/takt/blob/dd6c69e59c78f81dfb2004ab7c21de166eec8835/cmd/takt/join.go#L314),
  [approval](https://github.com/crmne/takt/blob/dd6c69e59c78f81dfb2004ab7c21de166eec8835/internal/coord/pair.go)
  and [first job](https://github.com/crmne/takt/blob/dd6c69e59c78f81dfb2004ab7c21de166eec8835/cmd/takt/onboard.go#L281).
- GitLab documents [registration](https://docs.gitlab.com/runner/register/)
  and [macOS installation and login constraints](https://docs.gitlab.com/runner/install/osx/).
- Local fleet evidence in mac-cluster includes machine-setup/setup,
  docs/new-mac-runbook.md and tools/fleetd/crates/fofa/src/roles/pool.rs.

## Design decisions

1. **Copy GitHub's short path.** One place to add a runner, one copy action,
   visible expiration and immediate confirmation on both ends. Detect the
   architecture on the Mac. The owner should never need to edit an inventory,
   choose threads or supply a GitHub credential to Grove.
2. **Keep Takt's remote convenience.** A configured mini should be reachable
   from the MacBook without visiting it. A fresh Mac should be able to join
   without enabling Remote Login. Both paths call the same enrollment logic.
3. **Make useful work visible.** A GitHub workflow can install dependencies
   and run the same qualification check. Include this in the GitHub trial.
   Grove's proposed convenience is to do that automatically and expose the
   outcome before assigning real jobs. Show progress while preparing Rust.
4. **Count recovery costs.** Include automatic startup, macOS prompts and
   the effort of retrying an interrupted install. Make the next action
   explicit and preserve already downloaded, verified dependencies.

## Repeatable benchmark

Use the same Mac and clean OS image, same network, identical known-good
Rust.js SHA and case, matched caches and equivalent admin permissions.
Use a private test repository with trusted code for GitHub Actions. Record
controller preparation, bundle generation and workflow authoring once,
separately from onboarding each additional mini.

Run two scenarios. A fresh Mac has local Terminal access only. A managed
Mac already trusts the MacBook over SSH. Include SSH bootstrap time whenever
a path requires setting it up. Include the operator's time at both machines.
Run each scenario at least five times per system with caches disabled.
Report medians, ranges and failures. Count image preparation and transfer
explicitly. Once optional cache integrations exist, measure five additional
runs with warm external caches and an unregistered runner. Report separately.

| Stopwatch from starting Add runner | Proof |
| --- | --- |
| Connected | The controller sees this unique runner online. |
| Persistent | Its service survives closing Terminal and reconnects. Test a reboot separately and record any required login. |
| Useful | This exact runner builds the same compiler and passes the native-vs-JS adapter_drops.rs case. Route only to that machine and verify its identity in the receipt. |

Measure [verified cleanup](../../DESIGN.md#completion-protocol) separately from time to first
test result. Record residual files, processes, global tool changes and time
until the runner can accept a fresh job. Mark unavailable guarantees explicitly.

Record active operator seconds, elapsed time at each milestone, copy/paste
actions, prompts, machine switches, bytes transferred and manual fixes.
For GitHub, target a dedicated label on the new runner. For each product
repeat with an interrupted download and an expired enrollment where supported.
Measure repair time and check for duplicate registrations.

**Decision rule.** Match or beat GitHub's median hands-on time to a persistent
runner on a fresh Mac, with no extra manual configuration. Compare time to a
verified result independently. A shorter command alone cannot support a
speed claim. Report any regression and the setup step responsible.

For future Grove features, document the closest existing workflow, its
prerequisites, the behaviors to adopt or change and a reproducible test
before claiming an improvement.
