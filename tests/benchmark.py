"""Time repeated checks of a single Rust.js HEAD and compare persisted cases."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import platform
import re
import tempfile
import time

from m1 import Mac


def snapshot(mac):
    return (mac.git("rev-parse", "HEAD").decode().strip(),
            mac.git("remote", "-v"),
            mac.git("status", "--porcelain=v1", "-z"),
            mac.git("diff", "HEAD", "--", ".github", ".grove"))


def cases(report):
    members = []
    suite = None
    for line in report.splitlines():
        if line.startswith("test/") and line.endswith(".test.ts:"):
            suite = line[:-1]
        if line.startswith("(pass) "):
            assert suite
            members.append((suite, re.sub(r" \[[0-9.]+ms\]$", "", line[7:])))
    assert len(set(members)) == len(members) > 0
    assert len(set(path for path, _ in members)) == 4
    assert f"Ran {len(members)} tests across 4 files." in report
    assert " 0 fail" in report and "(skip)" not in report
    return sorted(members)


def benchmark(mac, count):
    before = snapshot(mac)
    samples = []
    print(platform.mac_ver()[0], platform.machine(), mac.runner)
    for i in range(count):
        start = time.monotonic_ns()
        mac.cli("run", "rust-js")
        wall = (time.monotonic_ns() - start) // 1_000_000
        report = mac.verify("passed")
        revision, digest = mac.row("select revision,digest from runs order by id desc")
        assert revision == before[0]
        sample = mac.row("select prepare_ms,execute_ms,cleanup_ms from attempts order by id desc")
        samples.append((wall, *sample))
        print("wall,prepare,execute,cleanup (ms)", samples[-1], flush=True)
        if not i:
            baseline = (digest, cases(report))
            print(revision, digest, len(baseline[1]), "cases")
            assert mac.runner in mac.cli("dev")
            assert mac.cli("status", "1") == report
        else:
            assert baseline == (digest, cases(report))
        assert snapshot(mac) == before
    print("case digest", hashlib.sha256(json.dumps(baseline[1]).encode()).hexdigest())
    for q in [.5, .95]:
        print(f"p{int(100*q)}", [sorted(column)[math.ceil(count*q)-1]
                               for column in zip(*samples)])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("--inputs", type=Path)
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    if args.runs < 2:
        parser.error("at least two runs are required")
    with tempfile.TemporaryDirectory() as directory:
        benchmark(Mac(Path(directory), args.repo.resolve(), args.inputs), args.runs)
