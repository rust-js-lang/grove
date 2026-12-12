"""Check the signed inspect command against Git, without scheduling a guest."""
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import time
import sys
import tempfile

from m1 import BINARY


def check(root, rust):
    sample = root / "fixture"
    sample.mkdir()
    home = root / "unused"
    env = dict(os.environ, GROVE_HOME=str(home), GIT_OPTIONAL_LOCKS="0")

    def git(*args, cwd=sample):
        return subprocess.check_output(["git", *args], cwd=cwd, env=env).decode().strip()

    def inspect(repo, ok=True, args=("migrate", "inspect")):
        result = subprocess.run([BINARY, *args], cwd=repo, env=env, capture_output=True,
                                timeout=30, text=True)
        assert (result.returncode == 0) == ok, result
        assert not home.exists()
        if ok:
            return json.loads(result.stdout)
        assert not result.stdout
        return result.stderr

    def commit():
        git("add", ".")
        git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
            "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
            "commit", "-qm", "test")

    git("init", "-q")
    assert "usage:" in inspect(sample, False, ("migrate", "inspect", "extra"))
    flow = sample / ".github/workflows/check.yml"
    flow.parent.mkdir(parents=True)
    (sample / ".gitattributes").write_text(".github/workflows/* export-ignore\n")
    flow.write_text("""on: push
jobs:
  lint:
    runs-on: ubuntu-latest
    steps:
      - run: touch executed
      - uses: ./.github/actions/missing
""")
    commit()
    nested = flow.parent / "nested/ignored.yml"
    nested.parent.mkdir()
    nested.write_text("not a workflow")
    commit()
    head = git("rev-parse", "HEAD")
    flow.write_text("dirty")
    before = git("status", "--porcelain")
    report = inspect(flow.parent)
    assert report["revision"] == head and report["jobs"][0]["line"] == 3
    assert report["unresolved_local_uses"] == ["./.github/actions/missing"]
    assert not (sample / "executed").exists() and not (flow.parent / "executed").exists()
    assert git("status", "--porcelain") == before and flow.read_text() == "dirty"
    flow.unlink()
    flow.symlink_to("../../.gitattributes")
    commit()
    assert "expected regular" in inspect(sample, False)
    flow.unlink()
    flow.write_bytes(b"x" * (1024 * 1024 + 1))
    commit()
    assert "inventory limit" in inspect(sample, False)
    flow.write_text("jobs: [")
    commit()
    assert "check.yml" in inspect(sample, False)
    broken = git("rev-parse", "HEAD")
    git("reset", "--hard", head)
    git("replace", head, broken)
    assert inspect(sample) == report
    git("replace", "-d", head)
    flow.write_text("on: push\njobs: {a: &job {steps: []}, b: *job}\n")
    commit()
    assert "aliases" in inspect(sample, False)
    flow.write_bytes(b"on: push\njobs: \xff")
    commit()
    assert "UTF-8" in inspect(sample, False)
    flow.write_text("on: push\njobs:\n" + "".join(
        f"  j{i}: {{uses: a/workflow}}\n" for i in range(1025)))
    commit()
    assert "job limit" in inspect(sample, False)
    git("reset", "--hard", head)
    # Interrupt during a sequence of Git reads. No report should have started.
    for i in range(24):
        (flow.parent / f"fixture{i}.yml").write_text(flow.read_text())
    commit()
    with subprocess.Popen([BINARY, "migrate", "inspect"], cwd=sample, env=env,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        time.sleep(.15)
        proc.terminate()
        out, err = proc.communicate(timeout=5)
        assert proc.returncode and not out and b"interrupt" in err, (out, err)
    git("reset", "--hard", head)
    assert inspect(sample) == report
    # Wait until Git has exited and stdout is blocked by a full pipe.
    flow.write_text("on: push\njobs:\n" + "".join(
        f"  j{i}: {{uses: a/workflow}}\n" for i in range(1000)))
    commit()
    with subprocess.Popen([BINARY, "migrate", "inspect"], cwd=sample, env=env,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        try:
            assert select.select([proc.stdout], [], [], 10)[0]
            proc.send_signal(signal.SIGINT)
            assert proc.wait(timeout=3) == -signal.SIGINT
        finally:
            if proc.poll() is None:
                proc.kill()
    assert not home.exists()
    print("Verified resource limits, alias and encoding rejection, replacement refs, TERM and blocked-output INT")
    git("reset", "--hard", head)
    assert inspect(sample) == report
    print("Verified committed data, export-ignore, no execution, bad input rejection and repeat")

    def snapshot():
        return [git(*args, cwd=rust) for args in (("rev-parse", "HEAD"), ("status", "--porcelain"),
                                                 ("remote", "-v"), ("diff", "HEAD", "--", ".github"))]

    before = snapshot()
    report = inspect(rust)
    assert report == inspect(rust)
    assert before == snapshot() and report["revision"] == before[0]
    assert not report["unresolved_local_uses"]
    jobs = report["jobs"]
    for workflow in report["workflows"]:
        path = workflow["file"]
        lines = git("show", before[0] + ":" + path, cwd=rust).splitlines()
        for job in (j for j in jobs if j["file"] == path):
            assert job["line"] and lines[job["line"] - 1].strip() == job["id"] + ":"
    counts = [len(report["workflows"]), len(report["actions"]), len(jobs),
              sum(j["matrix"] is not None for j in jobs),
              sum(j["runs_on"] == "ubuntu-latest" for j in jobs),
              sum(j["runs_on"] is None for j in jobs)]
    if before[0] == "a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b":
        assert counts == [12, 4, 80, 19, 72, 7], counts
        check_jobs = {j["id"]: j for j in jobs if j["file"] == ".github/workflows/check.yml"}
        assert len(check_jobs) == 16
        assert "plan.test_shard_list" in check_jobs["test"]["reads_outputs"]
        assert "actions/cache@v6" in check_jobs["wasm"]["uses"]
        assert check_jobs["rustc"]["uses"] == ["./.github/workflows/rustc-tests.yml"]
    print("Verified", before[0], counts, "source lines, repeatability and unchanged checkout")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory), Path(sys.argv[1]).resolve())
