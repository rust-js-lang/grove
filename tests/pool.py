"""Compare the same standalone Rust.js cases across independent VM owners."""
import argparse
from contextlib import ExitStack, closing
import fcntl
import hashlib
import os
from pathlib import Path
import re
import shutil
import signal
import sqlite3
import subprocess
import tempfile
import time

from benchmark import cases
from m1 import BINARY
from pair import line


def check(root, repo, inputs):
    binary = root / "grove"
    shutil.copy2(BINARY, binary)
    master = "controller"
    names = ["east", "west"]
    three = [*names, "north"]
    addr = "127.0.0.1:0"
    profile = "rust-js-shards"
    peers = {}

    def checkout():
        def git(*args):
            return subprocess.check_output(["git", *args], cwd=repo, env=env(master))

        return git("rev-parse", "HEAD"), git("remote", "-v"), git("status", "--porcelain=v1", "-z")

    def env(role):
        return dict(os.environ, GROVE_HOME=str(root / role), GIT_OPTIONAL_LOCKS="0")

    def cli(*args, ok=True):
        p = subprocess.run([binary, *args], env=env(master), cwd=repo, text=True,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=90)
        assert (p.returncode == 0) == ok, p.stdout[-800:]
        return p.stdout

    before_checkout = checkout()
    revision = before_checkout[0]
    mismatch = root / "different-build"
    shutil.copy2(binary, mismatch)
    subprocess.run(["codesign", "--force", "--sign", "-", "--identifier",
                    "invalid.example.grove-test", mismatch], check=True)
    for name in [master, *three, "stray"]:
        cert = root / (name + ".der")
        with cert.open("xb") as output:
            subprocess.run([binary, "identity"], env=env(name), stdout=output, check=True)
        peers[name] = hashlib.sha256(cert.read_bytes()).hexdigest()
    files = root / master / "inputs"
    files.mkdir()
    for filename in ["kernel", "base", "bun", "cpp", "gcc"]:
        shutil.copy2(inputs / filename, files / filename)
    shutil.copytree(inputs / "rust", files / "rust")

    def clean(*pending):
        for name in [master, *three, "stray"]:
            folder = root / name
            allowed = {"keys.db", "history.db", "history.db-wal", "history.db-shm",
                       "slot.lock", "guest.lock"}
            if name == master:
                allowed.add("inputs")
            if name in pending:
                allowed.update(["attempt", "lease"])
            assert not {x.name for x in folder.iterdir()} - allowed, list(folder.iterdir())
            for lock in ["slot.lock", "guest.lock"]:
                if (folder / lock).exists():
                    with (folder / lock).open() as f:
                        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        assert os.fsencode(binary) not in subprocess.check_output(["ps", "-axo", "command="])
        assert set(x[0] for x in db.execute("select runner from attempts where clean=0")) == {
            peers[n] for n in pending}

    def scenario(kind):
        folder = root / kind
        tests = folder / "test"
        tests.mkdir(parents=True)
        (folder / "package.json").write_text('{"packageManager":"bun@1.4.5"}')
        for i, file in enumerate(sorted({file for file, _ in expected})):
            body = 'await Bun.sleep(250)'
            if kind == "unread":
                body = 'console.log("a".repeat(262144))'
            if i == 0 and kind == "failed":
                body = 'throw new Error("expected failure")'
            if i == 0 and kind == "timeout":
                body = 'await Bun.sleep(75000)'
            (folder / file).write_text('import {test} from "bun:test"; test("probe", async () => {' +
                                       body + '}, 90000);')
        for cmd in [["init", "-q"], ["add", "."], ["commit", "-qm", "probe"]]:
            subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false",
                            "-c", "user.name=Grove", "-c", "user.email=probe@example.invalid",
                            *cmd], cwd=folder, check=True)
        return folder

    def connect(args, order, fault=None, active=()):
        location = scenario(fault) if fault in ("failed", "timeout", "late", "unread") else repo
        success = fault in (None, "unread", "broken")
        with ExitStack() as stack:
            def spawn(role, *cmd):
                exe = mismatch if fault == "version" and role == "west" else binary
                proc = stack.enter_context(subprocess.Popen([exe, *cmd], cwd=location, env=env(role),
                                                           stderr=subprocess.PIPE, stdout=subprocess.PIPE,
                                                           bufsize=0))
                stack.callback(lambda: proc.kill() if proc.poll() is None else None)
                return proc
            ctl = spawn(master, *args)
            listening = line(ctl.stderr, 60)
            assert listening.startswith("Listening on 127.0.0.1:"), listening
            endpoint = listening.split()[2]
            workers = [spawn(n, "worker", endpoint, root / "controller.der") for n in order]
            if active:
                deadline = time.monotonic() + 20
                while True:
                    assert ctl.poll() is None and time.monotonic() < deadline, active
                    # A held lifetime lock on each owner, sampled twice,
                    # distinguishes overlap from queued or reserved work.
                    def live(n):
                        path = root / n / "guest.lock"
                        if not path.exists() or not (root / n / "attempt").is_dir():
                            return False
                        with path.open() as lock:
                            try:
                                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                            except BlockingIOError:
                                return True
                            return False
                    if fault == "late" and db.execute(
                            "select count(*) from attempts where run=(select id from runs where state='running')"
                    ).fetchone() != (4,):
                        time.sleep(.01)
                        continue
                    # Check for the helper processes first so the test
                    # does not seize a lock while a VM is starting.
                    if all((root / n / "attempt").is_dir() for n in active):
                        rows = subprocess.check_output(["ps", "-axo", "ppid=,command="], text=True)
                        owners = {int(row.split()[0]) for row in rows.splitlines()
                                  if str(binary) + " __vm " in row}
                        children = {master: ctl, **dict(zip(order, workers))}
                        if (all(children[n].pid in owners for n in active)
                                and all(live(n) for n in [*active, *reversed(active)])):
                            print("Overlapping guests", active, flush=True)
                            break
                    time.sleep(.01)
                run = db.execute("select max(id) from runs").fetchone()[0]
                if fault == "broken":
                    assert line(ctl.stdout).startswith(f"#{run} revision=")
                    for _ in active:
                        assert " running lease=" in line(ctl.stdout)
                    ctl.stdout.close()
                elif fault == "unread":
                    # No stdout reader until exit. The pipe is smaller than
                    # a single captured console, and no worker may be held up.
                    assert ctl.wait(timeout=30) == 0
                    assert db.execute("select count(*) from attempts where run=? and clean=1 and length(log)>262144",
                                      (run,)).fetchone() == (4,)
                elif fault == "late":
                    db.execute("begin immediate")
                    try:
                        until = time.monotonic() + 4
                        while any((root / n / "attempt").exists() for n in active):
                            assert time.monotonic() < until
                            time.sleep(.02)
                        time.sleep(.2)
                        assert ctl.poll() is None
                        ctl.terminate()
                        time.sleep(.1)
                    finally:
                        db.rollback()
                elif fault == "worker-term":
                    workers[0].terminate()
                elif fault == "worker":
                    workers[0].kill()
                elif fault == "controller":
                    ctl.kill()
                elif fault == "cancel":
                    cli("cancel", str(run))
                elif fault == "term":
                    ctl.send_signal(signal.SIGTERM)
            if fault == "broken":
                ctl.wait(timeout=30)
                report, err = b"", ctl.stderr.read()
            else:
                report, err = ctl.communicate(timeout=1500)
            for proc in workers:
                out, failure = proc.communicate(timeout=30)
                assert not success or proc.returncode == 0, (out, failure, err)
            assert (ctl.returncode == 0) == success, (report[-500:], err)
            if fault == "partial":
                assert b"remote teardown pending" in err and b"cleanup=verified" not in report
            if fault == "version":
                assert b"Grove builds differ" in err, err
            return report.decode()

    def membership():
        run, digest, state, revision_id = db.execute(
            "select id,digest,state,revision from runs order by id desc").fetchone()
        assert state == "passed" and revision_id == revision.decode().strip()
        rows = db.execute("select job,runner,state,clean,log from attempts where run=? order by id",
                          (run,)).fetchall()
        assert len(rows) == len({row[0] for row in rows}) == 4
        found = []
        for job, _, state, clean_flag, log in rows:
            assert state == "passed" and clean_flag == 1, (job, log[-600:])
            path = "test/" + job + ".test.ts"
            assert path + ":" in log
            found.extend((path, re.sub(r" \[[0-9.]+ms\]$", "", row[7:]))
                         for row in log.splitlines() if row.startswith("(pass) "))
        assert sorted(found) == expected, (sorted(found), expected)
        clean()
        print("Verified", run, digest, len(found), "cases", flush=True)
        return digest, [row[1] for row in rows]

    with closing(sqlite3.connect(root / master / "history.db", isolation_level=None)) as db:
        peers[master], = db.execute("select name from identity").fetchone()
        expected = cases(cli("run", "rust-js"))
        clean()
        cli("run", profile)
        fingerprint, owners = membership()
        assert owners == [peers[master]] * 4
        for name in three:
            result = connect(["qualify", name, "--listen", addr, root / (name + ".der")], [name])
            assert f"qualified {name}" in result
            clean()
            print("Verified compiler qualification", name, flush=True)

        pool = ["run", profile, "--pool", addr]
        mixed = ["run", profile, "--local", "--pool", addr]
        assert "duplicate" in cli(*pool, "east", "east", ok=False)
        assert "unavailable" in cli(*pool, "east", "absent", ok=False)
        clean()
        before = db.execute("select count(*) from runs").fetchone()
        assert "unavailable" in cli(*pool, "--local", "east", ok=False)
        for order, fault in [(["stray"], "pin"), (names, "version")]:
            connect([*pool, *names], order, fault=fault)
            assert before == db.execute("select count(*) from runs").fetchone()
            clean()

        def probe():
            connect([*pool, *names], names[::-1], active=names)
            assert membership() == (fingerprint, [peers[n] for n in names] * 2)

        probe()
        connect([*mixed, "west"], ["west"], active=[master, "west"])
        assert membership() == (fingerprint, [peers[master], peers["west"]] * 2)
        connect([*pool, *three], three[::-1], active=three)
        assert membership() == (fingerprint, [peers[n] for n in [*three, "east"]])
        connect([*mixed, *three], three, active=[master, *three])
        assert membership() == (fingerprint, [peers[n] for n in [master, *three]])
        for fault in ["broken", "unread", "late", "failed", "timeout"]:
            connect([*pool, *names], names, fault=fault, active=names)
            run, state = db.execute("select id,state from runs order by id desc").fetchone()
            assert state == {"broken":"passed", "unread":"passed", "late":"cancelled"}.get(fault, fault), state
            first = fault if fault in ("failed", "timeout") else "passed"
            statuses = db.execute("select state, clean from attempts where run=? order by id", (run,)).fetchall()
            assert statuses == [(first, 1)] + [("passed", 1)] * 3, statuses
            clean()
            print("Verified", fault, "and all four receipts", flush=True)
            probe()
        for fault in ["cancel", "term", "worker-term", "worker", "controller"]:
            connect([*pool, *names], names, fault=fault, active=names)
            run, state = db.execute("select id,state from runs order by id desc").fetchone()
            assert db.execute("select count(*) from attempts where run=?", (run,)).fetchone() == (2,)
            if fault in ["cancel", "term", "worker-term"]:
                assert state == "cancelled", state
            else:
                pending = names[:] if fault == "controller" else names[:1]
                assert state == ("running" if fault == "controller" else "quarantined")
                for n in pending[:]:
                    assert "unresolved" in cli("retire", n, ok=False)
                    connect(["recover", "--runner", n, addr], [n],
                            fault="partial" if len(pending) > 1 else None)
                    pending.remove(n)
                    state, = db.execute("select state from runs where id=?", (run,)).fetchone()
                    assert (state == "interrupted") == (not pending), state
                    clean(*pending)
            clean()
            print("Verified", fault, "and cleanup", flush=True)
            probe()
        connect([*mixed, "west"], ["west"], fault="controller", active=[master, "west"])
        run, = db.execute("select max(id) from runs").fetchone()
        assert "remote teardown pending" in cli("recover", ok=False)
        clean("west")
        assert db.execute("select state from runs where id=?", (run,)).fetchone() == ("running",)
        connect(["recover", "--runner", "west", addr], ["west"])
        clean()
        assert db.execute("select state from runs where id=?", (run,)).fetchone() == ("interrupted",)
        print("Verified mixed owner recovery", flush=True)
        probe()
        cli("retire", "west")
        assert "unavailable" in cli(*pool, *names, ok=False)
        cli("run", profile)
        assert membership() == (fingerprint, [peers[master]] * 4)
    assert checkout() == before_checkout


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        check(Path(temp), args.repo.resolve(), args.inputs.resolve())
