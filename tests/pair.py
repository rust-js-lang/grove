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
import sqlite3
import subprocess
import tempfile
import time

from m1 import BINARY
from benchmark import cases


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
        assert os.fsencode(home) not in subprocess.check_output(["ps", "-ax", "-o", "command="])

    def offer(ctl):
        message = line(ctl.stderr)
        assert message.startswith("Paste on test-mini"), message
        command = line(ctl.stderr)
        assert "https://127.0.0.1:" in command and digest in command
        return command

    def enroll(mode):
        flags = ["--workspace"] if workspace and mode == "approve" else []
        with listener("runner", "add", "test-mini", *flags, "--listen", address) as ctl:
            command = offer(ctl)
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
                    if mode in ("pin", "checksum", "request"):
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
                        assert "Candidate test-mini" in line(ctl.stderr)
                        assert "Enter the pairing code" in line(ctl.stderr)
                        if mode == "depart":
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
        if mode != "kill":
            released()
        print("Verified", mode, flush=True)
        return command

    for mode in ["pin", "checksum", "request", "reject", "interrupt", "depart"]:
        enroll(mode)
        assert not list(home.iterdir()), list(home.iterdir())
        with closing(sqlite3.connect(controller / "history.db")) as db:
            for table in ("workers", "runs", "attempts"):
                assert db.execute("select count(*) from " + table).fetchone() == (0,)
    if full:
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
