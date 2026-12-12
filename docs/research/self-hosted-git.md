# Free self-hosted Git and CI for Rust.js

Research snapshot · 12 December 2026 · [Grove design](../../DESIGN.md) · [Runner onboarding](runner-onboarding.md)

**Test Gitea first, Forgejo second.** They already solve private Git hosting,
review, Actions-style workflows and runner coordination. OneDev is the most
interesting alternative if workflow conversion is acceptable. Treat GitLab
as a broader platform benchmark. For a comparison with minimal infrastructure,
include bare Git over SSH and a small explicit publisher.

Grove is a design plus an offline Git experiment. The products below ship
software today. This is a documentation and source comparison with a static
Rust.js inventory. No candidate was deployed, timed or certified compatible.
The recommendation is a benchmark, with no change to Grove's standalone
[decision](../../adr/0003-standalone-grove.md).

## Scope

Free means software with a self-hostable, no-license-fee edition relevant to
personal projects. Hardware, operations, hosted services and premium features
are separate. A Git forge is a repository server with collaboration tools.
CI services, emulators and VM managers solve parts of that problem and are
listed separately. This survey covers practical candidates we could identify,
not every fork, demo or abandoned project. A listed project has not
necessarily been vetted for maintenance, licensing of every dependency or
production use. A gap means the reviewed material did not establish the
capability we need. It is not proof that an extension cannot provide it.

## Evidence from Rust.js

At [a2ccd87](https://github.com/rust-js-lang/rust-js/tree/a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b/.github/workflows),
we parsed all 12 workflow files and inspected four local composite actions.
Counts below are definitions before expansion. They exclude steps inside the
composites, repeated calls and matrix fan-out.

| Observation | What a candidate must demonstrate |
| --- | --- |
| 80 job definitions, 72 literal ubuntu-latest, seven workflow calls and one dynamic host | Preserve the actual reference OS, architecture and tools. A label mapped to an arbitrary Linux image or a native Mac shell cannot establish this. |
| 19 matrices, 59 jobs with needs, 64 with if | Compare expanded IDs, skipped checks and failure propagation using real event payloads. |
| 108 local action calls across four definitions | Exercise nested setup and tool paths on a cold worker. |
| 69 checkout@v7, 58 setup-bun@v2 and 36 setup-node@v7 | Verify exact action versions and provide their downloads and toolchains locally for offline use. |
| 59 upload-artifact@v7, 22 download-artifact@v8 and one download-artifact@v7 | Round-trip actual test maps and reports between different minis. A cache hit cannot replace a required artifact. |
| 20 job permission declarations and one job environment | Compare effective access and approval semantics. Keep privileged public jobs disabled during trials. |

The strongest migration test is the [Check workflow](https://github.com/rust-js-lang/rust-js/blob/a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b/.github/workflows/check.yml).
It depends on multiple jobs, matrices, artifacts and two calls into
rustc-tests.yml. Beyond YAML, [ci.ts](https://github.com/rust-js-lang/rust-js/blob/a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b/scripts/ci.ts)
reads GitHub job and artifact APIs, [artifacts.ts](https://github.com/rust-js-lang/rust-js/blob/a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b/scripts/artifacts.ts)
uses gh run download and [testMap.ts](https://github.com/rust-js-lang/rust-js/blob/a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b/scripts/testMap.ts)
expects a revision-specific map. Even perfect discovery of workflow files
leaves those application interfaces to verify. Keep Pages, issue edits and
npm trusted publishing out of local replay.

## Primary comparison

| Choice | Existing Rust.js workflows | Nine minis and a laptop | Fresh environment | GitHub publication |
| --- | --- | --- | --- | --- |
| Gitea community | Reads .github/workflows by default when .gitea/workflows is absent. Check action versions, scopes and expressions. | macOS server and runner service documented. Register with a token. | Host or container labels. A single-job credential does not destroy a Mac guest. | Built-in push mirror warns of force updates. Use a separate approved SHA push. |
| Forgejo | Falls back to .github/workflows. Familiar syntax with intentional differences. | Verify exact Darwin runner distribution or run compatible Linux guests. | Container or ephemeral runner options. Test guest destruction separately. | Push mirror documentation warns about overwrite. Same publication concern. |
| OneDev | Translate to .onedev-buildspec.yml. | Server and agents explicitly support Apple Silicon macOS. | Verify executor choice, guest provisioning and teardown. | A build step supports pushing to GitHub with Force disabled. Add SHA review and verification. |
| GitLab Self-Managed Free | Migrate to .gitlab-ci.yml. | Plan a Linux server environment. macOS runner uses a logged-in user session. | Instance executor supports single-use instances with a suitable provider. Local Mac VM lifecycle requires validation. | Free push mirrors can keep divergent refs. Explicit approval and a pinned public prefix still need policy. |
| CodeYard | Actions-style jobs with its own runner or act. High uncertainty for our exact files. | Separate runner role and join ticket. Confirm Apple Silicon support. | Podman-based execution by default. | Verify or use an explicit Git push. |
| Bare Git over SSH | No workflow engine. | Straightforward local Git service. Bring a CI layer. | Entirely up to that layer. | Explicit fast-forward of a selected commit is a natural fit. |
| Grove target | Inspect in place, explain unsupported behavior and compare actual results. No importer implemented. | Local pairing or remote join plus proof on the new mini. | Disposable guest per attempt and cleanup receipt before pass. Unproven. | Weekly reviewed fast-forward of main, preserving commit IDs. Only local Git behavior tested. |

### Gitea

[Community source and supported systems](https://github.com/go-gitea/gitea)
describe an MIT-licensed, cross-platform service. The [directory setting](https://docs.gitea.com/administration/config-cheat-sheet/)
uses the first matching workflow folder. The [comparison guide](https://docs.gitea.com/usage/actions/comparison/)
documents ignored job environments, differing token scopes and resolution of
unqualified actions. In particular, the Pages and identity-token permissions
in Rust.js are not portable by assumption. The [runner guide](https://docs.gitea.com/runner/1/)
and [label examples](https://docs.gitea.com/runner/labels/) show how the same
Mac can dispatch Linux container jobs or execute directly on the host.
The latter cannot meet Grove's clean-job goal on its own. Test the [artifact
service](https://docs.gitea.com/usage/actions/artifacts/) with exact action
versions. Do not enable the [push mirror](https://docs.gitea.com/usage/repository/repo-mirror/)
against public Rust.js. Even a correct tip mirror can publish a newer,
unapproved change.

### Forgejo

[Forgejo](https://forgejo.org/faq/) is community governed and distributed
under GPLv3+ from v9. The [workflow overview](https://forgejo.org/docs/latest/user/actions/overview/)
and [GitHub differences](https://forgejo.org/docs/latest/user/actions/github-actions/)
make the compatibility boundary explicit. [Action resolution](https://forgejo.org/docs/latest/user/actions/actions/)
can point a short action name at a different source. Pin the same underlying
content before comparing results. [Ephemeral mode](https://forgejo.org/docs/latest/admin/actions/security/)
limits assignments per runner. Measure what remains on disk independently.
Review [mirror behavior](https://forgejo.org/docs/latest/user/repo-mirror/)
before connecting a public destination.

### OneDev and GitLab

[OneDev core](https://github.com/theonedev/onedev/blob/main/license.txt)
uses MIT. See [agent management](https://docs.onedev.io/administration-guide/agent-management),
[server platforms](https://github.com/theonedev/onedev), [build specifications](https://docs.onedev.io/concepts)
and [GitHub sync](https://docs.onedev.io/tutorials/code/repo-mirror).
Its non-forced publishing job is worth benchmarking even if we keep Grove.
Verify the selected distribution exposes each required feature at no charge.

GitLab documents [Linux installation](https://docs.gitlab.com/install/package/),
[GitHub Actions conversion](https://docs.gitlab.com/ci/migration/github_actions/),
[macOS service setup](https://docs.gitlab.com/runner/install/osx/),
[one-use instances](https://docs.gitlab.com/runner/executors/instance/)
and [push mirror divergence](https://docs.gitlab.com/user/project/repository/mirror/push/).
Its migration and administration burden is harder to justify for one project
unless its integrated collaboration features become important.

### Additional integrated forges

| Project | Why consider it | Main question for our use |
| --- | --- | --- |
| [CodeYard](https://github.com/blurskye/codeyard) | Rust, Git over SSH/HTTP, remote runners, Actions-style jobs, LGPL. Closest implementation reference by language. | Verify release maturity, artifacts, actual runner engine and recovery on the minis. |
| [Harness Open Source](https://github.com/harness/harness) | Apache-licensed code hosting, pipelines, development environments and registries in one platform. | Estimate pipeline conversion and what runs offline in the free distribution. |
| [SourceHut](https://opentools.dev/guides/github-alternatives/) | Modular self-hosting, email-based collaboration and builds. Hosted pricing is separate. | Different collaboration and build model. Secondary source used because the primary installation manual was inaccessible. |
| [Tangled](https://tangled.org/) | Separately self-hostable repository nodes and CI workers. | Evaluate federation and identity dependencies on a disconnected LAN. |

## Other Git hosts and collaboration systems

These are candidates when a different priority dominates. Budget separately for
the Rust.js execution layer unless a specific integration passes the tests below.

| Project | Useful capability | Why it ranks below the shortlist for Rust.js |
| --- | --- | --- |
| [Gogs](https://github.com/gogs/gogs) | Small cross-platform Git service, issues, PRs, webhooks. | Its README marks Actions and compute as in development. |
| [GitBucket](https://github.com/gitbucket/gitbucket) | Scala/JVM forge, plugin support and GitHub-like API. | API resemblance alone does not prove Actions, artifact or gh compatibility. |
| [Gitblit](https://github.com/gitblit-org/gitblit) | Java Git hosting and administration. | Useful repository layer if we supply CI. |
| [GitPrep](https://github.com/yuki-kimoto/gitprep) | Portable GitHub-style project hosting. | Does not resolve the cluster execution problem in the reviewed material. |
| [SCM-Manager](https://scm-manager.org/) | Multi-VCS management and extensions. | Managing non-Git repositories brings little value here. |
| [Kallithea](https://kallithea-scm.org/) | Git and Mercurial hosting and review. | Prioritizes repository management over Actions migration. |
| [RhodeCode CE](https://rhodecode.com/open-source) | AGPL community core with multi-VCS management. | Distinguish CE from commercial features. A separate pipeline evaluation is needed. |
| [Pagure](https://packages.fedoraproject.org/pkgs/pagure/pagure/) | Git-centered projects, issues and pull requests. | Evaluate maintenance before deploying. No demonstrated advantage for this fleet. |
| [Gerrit](https://www.gerritcodereview.com/) | Review and replication for large Git installations. | Its review-centered approach is less aligned with Rust.js's direct-to-main loop. |
| [Radicle](https://radicle.dev/) | Peer-to-peer code collaboration on macOS and Linux. | A different synchronization model from our single authoritative main. |
| [Soft Serve](https://github.com/charmbracelet/soft-serve) | Command-line Git hosting over SSH. | Attractive minimal service if a web forge is unnecessary. CI is separate. |
| [Gitolite](https://gitolite.com/gitolite/) | Fine-grained Git access control. | Primarily authorization. No substitute for workflow execution. |
| [Bare Git](https://git-scm.com/book/en/v2/Git-on-the-Server-Setting-Up-the-Server) | Low-overhead Git transport and storage with restricted SSH. | Grove's planned baseline. Scheduling, reviews, backup and publication remain ours. |

## Related free tools worth studying separately

| Tool | Lesson for Grove | Boundary |
| --- | --- | --- |
| [Cilicon](https://github.com/traderepublic/Cilicon) | MIT macOS VM lifecycle, GitHub and GitLab runner provisioners, custom scripts. | Excellent isolation benchmark. Requires a controller and guest image. |
| [RunnerVM](https://github.com/andrejvysny/RunnerVM) | Per-job Linux ARM64 VMs on an Apple Silicon Mac with GitHub scale-set demand. | GitHub-dependent. The project identifies open hardware validation work. |
| [Lume](https://github.com/trycua/cua/tree/main/libs/lume) | [MIT](https://github.com/trycua/cua/blob/main/legal/LICENSING.md) VM provisioning on Apple Silicon. | VM tooling, with orchestration and cleanup verification left to Grove. |
| [Takt](https://github.com/crmne/takt/blob/dd6c69e59c78f81dfb2004ab7c21de166eec8835/docs/_machines/windows-and-macos.md) | Simple enrollment, per-job macOS guests, readiness reporting. | No Git forge. Account for session requirements. Its use of [Tart](https://github.com/openai/tart/blob/main/LICENSE) introduces separate source-available terms. |
| [Woodpecker CI](https://woodpecker-ci.org/docs/administration/installation/supported-platforms) | Lightweight separate CI for a forge. | Native macOS agent is limited to unisolated local execution. Evaluate inside a guest. |
| [Jenkins](https://www.jenkins.io/doc/book/pipeline/) | Flexible pipeline and agent ecosystem. | Workflow translation and independently managed clean workers. |
| [Buildbot](https://github.com/buildbot/buildbot) | Programmable scheduling and build logic. | Custom configurations and migration work. |
| [act](https://github.com/nektos/act) | Replay a local workflow to discover compatibility issues. | A useful test harness, not the whole cluster. |
| [Runner.Server](https://github.com/ChristopherHX/runner.server) | Unofficial emulator for testing GitHub workflows. | Check exact versions and event semantics. Not an authoritative Git service. |

A GitHub self-hosted runner is also the control experiment for minimal change.
[GitHub explains](https://docs.github.com/en/actions/reference/runners/self-hosted-runners)
that one-job deregistration still leaves wiping to the operator. It keeps the
GitHub control plane and cannot satisfy disconnected operation. Do not attach
trusted persistent Macs directly to unrestricted public workflows.

## Decision experiment

1. **Set up an isolated test.** Use one spare mini for a private disposable
   forge and two for execution. Use a read-only export of the same trusted
   Rust.js SHA in each trial. Pin server, runner, action and image versions.
   Start with triggers disabled, no public push credentials and no release,
   deployment or issue-writing permissions. Keep the production origin intact.
2. **Compare first use.** Time a fresh-Mac enrollment and a preconfigured SSH
   enrollment separately. Count terminal visits, prompts, commands and edits.
   Run adapter_drops.rs on the named runner. Repeat with the laptop asleep.
3. **Test real compatibility.** Start with a smaller read-only check, then run
   Check on green, known failing and path-filtered revisions. Compare matrix
   membership, skip reasons, compiler identity, case counts and failure output.
   Test JUnit upload on failure, test-map retrieval, blessing patches and the
   existing Bun status commands. Record file and line for every manual edit.
4. **Test cold and disconnected operation separately.** Stage verified inputs,
   disable optional caches and block external network access. Exercise Rust,
   Node, Bun, browser setup and action resolution. Measure transfers and
   distinguish unavailable required inputs from normal cache misses.
5. **Break the runner.** Cancel a job after leaving markers and a child process.
   Interrupt teardown. Verify the next job cannot see either. Record whether
   the coordinator actually withholds the pass and quarantines the machine
   until cleanup can be proved. Repeat after reboot.
6. **Test publication against a disposable remote.** Pin a verified SHA, advance
   local main again, add private refs and race a divergent remote push.
   Require exactly the selected history on one branch, no force update, no
   other ref changes and explicit conflict handling. Grove's existing
   [local experiment](../../tests/publication.sh) covers basic Git behavior.
7. **Compare economics.** Record setup minutes, required edits, continuing
   services, idle memory, queue wait, cold and warm time to first failure,
   complete verdict and cleanup time. Use the same hardware and workloads.
   Expand to nine minis only after equivalent correctness is demonstrated.

**Decision rule.** If Gitea or Forgejo passes the real checks with small,
maintainable changes, document exactly what Grove would gain by rebuilding
those capabilities. If the remaining gaps are isolated to execution and
publication, focus Grove's first implementation on those two areas. A move
to any external runtime dependency would require a new architecture decision.
Keep the design independent until evidence warrants a change.
