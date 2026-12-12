"""Verify a frozen Linux Bun install and run the real workspace typecheck."""
import argparse
from pathlib import Path
import signal
import subprocess
import tempfile
import time

from benchmark import snapshot
from m1 import Mac


def test_types(directory, repo, inputs):
    mac = Mac(directory, repo, inputs)
    before = snapshot(mac)
    if inputs is None:
        with subprocess.Popen([mac.binary, "stage", "rust-js-types"], env=mac.env,
                              cwd=repo, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              text=True) as proc:
            until = time.monotonic() + 600
            while not list(mac.home.glob("provision-*/javascript/work/node_modules")):
                assert proc.poll() is None and time.monotonic() < until
                time.sleep(.02)
            proc.send_signal(signal.SIGTERM)
            log = proc.communicate(timeout=20)[0]
            assert proc.returncode and "provisioning interrupted" in log, log
        mac.clean()
        print("Verified interrupted Bun provisioning", flush=True)
        print(mac.cli("stage", "rust-js-types"), flush=True)
    mac.clean()
    mac.cli("run", "rust-js-types")
    report = mac.verify("passed")
    assert f"revision={before[0]}" in report
    assert "v26.13.1" in report and "$ tsc --noEmit" in report
    assert "Native resolver verified" in report and "Node respawn verified" in report
    assert snapshot(mac) == before
    js = mac.home / "inputs/js"
    archives = list(js.glob("*.bundle"))
    assert archives
    for archive in set(archives):
        archive.rename(archive.with_suffix(".saved"))
        archive.write_bytes(b"corrupt")
    assert "corrupt JS dependencies" in mac.cli("run", "rust-js-types", ok=False)
    mac.clean()
    for archive in set(archives):
        archive.with_suffix(".saved").replace(archive)
    node = next(js.glob("nodejs-*.apk"))
    node.rename(node.with_suffix(".saved"))
    node.write_bytes(b"corrupt")
    mac.cli("run", "rust-js-types", ok=False)
    assert "corrupt Node input" in mac.verify("error")
    node.with_suffix(".saved").replace(node)
    mac.cli("run", "rust-js-types")
    assert "$ tsc --noEmit" in mac.verify("passed")
    assert snapshot(mac) == before
    print("Verified typecheck, teardown and corrupt bundle rejection")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("--inputs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        test_types(Path(directory), args.repo.resolve(), args.inputs)
