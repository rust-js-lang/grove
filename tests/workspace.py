"""Check the built-in offline development profile against committed Rust.js."""
import argparse
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time

from benchmark import snapshot
from m1 import Mac


def interrupt_pack(mac):
    count = mac.row("select count(*) from runs")[0]
    with subprocess.Popen([mac.binary, "run", "rust-js-check"], env=mac.env,
                          cwd=mac.repo, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as proc:
        deadline = time.monotonic() + 45
        try:
            while True:
                assert proc.poll() is None and time.monotonic() < deadline
                children = subprocess.check_output(
                    ["ps", "-ax", "-o", "pid=,ppid=,command="], text=True)
                packs = [int(parts[0]) for line in children.splitlines()
                         if len(parts := line.split(None, 2)) == 3
                         and parts[1] == str(proc.pid) and "pack-objects" in parts[2]]
                if packs:
                    proc.send_signal(signal.SIGTERM)
                    break
                time.sleep(.025)
            log = proc.communicate(timeout=10)[0]
            assert proc.returncode and "packing interrupted" in log, log
        finally:
            if proc.poll() is None:
                proc.terminate()
    for pid in packs:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            continue
        raise AssertionError("surviving Git pack process")
    assert mac.row("select count(*) from runs")[0] == count
    mac.clean()
    print("Verified packing interruption before lease creation", flush=True)


def faults(mac):
    for mode in ("cancel", "helper", "crash"):
        mac.interrupt(mode, "rust-js-check", "large", "Linux aarch64")
        mac.cli("run", "rust-js")
        assert "tests across 4 files." in mac.verify("passed")


def invalid_snapshot(mac):
    # Use a private index and refs. Omit one tracked file from git archive
    # to prove that the packed Git tree independently checks the checkout.
    original = mac.repo
    fixture = mac.home.parent / "fixture"
    subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "clone", "--shared",
                    "--no-checkout", "-q", original, fixture], check=True)
    mac.repo = fixture
    try:
        mac.git("read-tree", "HEAD")
        (fixture / ".gitattributes").write_text("README.md export-ignore\n")
        workflow = fixture / ".grove/workflows/limit.yml"
        workflow.parent.mkdir(parents=True)
        workflow.write_text("""version: 1
jobs:
  limit:
    runs-on: [linux, arm64]
    timeout-seconds: 3
    steps:
      - tools:
          bun: {from: package.json#packageManager}
      - tools:
          rust: {from: rust-toolchain.toml}
      - tools:
          javascript: {from: bun.lock}
      - run: sleep 60
""")
        mac.git("add", "-f", ".gitattributes", ".grove/workflows/limit.yml")
        mac.git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                "commit", "-qm", "snapshot fault")
        mac.cli("run", "limit", ok=False)
        mac.verify("timeout")
        mac.cli("run", "rust-js")
        mac.verify("passed")
        mac.cli("run", "rust-js-check", ok=False, timeout=3000)
        report = mac.verify("failed")
        assert "diff --git a/README.md b/README.md" in report
        assert "Verified guest revision" not in report
    finally:
        mac.repo = original
    mac.cli("run", "rust-js")
    mac.verify("passed")


def check(directory, repo, inputs):
    mac = Mac(directory, repo, inputs)
    before = snapshot(mac)
    if inputs is None:
        print(mac.cli("stage", "rust-js-check"), flush=True)
        mac.clean()
    interrupt_pack(mac)
    faults(mac)
    invalid_snapshot(mac)
    mac.cli("run", "rust-js-check", timeout=3000)
    report = mac.verify("passed")
    for marker in (f"Verified guest revision {before[0]}", "$ tsc --noEmit",
                   "Passed bun run fmt:check", "tests across 4 files.",
                   "(pass) adapter_drops.rs", "Passed cargo clippy --locked",
                   "Passed cargo test --locked", "test result:",
                   "Passed cargo check --locked --target wasm32-wasip1",
                   "std/ is what its sources make", "v26.13.1",
                   "Passed git diff --exit-code HEAD -- crates/rust-js-program/src/runtime/std_sites.js",
                   "Passed bun run --cwd examples/vite-react build"):
        assert marker in report, marker
    assert not re.search(r"^Failed ", report, re.M)
    assert snapshot(mac) == before
    mac.cli("run", "rust-js")
    assert "tests across 4 files." in mac.verify("passed")
    assert snapshot(mac) == before


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("--inputs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory), args.repo.resolve(), args.inputs)
