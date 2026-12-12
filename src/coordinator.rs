use crate::runner::Runner;
use crate::{inputs, plan::Node, runner, script, source::Source};
use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::BTreeSet, path::Path, sync::atomic::Ordering, time::Duration};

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
    println!("#{run} revision={} plan={fingerprint}", src.revision);
    let outcome = schedule(workers, c, run, src, plan, bundles);
    let state = match &outcome {
        Ok(s) => *s,
        Err(_) => "quarantined",
    };
    let state: String = c.query_row(
        "UPDATE runs SET state=CASE WHEN cancel=1 AND ?1!='quarantined' THEN 'cancelled' ELSE ?1 END
         WHERE id=?2 AND state='running' RETURNING state",
        params![state, run], |row| row.get(0),
    )?;
    println!("#{run} {state}");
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
    let mut outputs = script::Outputs::new();
    let mut failed = BTreeSet::new();
    let mut verdict = "passed";
    for node in plan {
        if cancelled(c, run) {
            return Ok("cancelled");
        }
        if node.needs.iter().any(|n| failed.contains(n)) {
            failed.insert(node.id.clone());
            println!("{} skipped", node.id);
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
        println!("{} running lease={lease}", node.id);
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
                        eprintln!("could not record progress for {lease}: {err}");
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
        println!(
            "{}\n{} {} prepare={}ms execute={}ms cleanup={}ms cleanup=verified",
            out.log, node.id, out.status, out.prepare_ms, out.execute_ms, clean
        );
        if out.status == "cancelled" {
            return Ok("cancelled");
        }
        if out.status != "passed" {
            failed.insert(node.id.clone());
            verdict = out.status;
        }
    }
    if cancelled(c, run) {
        return Ok("cancelled");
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
}
