"""Prove that only the named, pinned worker gains compiler eligibility."""
import argparse
from contextlib import closing
import fcntl
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import sqlite3
import subprocess
import tempfile
import time

from benchmark import cases
from cases import passed_names
from files import select_args, verify_files
from m1 import BINARY


def check(root, repo, inputs, full, workspace, pool=False):
    tool = root / "grove"
    shutil.copy2(BINARY, tool)
    coordinator = root / "coordinator"
    worker = root / "worker"
    other = root / "other"
    address = "127.0.0.1:0"

    def env(home):
        return dict(os.environ, GROVE_HOME=str(home), GIT_OPTIONAL_LOCKS="0")

    def cli(*args, ok=True, timeout=20):
        proc = subprocess.run([tool, *args], env=env(coordinator), cwd=repo, text=True,
                              capture_output=True, timeout=timeout)
        assert (proc.returncode == 0) == ok, (args, proc.stdout, proc.stderr)
        return proc.stdout + proc.stderr

    for home in (coordinator, worker, other):
        with home.with_suffix(".der").open("xb") as public:
            subprocess.run([tool, "identity"], env=env(home), cwd=root, check=True, stdout=public)
    cert = worker.with_suffix(".der")
    fingerprint = hashlib.sha256(cert.read_bytes()).hexdigest()
    files = coordinator / "inputs"
    files.mkdir()
    for name in ["base", "kernel", "bun", "cpp", "gcc"]:
        shutil.copy2(inputs / name, files / name)
    shutil.copytree(inputs / "rust", files / "rust")

    if full or workspace:
        shutil.copytree(inputs / "js", files / "js")

    def connect(*args, runner=worker, exe=tool, ok=True, interrupt=False, cancel_pool=False):
        with subprocess.Popen([tool, *args], env=env(coordinator), cwd=repo,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as ctl:
            try:
                assert select.select([ctl.stderr], [], [], 60)[0], "listener did not start"
                listening = ctl.stderr.readline()
                assert listening.startswith("Listening on 127.0.0.1:"), listening
                if "--pool" in args:
                    assert "for 1 workers" in listening
                else:
                    assert fingerprint in listening
                with subprocess.Popen([exe, "worker", listening.split()[2],
                                       coordinator.with_suffix(".der")], env=env(runner), cwd=root,
                                      text=True, stderr=subprocess.PIPE) as resp:
                    try:
                        if interrupt:
                            deadline = time.monotonic() + 20
                            while not (worker / "attempt").is_dir():
                                assert time.monotonic() < deadline and resp.poll() is None
                                time.sleep(.01)
                            resp.kill()
                        if cancel_pool:
                            deadline = time.monotonic() + 90
                            while True:
                                rows = db.execute("select run,log from attempts where state='running'").fetchall()
                                if len(rows) == 2 and all("Waiting for large guest slot" in row[1] for row in rows):
                                    assert not any("Linux aarch64" in row[1] for row in rows)
                                    cli("cancel", str(rows[0][0]))
                                    break
                                assert time.monotonic() < deadline and ctl.poll() is None, rows
                                time.sleep(.1)
                        out, err = ctl.communicate(timeout=4300)
                        _, failure = resp.communicate(timeout=20)
                        assert (ctl.returncode == 0) == ok, (out, err, failure)
                        assert (resp.returncode == 0) == (ok or cancel_pool), (out, err, failure)
                        return out + err
                    finally:
                        if resp.poll() is None:
                            resp.kill()
            finally:
                if ctl.poll() is None:
                    ctl.kill()

    large = Path(subprocess.check_output(["getconf", "DARWIN_USER_TEMP_DIR"], text=True).strip()) / "grove-large-guest.lock"

    def clean():
        if large.exists():
            with large.open() as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        for home in [coordinator, worker, other]:
            allowed = {"history.db", "history.db-wal", "history.db-shm", "keys.db",
                       "slot.lock", "guest.lock"}
            if home == coordinator:
                allowed.add("inputs")
            assert not {file.name for file in home.iterdir()} - allowed
            for name in ("slot.lock", "guest.lock"):
                if (home / name).exists():
                    with (home / name).open() as lock:
                        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        assert os.fsencode(tool) + b" __vm" not in subprocess.check_output(
            ["ps", "-ax", "-o", "command="])
        assert not db.execute("select id from attempts where clean=0").fetchall()
        assert not db.execute("select id from runs where state in ('running','quarantined')").fetchall()

    with closing(sqlite3.connect(coordinator / "history.db", isolation_level=None)) as db:
        wrong = root / "different-build"
        shutil.copy2(tool, wrong)
        subprocess.run(["codesign", "--force", "--sign", "-", "--identifier",
                        "invalid.example.grove-test", wrong], check=True)
        assert "Grove builds differ" in connect("run", "rust-js", "--listen", address, cert,
                                                exe=wrong, ok=False)
        clean()
        assert not cli("runners").strip()
        qualify = ["qualify", "mini-01", "--listen", address, cert]
        named = ["run", "rust-js", "--runner", "mini-01", address]
        invalid = root / "invalid.der"
        invalid.write_bytes(b"not a certificate")
        assert "invalid public DER" in cli(*qualify[:-1], invalid, ok=False)
        assert "separate identity" in cli(*qualify[:-1], coordinator.with_suffix(".der"), ok=False)
        assert not cli("runners").strip()
        def missing_inputs():
            before = db.execute("select count(*) from runs").fetchone()
            (files / "rust").rename(root / "offline")
            try:
                error = cli(*qualify, ok=False)
                assert "missing Cargo bundle" in error and "Listening on" not in error, error
            finally:
                (root / "offline").rename(files / "rust")
            assert db.execute("select count(*) from runs").fetchone() == before
            assert db.execute("select proof,workspace from workers").fetchall() == [(None, None)]
            assert "mini-01 unqualified" in cli("runners")
            assert "qualify again" in cli(*named, ok=False)
            clean()

        missing_inputs()
        connect(*qualify, runner=other, ok=False)
        clean()
        assert "mini-01 unqualified" in cli("runners")
        assert "qualify again" in cli(*named, ok=False)
        assert "registered certificate" in cli("run", "rust-js", "--listen", address, cert, ok=False)
        assert "another certificate" in cli(*qualify[:-1], other.with_suffix(".der"), ok=False)
        assert "already registered" in cli("qualify", "alias", "--listen", address, cert, ok=False)
        assert not db.execute("select id from runs").fetchall()
        clean()
        print("Verified wrong build, wrong identity, duplicate name and alias rejection", flush=True)
        if full or workspace:
            if workspace:
                qualify.insert(2, "--workspace")
            report = connect(*qualify)
            assert "qualified mini-01" in report and "cleanup=verified" in report
            assert "Comparing test/corpus/adapter_drops.rs" in report
            clean()
            status = cli("runners")
            assert "mini-01 qualified" in status and fingerprint in status
            proof, output = db.execute("select proof, output from workers").fetchone()
            assert f"proof=#{proof}" in status
            assert f"{output}  /tmp/native.log" in report and f"{output}  /tmp/js.log" in report
            assert db.execute("select runner, state, clean from attempts where run=?",
                              (proof,)).fetchall() == [(fingerprint, "passed", 1)]
            print("Verified named compiler proof", status.strip(), flush=True)

            route = ["--local", "--pool", address, "mini-01"]
            parts = ["rust-js-cases", "--all", "--parts", "2"]

            def changed_bundle(directory, profile, *selection, placement=None):
                # Preserve the lookup key but replace the archived content and
                # trailer together, so the qualification digest must catch it.
                # Leave all pinned tool files available for local pool admission.
                with tempfile.TemporaryDirectory(dir=root) as original:
                    archives = list(directory.glob("*.bundle"))
                    assert archives
                    try:
                        data = b"changed"
                        digest = hashlib.sha256(data).hexdigest().encode()
                        for archive in archives:
                            archive.rename(Path(original) / archive.name)
                            archive.write_bytes(data + archive.stem.encode() + digest)
                        error = cli("run", profile, *selection, *(placement or named[2:]), ok=False)
                        assert "qualify again" in error and "Listening on" not in error, error
                    finally:
                        for archive in Path(original).glob("*.bundle"):
                            archive.replace(directory / archive.name)

            chosen = ["test/architecture-formatting.test.ts", "test/runtime-option-identities.test.ts"]
            test_args = select_args(chosen)
            changed_bundle(files / "rust", "rust-js-compiler")
            if not workspace:
                for profile in ["rust-js-types", "rust-js-check"]:
                    assert "qualify again" in cli("run", profile, *named[2:], ok=False)
                assert "qualify again" in cli("run", "rust-js-cases", "--case", "adapter_drops.rs", *named[2:], ok=False)
                assert "qualify again" in cli("run", "rust-js-cases", "--all", *named[2:], ok=False)
                assert "qualify again" in cli("run", "rust-js-tests", *test_args, *named[2:], ok=False)
                assert "qualify again" in cli("run", *parts, *route, ok=False)
                print("Verified compiler-only capabilities and changed vendor refusal", flush=True)
            if workspace:
                check_id, = db.execute("select workspace from workers").fetchone()
                assert check_id > proof and f"workspace=#{check_id}" in status
                assert db.execute("select runner, state, clean from attempts where run=?",
                                  (check_id,)).fetchall() == [(fingerprint, "passed", 1)]
                assert "Passed cargo test --locked" in report
                assert "Passed cargo check --locked --target wasm32-wasip1" in report
                changed_bundle(files / "js", "rust-js-types")
                assert "Native resolver verified" in connect("run", "rust-js-types", *named[2:])
                clean()
                print("Verified workspace qualification and fresh named typecheck", flush=True)
                shard = ["--shard", "2/1024", "--with-controls"]
                changed_bundle(files / "js", "rust-js-cases", *shard)
                report = connect("run", "rust-js-cases", *shard, *named[2:])
                plan = json.loads(cli("plan", "rust-js-cases", *shard))[0]
                assert len(plan["controls"]) == 14 and plan["cases"]
                assert passed_names(report) == sorted(plan["cases"] + plan["controls"])
                clean()
                print("Verified named corpus shard with controls", plan["cases"], flush=True)
                changed_bundle(files / "js", "rust-js-tests", *test_args)
                report = connect("run", "rust-js-tests", *test_args, *named[2:])
                print("Verified named test files", verify_files(report, chosen), flush=True)
                clean()
                if pool:
                    changed_bundle(files / "rust", *parts, placement=route)
                    changed_bundle(files / "js", *parts, placement=route)
                    assert "duplicate" in cli("run", *parts, "--pool", address, "mini-01", "mini-01", ok=False)
                    clean()
                    # Hold the same account-wide lock as a running heavy VM.
                    # Both helpers should remain cancellable before boot.
                    with large.open() as lock:
                        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        connect("run", *parts, *route, ok=False, cancel_pool=True)
                    last = " from attempts where run=(select max(id) from runs) order by id"
                    assert db.execute("select state,clean" + last).fetchall() == [("cancelled", 1)] * 2
                    clean()
                    assert cases(connect(*named))
                    clean()
                    print("Verified pool grants, cancellation of two waiting owners and clean restart", flush=True)

                    # Check independent discovery against the single-guest plan.
                    single, = json.loads(cli("plan", "rust-js-cases", "--all"))
                    graph = json.loads(cli("plan", *parts))
                    connect("run", *parts, *route)
                    clean()
                    state, digest, plan = db.execute(
                        "select state,digest,plan from runs join manifests on runs.id=manifests.run order by runs.id desc limit 1"
                    ).fetchone()
                    assert state == "passed" and hashlib.sha256(plan).hexdigest() == digest
                    manifest = json.loads(plan)
                    assert manifest[0] == graph and all(manifest[3:6])
                    jobs = db.execute("select job,runner,state,clean,log" + last).fetchall()
                    local, = db.execute("select name from identity").fetchone()
                    assert [j[1] for j in jobs] == [local, fingerprint]
                    assert sum("Waiting for large guest slot" in j[4] for j in jobs) == 1
                    titles = []
                    for i, (job, owner, state, clean_flag, log) in enumerate(jobs):
                        assert (job, state, clean_flag) == (graph[i]["id"], "passed", 1)
                        assert graph[i]["cases"] == single["cases"][i::2]
                        assert graph[i].get("controls", []) == (single["controls"] if i == 0 else [])
                        observed = passed_names(log)
                        assert observed == sorted(graph[i]["cases"] + graph[i].get("controls", []))
                        titles.extend(observed)
                        print("Verified", job, owner, len(observed), "passing titles", flush=True)
                    assert sorted(titles) == sorted(single["cases"] + single["controls"])
                    assert cases(connect(*named))
                    clean()
                    print("Verified complete pooled corpus and fresh named guest", flush=True)
            assert "another certificate" in cli(*qualify[:-1], other.with_suffix(".der"), ok=False)
            assert "invalid public DER" in cli(*qualify[:-1], invalid, ok=False)
            assert status == cli("runners")
            connect(*named, ok=False, interrupt=True)
            assert "unresolved lease" in cli("retire", "mini-01", ok=False)
            assert "mini-01 unresolved" in cli("runners")
            assert "cleanup=verified" in connect("recover", "--listen", address, cert)
            clean()
            assert cases(connect(*named))
            clean()
            print("Verified retirement blocked until authenticated recovery and fresh guest", flush=True)
            missing_inputs()
            assert "qualify again" in cli("run", "rust-js-compiler", *named[2:], ok=False)
            print("Verified preflight invalidation after successful qualification", flush=True)
            connect(*qualify, runner=other, ok=False)
            assert "mini-01 unqualified" in cli("runners")
            assert "qualify again" in cli(*named, ok=False)
            clean()
            print("Verified fresh named run and failed requalification", flush=True)
        cli("retire", "mini-01")
        assert "mini-01 retired" in cli("runners")
        assert "qualify again" in cli(*named, ok=False)
        assert "retired" in cli(*qualify, ok=False)
        assert "registered certificate" in cli("run", "rust-js", "--listen", address, cert, ok=False)
        clean()
        print("Verified retirement", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("--compiler", action="store_true")
    parser.add_argument("--workspace", action="store_true")
    parser.add_argument("--pool", action="store_true", help="also run complete two-owner corpus")
    args = parser.parse_args()
    if args.pool and not args.workspace:
        parser.error("--pool requires --workspace")
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory), args.repo.resolve(), args.inputs.resolve(), args.compiler, args.workspace, args.pool)
