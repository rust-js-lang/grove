"""Run the pinned Rust.js compiler proof in a disposable installation."""
import argparse
from pathlib import Path
import re
import tempfile

from benchmark import snapshot
from m1 import Mac


def proof(directory, repo, inputs):
    mac = Mac(directory, repo, inputs)
    before = snapshot(mac)
    mac.cli("plan", "rust-js-compiler")
    if inputs is None:
        print(mac.cli("stage", "rust-js-compiler"), flush=True)
    mac.cli("run", "rust-js-compiler")
    report = mac.verify("passed")
    assert f"revision={before[0]}" in report
    assert "rustc 1.100.0 " in report and "cargo 1.100.0 " in report
    assert "Comparing test/corpus/adapter_drops.rs" in report
    hashes = dict((path, sha) for sha, path in
                  re.findall(r"^([0-9a-f]{64})  (.+)$", report, re.M))
    assert hashes["/tmp/native.log"] == hashes["/tmp/js.log"]
    assert hashes["target/debug/rust-js"] and hashes["actual.js"]
    assert snapshot(mac) == before
    print(report[report.index("Comparing test/corpus"):])
    print(mac.row("select prepare_ms,execute_ms,cleanup_ms from attempts"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("--inputs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        proof(Path(directory), args.repo.resolve(), args.inputs)
