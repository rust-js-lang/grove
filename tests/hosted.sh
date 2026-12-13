#!/usr/bin/env bash
# Only for GitHub's fresh, hosted Linux ARM64 checkout of the public fixture.
set -euo pipefail
cd fixture
test "$(uname -sm)" = "Linux aarch64"
test "$(git rev-parse HEAD)" = "$FIXTURE"
test "$(bun --version)" = 1.4.5
export NO_COLOR=1 LC_ALL=C
unset CI GITHUB_ACTIONS RUST_JS_CASES
case "$1" in
  smoke)
    config="$RUNNER_TEMP/isolated.toml"
    touch "$config"
    bun test --config="$config" ./test/{runtime-option-identities,architecture-cleanups,architecture-formatting,architecture-mir}.test.ts 2>&1 | tee "$RUNNER_TEMP/focused.log"
    grep -Eq '^Ran 17 tests across 4 files[.]' "$RUNNER_TEMP/focused.log"
    grep -Eq '^ +17 pass$' "$RUNNER_TEMP/focused.log"
    grep -Eq '^ +0 fail$' "$RUNNER_TEMP/focused.log"
    exit 0 ;;
  files|workspace) ;;
  1|2|3|4) export RUST_JS_CASES="$1/4" ;;
  *) exit 2 ;;
esac
rustup show
rustc --version | grep -F "rustc 1.100.0 "
test "$(node --version)" = v26.13.1
bun install --frozen-lockfile --ignore-scripts
cargo build --locked -j4
export RUST_JS_COMPILER="$PWD/target/debug/rust-js"
test -x "$RUST_JS_COMPILER"
log="$RUNNER_TEMP/corpus.log"
if [[ "$1" == workspace ]]; then
  bun run typecheck
  bun run fmt:check
  bun scripts/std-fresh.ts
  bun run --cwd examples/vite-react build
  cargo clippy --locked --all-targets -- -D warnings
  cargo test --locked
  cargo check --locked --target wasm32-wasip1 --workspace --exclude rust-js --exclude rust-js-lower --exclude rust-js-mir --exclude rust-js-jsx
  git diff --exit-code HEAD
  exit 0
fi
if [[ "$1" == files ]]; then
  file=test/corpus/adapter_drops.rs
  rustc --edition=2024 -Coverflow-checks=off -Cstrip=debuginfo "$file" -o "$RUNNER_TEMP/native"
  test ! -e actual.js && test ! -L actual.js || exit 1
  "$RUST_JS_COMPILER" "$file" -o actual.js -- --crate-type bin --edition=2024
  test -f actual.js && test ! -L actual.js && test -s actual.js || exit 1
  "$RUNNER_TEMP/native" >"$RUNNER_TEMP/native.log" 2>"$RUNNER_TEMP/native.err"
  bun actual.js >"$RUNNER_TEMP/js.log" 2>"$RUNNER_TEMP/js.err"
  test -s "$RUNNER_TEMP/native.log"
  diff -u "$RUNNER_TEMP/native.log" "$RUNNER_TEMP/js.log"
  diff -u "$RUNNER_TEMP/native.err" "$RUNNER_TEMP/js.err"
  rm actual.js
  {
    echo "$GITHUB_SHA $FIXTURE files"
    for file in test/{compiler,diagnostics,emission,link,semantics,traits}.test.ts; do
      echo "GROVE_TEST_BEGIN $file"
      bun test --timeout=60000 "./$file" </dev/null 2>&1
      echo "GROVE_TEST_END $file"
    done
  } | tee "$RUNNER_TEMP/receipt.txt"
  git diff --exit-code HEAD
  exit 0
fi
args=()
if [[ "$1" != 1 ]]; then
  args=(-t '^[A-Za-z0-9_][A-Za-z0-9_.-]*[.]rs$')
fi
bun test --timeout=60000 ./test/corpus.test.ts "${args[@]}" 2>&1 | tee "$log"
test "$(wc -c < "$log")" -le 2097152
git diff --exit-code HEAD
{
  echo "$GITHUB_SHA $FIXTURE $RUST_JS_CASES"
  if [[ "$1" == 1 ]]; then
    echo 'GROVE_TEST_BEGIN test/corpus.test.ts'
    cat "$log"
    echo 'GROVE_TEST_END test/corpus.test.ts'
  else
    cat "$log"
    # Grove checks the actual titles against its independent plan.
    echo "Verified $(grep -c '^(pass) ' "$log") corpus cases"
  fi
} > "$RUNNER_TEMP/receipt.txt"
