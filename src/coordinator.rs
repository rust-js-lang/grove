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
pub fn reconcile(root: &Path, c: &Connection) -> Result<()> {
    let pending = c
        .query_row(
            "SELECT id FROM attempts WHERE state IN ('running','quarantined')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .map(|id| id.to_string());
    runner::recover(root, pending.as_deref())?;
    c.execute_batch(
        "BEGIN IMMEDIATE;
    UPDATE attempts SET state='interrupted', clean=1 WHERE state IN ('running','quarantined');
    UPDATE runs SET state='interrupted' WHERE state IN ('running','quarantined');
    COMMIT;",
    )?;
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
            let mut attempts=c.prepare("SELECT job,state,clean,log,prepare_ms,execute_ms,cleanup_ms,id FROM attempts WHERE run=? ORDER BY id")?;
            let mut jobs = attempts.query([run])?;
            while let Some(row) = jobs.next()? {
                let ms = |i: usize| row.get::<_, Option<i64>>(i).map(|n| n.unwrap_or_default());
                println!(
                    "{} {} cleanup={} prepare={}ms execute={}ms cleanup={}ms lease={}\n{}",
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

pub fn run(root: &Path, c: &Connection, src: &Source, plan: &[Node]) -> Result<()> {
    let manifest = serde_json::to_vec(&(
        plan,
        inputs::INPUTS,
        inputs::digest(&src.tar),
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
    let outcome = schedule(root, c, run, src, plan);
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
    Ok(())
}

fn schedule(
    root: &Path,
    c: &Connection,
    run: i64,
    src: &Source,
    plan: &[Node],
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
        let worker = identity(c)?;
        let lease = c.query_row(
            "INSERT INTO attempts(run,job,runner,state) VALUES(?,?,?,'running') RETURNING id",
            params![run, node.id, worker],
            |r| r.get::<_, i64>(0),
        )?;
        println!("{} running lease={lease}", node.id);
        let receipt = runner::dispatch(
            root,
            worker.clone(),
            runner::Attempt {
                id: &lease.to_string(),
                source: &src.tar,
                script: &script,
                bun: node.bun,
                timeout: Duration::from_secs(node.timeout),
            },
            || cancelled(c, run),
        );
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
