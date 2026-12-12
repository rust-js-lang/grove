"""Exercise SIGKILL between Cargo startup and publishing the vendor bundle."""
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

from m1 import BINARY, Mac


def ordinary(directory, repo, inputs):
    project = directory / "bad-manifest"
    project.mkdir()
    mac = Mac(directory, project, inputs)
    mac.git("init", "-q")
    for name in ("package.json","rust-toolchain.toml","Cargo.lock"):
        (project / name).write_bytes(subprocess.check_output(
            ["git", "show", "HEAD:" + name], cwd=repo))
    (project / "Cargo.toml").write_text("[")
    mac.git("add", ".")
    mac.git("-c", "user.name=Grove", "-c", "user.email=test@example.invalid",
            "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
            "commit", "-qm", "invalid manifest")
    assert "cargo vendor" in mac.cli("stage", "rust-js-compiler", ok=False)
    mac.clean()
    kernel = mac.home / "inputs/kernel"
    original = kernel.read_bytes()
    kernel.write_bytes(b"corrupt")
    assert "bad checksum for kernel" in mac.cli("dev", ok=False)
    mac.clean()
    kernel.write_bytes(original)
    assert "cleanup=verified" in mac.cli("dev")
    mac.clean()
    print("Verified malformed manifest and checksum failure cleanup before recovery, clean restart")


def check(root, repo, inputs):
    shutil.copytree(inputs, root / "inputs")
    env = dict(os.environ, GROVE_HOME=str(root))
    proc = subprocess.Popen([BINARY, "stage", "rust-js-compiler"], env=env,
                            cwd=repo, start_new_session=True)
    def recover():
        return subprocess.run([BINARY, "recover"], env=env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)

    try:
        deadline = time.monotonic() + 60
        while not list(root.glob("provision-*/cargo-home/git")):
            assert time.monotonic() < deadline and proc.poll() is None
            time.sleep(.05)
        group, token = (root / "provision.lease").read_text().split()
        assert int(group) == proc.pid
        work = root / f"provision-{token}"
        proc.kill()
        proc.wait()
        result = recover()
        assert result.returncode and "provisioning process group" in result.stdout, result
        assert work.is_dir()
    finally:
        # This temporary test owns the entire newly created session.
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait()
    deadline = time.monotonic() + 15
    while True:
        result = recover()
        if not result.returncode:
            break
        assert time.monotonic() < deadline, result
        time.sleep(.1)
    assert not work.exists() and not (root / "provision.lease").exists()
    foreign = root / "provision-unowned"
    foreign.mkdir()
    assert recover().returncode and foreign.is_dir()
    print("Verified live child quarantine, owned scratch recovery and unowned directory preservation")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        ordinary(Path(directory), Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory), Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
