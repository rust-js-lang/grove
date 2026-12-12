"""Check deterministic corpus selection and genuine guest evidence."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile

from benchmark import cases, snapshot
from m1 import Mac

PROFILE = "rust-js-cases"


def receipts(root):
    plan = Path(__file__).resolve().parents[1] / "profiles/rust-js/.grove/workflows/cases.yml"
    body = plan.read_text().split("      - run: |\n")[1].replace("/grove/", str(root) + "/")
    (root / "cases").write_text("a.rs\nb.rs\n")
    for output, code, success in [
            ("(pass) a.rs\n(pass) b.rs", 0, True),
            ("(pass) b.rs [1ms]\n(pass) a.rs", 0, True),
            ("(pass) a.rs", 0, False),
            ("(pass) a.rs\n(skip) b.rs", 0, False),
            ("(pass) a.rs\n(pass) b.rs\n(pass) b.rs", 0, False),
            ("(pass) a.rs\n(pass) c.rs", 0, False),
            ("(pass) a.rs\n(pass) b.rs\n(pass) c.rs", 0, False),
            ("(pass) a.rs\n(pass) b.rs", 1, False)]:
        (root / "fixture").write_text(output + "\n 0 fail\n")
        script = f'bun() {{ cat fixture; return {code}; }}\n' + body
        result = subprocess.run(["/bin/sh", "-eu", "-c", script], cwd=root, capture_output=True)
        assert (result.returncode == 0) == success, (output, result)
    print("Verified exact per-case receipt checks", flush=True)


def proof(root, repo, inputs, selected):
    mac = Mac(root, repo, inputs)
    before = snapshot(mac)
    mac.cli("stage", PROFILE)
    mac.clean()
    assert "named workers require" in mac.cli("run", "cases", "--runner", "worker", "127.0.0.1:0", ok=False)
    current = sorted(p[12:] for p in mac.git("ls-tree", "-r", "--name-only", "HEAD",
                                            "--", "test/corpus").decode().splitlines()
                     if re.fullmatch(r"test/corpus/[^/]+[.]rs", p))

    def plan(*args):
        nodes = json.loads(mac.cli("plan", PROFILE, *args))
        assert len(nodes) == 1 and nodes[0]["javascript"] and nodes[0]["rust"]
        return nodes[0]["cases"]

    assert plan("--shard", "1/1") == current
    for i in range(7):
        assert plan("--shard", f"{i+1}/7") == current[i::7]
    a, b = current[:2]
    assert plan("--case", "test/corpus/" + b, "--case", a) == [a, b]
    for bad in [[], ["--case", "../../x.rs"], ["--case", "nonexistent-grove-test.rs"],
                ["--case", a, "--case", a], ["--shard", "0/2"], ["--shard", "2/1"],
                ["--shard", f"1/{len(current)+1}"], ["--case", a, "--shard", "1/2"]]:
        mac.cli("run", PROFILE, *bad, ok=False)
        assert mac.row("select count(*) from runs") == (0,)
        mac.clean()
    print("Verified", len(current), "committed names and seven disjoint selections", flush=True)
    names = plan(*selected)
    mac.cli("run", PROFILE, *selected, timeout=3750)
    report = mac.verify("passed")
    assert f"Verified guest revision {before[0]}" in report
    assert f"Verified {len(names)} corpus cases" in report
    observed = sorted(re.findall(r"^\(pass\) ([A-Za-z0-9_.-]+[.]rs)(?: |$)", report, re.M))
    assert observed == names
    manifest = json.loads(mac.row("select plan from manifests")[0])
    assert manifest[0][0]["cases"] == names
    print("Matched guest evidence and manifest for", names, flush=True)
    mac.cli("run", "rust-js")
    assert cases(mac.verify("passed"))
    assert snapshot(mac) == before


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("--shard")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        receipts(root)
        selection = ["--shard", args.shard] if args.shard else [
            "--case", "adapter_drops.rs", "--case", "adapter_size_hints.rs"]
        proof(root, args.repo.resolve(), args.inputs.resolve(), selection)
