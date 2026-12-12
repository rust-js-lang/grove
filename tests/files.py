"""Check exact file selection and workspace evidence on a signed Grove binary."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile
import time

from benchmark import cases, snapshot
from m1 import Mac

PROFILE = "rust-js-tests"


def select_args(files):
    return [part for file in files for part in ("--file", file)]


def verify_files(report, files):
    assert "Verified loopback-only guest" in report
    assert re.findall(r"^GROVE_TEST_BEGIN (.*)$", report, re.M) == files
    assert re.findall(r"^GROVE_TEST_END (.*)$", report, re.M) == files
    counts = {}
    for file in files:
        block = report.split(f"GROVE_TEST_BEGIN {file}\n")[1].split(f"GROVE_TEST_END {file}\n")[0]
        assert re.findall(r"^(test/.*[.]test[.]ts):$", block, re.M) == [file]
        assert not re.search(r"^\((skip|todo|fail|error)\)", block, re.M)
        passed = len(re.findall(r"^\(pass\) .+", block, re.M))
        assert passed and re.findall(r"^ +(\d+) pass$", block, re.M) == [str(passed)]
        assert re.findall(r"^ +(\d+) fail$", block, re.M) == ["0"]
        assert re.findall(r"^Ran (\d+) tests? across 1 file[.]", block, re.M) == [str(passed)]
        counts[file] = passed
    return counts


def overflow(mac, revision, noisy):
    # Require visibility while Bun is still active and termination before
    # its final sleep could finish. An unbounded guest file would hide both.
    with subprocess.Popen([mac.binary, "run", PROFILE, "--sha", revision, "--file", noisy],
                          cwd=mac.repo, env=mac.env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as proc:
        try:
            until = time.monotonic() + 900
            while True:
                row = mac.row("select log from attempts order by run desc limit 1")
                if "streaming-noise" in row[0]:
                    break
                assert time.monotonic() < until and proc.poll() is None
                time.sleep(.1)
            out = proc.communicate(timeout=30)[0]
            assert proc.returncode and "console limit exceeded" in out, out[-500:]
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.communicate(timeout=20)
    assert "console limit exceeded" in mac.verify("error")
    print("Verified live progress and console cap before Bun finished", flush=True)


def fixture(mac, root):
    original = mac.repo
    repo = root / "fixture"
    subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "clone", "--shared",
                    "--no-checkout", "-q", original, repo], check=True)
    mac.repo = repo
    try:
        mac.git("read-tree", "HEAD")
        (repo / "test").mkdir()
        first = "test/grove-partial.test.ts"
        second = "test/grove-followup.test.ts"
        (repo / first).write_text("""import {test} from "bun:test";
test("the passing test", () => {});
test.skip("intentionally skipped", () => {});
""")
        (repo / second).write_text("""import {test} from "bun:test";
test("another file", () => {});
""")
        broken = "test/grove-broken.test.ts"
        noisy = "test/grove-noise.test.ts"
        (repo / broken).write_text("""import {test} from "bun:test";
test("deliberate failure", () => { throw Error("fixture"); });
""")
        (repo / noisy).write_text("""import {test} from "bun:test";
test("overflow", async () => {
  console.log("streaming-noise");
  await Bun.sleep(5000);
  for (let i = 0; i < 192; i++) console.log("x".repeat(16384));
  await Bun.sleep(120000);
}, 150000);
""")
        mac.git("add", "-f", first, second, broken, noisy)
        mac.git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                "commit", "-qm", "intentional skip")
        revision = mac.git("rev-parse", "HEAD").decode().strip()
        lock = repo / "serde/Cargo.lock"
        lock.parent.mkdir()
        lock.write_bytes(mac.git("show", "HEAD:serde/Cargo.lock") + b"\n# changed input\n")
        mac.git("add", "-f", "serde/Cargo.lock")
        mac.git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                "commit", "-qm", "changed serde lock")
        previous = mac.row("select count(*) from runs")
        assert "missing Cargo bundle" in mac.cli("run", PROFILE, "--file", first, ok=False)
        assert mac.row("select count(*) from runs") == previous
        mac.clean()
        print("Verified changed serde lock invalidates bundle before dispatch", flush=True)
        mac.cli("run", PROFILE, "--sha", revision, *select_args([first, second]), ok=False, timeout=3750)
        report = mac.verify("failed")
        assert "(pass) the passing test" in report and "(skip) intentionally skipped" in report, report[-800:]
        assert "(pass) another file" in report
        assert "non-passing result" in report or "incomplete test file" in report
        print("Verified a selected skip cannot pass on zero exit", flush=True)
        mac.repo = original
        mac.cli("run", "rust-js")
        assert cases(mac.verify("passed"))
        mac.repo = repo
        mac.cli("run", PROFILE, "--sha", revision, *select_args([second, broken]), ok=False, timeout=3750)
        report = mac.verify("failed")
        assert report.index("(fail) deliberate failure") < report.index("(pass) another file")
        print("Verified first failure survives later passing file", flush=True)
        mac.repo = original
        mac.cli("run", "rust-js")
        assert cases(mac.verify("passed"))
        mac.repo = repo
        overflow(mac, revision, noisy)
    finally:
        mac.repo = original
    mac.cli("run", "rust-js")
    assert cases(mac.verify("passed"))


def proof(root, repo, inputs):
    mac = Mac(root, repo, inputs)
    before = snapshot(mac)
    pinned = ["--sha", before[0]]
    package = json.loads(mac.git("show", "HEAD:package.json"))
    cmd = package["scripts"]["test:compiler"].split()
    assert cmd[:2] == ["bun", "test"]
    files = sorted(cmd[2:])
    current = sorted(path for path in mac.git("ls-tree", "-r", "--name-only", before[0], "--", "test")
                     .decode().splitlines() if re.fullmatch(r"test/[^/]+[.]test[.]ts", path))

    def plan(paths):
        nodes = json.loads(mac.cli("plan", PROFILE, *pinned, *select_args(paths)))
        assert len(nodes) == 1 and nodes[0]["rust"] and nodes[0]["javascript"] and nodes[0]["bun"]
        assert "cases" not in nodes[0]
        return nodes

    assert plan(reversed(current))[0]["test_files"] == current
    names = [files[-1].removeprefix("test/"), *files[:-1]]
    nodes = plan(names)
    assert nodes[0]["test_files"] == files
    for bad in [[], ["../outside.test.ts"], ["test/value.ts"], ["nested/a.test.ts"],
                ["missing-grove-test.test.ts"], ["--help"], ["a*.test.ts"], ["a\nb.test.ts"],
                [files[0], files[0].removeprefix("test/")]]:
        mac.cli("run", PROFILE, *pinned, *select_args(bad), ok=False)
        mac.clean()
    assert "named workers require" in mac.cli("run", "tests", "--runner", "mini", "127.0.0.1:0", ok=False)
    assert mac.row("select count(*) from runs") == (0,)
    print("Verified all", len(current), "paths and rejected invalid selections before dispatch", flush=True)
    mac.cli("run", PROFILE, *pinned, *select_args(names), timeout=3750)
    report = mac.verify("passed")
    assert f"Verified guest revision {before[0]}" in report
    manifest = json.loads(mac.row("select plan from manifests")[0])
    assert manifest[0] == nodes and manifest[3][0] == before[0] and manifest[4] and manifest[5]
    print("Verified compiler suite", verify_files(report, files), flush=True)
    mac.cli("run", "rust-js")
    assert cases(mac.verify("passed"))
    fixture(mac, root)
    assert before == snapshot(mac) and not (root / "state/attempt").exists()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        proof(Path(directory), args.repo.resolve(), args.inputs.resolve())
