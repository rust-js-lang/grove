"""Run two signed Grove processes with isolated homes on loopback."""
import argparse
from contextlib import contextmanager, closing
import fcntl
import hashlib
import os
from pathlib import Path
import shutil
import signal
import sqlite3
import subprocess
import tempfile
import time

from benchmark import cases
from m1 import BINARY


def fixture(repo):
    workflows = repo / ".grove/workflows"
    workflows.mkdir(parents=True)
    (workflows / "slow.yml").write_text("""version: 1
jobs:
  hold:
    runs-on: [linux, arm64]
    steps:
      - run: test ! -e /root/token && touch /root/token && echo active; sleep 90
  second:
    runs-on: [linux, arm64]
    steps:
      - run: echo unexpected
""")
    (workflows / "pair.yml").write_text("""version: 1
jobs:
  first:
    runs-on: [linux, arm64]
    steps:
      - run: touch /root/token && echo created
  second:
    runs-on: [linux, arm64]
    steps:
      - run: test ! -e /root/token && echo isolated
""")
    for name, command in [("lost", "sleep 2"), ("error", "exit 1"), ("timeout", "sleep 90")]:
        (workflows / (name + ".yml")).write_text(f"""version: 1
jobs:
  check:
    runs-on: [linux, arm64]
    timeout-seconds: 5
    steps:
      - run: test ! -e /root/token && echo isolated && {command}
""")
    subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
    subprocess.run(["git", "add", "."], cwd=repo, check=True)
    subprocess.run(["git", "-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                    "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                    "commit", "-qm", "test"], cwd=repo, check=True)


def run(root, repo, inputs, workspace):
    binary = root / "grove"
    shutil.copy2(BINARY, binary)
    fixture(root / "fixture")

    def env(role):
        return dict(os.environ, GROVE_HOME=str(root / role), GIT_OPTIONAL_LOCKS="0")

    for role in ["coordinator", "worker", "other"]:
        with (root / (role + ".der")).open("xb") as public:
            subprocess.run([binary, "identity"], env=env(role), cwd=root,
                           stdout=public, check=True)
    files = root / "coordinator/inputs"
    files.mkdir()
    for name in ["base", "kernel", "bun", "cpp", "gcc"]:
        shutil.copy2(inputs / name, files / name)
    if workspace:
        for name in ["js", "rust"]:
            shutil.copytree(inputs / name, files / name)
    worker_id = hashlib.sha256((root / "worker.der").read_bytes()).hexdigest()

    @contextmanager
    def session(*args, pin="worker.der", role="worker", controller="coordinator.der"):
        cwd = root / "fixture" if set(args) & {"pair", "lost", "slow", "error", "timeout"} else repo
        with subprocess.Popen([binary, *args, "--listen", "127.0.0.1:0", root / pin],
                              cwd=cwd, env=env("coordinator"), stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True) as ctl:
            try:
                line = ctl.stderr.readline()
                assert line.startswith("Listening on 127.0.0.1:"), line
                with subprocess.Popen([binary, "worker", line.split()[2], root / controller],
                                      env=env(role), cwd=root, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE, text=True) as worker:
                    try:
                        yield ctl, worker
                    finally:
                        if worker.poll() is None:
                            worker.kill()
            finally:
                if ctl.poll() is None:
                    ctl.kill()

    def finish(ctl, worker, success=True, timeout=60):
        out, err = ctl.communicate(timeout=timeout)
        _, failure = worker.communicate(timeout=15)
        assert (ctl.returncode == 0) == success, (out, err, failure)
        if success:
            assert worker.returncode == 0 and "cleanup=verified" in out, (out, err, failure)
        return out, err

    def resources_released():
        for role in ["coordinator", "worker", "other"]:
            home = root / role
            allowed = {"history.db", "history.db-shm", "history.db-wal",
                       "slot.lock", "guest.lock", "keys.db"}
            if role == "coordinator":
                allowed.add("inputs")
            unexpected = {p.name for p in home.iterdir()} - allowed
            assert not unexpected, unexpected
            for name in ["slot.lock", "guest.lock"]:
                if (home / name).exists():
                    with (home / name).open() as lock:
                        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        assert os.fsencode(binary) + b" __vm" not in subprocess.check_output(
            ["ps", "-ax", "-o", "command="])

    def clean():
        resources_released()
        assert not db.execute("select id from attempts where clean=0").fetchall()
        assert not db.execute("select id from runs where state in ('running','quarantined')").fetchall()

    def probe():
        with session("run", "rust-js") as pair:
            out, _ = finish(*pair)
            assert cases(out) == local_cases
            remote_digest = db.execute("select digest from runs order by id desc limit 1").fetchone()[0]
            assert remote_digest == local_digest
        clean()
        row = db.execute("select runner,state,clean from attempts order by id desc limit 1").fetchone()
        assert row == (worker_id, "passed", 1), row
        print("Verified fresh Rust.js guest on", worker_id, flush=True)

    with closing(sqlite3.connect(root / "coordinator/history.db", isolation_level=None)) as db:
        with session("run", "slow", role="other") as pair:
            finish(*pair, success=False)
            assert pair[1].returncode
        clean()
        with session("run", "slow", controller="other.der") as pair:
            finish(*pair, success=False)
            assert pair[1].returncode
        clean()
        (files / "base").write_bytes(b"bad")
        with session("run", "slow") as pair:
            _, err = finish(*pair, success=False)
            assert "corrupt input base" in err and pair[1].returncode, err
        clean()
        assert not db.execute("select id from runs").fetchall()
        shutil.copy2(inputs / "base", files / "base")
        print("Verified both wrong pins and corrupt base after kernel delivery", flush=True)
        local = subprocess.run([binary, "run", "rust-js"], env=env("coordinator"), cwd=repo,
                               check=True, capture_output=True, text=True, timeout=60)
        local_cases = cases(local.stdout)
        local_digest = db.execute("select digest from runs").fetchone()[0]
        clean()
        probe()
        previous = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root / "fixture", text=True).strip()
        (root / "fixture/.grove/workflows/pair.yml").write_text("invalid successor")
        subprocess.run(["git", "-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                        "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                        "commit", "-qam", "change pair"], cwd=root / "fixture", check=True)
        with session("run", "pair", "--sha", previous) as pair:
            out, _ = finish(*pair)
            assert f"revision={previous}" in out
            assert "created" in out and "isolated" in out and out.count("cleanup=verified") == 2
        clean()
        print("Verified remote replay after HEAD changed", previous, flush=True)
        for name, expected in [("error", "failed"), ("timeout", "timeout")]:
            with session("run", name) as pair:
                out, _ = finish(*pair, success=False)
                assert pair[1].returncode == 0 and "isolated" in out, out
            clean()
            assert db.execute("select state,clean from attempts order by id desc limit 1").fetchone() == (expected, 1)
            print("Verified", expected, flush=True)
            probe()
        for fault in ["controller", "worker", "cancel", "worker-term", "lost", "stall", "upload", "upload-kill"]:
            uploading = fault.startswith("upload")
            crash = fault not in ("cancel", "worker-term")
            if fault == "upload":
                # Enlarge only the last fixture snapshot. Stop the sender once
                # worker RSS records pages from the source, before dispatch.
                with (root / "fixture/padding").open("wb") as padding:
                    padding.truncate(128 * 1024 * 1024)
                subprocess.run(["git", "add", "padding"], cwd=root / "fixture", check=True)
                subprocess.run(["git", "-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
                                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                                "commit", "-qm", "padding"], cwd=root / "fixture", check=True)
            with session("run", "lost" if fault == "lost" else "slow") as (ctl, worker):
                deadline = time.monotonic() + 20
                def ready():
                    if uploading:
                        rss = subprocess.check_output(["ps", "-p", str(worker.pid), "-o", "rss="])
                        return int(rss) > 64 * 1024
                    marker = "isolated" if fault == "lost" else "active"
                    return db.execute("select id from attempts where state='running' and instr(log,?)>0",
                                      (marker,)).fetchone()

                while not ready():
                    assert time.monotonic() < deadline and ctl.poll() is None and worker.poll() is None
                    time.sleep(.005 if uploading else .05)
                run_id = db.execute("select max(id) from runs").fetchone()[0]
                if uploading or fault in ("lost", "stall"):
                    ctl.send_signal(signal.SIGSTOP)
                    attempt = root / "worker/attempt"
                    if uploading:
                        assert not attempt.exists()
                        if fault == "upload":
                            worker.terminate()
                            assert worker.wait(timeout=3)
                            ctl.send_signal(signal.SIGCONT)
                        else:
                            ctl.kill()
                            assert worker.wait(timeout=3)
                        assert not attempt.exists()
                    else:
                        assert attempt.exists()
                        deadline = time.monotonic() + 15
                        while attempt.exists() or (root / "worker/lease").exists():
                            assert time.monotonic() < deadline
                            time.sleep(.05)
                        if fault == "lost":
                            # The coordinator was paused through the guest's
                            # normal exit. It cannot have committed the receipt.
                            assert worker.poll() is None
                        ctl.kill()
                elif fault == "controller":
                    ctl.kill()
                elif fault == "worker":
                    worker.kill()
                elif fault == "worker-term":
                    worker.terminate()
                else:
                    subprocess.run([binary, "cancel", str(run_id)], cwd=root,
                                   env=env("coordinator"), check=True)
                finish(ctl, worker, success=False)
                assert (worker.returncode == 0) != crash
            query = "select state,clean from attempts where run=?"
            assert db.execute(query, (run_id,)).fetchone()[1] == int(not crash)
            assert db.execute("select count(*) from attempts where run=?", (run_id,)).fetchone() == (1,)
            if fault != "worker":
                resources_released()
            else:
                assert (root / "worker/lease").is_file()
                assert (root / "worker/attempt").is_dir()
            if crash:
                rec = subprocess.run([binary, "recover"], env=env("coordinator"), cwd=root,
                                     capture_output=True, text=True)
                assert rec.returncode and "remote teardown pending" in rec.stderr, rec
                with session("recover", pin="other.der", role="other") as pair:
                    _, err = finish(*pair, success=False)
                    assert "remote teardown pending" in err
                assert db.execute(query, (run_id,)).fetchone()[1] == 0
                files.rename(root / "offline")
                with session("recover") as pair:
                    finish(*pair)
                (root / "offline").rename(files)
            clean()
            expected = "interrupted" if crash else "cancelled"
            assert db.execute(query, (run_id,)).fetchone() == (expected, 1)
            assert db.execute("select state from runs where id=?", (run_id,)).fetchone() == (expected,)
            print("Verified", fault, flush=True)
            probe()

        if workspace:
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
            with session("run", "rust-js-check") as pair:
                out, _ = finish(*pair, timeout=3000)
                for marker in [f"Verified guest revision {head}", "Node respawn verified",
                               "Native resolver verified", "Passed bun run typecheck",
                               "Passed bun scripts/std-fresh.ts", "(pass) adapter_drops.rs",
                               "Passed bun run fmt:check", "Passed bun run --cwd examples/vite-react build",
                               "Passed git diff --exit-code HEAD -- crates/rust-js-program/src/runtime/std_sites.js",
                               "Passed cargo clippy", "Passed cargo test",
                               "Passed cargo check --locked --target wasm32-wasip1"]:
                    assert marker in out, marker
            clean()
            print("Verified remote workspace", head, flush=True)
            probe()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("--workspace", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        run(Path(work), args.repo.resolve(), args.inputs.resolve(), args.workspace)
