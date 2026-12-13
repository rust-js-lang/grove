"""Exercise SIGKILL between Cargo startup and publishing the vendor bundle."""
from contextlib import contextmanager
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

from m1 import Mac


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


def group_present(pid, deadline):
    # Darwin can report EPERM while the last group member exits.
    # Require ESRCH for absence, and never signal on an uncertain probe.
    while True:
        try:
            os.killpg(pid, 0)
            return True
        except ProcessLookupError:
            return False
        except PermissionError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(.02)


def finish_session(pid):
    # This harness created the session and owns the group, including any
    # descendants with private stdio that outlasted a reaped group leader.
    intervened = False
    for sig in (signal.SIGTERM, signal.SIGKILL):
        if not group_present(pid, time.monotonic() + 2):
            return intervened
        intervened = True
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            try:
                os.killpg(pid, sig)
            except ProcessLookupError:
                return intervened
        else:
            raise RuntimeError("reaped session leader PID no longer exclusive")
        limit = time.monotonic() + 2
        while time.monotonic() < limit:
            if not group_present(pid, limit):
                return intervened
            time.sleep(.02)
    raise RuntimeError("stage session still active")


@contextmanager
def stage_session(mac, repo, leader):
    """Defer harness cancellation across child creation and teardown."""
    pending = False
    running = False

    def cancel(*_):
        nonlocal pending
        pending = True
        if running:
            raise KeyboardInterrupt

    previous = {sig: signal.signal(sig, cancel) for sig in (signal.SIGINT, signal.SIGTERM)}
    try:
        with subprocess.Popen([mac.binary, "stage", "rust-js-compiler"], cwd=repo,
                              env=mac.env, start_new_session=leader,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              text=True) as proc:
            try:
                running = True
                if pending:
                    raise KeyboardInterrupt
                yield proc
            finally:
                running = False
                intervened = proc.poll() is None
                if intervened:
                    proc.terminate()
                    try:
                        proc.communicate(timeout=4)
                    except subprocess.TimeoutExpired:
                        if leader:
                            try:
                                os.killpg(proc.pid, signal.SIGKILL)
                            except ProcessLookupError:
                                pass
                        else:
                            proc.kill()
                        proc.wait(timeout=2)
                if leader and finish_session(proc.pid):
                    intervened = True
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)
    if pending:
        raise KeyboardInterrupt
    if intervened:
        raise AssertionError("provisioning required harness cleanup")


def interrupt(directory, repo, inputs):
    mac = Mac(directory, repo, inputs)
    for leader in (False, True):
        for sig in (signal.SIGINT, signal.SIGTERM):
            with stage_session(mac, repo, leader) as proc:
                until = time.monotonic() + 30
                while not list(mac.home.glob("provision-*/bin/*")):
                    assert proc.poll() is None and time.monotonic() < until
                    time.sleep(.01)
                group = int((mac.home / "provision.lease").read_text().split()[0])
                assert (proc.pid == group) == leader
                proc.send_signal(sig)
                log = proc.communicate(timeout=12)[0]
                assert proc.returncode and "provisioning interrupted" in log, log
                mac.clean()
                try:
                    os.killpg(group, 0)
                except ProcessLookupError:
                    pass
                else:
                    raise AssertionError("surviving provisioning process group")
            assert "cleanup=verified" in mac.cli("dev")
            mac.clean()
            print("Clean interruption", sig.name, "leader", leader, flush=True)


def check(root, repo, inputs, profile="rust-js-compiler", marker="cargo-home/git"):
    client = Mac(root, repo, inputs)
    root = client.home
    env = client.env
    proc = subprocess.Popen([client.binary, "stage", profile], env=env,
                            cwd=repo, start_new_session=True)
    def recover():
        return subprocess.run([client.binary, "recover"], env=env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)

    try:
        deadline = time.monotonic() + 60
        while not list(root.glob("provision-*/" + marker)):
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
    client.clean()
    assert "cleanup=verified" in client.cli("dev")
    client.clean()
    foreign = root / "provision-unowned"
    foreign.mkdir()
    assert recover().returncode and foreign.is_dir()
    print("Verified live child quarantine, owned scratch recovery and unowned directory preservation")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        ordinary(Path(directory), Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
    with tempfile.TemporaryDirectory() as directory:
        interrupt(Path(directory), Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
    for profile, marker in [("rust-js-compiler", "cargo-home/git"),
                            ("rust-js-check", "cargo-home/git"),
                            ("rust-js-types", "javascript/work/node_modules")]:
        with tempfile.TemporaryDirectory() as directory:
            check(Path(directory), Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(),
                  profile, marker)
