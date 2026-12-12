"""Black-box tests for the signed release on Apple Silicon. Python 3.9+."""
import fcntl
import hashlib
import os
from pathlib import Path
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time

BINARY = Path(__file__).resolve().parents[1] / "target/release/grove"


class Mac:
    def __init__(self, directory, repo, inputs=None):
        self.repo = repo
        self.home = directory / "state"
        self.home.mkdir(mode=0o700)
        self.binary = directory / "grove"
        shutil.copy2(BINARY, self.binary)
        if inputs:
            shutil.copytree(inputs, self.home / "inputs")
        self.env = dict(os.environ, GROVE_HOME=str(self.home),
                        GIT_OPTIONAL_LOCKS="0")
        self.ready = self.cli("dev")
        self.db = sqlite3.connect(self.home / "history.db", isolation_level=None)
        self.runner = self.row("select name from identity")[0]
        assert self.runner in self.ready
        self.clean()

    def row(self, query):
        result = self.db.execute(query).fetchone()
        assert result, query
        return result

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.repo, env=self.env)

    def cli(self, *args, ok=True, timeout=1500):
        p = subprocess.run([self.binary, *args], env=self.env, cwd=self.repo,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           timeout=timeout, text=True)
        assert (p.returncode == 0) == ok, (args, p.stdout)
        return p.stdout

    def clean(self):
        allowed = {"inputs", "history.db", "history.db-shm", "history.db-wal",
                   "slot.lock", "guest.lock"}
        unexpected = {p.name for p in self.home.iterdir()} - allowed
        assert not unexpected, unexpected
        assert not list(self.home.rglob("*.part"))
        for name in ("slot.lock", "guest.lock"):
            with (self.home / name).open() as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        processes = subprocess.check_output(["ps", "-ax", "-o", "command="])
        assert os.fsencode(self.binary) + b" __vm" not in processes
        assert os.fsencode(self.home / "provision-") not in processes
        assert self.row("select count(*) from attempts where clean=0")[0] == 0
        assert self.row("select count(*) from runs where state in ('running','quarantined')")[0] == 0

    def probe(self):
        self.cli("run", "probe")
        assert "isolation-ok" in self.verify("passed")

    def verify(self, expected):
        run, state, digest, plan = self.row(
            "select id,state,digest,plan from runs join manifests on id=run order by id desc")
        assert state == expected, (run, state)
        assert digest == hashlib.sha256(plan).hexdigest()
        attempts = self.db.execute(
            "select runner,clean,state from attempts where run=?", (run,)).fetchall()
        assert attempts and all(a[:2] == (self.runner, 1) for a in attempts), attempts
        report = self.cli("status", str(run))
        assert f"#{run} {expected} " in report and self.runner in report
        assert report.count("cleanup=verified") == len(attempts), report
        self.clean()
        print(f"#{run} {state} verified {len(attempts)} guest(s)", flush=True)
        return report

    def busy_writer(self):
        with subprocess.Popen([self.binary, "run", "timeout"], cwd=self.repo,
                              env=self.env, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True) as proc:
            until = time.monotonic() + 10
            while not (self.home / "attempt").exists():
                assert proc.poll() is None and time.monotonic() < until
                time.sleep(.01)
            self.db.execute("BEGIN IMMEDIATE")
            try:
                time.sleep(3.6)
                assert proc.poll() is None  # Waiting to commit the final receipt.
                assert not (self.home / "attempt").exists()
                with (self.home / "guest.lock").open() as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                assert os.fsencode(self.binary) + b" __vm" not in subprocess.check_output(
                    ["ps", "-ax", "-o", "command="])
            finally:
                self.db.rollback()
            log = proc.communicate(timeout=10)[0]
            assert proc.returncode != 0, log
        assert "markers-created" in self.verify("timeout")
        assert self.row("select execute_ms from attempts order by id desc")[0] < 3000

    def interrupt(self, mode, profile="slow", size="small", marker="slow-start"):
        with subprocess.Popen([self.binary, "run", profile], cwd=self.repo,
                              env=self.env, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True) as proc:
            try:
                until = time.monotonic() + (180 if size == "large" else 10)
                with (self.home / "guest.lock").open() as lock:
                    while True:
                        assert proc.poll() is None and time.monotonic() < until
                        try:
                            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                            fcntl.flock(lock, fcntl.LOCK_UN)
                        except BlockingIOError:
                            break
                        time.sleep(.03)
                time.sleep(.6)
                run = str(self.row("select id from runs where state='running'")[0])
                assert "owns the local slot" in self.cli("recover", ok=False)
                while marker not in self.cli("status", run):
                    assert time.monotonic() < until
                    time.sleep(.1)
                if mode == "helper":
                    children = subprocess.check_output(["ps", "-ax", "-o", "pid=,ppid=,command="], text=True)
                    helper, = [int(parts[0]) for line in children.splitlines()
                               if len(parts := line.split(None, 2)) == 3
                               and parts[1] == str(proc.pid)
                               and parts[2] == f"{self.binary} __vm {proc.pid} {size}"]
                    os.kill(helper, 9)
                elif mode in ("SIGINT", "SIGTERM"):
                    proc.send_signal(getattr(signal, mode))
                elif mode == "crash":
                    proc.kill()
                else:
                    if mode == "fault":
                        foreign = self.home / "attempt/foreign"
                        foreign.write_text("preserve")
                    self.cli("cancel", run)
                log = proc.communicate(timeout=12)[0]
                assert proc.returncode != 0, log
                if mode in ("cancel", "helper", "SIGINT", "SIGTERM"):
                    self.verify("error" if mode == "helper" else "cancelled")
                    return
                if mode == "fault":
                    assert "quarantined" in log and foreign.read_text() == "preserve", log
                    assert "unexpected file" in self.cli("run", "check", ok=False)
                    assert "cleanup=unverified" in self.cli("status", run)
                    foreign.unlink()
                self.cli("recover")
                self.cli("recover")
                self.verify("interrupted")
            finally:
                if proc.poll() is None:
                    proc.kill()


def integration(directory, inputs):
    repo = directory / "fixture"
    workflows = repo / ".grove/workflows"
    action = repo / ".grove/actions/setup"
    for d in [workflows, action]:
        d.mkdir(parents=True)
    mac = Mac(directory, repo, inputs)
    mac.git("init", "-q")
    (action / "action.yml").write_text("""version: 1
outputs:
  value: {type: string, value: '${{ steps.seed.outputs.msg }}'}
steps:
  - id: seed
    run: |
      for f in /tmp/token /root/token /bin/token /work/token /root/.profile; do
        test ! -e "$f"
        touch "$f"
      done
      sleep 111 &
      echo 'msg=one=two' >> "$GROVE_OUTPUT"
""")
    (workflows / "child.yml").write_text("""version: 1
call:
  inputs:
    marker: {type: integer, required: true}
  outputs:
    answer: {type: string, value: '${{ jobs.inner.outputs.answer }}'}
jobs:
  inner:
    runs-on: [linux, arm64]
    outputs:
      answer: ${{ steps.setup.outputs.value }}
    steps:
      - id: setup
        uses: ./.grove/actions/setup
      - env:
          MARKER: ${{ inputs.marker }}
        run: |
          test -f token
          echo "marker=$MARKER"
""")
    (workflows / "check.yml").write_text("""version: 1
jobs:
  first:
    uses: ./.grove/workflows/child.yml
    with: {marker: 1}
  second:
    uses: ./.grove/workflows/child.yml
    with: {marker: 2}
  report:
    needs: [first, second]
    runs-on: [linux, arm64]
    steps:
      - env:
          RESULT: ${{ needs.first.outputs.answer }}
        run: |
          test "$RESULT" = one=two
          test ! -e token
          test ! -e /bin/bun
          test ! -e /sys/class/net/eth0
          if ps | grep '[s]leep 111'; then exit 1; fi
""")
    (workflows / "probe.yml").write_text("""version: 1
jobs:
  probe:
    runs-on: [linux, arm64]
    steps:
      - run: |
          for f in /tmp/token /root/token /bin/token /work/token /root/.profile; do
            test ! -e "$f"
          done
          if ps | grep '[s]leep 111'; then exit 1; fi
          echo isolation-ok
""")
    for name, script, limit in [("slow", "echo slow-start; sleep 60", 75), ("timeout", "sleep 60", 2),
                                ("overflow", "head -c 2200000 /dev/zero", 30),
                                ("failed", "touch /root/token; exit 7", 10)]:
        (workflows / f"{name}.yml").write_text(f"""version: 1
jobs:
  task:
    runs-on: [linux, arm64]
    timeout-seconds: {limit}
    steps:
      - run: |
          touch /tmp/token /root/token /bin/token /work/token /root/.profile
          sleep 111 &
          echo markers-created
          {script}
  dependent:
    needs: [task]
    runs-on: [linux, arm64]
    steps:
      - run: echo forbidden
""")
    (repo / "package.json").write_text('{"packageManager":"bun@1.4.5"}')
    (workflows / "tools.yml").write_text("""version: 1
jobs:
  setup:
    runs-on: [linux, arm64]
    steps:
      - run: test ! -e /bin/bun
      - tools:
          bun: {from: package.json#packageManager}
      - run: test "$(bun --version)" = 1.4.5
""")
    mac.git("add", ".grove", "package.json")
    mac.git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
            "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
            "commit", "-qm", "test")
    for name in ["failed", "timeout"]:
        assert "dependent skipped" in mac.cli("run", name, ok=False)
        report = mac.verify(name)
        assert "markers-created" in report and "forbidden" not in report
        mac.probe()
    mac.busy_writer()
    mac.probe()
    mac.cli("run", "overflow", ok=False)
    assert "console limit exceeded" in mac.verify("error")
    mac.probe()
    for mode in ["cancel", "SIGINT", "SIGTERM", "crash", "helper", "fault"]:
        mac.interrupt(mode)
        mac.probe()
    mac.cli("run", "tools")
    mac.verify("passed")
    mac.cli("run", "check")
    report = mac.verify("passed")
    assert "marker=1" in report and "marker=2" in report
    assert report.count("cleanup=verified") == 3
    mac.probe()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        integration(Path(scratch), Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else None)
