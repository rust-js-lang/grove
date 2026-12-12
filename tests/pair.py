"""Run the generated macOS command in isolated homes on loopback."""
import argparse
from contextlib import contextmanager, closing
import fcntl
import hashlib
import os
from pathlib import Path
import re
import select
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

from benchmark import cases
from link import fixture
from m1 import BINARY


def line(stream, timeout=30):
    end = time.monotonic() + timeout
    data = bytearray()
    while len(data) < 8192:
        assert select.select([stream], [], [], max(0, end - time.monotonic()))[0], data
        byte = os.read(stream.fileno(), 1)
        assert byte, data
        if byte == b"\n":
            return data.decode()
        data.extend(byte)
    raise AssertionError("long prompt")


def check(root, repo, inputs, full, workspace):
    binary = root / "grove"
    shutil.copy2(BINARY, binary)
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    controller = root / "controller"
    files = controller / "inputs"
    controller.mkdir(mode=0o700)
    shutil.copytree(inputs, files)
    env = dict(os.environ, GROVE_HOME=str(controller), GIT_OPTIONAL_LOCKS="0")
    home = root / "fresh"
    home.mkdir(mode=0o700)
    worker = home / ".grove-local"
    worker_env = dict(HOME=str(home), PATH="/usr/bin:/bin:/usr/sbin:/sbin")
    address = "127.0.0.1:0"

    @contextmanager
    def listener(*args):
        with subprocess.Popen([binary, *args], cwd=repo, env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0) as ctl:
            try:
                yield ctl
            finally:
                if ctl.poll() is None:
                    ctl.kill()

    def released():
        assert not list(home.glob(".grove-download.*"))
        for folder in (worker, controller):
            if not folder.exists():
                continue
            for lock in ("slot.lock", "guest.lock"):
                if (folder / lock).exists():
                    with (folder / lock).open() as f:
                        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            assert not any((folder / name).exists() for name in ("attempt", "lease", "provision.lease"))
            assert not list(folder.glob("provision-*"))
        assert not (worker / "inputs").exists()
        processes = subprocess.check_output(["ps", "-ax", "-o", "command="])
        assert all(os.fsencode(path) not in processes for path in (home, worker, binary))

    def offer(ctl, name="test-mini"):
        message = line(ctl.stderr)
        assert message.startswith("Paste on " + name), message
        command = line(ctl.stderr)
        assert "https://127.0.0.1:" in command and digest in command
        return command

    def original(*args, crash=False, lost=False):
        with subprocess.Popen([binary, *args, "--listen", address, root / "worker.der"],
                              cwd=(root / "fixture" if lost else repo), env=original_env, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, bufsize=0) as ctl:
            try:
                addr = line(ctl.stderr).split()[2]
                with subprocess.Popen([binary, "worker", addr, root / "original.der"],
                                      cwd=home, env=worker_env, stderr=subprocess.PIPE) as peer:
                    try:
                        if crash:
                            deadline = time.monotonic() + 30
                            while not (worker / "attempt").is_dir():
                                assert time.monotonic() < deadline and peer.poll() is None
                                time.sleep(.01)
                            peer.kill()
                        if lost:
                            deadline = time.monotonic() + 20
                            with closing(sqlite3.connect(prior / "history.db")) as db:
                                while not db.execute("select id from attempts where state='running' and instr(log,'isolated')>0").fetchone():
                                    assert time.monotonic() < deadline and peer.poll() is None
                                    time.sleep(.025)
                            ctl.send_signal(signal.SIGSTOP)
                            assert (worker / "attempt").exists()
                            while (worker / "attempt").exists() or (worker / "lease").exists():
                                assert time.monotonic() < deadline
                                time.sleep(.025)
                            ctl.kill()
                        out, err = ctl.communicate(timeout=60)
                        _, detail = peer.communicate(timeout=15)
                        if lost:
                            assert ctl.returncode
                            return
                        if crash:
                            assert ctl.returncode and peer.returncode
                            return (worker / "lease").read_bytes()
                        assert ctl.returncode == peer.returncode == 0, (out, err, detail)
                        assert b"cleanup=verified" in out
                        if args[0] == "run":
                            assert cases(out.decode())
                    finally:
                        if peer.poll() is None:
                            peer.kill()
            finally:
                if ctl.poll() is None:
                    ctl.kill()
        released()

    def enroll(mode):
        flags = ["--workspace"] if workspace and mode == "approve" else []
        name = "another" if mode == "alias" else "test-mini"
        with listener("runner", "add", name, *flags, "--listen", address) as ctl:
            command = offer(ctl, name)
            if mode == "pin":
                command = re.sub(r"sha256//[^']+", "sha256//" + "A"*43 + "=", command)
            if mode == "request":
                command = re.sub(r" test-mini [0-9a-f]{64} ", " test-mini " + "0"*64 + " ", command)
            if mode == "checksum":
                command = command.replace(digest, "0"*64)
            with subprocess.Popen(["/bin/zsh", "-f", "-c", command], env=worker_env, cwd=home,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  start_new_session=True, bufsize=0) as client:
                try:
                    if mode in ("manual", "pending", "foreign"):
                        _, refused = client.communicate(timeout=15)
                        expected = {"manual": b"fresh GROVE_HOME", "pending": b"original coordinator",
                                    "foreign": b"already paired"}
                        assert client.returncode and expected[mode] in refused, refused
                        ctl.terminate()
                    elif mode in ("pin", "checksum", "request"):
                        out, err = client.communicate(timeout=20)
                        assert client.returncode, (out, err)
                        if mode != "request":
                            assert b"Pairing code" not in err, err
                        if mode == "pin":
                            assert b"(90)" in err, err
                        elif mode == "checksum":
                            assert b"FAILED" in out, (out, err)
                        if mode != "request":
                            ctl.terminate()
                    else:
                        message = line(client.stderr)
                        assert message.startswith("Pairing code "), message
                        code = message.split()[2]
                        assert re.fullmatch("[0-9a-f]{10}", code)
                        assert "Candidate " + name in line(ctl.stderr)
                        assert "Enter the pairing code" in line(ctl.stderr)
                        if mode == "power-loss":
                            os.killpg(client.pid, signal.SIGKILL)
                        elif mode in ("SIGINT", "SIGTERM", "SIGHUP"):
                            os.killpg(client.pid, getattr(signal, mode))
                        elif mode == "depart":
                            pid, = subprocess.check_output(["pgrep", "-g", str(client.pid), "-x", "grove"]).split()
                            os.kill(int(pid), signal.SIGTERM)
                        elif mode == "interrupt":
                            ctl.send_signal(signal.SIGINT)
                        else:
                            if mode == "reject":
                                code = ("1" if code[0] == "0" else "0") + code[1:]
                            ctl.stdin.write((code + "\n").encode())
                    if mode == "kill":
                        deadline = time.monotonic() + 30
                        while not (worker / "attempt").is_dir():
                            assert time.monotonic() < deadline and client.poll() is None
                            time.sleep(.025)
                        assert not list(home.glob(".grove-download.*"))
                        os.killpg(client.pid, signal.SIGKILL)
                    out, err = ctl.communicate(timeout=1400 if mode == "approve" else 20)
                    if mode == "request":
                        assert b"incorrect pairing request" in err, err
                    _, detail = client.communicate(timeout=20)
                    if mode in ("occupied", "retired"):
                        assert b"worker retired or name bound" in err and b"Installed " not in detail
                    if mode == "alias":
                        assert b"different name" in err and b"Installed " not in detail
                    if mode == "approve":
                        assert ctl.returncode == client.returncode == 0, (out[-800:], err, detail)
                        assert b"qualified test-mini" in out and b"cleanup=verified" in out
                        assert b"Installed " in detail
                        assert b"Comparing test/corpus/adapter_drops.rs" in out
                        if workspace:
                            assert b"Passed cargo test --locked" in out
                            assert b"Passed cargo check --locked --target wasm32-wasip1" in out
                    else:
                        assert ctl.returncode and client.returncode, (out, err, detail)
                finally:
                    if client.poll() is None:
                        os.killpg(client.pid, signal.SIGKILL)
        if mode == "power-loss":
            # SIGKILL before approval bypasses the shell EXIT trap. Only
            # the public download may remain in this isolated account.
            scratch, = home.iterdir()
            assert scratch.name.startswith(".grove-download.")
            assert (scratch.stat().st_mode & 0o077) == 0
            assert list(scratch.iterdir()) == [scratch / "grove"]
            assert hashlib.sha256((scratch / "grove").read_bytes()).hexdigest() == digest
            (scratch / "grove").unlink()
            scratch.rmdir()
        if mode not in ("pending", "kill"):
            released()
        print("Verified", mode, flush=True)
        return command

    for mode in ["pin", "checksum", "request", "reject", "interrupt", "depart",
                 "SIGINT", "SIGTERM", "SIGHUP", "power-loss"]:
        stale = enroll(mode)
        assert not list(home.iterdir()), list(home.iterdir())
        with closing(sqlite3.connect(controller / "history.db")) as db:
            for table in ("workers", "runs", "attempts"):
                assert db.execute("select count(*) from " + table).fetchone() == (0,)
    # Reuse the port, so failure requires a fresh invitation check.
    endpoint = re.search(r"https://(127[.]0[.]0[.]1:[0-9]+)/", stale)[1]
    with listener("runner", "add", "test-mini", "--listen", endpoint) as ctl:
        assert offer(ctl) != stale
        replay = subprocess.run(["/bin/zsh", "-f", "-c", stale], env=worker_env, cwd=home,
                                capture_output=True, timeout=15)
        _, failure = ctl.communicate(timeout=10)
        assert replay.returncode and ctl.returncode and b"wrong pairing request" in failure, failure
        assert not list(home.iterdir())
    released()
    print("Verified stale command rejected by a fresh listener on the same port", flush=True)
    with listener("runner", "add", "test-mini", "--listen", address) as ctl:
        port = int(re.search(r"https://127[.]0[.]0[.]1:([0-9]+)/", offer(ctl))[1])
        with socket.create_connection(("127.0.0.1", port), timeout=5) as stray:
            stray.sendall(b"unexpected")
        ctl.communicate(timeout=15)
        assert ctl.returncode and not list(home.iterdir())
    released()
    print("Verified stray first connection consumes invitation", flush=True)
    bare = subprocess.run([binary, "worker", address], env=worker_env, cwd=home,
                          capture_output=True, timeout=10)
    keys = worker / "keys.db"
    assert bare.returncode and b"no paired controller" in bare.stderr and not keys.exists()
    # Force dirty pages out, then kill the writer before the initial commit.
    with subprocess.Popen([sys.executable, "-c", """
import sqlite3, sys, time
db = sqlite3.connect(sys.argv[1])
db.execute("pragma cache_size=2")
db.execute("begin")
db.execute("create table link_identity(singleton integer primary key, secret blob)")
db.execute("insert into link_identity values(1,zeroblob(524288))")
print("dirty", flush=True)
time.sleep(15)
""", keys], stdout=subprocess.PIPE) as writer:
        assert line(writer.stdout) == "dirty"
        writer.kill()
    assert keys.with_name("keys.db-journal").exists()
    enroll("reject")
    with closing(sqlite3.connect(keys)) as db:
        assert db.execute("select count(*) from sqlite_master").fetchone() == (0,)
    print("Verified missing pin and rolled-back identity retry", flush=True)
    if full:
        # A different, manually provisioned home remains recoverable
        # even when only the original controller knows about a lost receipt.
        fresh = worker
        worker = root / "manual"
        worker_env["GROVE_HOME"] = str(worker)
        fixture(root / "fixture")
        prior = root / "original"
        prior.mkdir(mode=0o700)
        original_env = dict(env, GROVE_HOME=str(prior))
        for role, environment in [("original", original_env), ("worker", worker_env)]:
            with (root / (role + ".der")).open("xb") as cert:
                subprocess.run([binary, "identity"], env=environment, stdout=cert, check=True)
        (prior / "inputs").mkdir()
        for name in ["base", "kernel", "bun", "cpp", "gcc"]:
            shutil.copy2(files / name, prior / "inputs" / name)
        pending = original("run", "rust-js", crash=True)
        enroll("pending")
        assert (worker / "lease").read_bytes() == pending and (worker / "attempt").exists()
        assert not list(home.glob(".grove-download.*"))
        with closing(sqlite3.connect(worker / "keys.db")) as db:
            assert not db.execute("select 1 from sqlite_master where name='paired_controller'").fetchone()
            assert db.execute("select certificate from link_identity").fetchone()[0] == (root / "worker.der").read_bytes()
        original("recover")
        original("run", "rust-js")
        original("run", "lost", lost=True)
        assert not (worker / "lease").exists() and not (worker / "attempt").exists()
        enroll("manual")
        original("recover")
        original("run", "rust-js")
        with closing(sqlite3.connect(prior / "history.db")) as db:
            assert db.execute("select state,clean from attempts order by id").fetchall() == [
                ("interrupted", 1), ("passed", 1)] * 2
        print("Verified original controller recovery and fresh probe before enrollment", flush=True)
        worker = fresh
        del worker_env["GROVE_HOME"]
        if workspace:
            # Exercise both a wholly absent home and a recovered empty DB.
            worker.rename(root / "empty-after-rollback")
        enroll("kill")
        installed = worker / ("grove-" + digest)
        assert (worker / "lease").exists() and (worker / "attempt").is_dir()
        assert not list(home.glob(".grove-download.*"))
        status = subprocess.check_output([binary, "runners"], env=env, text=True)
        assert "test-mini unresolved" in status, status
        pin = status.split("runner=")[1].split()[0]
        with listener("recover", "--runner", "test-mini", address) as ctl:
            addr = line(ctl.stderr).split()[2]
            subprocess.run([installed, "worker", addr], env=worker_env, cwd=home,
                           check=True, timeout=30)
            out, err = ctl.communicate(timeout=10)
            assert ctl.returncode == 0 and b"cleanup=verified" in out, err
        released()
        print("Verified interrupted installation recovery", flush=True)
        env["GROVE_HOME"] = str(prior)
        shutil.copytree(files / "rust", prior / "inputs" / "rust")
        enroll("foreign")
        env["GROVE_HOME"] = str(controller)
        other = root / "another-worker"
        worker_env["GROVE_HOME"] = str(other)
        enroll("occupied")
        assert not other.exists()
        del worker_env["GROVE_HOME"]
        enroll("alias")
        if workspace:
            # Model a power loss after key commit but before linking the build.
            installed.unlink()
        command = enroll("approve")
        assert hashlib.sha256(installed.read_bytes()).hexdigest() == digest
        wrong = root / "wrong.der"
        with closing(sqlite3.connect(worker / "keys.db")) as db:
            wrong.write_bytes(db.execute("select certificate from link_identity").fetchone()[0])
        denied = subprocess.run([installed, "worker", address, wrong], env=worker_env, cwd=home,
                                capture_output=True, timeout=10)
        assert denied.returncode and b"already paired" in denied.stderr, denied.stderr
        released()
        replay = subprocess.run(["/bin/zsh", "-f", "-c", command], env=worker_env, cwd=home,
                                capture_output=True, timeout=12)
        assert replay.returncode
        with listener("run", "rust-js", "--runner", "test-mini", address) as ctl:
            addr = line(ctl.stderr).split()[2]
            subprocess.run([installed, "worker", addr], env=worker_env, cwd=home,
                           check=True, timeout=60)
            out, err = ctl.communicate(timeout=10)
            assert ctl.returncode == 0 and cases(out.decode()), err
        released()
        with closing(sqlite3.connect(controller / "history.db")) as db:
            key, proof, check_id = db.execute("select fingerprint,proof,workspace from workers").fetchone()
            assert check_id == (3 if workspace else None)
            assert proof == 2 and key == pin
            assert db.execute("select runner,state,clean from attempts order by id").fetchall() == [
                (key, "interrupted", 1)] + [(key, "passed", 1)] * (3 if workspace else 2)
        print("Verified installed worker, replay refusal and fresh guest", flush=True)
        subprocess.run([binary, "retire", "test-mini"], env=env, check=True, timeout=10)
        enroll("retired")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--compiler", action="store_true")
    mode.add_argument("--workspace", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory), args.repo.resolve(), args.inputs.resolve(),
              args.compiler or args.workspace, args.workspace)
