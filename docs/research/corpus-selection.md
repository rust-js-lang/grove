# Selecting Rust.js corpus cases

Examined Rust.js at a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b.
The repository has its own case runner, so Grove should select work and
verify membership while leaving interpretation of directives, snapshots,
native Rust and JavaScript behavior to Rust.js.

- test/corpus-cases.ts discovers the .rs basenames directly in test/corpus.
- scripts/shard.ts sorts a list and assigns positions round robin using a
  one-based index. The current 3,228 names are ASCII. Lexical ordering
  agrees across the guest, Rust and JavaScript for this set.
- test/support.ts caseShard accepts a selected file as RUST_JS_CASES.
  The equals form takes an already assigned list without splitting it
  again. test/corpus.test.ts names the actual tests after their files.
- The existing combined check exercises adapter_drops.rs. A name filter
  alone can succeed without proving that all requested tests ran. Compare
  every reported passing basename with the exact assigned list, including
  duplicates. The targeted mode excludes the suite's unrelated controls.
- scripts/test.ts also coordinates browser tests, nightly cases, job
  timing and broader selection. Running targeted corpus tests cannot
  establish that broader coverage.
