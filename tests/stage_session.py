"""Host-only regression for interruption of an independently grouped stage."""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

from provision import stage_session


def exercise(root):
    script = root / "stage"
    script.write_text("#!/bin/sh\necho $$ > leader\nexec sleep 90\n")
    script.chmod(0o700)
    mac = SimpleNamespace(binary=script, env=os.environ)
    with stage_session(mac, root, True) as proc:
        proc.wait()


if __name__ == "__main__":
    if len(sys.argv) == 2:
        try:
            exercise(Path(sys.argv[1]))
        except KeyboardInterrupt:
            sys.exit(130)
    else:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            # A reaped leader can leave Cargo alive with no pipe back
            # to the harness. Exercise escalation with TERM ignored.
            script = root / "detached"
            script.write_text("#!/bin/sh\ntrap '' TERM\nsleep 30 </dev/null >/dev/null 2>&1 &\n")
            script.chmod(0o700)
            with stage_session(SimpleNamespace(binary=script, env=os.environ), root, True) as proc:
                assert proc.wait(timeout=5) == 0
                os.killpg(proc.pid, 0)
            try:
                os.killpg(proc.pid, 0)
            except ProcessLookupError:
                print("Verified teardown of redirected child after leader exit")
            else:
                raise AssertionError("redirected child survived")
            with subprocess.Popen([sys.executable, "-EB", __file__, directory]) as harness:
                try:
                    until = time.monotonic() + 5
                    while not (root / "leader").exists() or not (root / "leader").read_text():
                        assert harness.poll() is None and time.monotonic() < until
                        time.sleep(.01)
                    pid = int((root / "leader").read_text())
                    harness.send_signal(signal.SIGINT)
                    assert harness.wait(timeout=7) == 130
                    try:
                        os.killpg(pid, 0)
                    except ProcessLookupError:
                        print("Verified interrupted provisioning harness leaves no stage session")
                    else:
                        raise AssertionError("stage leader survived")
                finally:
                    if harness.poll() is None:
                        try:
                            harness.wait(timeout=3)
                        except subprocess.TimeoutExpired:
                            harness.send_signal(signal.SIGINT)
                            harness.wait(timeout=7)
