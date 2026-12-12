# Weekly publication of Rust.js

Grove main is the development history after cutover. GitHub main is a
delayed public copy of a **prefix of that same history**. One update can
publish hundreds of commits with the same IDs, authors and dates. This is
one-way publication of one branch. It excludes private refs, unrelated
branches, tags, run logs, issues and pull requests.

**Every ancestor of the published commit becomes public**, including deleted
files, intermediate experiments, merge parents, commit messages and author
addresses. Keep private-only material outside publishable history. Never
mirror every ref or squash a weekly batch. Squashing would break shared IDs
and complicate subsequent fast-forwards.

## Cutover checklist

1. While GitHub is primary, seed a separate bare Rust.js repository from
   public main and use read-only shadow runs. Do not move existing clones.
2. Test the local check pipeline, map generation, dependency availability,
   Grove's read-only runner fetch path, status lookup and backup recovery. Inventory
   Git LFS, submodules, branch rules, automation identities, release scripts
   and external consumers. Block unsupported object dependencies.
3. Arrange a brief write freeze, finish outstanding pushes, fetch the final
   public main, and compare exact IDs. Record the agreed initial public ID.
   Set Grove as the single write destination for development. Configure
   migrated clones with Grove as origin and GitHub as a fetch-only upstream.
   Update push guards, agent instructions and CI assumptions together.
   Preserve existing worktrees and unpushed commits.
4. Restrict public main to the publisher where supported. Disable force
   pushes and deletion. Check required reviews and status rules before the
   first cycle. If direct fast-forward is prohibited, stop and resolve the
   policy explicitly. Never bypass protection.
5. Identify push-triggered workflows including Check, React and test-map.
   GitHub may run them once for a published batch. Move required work to the
   cluster and review external triggers before cutover. A strict mirror-only
   deployment requires separately disabling or changing external triggers.
   Do not rely on GitHub Actions for Grove verification or scheduling.

## Proposed operating policy

Every seven days a local launchd task on 04 prepares a preview. A missed
interval is picked up after restart. Tu can request an earlier preview.
Only explicit approval of a specific preview authorizes a public write.
This is a proposed cadence, not an installed schedule.

1. Acquire a per-destination lock. Read public main directly from the
   configured URL. Require it to match the last confirmed publication.
   Fetch its objects into a publisher-only repository. Fail closed on
   unreadable or missing refs, unexpected changes or ambiguous state.
2. Freeze the latest fully verified eligible Grove main commit. It must
   descend from the recorded public ID and still belong to Grove main.
   Pin the object until the attempt ends. If unchanged, record a no-op.
   If main is ahead, show exactly what will remain private.
3. Recheck the frozen tree using the required full policy and include
   mutation coverage across the entire unpublished range. Verify receipts
   and restore readiness. Review every new commit and reachable object for
   secrets, private data, workflow changes and unsupported large objects.
   Include the full commit list, net diff, test summary and excluded tail in
   the preview. A clean final diff alone is insufficient.
4. Bind approval to repository, destination, old and new IDs, policy and
   evidence digest. Invalidate it if any of those change. Use a separate
   publisher identity scoped to Rust.js with a short-lived credential.
   Never run project scripts in the publisher account.
5. Re-read public main, validate ancestry again and push the approved SHA
   only. Use an isolated Git configuration, a single fixed destination,
   no follow-tags and no force option. Never push a moving local HEAD.

```sh
# Illustrative Git primitives only. The policy checks above are mandatory.
git merge-base --is-ancestor "$previous" "$candidate" || exit 1
git -c push.followTags=false push "$destination" "$candidate:refs/heads/main"
git ls-remote --exit-code "$destination" refs/heads/main
```

6. Check the returned ID against the candidate before recording success.
   Persist the publication record and timestamp. Track any external workflow
   result separately. A public failure needs a forward fix, not a history
   rewrite.

The ordinary push rejects divergent concurrent updates. A preflight read
alone cannot atomically enforce the expected old ID across a network race.
Keep the publisher the sole writer and serialize its attempts. If other
writers must be supported, require server-side expected-old-ID enforcement
before enabling unattended publication.

## Failure handling

| Observation | Action |
| --- | --- |
| GitHub unavailable | Keep developing locally. Retain the pinned candidate and retry after checking remote state. |
| Push response lost | Read the public ID. Candidate means success, previous means retry after validation, anything else means stop. |
| Public main advanced independently | Freeze publishing. Review the external commits in isolation. Integrate both histories with an explicitly reviewed merge preserving public ancestry, rerun all gates and approve a new baseline and preview. If linear-only rules forbid this, resolve policy before proceeding. |
| Public ref missing or rewritten | Stop. Investigate with the audit log and backup. No automatic creation or overwrite. |
| Public PR arrives | Review separately. Import approved changes into Grove through the normal checks. Avoid merging on GitHub between batches. |
| Sensitive commit found | Block the whole affected range. Rotate exposed credentials if needed. Prepare a reviewed clean unpublished history and revalidate all descendants before another preview. |
| Need to leave Grove | Pause local writes, reconcile both tips, publish the approved outstanding range, verify equality and only then move writers back to GitHub. Keep Grove read-only for recovery. |

A public mirror is optional for future repositories. Each destination gets
its own credentials, history baseline, eligibility policy and approval.
