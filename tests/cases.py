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


def invalid_dotfile(mac, root, revision):
    original = mac.repo
    clone = root / "dotfile"
    subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "clone", "--shared",
                    "--no-checkout", "-q", original, clone], check=True)
    mac.repo = clone
    try:
        mac.git("read-tree", revision)
        path = clone / "test/corpus/.rs"
        path.parent.mkdir(parents=True)
        path.write_text("//@ unknown\n")
        mac.git("add", "-f", "test/corpus/.rs")
        mac.git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                "commit", "-qm", "invalid corpus basename")
        for command in ("plan", "run"):
            assert "invalid Rust.js case" in mac.cli(command, PROFILE, "--all", ok=False)
        for table in ("runs", "attempts", "manifests"):
            assert mac.row("select count(*) from " + table) == (0,)
        mac.clean()
        print("Verified mixed .rs dotfile refused before dispatch", flush=True)
    finally:
        mac.repo = original


def changed_control(mac, root, revision):
    # Preserve a genuine zero exit and count while substituting one control.
    # Only the coordinator's independent list can catch this.
    original = mac.repo
    clone = root / "renamed"
    subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "clone", "--shared",
                    "--no-checkout", "-q", original, clone], check=True)
    mac.repo = clone
    try:
        mac.git("read-tree", revision)
        harness = clone / "test/corpus.test.ts"
        harness.parent.mkdir()
        source = mac.git("show", revision + ":test/corpus.test.ts")
        assert source.count(b'"the corpus has cases"') == 1
        harness.write_bytes(source.replace(b'"the corpus has cases"', b'"different control"'))
        mac.git("add", "-f", "test/corpus.test.ts")
        mac.git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                "commit", "-qm", "renamed harness control")
        mac.cli("run", PROFILE, "--case", "adapter_drops.rs", "--with-controls", ok=False, timeout=3750)
        report = mac.verify("failed")
        assert " 15 pass" in report and " 0 fail" in report
        assert '(pass) different control' in report and 'unexpected or repeated corpus result' in report
        print("Verified renamed control rejected despite all 15 passing", flush=True)
    finally:
        mac.repo = original
    mac.cli("run", "rust-js")
    assert cases(mac.verify("passed"))


def proof(root, repo, inputs, selected, revision=None, serial=False, staged=False):
    mac = Mac(root, repo, inputs)
    before = snapshot(mac)
    revision = revision or before[0]
    pinned = ["--sha", revision]
    if not staged:
        mac.cli("stage", PROFILE, *pinned)
    mac.clean()
    assert "named workers require" in mac.cli("run", "cases", "--runner", "worker", "127.0.0.1:0", ok=False)
    entries = mac.git("--no-replace-objects", "ls-tree", "-z", "--name-only",
                      revision + ":test/corpus").split(b"\0")
    current = sorted(name.decode() for name in entries if name.endswith(b".rs"))

    source = mac.git("--no-replace-objects", "show", revision + ":test/corpus.test.ts").decode()
    controls = re.findall(r'firstPart\)?\("([^"]+)"', source)
    assert len(controls) == len(set(controls)) == 14

    def plan(*args):
        nodes = json.loads(mac.cli("plan", PROFILE, *pinned, *args))
        assert len(nodes) == 1 and nodes[0]["javascript"] and nodes[0]["rust"]
        commands = "\n".join(step["run"] for step in nodes[0]["commands"])
        assert commands.index("cargo build --frozen") < commands.index("RUST_JS_CASES=1/1=/grove/cases")
        assert "bun test" in commands and "./test/corpus.test.ts" in commands
        if "--all" in args or "--with-controls" in args:
            mode = "all" if "--all" in args else "assigned"
            final = nodes[0]["commands"][-1]
            assert final["env"]["GROVE_CORPUS_MODE"] == {"Literal": mode}
            assert "all) unset RUST_JS_CASES" in final["run"]
            assert nodes[0]["controls"] == controls
            assert nodes[0]["test_files"] == ["test/corpus.test.ts"]
            assert " -t " not in nodes[0]["commands"][-1]["run"]
        else:
            assert "controls" not in nodes[0] and "test_files" not in nodes[0]
        return nodes[0]["cases"]

    assert plan("--all") == current
    assert plan("--shard", "1/7", "--with-controls") == current[::7]
    assert plan("--case", current[0], "--with-controls") == current[:1]
    assert plan("--shard", "1/1") == current
    if (repo / "test").is_dir():
        mac.repo = repo / "test"
        assert plan("--shard", "1/1") == current
        mac.repo = repo
    for i in range(7):
        assert plan("--shard", f"{i+1}/7") == current[i::7]
    a, b = current[:2]
    assert plan("--case", "test/corpus/" + b, "--case", a) == [a, b]
    for count in (2, 3, 4):
        for choice, names, controlled in [
            (["--all"], current, True),
            (["--shard", "1/7", "--with-controls"], current[::7], True),
            ([arg for name in reversed(current[:9]) for arg in ("--case", name)], current[:9], False),
        ]:
            graph = json.loads(mac.cli("plan", PROFILE, *pinned, *choice, "--parts", str(count)))
            assert len(graph) == count
            for i, node in enumerate(graph):
                assert node["id"] == f"corpus-{i+1}-of-{count}"
                assert node["cases"] == names[i::count]
                assert node.get("controls", []) == (controls if controlled and i == 0 else [])
                mode = node["commands"][-1]["env"].get("GROVE_CORPUS_SHARD")
                assert mode == ({"Literal": f"{i+1}/{count}"} if choice == ["--all"] else None)
    print("Verified 2/3/4 parts for complete, assigned and explicit selections", flush=True)
    for bad in [[], ["--all", "--parts", "0"], ["--all", "--parts", "1"],
                ["--all", "--parts", "5"], ["--all", "--parts", "bad"],
                ["--case", a, "--parts", "2"], ["--all", "--parts", "2", "--local"],
                ["--all", "--pool", "127.0.0.1:0", "east", "west"],
                ["--all", "--parts", "3", "--pool", "127.0.0.1:0", "east", "west"],
                ["--with-controls"], ["--all", "--case", a], ["--all", "--shard", "1/1"],
                ["--all", "--with-controls"], ["--case", a, "--with-controls", "--with-controls"],
                ["--case", "../../x.rs"], ["--case", "nonexistent-grove-test.rs"],
                ["--case", a, "--case", a], ["--shard", "0/2"], ["--shard", "2/1"],
                ["--shard", f"1/{len(current)+1}"], ["--case", a, "--shard", "1/2"]]:
        mac.cli("run", PROFILE, *pinned, *bad, ok=False)
        assert mac.row("select count(*) from runs") == (0,)
        mac.clean()
    print("Verified", len(current), "committed names and seven disjoint selections", flush=True)
    invalid_dotfile(mac, root, revision)
    names = plan(*selected)
    mac.cli("run", PROFILE, *pinned, *selected, timeout=3750)
    report = mac.verify("passed")
    assert f"Verified guest revision {revision}" in report
    if "--all" in selected or "--with-controls" in selected:
        assert passed_names(report) == sorted(names + controls)
        assert f"Ran {len(names)+len(controls)} tests across 1 file." in report
        assert not re.search(r"^ +[0-9]+ filtered out$", report, re.M)
    else:
        assert f"Verified {len(names)} corpus cases" in report
        assert passed_names(report) == names
    assert "Verified ARM64 GNU native execution" in report
    assert "Node respawn verified" in report and "Native resolver verified" in report
    manifest = json.loads(mac.row("select plan from manifests")[0])
    assert manifest[0] == json.loads(mac.cli("plan", PROFILE, *pinned, *selected))
    assert manifest[0][0]["cases"] == names
    if "--all" in selected or "--with-controls" in selected:
        assert manifest[0][0]["controls"] == controls
    archive = mac.git("--no-replace-objects", "archive", "--format=tar", revision)
    assert manifest[2] == hashlib.sha256(archive).hexdigest()
    assert manifest[3][0] == revision
    assert mac.row("select revision from runs") == (revision,)
    print("Matched guest evidence and manifest for", len(names), "cases and",
          len(manifest[0][0].get("controls", [])), "controls", flush=True)
    mac.cli("run", "rust-js")
    assert cases(mac.verify("passed"))
    if "--all" in selected:
        changed_control(mac, root, revision)
    if serial:
        split = ["--shard", "2/1024", "--with-controls", "--parts", "2"]
        graph = json.loads(mac.cli("plan", PROFILE, *pinned, *split))
        mac.cli("run", PROFILE, *pinned, *split, timeout=7500)
        report = mac.verify("passed")
        assert passed_names(report) == sorted(current[1::1024] + controls)
        assert json.loads(mac.row("select plan from manifests order by run desc limit 1")[0])[0] == graph
        logs = mac.db.execute("select job,log from attempts where run=(select max(id) from runs) order by id").fetchall()
        assert len(logs) == 2
        for (job, log), node in zip(logs, graph):
            assert job == node["id"] and passed_names(log) == sorted(node["cases"] + node.get("controls", []))
        print("Verified serial partition receipts with controls exactly once", flush=True)
        mac.cli("run", "rust-js")
        assert cases(mac.verify("passed"))
    assert snapshot(mac) == before


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("--staged", action="store_true", help="require existing staged inputs")
    parser.add_argument("--serial", action="store_true")
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--shard")
    choice.add_argument("--all", action="store_true")
    version = parser.add_mutually_exclusive_group()
    version.add_argument("--sha")
    version.add_argument("--sha256", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        receipts(root)
        selection = ["--shard", args.shard] if args.shard else [
            "--case", "adapter_drops.rs", "--case", "adapter_size_hints.rs",
            "--case", "io_error_from_raw_os_error.rs", "--case", "stack_overflow_aborts.rs",
            "--case", "stack_overflow_caught_aborts.rs", "--case", "stack_overflow_no_drops_aborts.rs",
            "--case", "stack_overflow_uncaught_aborts.rs", "--case", "address_kept_when_assigned_again.rs"]
        if args.all:
            selection = ["--all"]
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
        proof(root, repo, args.inputs.resolve(), selection, args.sha, args.serial, args.staged)
