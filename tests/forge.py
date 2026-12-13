"""Exercise Forge's full routing in a disposable checkout. No workload verdict."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

EXPECTED = [
    "m1 I", "inventory R", "revisions I", "provision R I", "link R I",
    "benchmark R --inputs I", "typecheck R --inputs I", "compiler R --inputs I",
    "pair R I --compiler", "qualification R I --compiler", "workspace R --inputs I",
    "files R I", "pool R I", "cases R I --serial --staged --all",
    "qualification R I --workspace --pool",
]

RECORDER = r'''
if __name__ == "__main__":
    import json, os, sys
    from pathlib import Path
    assert __debug__ and sys.flags.ignore_environment and sys.dont_write_bytecode
    paths = [Path(x) for x in sys.argv[1:] if x.startswith("/")]
    home = Path(os.environ["GROVE_HOME"])
    fixture = Path(os.environ["GROVE_RUST_JS"])
    assert home.is_dir() and fixture.is_dir() and paths
    assert all(x in (home / "inputs", fixture) for x in paths)
    assert fixture == Path(os.environ["GROVE_TEST_FIXTURE"])
    guard = Path("target/in-use")
    guard.mkdir()
    log = Path("target/calls")
    with log.open("a") as out:
        print(json.dumps([Path(__file__).stem, *sys.argv[1:]]), file=out)
    guard.rmdir()
    if len(log.read_text().splitlines()) == int(os.environ["FAIL_AT"]):
        sys.exit(7)
'''


def test(root, tool, repo, home):
    def command(*args, **kw):
        return subprocess.check_output(args, cwd=root, text=True, **kw).strip()

    command("git", "clone", "-q", "--no-hardlinks", Path(__file__).resolve().parents[1], ".")
    print("Routing fixture based on", command("git", "rev-parse", "HEAD"))
    for name in {line.split()[0] for line in EXPECTED}:
        path = root / "tests" / (name + ".py")
        source, marker, _ = path.read_text().partition('if __name__ == "__main__":')
        assert marker
        path.write_text(source + RECORDER)
    command("git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Fixture",
            "-c", "user.email=fixture@example.invalid", "commit", "--no-gpg-sign",
            "-qam", "Synthetic suite recorders for routing only")
    assert json.loads(command(tool, "plan", ".", "full")) == [
        "format", "lint", "check", "build", "publication", "stage-session", "verify", "full"]
    schedule = json.loads(command(tool, "plan", ".", "full", "--resources"))
    assert schedule["effective"]["cpus"] <= 12
    assert schedule["effective"]["memory_mib"] <= 24576
    assert schedule["reservations"]["full"] == {"cpus": 8, "memory_mib": 16384}
    assert set(schedule["cargo_jobs"]) == {"build", "lint", "check"}
    assert all(0 < n <= min(10, schedule["effective"]["cpus"])
               for n in schedule["cargo_jobs"].values())
    calls = root / "target/calls"
    for fail in (4, 15, 0):
        env = dict(os.environ, GROVE_RUST_JS=str(repo), GROVE_HOME=str(home),
                   PYTHONOPTIMIZE="1", FAIL_AT=str(fail))
        result = subprocess.run([tool, "verify", ".", "--full"], cwd=root, env=env)
        record = json.loads(command(tool, "json", "."))
        assert record["schedule"] == schedule
        final = record["profile"]["spans"][-1]
        assert final["part"] == "full"
        if not calls.exists():
            raise RuntimeError(Path(final["log"]).read_text()[-1500:])
        rows = [json.loads(line) for line in calls.read_text().splitlines()]
        calls.unlink()
        inputs, clone = rows[0][1], rows[1][1]
        assert Path(inputs) != home / "inputs" and Path(clone) != repo
        assert not Path(inputs).exists() and not Path(clone).exists()
        expected = [[{"R": clone, "I": inputs}.get(word, word) for word in row.split()]
                    for row in EXPECTED[:fail or None]]
        assert rows == expected, rows
        assert result.returncode == bool(fail)
        assert record["status"] == ("failed" if fail else "passed")
        assert "Verified staged installation" in Path(final["log"]).read_text()
        if fail:
            assert "exit 7" in Path(final["log"]).read_text()
        print("Verified routing only", len(rows), "calls, failure position", fail)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    with tempfile.TemporaryDirectory() as folder:
        test(Path(folder), *(Path(value).resolve() for value in sys.argv[1:]))
