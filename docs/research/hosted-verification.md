# Hosted verification

GitHub's [runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
lists four CPUs and 16 GB of RAM for a public Ubuntu ARM64 runner. The
macOS runners lack nested virtualization. [Standard public jobs](https://docs.github.com/en/billing/concepts/product-billing/github-actions)
have free compute. [Concurrency limits](https://docs.github.com/en/actions/reference/limits)
and artifact storage still apply.

At Rust.js a2ccd87, test/support.ts accepts RUST_JS_CASES=i/n to discover
a numbered shard. firstPart registers the controls only on the first
shard. The compiler can be supplied via RUST_JS_COMPILER. The root
rust-toolchain.toml installs the requested rustc-dev and WASI tools.
The root packageManager pins Bun. Run the source with frozen dependencies
on fresh hosted ARM64 Linux instances. Use the same case policy as Grove
and compare raw output with the archive on a separate macOS runner.

This tests Grove's planning and receipt checks against a public fixture.
An Ubuntu process has external networking and host tools. It cannot
verify the Apple guest lifecycle, Alpine provisioning, the private runner
link or the pinning of input archives. Keep those gates on real Macs.
