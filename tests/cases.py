"""Check deterministic corpus selection and genuine guest evidence."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

from benchmark import cases, snapshot
from m1 import Mac

PROFILE = "rust-js-cases"


def passed_names(report):
    titles = re.findall(r"^\(pass\) (.*)$", report, re.M)
    return sorted(re.sub(r" \[[0-9]+(?:[.][0-9]+)?(?:ms|s)\]$", "", t) for t in titles)


def receipts(root):
    plan = Path(__file__).resolve().parents[1] / "profiles/rust-js/.grove/workflows/cases.yml"
    body = plan.read_text().split("      - run: |\n")[1].replace("/grove/", str(root) + "/")
    (root / "cases").write_text("a.rs\nb.rs\n")
    fixtures = json.loads(Path(__file__).with_name("corpus-receipts.json").read_text())
    checks = [(success, output, 0) for success, output in fixtures]
    checks.append((False, fixtures[0][1], 1))
    for success, output, code in checks:
        (root / "fixture").write_text(output + "\n")
        script = f'bun() {{ cat fixture; return {code}; }}\n' + body
        result = subprocess.run(["/bin/sh", "-eu", "-c", script], cwd=root, capture_output=True)
        assert (result.returncode == 0) == success, (output, result)
    print("Verified exact per-case receipt checks", flush=True)


def proof(root, repo, inputs, selected, revision=None):
    mac = Mac(root, repo, inputs)
    before = snapshot(mac)
    revision = revision or before[0]
    pinned = ["--sha", revision]
    mac.cli("stage", PROFILE, *pinned)
    mac.clean()
    assert "named workers require" in mac.cli("run", "cases", "--runner", "worker", "127.0.0.1:0", ok=False)
    current = sorted(p[12:] for p in mac.git("--no-replace-objects", "ls-tree", "-r", "--name-only", revision,
                                            "--", "test/corpus").decode().splitlines()
                     if re.fullmatch(r"test/corpus/[^/]+[.]rs", p))

    def plan(*args):
        nodes = json.loads(mac.cli("plan", PROFILE, *pinned, *args))
        assert len(nodes) == 1 and nodes[0]["javascript"] and nodes[0]["rust"]
        commands = "\n".join(step["run"] for step in nodes[0]["commands"])
        assert commands.index("cargo build --frozen") < commands.index("RUST_JS_CASES=1/1=/grove/cases")
        assert "bun test ./test/corpus.test.ts" in commands
        return nodes[0]["cases"]

    assert plan("--shard", "1/1") == current
    if (repo / "test").is_dir():
        mac.repo = repo / "test"
        assert plan("--shard", "1/1") == current
        mac.repo = repo
    for i in range(7):
        assert plan("--shard", f"{i+1}/7") == current[i::7]
    a, b = current[:2]
    assert plan("--case", "test/corpus/" + b, "--case", a) == [a, b]
    for bad in [[], ["--case", "../../x.rs"], ["--case", "nonexistent-grove-test.rs"],
                ["--case", a, "--case", a], ["--shard", "0/2"], ["--shard", "2/1"],
                ["--shard", f"1/{len(current)+1}"], ["--case", a, "--shard", "1/2"]]:
        mac.cli("run", PROFILE, *pinned, *bad, ok=False)
        assert mac.row("select count(*) from runs") == (0,)
        mac.clean()
    print("Verified", len(current), "committed names and seven disjoint selections", flush=True)
    names = plan(*selected)
    mac.cli("run", PROFILE, *pinned, *selected, timeout=3750)
    report = mac.verify("passed")
    assert f"Verified guest revision {revision}" in report
    assert f"Verified {len(names)} corpus cases" in report
    assert passed_names(report) == names
    manifest = json.loads(mac.row("select plan from manifests")[0])
    assert manifest[0][0]["cases"] == names
    archive = mac.git("--no-replace-objects", "archive", "--format=tar", revision)
    assert manifest[2] == hashlib.sha256(archive).hexdigest()
    assert manifest[3][0] == revision
    assert mac.row("select revision from runs") == (revision,)
    print("Matched guest evidence and manifest for", names, flush=True)
    mac.cli("run", "rust-js")
    assert cases(mac.verify("passed"))
    assert snapshot(mac) == before


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("--shard")
    version = parser.add_mutually_exclusive_group()
    version.add_argument("--sha")
    version.add_argument("--sha256", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        receipts(root)
        selection = ["--shard", args.shard] if args.shard else [
            "--case", "adapter_drops.rs", "--case", "adapter_size_hints.rs"]
        repo = args.repo.resolve()
        if args.sha:
            # Keep the real checkout untouched. Only the private clone sees
            # a replacement commit for the selected historical revision.
            clone = root / "clone"
            subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "clone", "--shared",
                            "--no-checkout", "-q", repo, clone], check=True)
            repo = clone
            subprocess.run(["git", "replace", args.sha, "HEAD"], cwd=repo, check=True)
            print("Pinned historical commit with local replacement", args.sha, flush=True)
        if args.sha256:
            # Re-encode the selected Rust.js tree in an isolated SHA-256 repo.
            clone = root / "converted"
            subprocess.run(["git", "init", "-q", "--object-format=sha256", clone], check=True)
            stream = subprocess.check_output(["git", "--no-replace-objects", "--no-lazy-fetch",
                                               "fast-export", "--full-tree", "HEAD^!"], cwd=repo)
            subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "fast-import", "--quiet"],
                           input=stream, cwd=clone, check=True)
            del stream
            refs = subprocess.check_output(["git", "show-ref", "--heads", "--hash"], cwd=clone, text=True)
            args.sha, = refs.splitlines()
            assert len(args.sha) == 64
            subprocess.run(["git", "update-ref", "HEAD", args.sha], cwd=clone, check=True)
            repo = clone
            print("Converted Rust.js to SHA-256", args.sha, flush=True)
        if args.sha:
            (repo / "test").mkdir(exist_ok=True)
        proof(root, repo, args.inputs.resolve(), selection, args.sha)
