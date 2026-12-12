# Targeted Rust.js Bun files

At Rust.js a2ccd87, 509 files directly under test/ end in .test.ts.
The test:compiler script names compiler, diagnostics, emission, traits,
semantics and link. The standalone Grove check covers four different
files. The repository's full scripts/test.ts also deals files by timing
and separately schedules corpus, metamorphic and browser tests. An
explicit file list cannot establish that its automatic selection is correct.

bunfig.toml loads test/setup.ts. The setup provides timeouts, compiler
selection, fixture cleanup and the Node-compatible surface. Use the
workspace preparation and RUST_JS_COMPILER from the combined check.
Use an explicit ./test/ path per process and the minute timeout from
test:serial. This prevents one file with many passing tests from hiding
a second file that ran none. Keep the build in the same disposable VM.

A probe of Bun 1.4.5 with a passing test and test.skip or test.todo
returned zero and reported the omitted test separately. Require the
individual file heading and the same positive number on the passing
lines, pass count and single-file total. Refuse skip, todo, filtered
and failure indications. As elsewhere, this is consistency checking of
trusted project output. It cannot determine what tests a program
should have registered.

test/compiler.test.ts builds native Rust and calls serde/build.sh.
That script builds the independent workspace in serde/ with --locked.
Comparing Cargo.lock and serde/Cargo.lock found additional registry
packages including serde_path_to_error 0.1.20 and foldhash 0.2.0.
Cargo vendor must resolve the extra workspace alongside the pinned
standard library and root workspace before going offline.

The first compiler trial passed 591 tests and failed the async test in
compiler.test.ts. It starts Bun.serve on an ephemeral port and calls the
generated JavaScript against localhost. With lo down, the fetch reported
ECONNREFUSED. A disposable guest with only lo present, IPv4 loopback up
and localhost mapped to 127.0.0.1 completed the same serve/fetch exchange.
No network device, bridge or host service is needed.
