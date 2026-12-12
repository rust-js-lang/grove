# Replaying local Rust.js commits

A Rust.js shard series or CI comparison can span multiple pushes.
Resolving HEAD independently for each command risks changing the list,
tool inputs and source between inspection and execution.

A two-commit local repository reproduced a second mismatch. After replacing
HEAD with its parent via git replace, git archive of the explicit HEAD
hash contained the parent's file. Git still reported the newer commit
ID. Disabling replacements on the Git command returned the newer bytes.
The same rule must apply to blob reads, archiving, object enumeration and
packing. A private replacement ref must not silently change a receipt.

Rust.js a2ccd87 and its parent 97b005dc differ in six files including
test/compiles.ts. The toolchain, workspace inputs and focused cases are
unchanged. These commits allow a historical guest test with a replacement
ref in a separate clone. Use a separate synthetic fixture to force an
observable verdict change between revisions.

Inspection reads Git blobs. Grove's execution source remains a Git archive
and obeys archive attributes. The manifest records the archive digest.
A commit ID alone does not identify an entire runtime environment or
guarantee that an archive includes files excluded by attributes.
