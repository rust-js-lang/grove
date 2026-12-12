use crate::runner::Runner;
use crate::{inputs, plan::Node, runner, script, source::Source};
use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::BTreeSet, path::Path, sync::atomic::Ordering, time::Duration};

// Durable run state must survive a detached terminal or a short-lived
// reader such as head. The CLI can replay every committed job with status.
macro_rules! report {
    ($($arg:tt)*) => {{
        crate::report::line(format!($($arg)*));
    }}
}

pub fn open(root: &Path) -> Result<Connection> {
    let c = Connection::open(root.join("history.db"))?;
    c.busy_timeout(Duration::from_secs(5))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS identity(id INTEGER PRIMARY KEY, name TEXT);
        INSERT OR IGNORE INTO identity VALUES(1, lower(hex(randomblob(16))));
        CREATE TABLE IF NOT EXISTS runs(id INTEGER PRIMARY KEY, revision TEXT, digest TEXT, state TEXT,
            cancel INTEGER DEFAULT 0, created TEXT DEFAULT CURRENT_TIMESTAMP);
        CREATE TABLE IF NOT EXISTS manifests(run INTEGER PRIMARY KEY, plan BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS attempts(id INTEGER PRIMARY KEY, run INTEGER, job TEXT, runner TEXT,
            state TEXT, clean INTEGER DEFAULT 0, log TEXT DEFAULT '', prepare_ms INTEGER, execute_ms INTEGER, cleanup_ms INTEGER);")?;
    Ok(c)
}
pub fn identity(c: &Connection) -> Result<String> {
    Ok(c.query_row("SELECT name FROM identity WHERE id=1", [], |r| r.get(0))?)
}
pub fn reconcile(worker: &dyn Runner, c: &Connection) -> Result<()> {
    let pending = c
        .query_row(
            "SELECT id FROM attempts WHERE runner=? AND state IN ('running','quarantined')",
            [worker.id()],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .map(|id| id.to_string());
    worker.reconcile(pending.as_deref())?;
    let tx = c.unchecked_transaction()?;
    tx.execute(
        "UPDATE attempts SET state='interrupted', clean=1
        WHERE runner=? AND state IN ('running','quarantined')",
        [worker.id()],
    )?;
    tx.execute(
        "UPDATE runs SET state='interrupted' WHERE state IN ('running','quarantined')
        AND NOT EXISTS (SELECT 1 FROM attempts WHERE attempts.run=runs.id AND clean=0)",
        [],
    )?;
    tx.commit()?;
    Ok(())
}
pub fn status(c: &Connection, id: Option<i64>) -> Result<()> {
    println!("runner {}", identity(c)?);
    let mut select=c.prepare("SELECT id,revision,digest,state,created FROM runs WHERE ?1 IS NULL OR id=?1 ORDER BY id DESC LIMIT 20")?;
    let mut rows = select.query([id])?;
    let mut found = false;
    while let Some(r) = rows.next()? {
        found = true;
        let run: i64 = r.get(0)?;
        println!(
            "#{} {} {} UTC revision={} plan={}",
            run,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?
        );
        if id.is_some() {
            let mut attempts=c.prepare("SELECT job,state,clean,log,prepare_ms,execute_ms,cleanup_ms,id,runner FROM attempts WHERE run=? ORDER BY id")?;
            let mut jobs = attempts.query([run])?;
            while let Some(row) = jobs.next()? {
                let ms = |i: usize| row.get::<_, Option<i64>>(i).map(|n| n.unwrap_or_default());
                println!(
                    "{} {} cleanup={} prepare={}ms execute={}ms cleanup={}ms lease={} runner={}\n{}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    if row.get::<_, bool>(2)? {
                        "verified"
                    } else {
                        "unverified"
                    },
                    ms(4)?,
                    ms(5)?,
                    ms(6)?,
                    ms(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, String>(3)?
                );
            }
        }
    }
    ensure!(found || id.is_none(), "unknown run");
    Ok(())
}
pub fn cancel(c: &Connection, id: i64) -> Result<()> {
    ensure!(
        c.execute(
            "UPDATE runs SET cancel=1 WHERE id=? AND state='running'",
            [id]
        )? == 1,
        "no active run {id}"
    );
    Ok(())
}
fn cancelled(c: &Connection, id: i64) -> bool {
    runner::STOP.load(Ordering::Relaxed)
        || c.query_row("SELECT cancel FROM runs WHERE id=?", [id], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap_or(true)
}

pub fn run(
    workers: &[&dyn Runner],
    c: &Connection,
    src: &Source,
    plan: &[Node],
    bundles: runner::Bundles,
) -> Result<i64> {
    let ids: BTreeSet<_> = workers.iter().map(|w| w.id()).collect();
    ensure!(ids.len() == workers.len(), "duplicate runner identity");
    for node in plan.iter().filter(|n| !n.barrier()) {
        ensure!(
            workers
                .iter()
                .any(|w| w.supports(node.bun, node.rust, node.javascript)),
            "no eligible Linux ARM64 runner for {}, run grove dev",
            node.id
        );
    }
    let manifest = serde_json::to_vec(&(
        plan,
        inputs::INPUTS,
        inputs::digest(&src.tar),
        bundles.git.map(|(rev, p)| (rev, inputs::digest(p))),
        bundles
            .modules
            .map(|bytes| (crate::javascript::NODE, inputs::digest(bytes))),
        bundles
            .vendor
            .map(|bytes| (crate::compiler::GUEST, inputs::digest(bytes))),
        inputs::digest(include_bytes!("guest.sh")),
    ))?;
    let fingerprint = inputs::digest(&manifest);
    let tx = c.unchecked_transaction()?;
    let run = tx.query_row(
        "INSERT INTO runs(revision,digest,state) VALUES(?,?,'running') RETURNING id",
        params![src.revision, fingerprint],
        |r| r.get::<_, i64>(0),
    )?;
    tx.execute("INSERT INTO manifests VALUES(?,?)", params![run, manifest])?;
    tx.commit()?;
    report!("#{run} revision={} plan={fingerprint}", src.revision);
    let outcome = schedule(workers, c, run, src, plan, bundles);
    let state = match &outcome {
        Ok(s) => *s,
        Err(_) => "quarantined",
    };
    // Acquire the writer first. A signal can arrive while the last
    // receipts or the final state transition are waiting on SQLite.
    let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
    let state: String = tx.query_row(
        "UPDATE runs SET state=CASE WHEN (cancel=1 OR ?3) AND ?1!='quarantined' THEN 'cancelled' ELSE ?1 END
         WHERE id=?2 AND state='running' RETURNING state",
        params![state, run,runner::STOP.load(Ordering::Relaxed)], |row| row.get(0),
    )?;
    tx.commit()?;
    report!("#{run} {state}");
    outcome?;
    ensure!(state == "passed", "run #{run} {state}");
    Ok(run)
}

fn schedule(
    workers: &[&dyn Runner],
    c: &Connection,
    run: i64,
    src: &Source,
    plan: &[Node],
    bundles: runner::Bundles,
) -> Result<&'static str> {
    if workers.len() > 1 {
        return independent(workers, c, run, src, plan, bundles);
    }
    let mut outputs = script::Outputs::new();
    let mut failed = BTreeSet::new();
    let mut verdict = "passed";
    for node in plan {
        if cancelled(c, run) {
            return Ok("cancelled");
        }
        if node.needs.iter().any(|n| failed.contains(n)) {
            failed.insert(node.id.clone());
            report!("{} skipped", node.id);
            continue;
        }
        if node.barrier() {
            let mut fields = std::collections::BTreeMap::new();
            for (name, reference) in &node.outputs {
                fields.insert(
                    name.clone(),
                    script::lookup(&outputs, reference)?.to_owned(),
                );
            }
            outputs.insert(node.id.clone(), fields);
            continue;
        }
        let script = script::render(node, &outputs)?;
        let selected = workers
            .iter()
            .find(|w| w.supports(node.bun, node.rust, node.javascript))
            .ok_or_else(|| anyhow::anyhow!("runner no longer available"))?;
        let worker = selected.id();
        let lease = c.query_row(
            "INSERT INTO attempts(run,job,runner,state) VALUES(?,?,?,'running') RETURNING id",
            params![run, node.id, worker],
            |r| r.get::<_, i64>(0),
        )?;
        report!("{} running lease={lease}", node.id);
        // Provisional logs must never wait for a SQLite writer while
        // the VM is live. Restore normal retries for durable receipts.
        c.busy_timeout(Duration::ZERO)?;
        let receipt = selected.dispatch(
            runner::Attempt {
                id: &lease.to_string(),
                progress: &|log| {
                    if let Err(err) = c.execute(
                        "UPDATE attempts SET log=? WHERE id=? AND runner=? AND state='running'",
                        params![log, lease, worker],
                    ) {
                        report!("could not record progress for {lease}: {err}");
                    }
                },
                source: &src.tar,
                script: &script,
                bun: node.bun,
                bundles: runner::Bundles {
                    git: bundles.git,
                    vendor: bundles.vendor.filter(|_| node.rust),
                    modules: bundles.modules.filter(|_| node.javascript),
                },
                timeout: Duration::from_secs(node.timeout),
            },
            &|| cancelled(c, run),
        );
        c.busy_timeout(Duration::from_secs(5))?;
        let status = record(c, run, node, worker, lease, receipt, &mut outputs)?;
        if status == "cancelled" {
            return Ok("cancelled");
        }
        if status != "passed" {
            failed.insert(node.id.clone());
            verdict = status;
        }
    }
    if cancelled(c, run) {
        return Ok("cancelled");
    }
    Ok(verdict)
}

fn record(
    c: &Connection,
    run: i64,
    node: &Node,
    worker: &str,
    lease: i64,
    receipt: runner::Receipt,
    outputs: &mut script::Outputs,
) -> Result<&'static str> {
    ensure!(
        receipt.runner == worker && receipt.lease == lease.to_string(),
        "mismatched receipt"
    );
    let result = receipt.result;
    if let Err(e) = receipt.cleanup {
        let detail = match result {
            Ok(r) => format!("{}\n{}", r.status, r.log),
            Err(err) => format!("{err:#}"),
        };
        c.execute(
            "UPDATE attempts SET state='quarantined',log=? WHERE id=?",
            params![format!("{detail}\ncleanup failed: {e:#}"), lease],
        )?;
        bail!("cleanup failed: {e:#}");
    }
    let clean = receipt.cleanup_ms;
    let mut out = result.unwrap_or_else(|e| runner::Outcome {
        status: "error",
        log: format!("{e:#}"),
        prepare_ms: 0,
        execute_ms: 0,
    });
    if out.status == "passed" {
        match script::extract(node, &out.log) {
            Ok(values) => {
                outputs.insert(node.id.clone(), values);
            }
            Err(e) => {
                out.status = "failed";
                out.log.push_str(&e.to_string());
            }
        }
    }
    ensure!(c.execute("UPDATE attempts SET state=?,clean=1,log=?,prepare_ms=?,execute_ms=?,cleanup_ms=? WHERE id=? AND run=? AND runner=? AND state='running'",
            params![out.status,out.log,out.prepare_ms as i64,out.execute_ms as i64,clean,lease,run,receipt.runner])?==1,"stale lease");
    report!(
        "{}\n{} {} prepare={}ms execute={}ms cleanup={}ms cleanup=verified",
        out.log,
        node.id,
        out.status,
        out.prepare_ms,
        out.execute_ms,
        clean
    );
    Ok(out.status)
}

struct Assignment<'a> {
    node: &'a Node,
    worker: &'a dyn Runner,
    script: String,
    lease: i64,
}

// Pool admission is limited to independent jobs. Keep dependency and
// output handling on the serial path until placement supports a full DAG.
fn independent(
    workers: &[&dyn Runner],
    c: &Connection,
    run: i64,
    src: &Source,
    plan: &[Node],
    bundles: runner::Bundles,
) -> Result<&'static str> {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    ensure!(
        plan.iter()
            .all(|n| !n.barrier() && n.needs.is_empty() && n.outputs.is_empty()),
        "pool requires independent jobs"
    );
    let mut verdict = "passed";
    let mut remaining = plan;
    while !remaining.is_empty() {
        if cancelled(c, run) {
            return Ok("cancelled");
        }
        // A committed batch is the crash boundary. Even an assignment
        // lost before delivery must be reconciled by its selected owner.
        let tx = c.unchecked_transaction()?;
        let mut jobs: Vec<Assignment> = Vec::new();
        for node in remaining {
            let Some(&worker) = workers.iter().find(|w| {
                w.supports(node.bun, node.rust, node.javascript)
                    && !jobs.iter().any(|j| j.worker.id() == w.id())
            }) else {
                break;
            };
            let script = script::render(node, &script::Outputs::new())?;
            let lease = tx.query_row(
                "INSERT INTO attempts(run,job,runner,state) VALUES(?,?,?,'running') RETURNING id",
                params![run, node.id, worker.id()],
                |r| r.get::<_, i64>(0),
            )?;
            jobs.push(Assignment {
                node,
                worker,
                script,
                lease,
            });
        }
        ensure!(!jobs.is_empty(), "runner no longer available");
        tx.commit()?;
        remaining = &remaining[jobs.len()..];
        let stopped = AtomicBool::new(cancelled(c, run));
        let logs: Vec<_> = jobs.iter().map(|_| Mutex::new(None::<String>)).collect();
        c.busy_timeout(Duration::ZERO)?;
        let receipts = thread::scope(|scope| {
            let mut handles = Vec::new();
            for (job, log) in jobs.iter().zip(&logs) {
                report!(
                    "{} running lease={} runner={}",
                    job.node.id,
                    job.lease,
                    job.worker.id()
                );
                let stop = &stopped;
                handles.push(scope.spawn(move || {
                    let receipt = job.worker.dispatch(
                        runner::Attempt {
                            id: &job.lease.to_string(),
                            progress: &|text| {
                                if let Ok(mut buffer) = log.try_lock() {
                                    *buffer = Some(text.to_owned());
                                }
                            },
                            source: &src.tar,
                            script: &job.script,
                            bun: job.node.bun,
                            bundles: runner::Bundles {
                                git: bundles.git,
                                vendor: bundles.vendor.filter(|_| job.node.rust),
                                modules: bundles.modules.filter(|_| job.node.javascript),
                            },
                            timeout: Duration::from_secs(job.node.timeout),
                        },
                        &|| stop.load(Ordering::Relaxed) || runner::STOP.load(Ordering::Relaxed),
                    );
                    if receipt.cleanup.is_err()
                        || receipt
                            .result
                            .as_ref()
                            .is_ok_and(|o| o.status == "cancelled")
                    {
                        stop.store(true, Ordering::Relaxed);
                    }
                    receipt
                }));
            }
            // Only this thread touches SQLite. Each slot retains at most
            // one provisional console, and the final receipt is authoritative.
            while handles.iter().any(|h| !h.is_finished()) {
                if cancelled(c, run) {
                    stopped.store(true, Ordering::Relaxed);
                }
                for (job, log) in jobs.iter().zip(&logs) {
                    let text = log.lock().ok().and_then(|mut log| log.take());
                    if let Some(text) = text {
                        let _ = c.execute(
                            "UPDATE attempts SET log=? WHERE id=? AND state='running'",
                            params![text, job.lease],
                        );
                    }
                }
                thread::sleep(Duration::from_millis(40));
            }
            handles
                .into_iter()
                .map(|h| h.join().map_err(|_| anyhow::anyhow!("dispatch panicked")))
                .collect::<Vec<_>>()
        });
        c.busy_timeout(Duration::from_secs(5))?;
        // Always check and persist sibling receipts, including when
        // another slot has already failed verification or lost its link.
        let mut fault = None;
        for (job, delivery) in jobs.iter().zip(receipts) {
            match delivery.and_then(|receipt| {
                record(
                    c,
                    run,
                    job.node,
                    job.worker.id(),
                    job.lease,
                    receipt,
                    &mut script::Outputs::new(),
                )
            }) {
                Err(e) => {
                    fault.get_or_insert(e);
                }
                Ok("passed") => (),
                Ok(other) => verdict = other,
            }
        }
        if let Some(e) = fault {
            return Err(e);
        }
        if stopped.load(Ordering::Relaxed) || cancelled(c, run) {
            return Ok("cancelled");
        }
    }
    Ok(verdict)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Peer(&'static str, bool, bool);
    impl Runner for Peer {
        fn id(&self) -> &str {
            self.0
        }
        fn supports(&self, bun: bool, _rust: bool, _js: bool) -> bool {
            !bun || self.1
        }
        fn reconcile(&self, _: Option<&str>) -> Result<()> {
            Ok(())
        }
        fn dispatch(&self, job: runner::Attempt, _: &dyn Fn() -> bool) -> runner::Receipt {
            assert_eq!(job.source, b"snapshot");
            assert!(job.bun);
            runner::Receipt {
                runner: self.id().into(),
                lease: if self.2 {
                    "stale".into()
                } else {
                    job.id.into()
                },
                result: Ok(runner::Outcome {
                    status: "passed",
                    log: String::new(),
                    prepare_ms: 0,
                    execute_ms: 0,
                }),
                cleanup: Ok(()),
                cleanup_ms: 0,
            }
        }
    }

    #[test]
    fn same_plan_moves_between_eligible_runners_and_rejects_stale_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(dir.path()).unwrap();
        let src = Source {
            revision: "abc".into(),
            tar: b"snapshot".to_vec(),
            files: Default::default(),
        };
        let plan = [Node {
            id: "check".into(),
            bun: true,
            commands: vec![crate::plan::Command {
                location: "test".into(),
                run: "bun --version".into(),
                env: Default::default(),
                required: vec![],
            }],
            ..Default::default()
        }];
        let shell = Peer("shell", false, false);
        let first = Peer("a", true, false);
        let second = Peer("b", true, false);
        let stale = Peer("c", true, true);
        assert!(run(&[&shell], &db, &src, &plan, Default::default()).is_err());
        run(&[&shell, &first], &db, &src, &plan, Default::default()).unwrap();
        run(&[&second], &db, &src, &plan, Default::default()).unwrap();
        assert!(run(&[&stale], &db, &src, &plan, Default::default()).is_err());
        reconcile(&second, &db).unwrap();
        let count = |sql| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT count(DISTINCT digest) FROM runs"), 1);
        assert_eq!(
            count("SELECT count(DISTINCT runner) FROM attempts WHERE state='passed' AND clean=1"),
            2
        );
        assert_eq!(
            count("SELECT count(*) FROM attempts WHERE runner='c' AND clean=0"),
            1
        );
        reconcile(&stale, &db).unwrap();
        assert_eq!(
            count("SELECT count(*) FROM runs WHERE state='interrupted'"),
            1
        );
    }
    struct Parallel<'a> {
        id: &'static str,
        active: &'a std::sync::atomic::AtomicUsize,
        stale: bool,
    }
    impl Runner for Parallel<'_> {
        fn id(&self) -> &str {
            self.id
        }
        fn supports(&self, _: bool, _: bool, _: bool) -> bool {
            true
        }
        fn reconcile(&self, _: Option<&str>) -> Result<()> {
            Ok(())
        }
        fn dispatch(&self, job: runner::Attempt, _: &dyn Fn() -> bool) -> runner::Receipt {
            let start = std::time::Instant::now();
            self.active.fetch_add(1, Ordering::SeqCst);
            while self.active.load(Ordering::SeqCst) < 2 {
                assert!(start.elapsed() < Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(5));
            }
            (job.progress)(self.id);
            Peer(self.id, true, self.stale).dispatch(job, &|| false)
        }
    }

    #[test]
    fn overlapping_attempts_record_healthy_siblings_and_fence_lost_results() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = open(dir.path())?;
        let src = Source {
            revision: "abc".into(),
            tar: b"snapshot".to_vec(),
            files: Default::default(),
        };
        let plan: Vec<_> = ["one", "two", "three"]
            .into_iter()
            .map(|id| Node {
                id: id.into(),
                bun: true,
                commands: vec![crate::plan::Command {
                    location: id.into(),
                    run: "true".into(),
                    env: Default::default(),
                    required: vec![],
                }],
                ..Default::default()
            })
            .collect();
        let active = std::sync::atomic::AtomicUsize::new(0);
        let first = Parallel {
            id: "a",
            active: &active,
            stale: true,
        };
        let second = Parallel {
            id: "b",
            active: &active,
            stale: false,
        };
        let schedule = |workers: &[&dyn Runner]| run(workers, &db, &src, &plan, Default::default());
        assert!(schedule(&[&first, &first]).is_err());
        assert_eq!(active.load(Ordering::Relaxed), 0);
        assert!(schedule(&[&first, &second]).is_err());
        assert_eq!(active.load(Ordering::Relaxed), 2);
        let states = || -> Result<String> {
            Ok(db.query_row(
                "SELECT group_concat(runner||clean,'') FROM (select * from attempts order by id)",
                [],
                |r| r.get(0),
            )?)
        };
        assert_eq!(states()?, "a0b1");
        reconcile(&second, &db)?;
        assert_eq!(states()?, "a0b1");
        reconcile(&first, &db)?;
        assert_eq!(states()?, "a1b1");
        let healthy = Parallel {
            stale: false,
            ..first
        };
        schedule(&[&healthy, &second])?;
        assert_eq!(states()?, "a1b1a1b1a1");
        Ok(())
    }

    #[test]
    fn parallel_corpus_parts_verify_their_own_titles_and_receive_all_inputs() -> Result<()> {
        struct Part<'a>(Parallel<'a>, &'static str);
        impl Runner for Part<'_> {
            fn id(&self) -> &str {
                self.0.id()
            }
            fn supports(&self, bun: bool, rust: bool, js: bool) -> bool {
                bun && rust && js
            }
            fn reconcile(&self, _: Option<&str>) -> Result<()> {
                Ok(())
            }
            fn dispatch(&self, job: runner::Attempt, cancel: &dyn Fn() -> bool) -> runner::Receipt {
                assert_eq!(job.bundles.vendor, Some(b"vendor".as_slice()));
                assert_eq!(job.bundles.modules, Some(b"modules".as_slice()));
                assert_eq!(job.bundles.git, Some(("abc", b"pack".as_slice())));
                let mut receipt = self.0.dispatch(job, cancel);
                receipt.result.as_mut().unwrap().log =
                    format!("(pass) {}.rs\n 0 fail\nVerified 1 corpus cases\n", self.1);
                receipt
            }
        }
        let dir = tempfile::tempdir()?;
        let db = open(dir.path())?;
        let src = Source {
            revision: "abc".into(),
            tar: b"snapshot".to_vec(),
            files: Default::default(),
        };
        let plan: Vec<_> = ["a", "b"]
            .iter()
            .map(|name| Node {
                id: name.to_string(),
                cases: vec![format!("{name}.rs")],
                bun: true,
                rust: true,
                javascript: true,
                commands: vec![crate::plan::Command {
                    location: "test".into(),
                    run: "true".into(),
                    env: Default::default(),
                    required: vec![],
                }],
                ..Default::default()
            })
            .collect();
        let bundles = runner::Bundles {
            vendor: Some(b"vendor"),
            modules: Some(b"modules"),
            git: Some(("abc", b"pack")),
        };
        let active = std::sync::atomic::AtomicUsize::new(0);
        let peer = |id, name| {
            Part(
                Parallel {
                    id,
                    active: &active,
                    stale: false,
                },
                name,
            )
        };
        run(
            &[&peer("east", "a"), &peer("west", "b")],
            &db,
            &src,
            &plan,
            bundles,
        )?;
        // The global union is still correct. Swapping the two receipts
        // must fail each individual lease.
        active.store(0, Ordering::SeqCst);
        assert!(
            run(
                &[&peer("east", "b"), &peer("west", "a")],
                &db,
                &src,
                &plan,
                bundles
            )
            .is_err()
        );
        let count: i64 = db.query_row(
            "select count(*) from attempts where state='failed' and clean=1",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 2);
        Ok(())
    }
}
