"""A replay must select committed code, metadata and workflow together."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile

from benchmark import snapshot
from m1 import Mac


def check(root, inputs, algorithm):
    repo = root / "checkout"
    repo.mkdir()
    mac = Mac(root, repo, inputs)
    mac.git("init", "-q", "--object-format=" + algorithm)
    ci = repo / ".github/workflows/check.yml"
    workflow = repo / ".grove/workflows/probe.yml"
    for path in (ci, workflow):
        path.parent.mkdir(parents=True)
    nested = repo / "nested"
    shadow = nested / ".grove/workflows/probe.yml"
    shadow.parent.mkdir(parents=True)
    shadow.write_text("version: 1\njobs: {shadow: {runs-on: [linux, arm64], steps: [{run: exit 1}]}}\n")
    identity = ("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null")

    def commit(name, code):
        ci.write_text(f"on: push\njobs:\n  {name}: {{runs-on: ubuntu-latest, steps: [{{run: ignored}}]}}\n")
        workflow.write_text(f"""version: 1
jobs:
  {name}:
    runs-on: [linux, arm64]
    steps:
      - run: |
          test ! -e /tmp/previous
          touch /tmp/previous
          test "$(cat value)" = {name}
          echo selected-{name}
          exit {code}
""")
        (repo / "value").write_text(name)
        mac.git("add", ".")
        mac.git(*identity, "commit", "-qm", name)
        return mac.git("rev-parse", "HEAD").decode().strip()

    previous = commit("previous", 7)
    head = commit("current", 0)
    blob = mac.git("rev-parse", "HEAD:value").decode().strip()
    tree = mac.git("rev-parse", "HEAD^{tree}").decode().strip()
    mac.git(*identity, "tag", "-a", "-m", "tag", "test-tag")
    tag = mac.git("rev-parse", "test-tag").decode().strip()
    mac.git("replace", head, previous)
    assert mac.git("show", "HEAD:value") == b"previous"
    (repo / "value").write_text("dirty")
    workflow.write_text("dirty")
    ci.write_text("dirty")
    before = snapshot(mac)
    assert len(previous) == (40 if algorithm == "sha1" else 64)
    for invalid in [[head[:40]] if algorithm == "sha256" else [head + "a" * 24], [], ["HEAD"], ["--help"], ["a" * 40], [head[:12]], [blob], [tree], [tag],
                    [previous, "--sha", head]]:
        for cmd in [("run", "probe"), ("plan", "probe"), ("migrate", "inspect")]:
            mac.cli(*cmd, "--sha", *invalid, ok=False)
        mac.clean()
    assert mac.row("select count(*) from runs") == (0,)
    print("Verified rejected IDs and argument forms without dispatch")

    def replay(args, revision, name, success, cwd=repo):
        mac.repo = cwd
        inventory = json.loads(mac.cli("migrate", "inspect", *args))
        assert inventory["revision"] == revision and inventory["jobs"][0]["id"] == name
        plan = json.loads(mac.cli("plan", "probe", *args))
        assert plan[0]["id"] == name
        mac.cli("run", "probe", *args, ok=success)
        output = mac.verify("passed" if success else "failed")
        assert f"revision={revision}" in output and f"selected-{name}" in output
        recorded, manifest = mac.row("select revision,plan from runs join manifests on id=run order by id desc limit 1")
        mac.repo = repo
        raw = mac.git("--no-replace-objects", "archive", "--format=tar", revision)
        assert recorded == revision and json.loads(manifest)[0] == plan
        assert json.loads(manifest)[2] == hashlib.sha256(raw).hexdigest()
        assert snapshot(mac) == before
        return manifest

    baseline = replay([], head, "current", True)
    assert replay([], head, "current", True, nested) == baseline
    assert replay(["--sha", head], head, "current", True, nested) == baseline
    mac.repo = nested
    saved = mac.env
    try:
        mac.env = dict(saved, GIT_DIR="../.git", GIT_WORK_TREE="..")
        assert json.loads(mac.cli("plan", "probe", "--sha", head)) == json.loads(baseline)[0]
    finally:
        mac.env = saved
        mac.repo = repo
    assert replay(["--sha", previous], previous, "previous", False, nested) != baseline
    assert replay(["--sha", head.upper()], head, "current", True) == baseline
    mac.git("replace", "-d", head)
    mac.git("replace", blob, mac.git("rev-parse", previous + ":value").decode().strip())
    assert mac.git("show", "HEAD:value") == b"previous"
    before = snapshot(mac)
    assert replay([], head, "current", True) == baseline
    print("Verified", algorithm, "root and nested replays despite replacement commits, replacement blobs and dirty files")


if __name__ == "__main__":
    for algorithm in ["sha1", "sha256"]:
        with tempfile.TemporaryDirectory() as directory:
            check(Path(directory), Path(sys.argv[1]).resolve(), algorithm)
