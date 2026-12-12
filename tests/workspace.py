"""Check the built-in offline development profile against committed Rust.js."""
import argparse
import fcntl
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time

from benchmark import snapshot
from m1 import Mac


def interrupt_pack(mac, hard=False):
    count = mac.row("select count(*) from runs")[0]
    stopped = None
    with subprocess.Popen([mac.binary, "run", "rust-js-check"], env=mac.env,
                          cwd=mac.repo, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as proc:
        deadline = time.monotonic() + 60
        try:
            while True:
                assert proc.poll() is None and time.monotonic() < deadline
                children = subprocess.check_output(
                    ["ps", "-ax", "-o", "pid=,ppid=,command="], text=True)
                packs = [int(parts[0]) for line in children.splitlines()
                         if len(parts := line.split(None, 2)) == 3
                         and parts[1] == str(proc.pid) and "pack-objects" in parts[2]]
                if packs:
                    child, = packs
                    break
                time.sleep(.025)
            if hard:
                # Give Git time to consume the ids. Stop only our confirmed child.
                time.sleep(.3)
                assert proc.poll() is None
                parent = subprocess.check_output(["ps", "-p", str(child), "-o", "ppid="])
                assert int(parent) == proc.pid
                os.kill(child, signal.SIGSTOP)
                stopped = child
                proc.kill()
                proc.wait(timeout=5)
                assert "owns the local slot" in mac.cli("recover", ok=False)
                assert "owns the local slot" in mac.cli("run", "rust-js", ok=False)
            else:
                proc.terminate()
                log = proc.communicate(timeout=10)[0]
                assert proc.returncode and "snapshot interrupted" in log, log
        finally:
            if stopped:
                os.kill(stopped, signal.SIGCONT)
            if proc.poll() is None:
                proc.terminate()
    deadline = time.monotonic() + 15
    while True:
        try:
            os.kill(child, 0)
        except ProcessLookupError:
            break
        assert time.monotonic() < deadline, "surviving Git pack process"
        time.sleep(.05)
    assert mac.row("select count(*) from runs")[0] == count
    if hard:
        assert "cleanup=verified" in mac.cli("recover")
    mac.clean()
    print("Verified packing interruption before lease creation, hard kill", hard, flush=True)
    mac.cli("run", "rust-js")
    mac.verify("passed")


def before_launch(mac, timeout=False):
    name = "limit" if timeout else "rust-js-check"
    image = mac.home / "attempt/ramdisk"
    with subprocess.Popen([mac.binary, "run", name], env=mac.env, cwd=mac.repo,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as proc:
        deadline = time.monotonic() + 60
        mode = mac.binary.stat().st_mode & 0o777
        try:
            while not image.exists():
                assert proc.poll() is None and time.monotonic() < deadline
                time.sleep(.01)
            proc.send_signal(signal.SIGSTOP)
            if timeout:
                time.sleep(4)
            else:
                run = mac.row("select id from runs where state='running'")[0]
                mac.cli("cancel", str(run))
            # Disable launch of this test copy. A mistaken exec would return
            # permission denied and produce an error receipt.
            mac.binary.chmod(0o600)
            proc.send_signal(signal.SIGCONT)
            log = proc.communicate(timeout=12)[0]
            assert proc.returncode and "Stopped before VM launch" in log, log
        finally:
            mac.binary.chmod(mode)
            if proc.poll() is None:
                proc.send_signal(signal.SIGCONT)
                proc.terminate()
    mac.verify("timeout" if timeout else "cancelled")
    assert mac.row("select execute_ms from attempts order by id desc")[0] == 0
    mac.cli("run", "rust-js")
    mac.verify("passed")


def faults(mac):
    before_launch(mac)
    mac.interrupt("SIGTERM", "rust-js-check", "large", "Compiling ")
    mac.cli("run", "rust-js")
    mac.verify("passed")
    large = Path(subprocess.check_output(["getconf", "DARWIN_USER_TEMP_DIR"], text=True).strip()) / "grove-large-guest.lock"
    with large.open() as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        # The orphan must exit and allow recovery while another owner
        # still holds the account slot. No framework startup is needed.
        mac.interrupt("crash", "rust-js-check", "large", "Waiting for large guest slot")
        assert "Linux aarch64" not in mac.row("select log from attempts order by id desc")[0]
    mac.cli("run", "rust-js")
    mac.verify("passed")
    for mode in ("cancel", "helper", "crash"):
        mac.interrupt(mode, "rust-js-check", "large", "Linux aarch64")
        with large.open() as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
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
        before_launch(mac, timeout=True)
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
    interrupt_pack(mac, hard=True)
    faults(mac)
    invalid_snapshot(mac)
    mac.cli("run", "rust-js-check", timeout=3000)
    report = mac.verify("passed")
    for marker in ("Native resolver verified", "Node respawn verified",
                   f"Verified guest revision {before[0]}", "$ tsc --noEmit",
                   "Passed bun run typecheck", "Passed bun scripts/std-fresh.ts",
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
