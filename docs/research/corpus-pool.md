# Partitioning the corpus across the runner link

At Rust.js a2ccd87, scripts/shard.ts sorts names and deals them in turn.
test/support.ts gives the control tests to the first part. An ordinal
i/n asks the test harness to discover and partition the corpus itself.
The equals form i/n=file takes already assigned names. Repartitioning
that list in the guest would lose cases.

Grove 8f26e35 ran all 3,228 cases and 14 controls on one Mac in 1,234
seconds including compilation. Every additional guest pays its own
setup cost. Keep a single guest by default and allow explicit partitioning
for separate machines. Preserve the existing plan, lease and receipt
boundaries so the same plan can also run serially.

The standalone pool waits for a batch before reusing its workers. A corpus
part can last an hour, beyond the idle window. Assign one part per owner
and release each worker on return of its receipt. Admission must check
both staged bundles and the signed build before sending any inputs.

Large guests each request six CPUs and 14 GiB. Separate homes can exist
under the same login. Serialize large VM boots and execution under a
common account lock owned by the VM helper itself. Darwin's
_CS_DARWIN_USER_TEMP_DIR lookup is independent of a caller's chosen
GROVE_HOME. The supervisor's normal cancellation and timeout cover the
wait. The guest lock still fences each home's scratch and recovery.
