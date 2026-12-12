# Inspecting Rust.js before running a shadow check

At Rust.js a2ccd87, the committed .github directory has 12 workflows and
four local composite actions. The 80 source jobs include seven workflow
calls. Of the other 73, qualify.yml uses a matrix host and 72 specify
ubuntu-latest. Nineteen jobs declare matrices. Counting a matrix once
does not predict how many jobs GitHub schedules.

check.yml has 16 jobs. Its lint job overlaps the combined development
profile, including the exact WASI workspace exclusions, Clippy, Cargo
tests, std regeneration and Vite. Setup order, installation hooks, host
architecture and tool provisioning differ. Its test job additionally
uses a change-specific plan, timing data, a native outcome cache and
test-map artifacts. Running selected cases cannot certify that job.

Some steps contain parallel blocks. Following just top-level steps misses
the Rust frontend fetch in wasm and tool setup elsewhere. Several jobs
call rustc-tests.yml, which itself calls test-map.yml. Preserve these
edges and the action references in composite actions. Keep expressions
as data. Evaluating a matrix, expression or script needs event context
and a separate execution policy.

A Git archive can omit definitions through export-ignore and rewrite
contents through export-subst. Read committed Git tree entries and blob
IDs directly. Reject symlinks in place of definitions. Use one resolved
revision for the entire inspection and disable lazy fetching.
