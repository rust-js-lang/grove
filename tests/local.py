"""Run Grove's signed Mac checks directly or as a trusted Forge task."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

from m1 import BINARY

ROOT = Path(__file__).resolve().parents[1]


def output(*argv, **kw):
    return subprocess.check_output(argv, text=True, **kw).strip()


def revision(repo):
    if output("git", "-C", repo, "status", "--porcelain=v1", "--untracked-files=all"):
        raise RuntimeError(f"dirty checkout {repo}")
    return output("git", "-C", repo, "rev-parse", "HEAD")


def binary():
    subprocess.run(["codesign", "--verify", BINARY], check=True)
    return hashlib.sha256(BINARY.read_bytes()).hexdigest()


def idle():
    tmp = Path(output("getconf", "DARWIN_USER_TEMP_DIR"))
    lock = tmp / "grove-large-guest.lock"
    if lock.exists():
        with lock.open() as fd:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    if any(re.fullmatch(r".*/grove __vm [0-9]+ (small|large)", line) for line in output("ps", "-x", "-o", "command=").splitlines()):
        raise RuntimeError("another Grove VM helper is active")


def suites(mode, repo, inputs):
    yield "m1", inputs
    if mode == "vm":
        return
    yield "inventory", repo
    yield "revisions", inputs
    yield "provision", repo, inputs
    yield "link", repo, inputs
    for name in ("benchmark", "typecheck", "compiler"):
        yield name, repo, "--inputs", inputs
    yield "pair", repo, inputs, "--compiler"
    yield "qualification", repo, inputs, "--compiler"
    yield "workspace", repo, "--inputs", inputs
    yield "files", repo, inputs
    yield "pool", repo, inputs
    yield "cases", repo, inputs, "--serial", "--staged", "--all"
    yield "qualification", repo, inputs, "--workspace", "--pool"


def run(mode, temp):
    head = revision(ROOT)
    digest = binary()
    print("Grove", head, "signed SHA256", digest)
    unused = temp / "unused"
    report = json.loads(output(BINARY, "migrate", "inspect", "--sha", head,
                               env=dict(os.environ, GROVE_HOME=str(unused))))
    if report["revision"] != head or not report["jobs"] or unused.exists():
        raise RuntimeError("signed CLI inspection failed")
    if binary() != digest or revision(ROOT) != head:
        raise RuntimeError("binary or checkout changed during inspection")
    if mode == "verify":
        return

    home = Path(os.environ.get("GROVE_HOME", Path.home() / ".grove-local")).resolve()
    inputs = home / "inputs"
    if not inputs.is_dir():
        raise RuntimeError(f"missing {inputs}, run grove dev or stage explicitly")
    if mode == "full":
        repo = Path(os.environ.get("GROVE_RUST_JS", ROOT.parent / "rust-js")).resolve()
        fixture = revision(repo)
        if fixture != "a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b":
            raise RuntimeError("full verification requires the hosted Rust.js fixture a2ccd87")
    else:
        repo = None
    home = temp / "staged"
    # Never give the test suites a writable path to the installation.
    shutil.copytree(inputs, home / "inputs")
    inputs = home / "inputs"
    env = dict(os.environ, GROVE_HOME=str(home))
    for key in ("GROVE_TEST_FIXTURE", "GROVE_TEST_REVISION", "GROVE_RUST_JS"):
        env.pop(key, None)
    if mode == "full":
        print("Rust.js", fixture)
        subprocess.run(["git", "clone", "--no-hardlinks", "--no-checkout", "--quiet",
                        repo, temp / "rust-js"], check=True)
        repo = temp / "rust-js"
        subprocess.run(["git", "-C", repo, "checkout", "--quiet", "--detach", fixture], check=True)
        if revision(repo) != fixture:
            raise RuntimeError("fixture clone mismatch")
        env.update(GROVE_TEST_FIXTURE=str(repo), GROVE_TEST_REVISION=fixture)
    validation = output("cargo", "test", "--offline", "--locked", "--bin", "grove",
                        "inputs::staged_installation", "--", "--exact", "--ignored",
                        "--nocapture", env=env)
    if "Verified staged installation" not in validation.splitlines():
        raise RuntimeError("staged inputs were not checked")
    print(validation)

    if repo:
        env["GROVE_RUST_JS"] = str(repo)
    for name, *args in suites(mode, repo, inputs):
        idle()
        start = time.monotonic()
        command = [sys.executable, "-EBu", f"tests/{name}.py", *args]
        print("Running", *command)
        with subprocess.Popen(command, env=env) as proc:
            try:
                code = proc.wait()
            except KeyboardInterrupt:
                # Forge signals the whole group. Let the harness unwind its
                # temporary homes and any separately owned child sessions.
                proc.wait()
                idle()
                raise
        print(name, "exit", code, "seconds", round(time.monotonic() - start, 2))
        idle()
        if code:
            raise RuntimeError(f"{name} failed")
        if binary() != digest or revision(ROOT) != head or (
                mode == "full" and revision(repo) != fixture):
            raise RuntimeError("binary or checkout changed during verification")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=("verify", "vm", "full"))
    options = parser.parse_args()
    os.chdir(ROOT)
    os.environ["GIT_OPTIONAL_LOCKS"] = "0"
    if not __debug__:
        parser.error("do not disable Python assertions")
    signal.signal(signal.SIGINT, signal.default_int_handler)
    with tempfile.TemporaryDirectory() as scratch:
        run(options.mode, Path(scratch))
    print("Grove", options.mode, "passed")
