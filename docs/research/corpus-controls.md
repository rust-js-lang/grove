# Rust.js corpus controls

At a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b, test/corpus-cases.ts
discovers every direct .rs entry. test/corpus.test.ts registers 3,228
such names and 14 additional tests via firstPart. These check snapshot
coverage, negative examples, directives, output handling, configuration
and target semantics. The existing Grove basename filter drops all 14.

In test/support.ts the equals form of RUST_JS_CASES uses a preassigned
list, validates the names and keeps firstPart active for ordinal 1.
Using 1/1 with a list exercises controls if Bun runs without a
filter. With no setting Rust.js uses the full 1/1 by default. Match
its raw filename suffix before validation so even a file named .rs
triggers rejection. Multiple independently requested shards with controls therefore
repeat those controls. Their counts must stay separate from case counts.

The Rust.js test driver and Forge also schedule other suites. This work
only covers test/corpus.test.ts. Preserve its checks inside the guest.
Compare titles at the coordinator against a reviewed list of controls
and the archive membership. An unreviewed change to the titles should
require attention even when the total count stays the same.
