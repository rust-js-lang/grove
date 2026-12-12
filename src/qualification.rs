//! A public key identifies one named worker. Only a verified compiler run
//! on that key grants eligibility. No credential is inferred from a hostname.
use crate::inputs;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS workers(
        name TEXT PRIMARY KEY, fingerprint TEXT NOT NULL UNIQUE, certificate BLOB NOT NULL,
        retired INTEGER NOT NULL DEFAULT 0, previous_run INTEGER NOT NULL, build TEXT, environment TEXT, proof INTEGER,
        output TEXT, workspace INTEGER, modules TEXT, updated TEXT DEFAULT CURRENT_TIMESTAMP
    );",
    )?;
    Ok(())
}

pub fn valid_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 63
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "invalid worker name"
    );
    Ok(())
}

pub fn certificate(db: &Connection, name: &str) -> Result<Vec<u8>> {
    let (cert, id): (Vec<u8>, String) = db
        .query_row(
            "SELECT certificate,fingerprint FROM workers WHERE name=?",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("unknown worker")?;
    ensure!(
        inputs::digest(&cert) == id,
        "stored worker certificate changed"
    );
    Ok(cert)
}

pub fn start(db: &Connection, name: &str, cert: &[u8]) -> Result<()> {
    valid_name(name)?;
    let id = inputs::digest(cert);
    // Invalidate any previous grant before requalification, including
    // when the process exits between the VM receipt and promotion.
    let changed=db.execute("INSERT INTO workers(name,fingerprint,certificate,previous_run) VALUES(?1,?2,?3,(SELECT coalesce(max(id),0) FROM runs))
        ON CONFLICT(name) DO UPDATE SET previous_run=excluded.previous_run,proof=NULL,workspace=NULL,modules=NULL,build=NULL,environment=NULL,output=NULL,updated=CURRENT_TIMESTAMP
        WHERE retired=0 AND fingerprint=excluded.fingerprint AND certificate=excluded.certificate",
        params![name,id,cert]).context("worker key already registered under a different name")?;
    ensure!(
        changed == 1,
        "worker retired or name bound to another certificate"
    );
    Ok(())
}

pub fn unmanaged(db: &Connection, cert: &[u8]) -> Result<()> {
    let name = db
        .query_row(
            "SELECT name FROM workers WHERE fingerprint=?",
            [inputs::digest(cert)],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if let Some(name) = name {
        anyhow::bail!("registered certificate, select --runner {name} or requalify")
    }
    Ok(())
}

pub fn environment(build: &str, vendor: &[u8]) -> String {
    inputs::digest(format!("rust-js-compiler/v1/{build}/{}", inputs::digest(vendor)).as_bytes())
}

fn evidence(log: &str) -> Result<&str> {
    let case = "Comparing test/corpus/adapter_drops.rs";
    ensure!(
        log.lines().filter(|line| *line == case).count() == 1,
        "missing or repeated qualification case"
    );
    let hash = |file: &str| -> Result<&str> {
        let suffix = format!("  {file}");
        let mut entries = log.lines().filter_map(|line| line.strip_suffix(&suffix));
        let value = entries
            .next()
            .with_context(|| format!("missing {file} digest"))?;
        ensure!(
            entries.next().is_none()
                && value.len() == 64
                && value.bytes().all(|x| x.is_ascii_hexdigit()),
            "invalid or repeated {file} digest"
        );
        Ok(value)
    };
    hash("target/debug/rust-js")?;
    hash("actual.js")?;
    let output = hash("/tmp/native.log")?;
    ensure!(
        output != inputs::digest(&[]) && output == hash("/tmp/js.log")?,
        "inconsistent compiler result"
    );
    Ok(output)
}

pub fn check_compiler(db: &Connection, runner: &str, run: i64) -> Result<String> {
    let log = db
        .query_row(
            "SELECT a.log FROM attempts a JOIN runs r ON a.run=r.id
        WHERE r.id=? AND r.state='passed' AND r.cancel=0 AND a.state='passed' AND a.clean=1
        AND a.job='compiler' AND a.runner=? AND (SELECT COUNT(*) FROM attempts WHERE run=r.id)=1",
            params![run, runner],
            |row| row.get::<_, String>(0),
        )
        .context("no verified compiler receipt on this worker")?;
    Ok(evidence(&log)?.to_owned())
}

pub fn grant(
    db: &Connection,
    name: &str,
    runner: &str,
    run: i64,
    workspace: Option<(i64, &str)>,
    build: &str,
    environment: &str,
) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let digest = check_compiler(&tx, runner, run)?;
    if let Some((check, _)) = workspace {
        let ok=tx.query_row("SELECT EXISTS(SELECT 1 FROM runs r JOIN attempts a ON a.run=r.id
            WHERE r.id=? AND r.state='passed' AND r.cancel=0 AND a.job='check' AND a.clean=1 AND a.state='passed'
            AND a.runner=? AND r.revision=(SELECT revision FROM runs WHERE id=?) AND (SELECT COUNT(*) FROM attempts WHERE run=r.id)=1)", params![check,runner,run],|row|row.get::<_,bool>(0))?;
        ensure!(
            check > run && ok,
            "missing workspace proof on this worker and revision"
        );
    }
    ensure!(
        tx.execute(
            "UPDATE workers SET build=?,environment=?,proof=?,output=?,workspace=?,modules=?,updated=CURRENT_TIMESTAMP
        WHERE name=? AND fingerprint=? AND retired=0 AND proof IS NULL AND previous_run<?",
            params![build, environment, run, digest, workspace.map(|w|w.0), workspace.map(|w|w.1),name, runner, run]
        )? == 1,
        "stale qualification"
    );
    tx.commit()?;
    crate::report::line(format!(
        "qualified {name} runner={runner} proof=#{run} environment={environment} adapter_drops.rs={digest} cleanup=verified"
    ));
    Ok(())
}

pub fn select(
    db: &Connection,
    name: &str,
    build: &str,
    env: Option<&str>,
    js: Option<&str>,
) -> Result<Vec<u8>> {
    let (cert,id):(Vec<u8>,String)=db.query_row(
        "SELECT certificate,fingerprint FROM workers WHERE name=?1 AND retired=0 AND proof IS NOT NULL AND build=?2
         AND (?3 IS NULL OR environment=?3) AND (?4 IS NULL OR (workspace IS NOT NULL AND modules=?4))",params![name,build,env,js],|r|Ok((r.get(0)?,r.get(1)?))).context("worker unavailable or environment changed, qualify again")?;
    ensure!(
        inputs::digest(&cert) == id,
        "stored worker certificate changed"
    );
    Ok(cert)
}

pub fn retire(db: &Connection, name: &str) -> Result<()> {
    ensure!(
        db.execute(
            "UPDATE workers SET retired=1,updated=CURRENT_TIMESTAMP WHERE name=? AND NOT EXISTS
        (SELECT 1 FROM attempts WHERE runner=workers.fingerprint AND clean=0)",
            [name]
        )? == 1,
        "unknown worker or unresolved lease, recover first"
    );
    println!("retired {name}");
    Ok(())
}

pub fn list(db: &Connection, build: &str) -> Result<()> {
    let mut stmt=db.prepare("SELECT name,fingerprint,CASE WHEN retired=1 THEN 'retired' WHEN EXISTS(SELECT 1 FROM attempts WHERE runner=workers.fingerprint AND clean=0)
        THEN 'unresolved' WHEN proof IS NULL THEN 'unqualified' WHEN build!=? THEN 'build-changed' ELSE 'qualified' END,proof,environment,updated,workspace FROM workers ORDER BY name")?;
    let mut rows = stmt.query([build])?;
    while let Some(row) = rows.next()? {
        println!(
            "{} {} runner={} proof={} environment={} {} UTC workspace={}",
            row.get::<_, String>(0)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<i64>>(3)?
                .map(|n| format!("#{n}"))
                .unwrap_or_else(|| "-".into()),
            row.get::<_, Option<String>>(4)?.as_deref().unwrap_or("-"),
            row.get::<_, String>(5)?,
            row.get::<_, Option<i64>>(6)?
                .map(|n| format!("#{n}"))
                .unwrap_or_else(|| "-".into())
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> String {
        let digest = inputs::digest(b"case");
        format!(
            "Comparing test/corpus/adapter_drops.rs\n{digest}  target/debug/rust-js\n{digest}  actual.js\n{digest}  /tmp/native.log\n{digest}  /tmp/js.log\n"
        )
    }
    #[test]
    fn qualification_requires_unique_nonempty_matching_outputs() {
        let output = log();
        let good = inputs::digest(b"case");
        assert_eq!(evidence(&output).unwrap(), good);
        for bad in [
            output.replace(&good, &inputs::digest(&[])),
            output.replace("actual.js", "missing.js"),
            output.replace("adapter_drops", "wrong"),
            output.replace(
                &format!("{good}  /tmp/js.log"),
                &format!("{}  /tmp/js.log", inputs::digest(b"wrong")),
            ),
            format!("{output}{good}  /tmp/js.log"),
        ] {
            assert!(evidence(&bad).is_err());
        }
    }

    #[test]
    fn workspace_needs_both_clean_receipts_on_the_same_worker_and_revision() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = crate::coordinator::open(tmp.path())?;
        init(&db)?;
        let cert = b"cert";
        let id = inputs::digest(cert);
        start(&db, "mini", cert)?;
        db.execute_batch(
            "INSERT INTO runs(id,state,revision) VALUES(1,'passed','a'),(2,'passed','b')",
        )?;
        db.execute(
            "INSERT INTO attempts(run,runner,state,clean,log,job) VALUES
            (1,?1,'passed',1,?2,'compiler'),(2,'other','passed',0,'','check')",
            params![id, log()],
        )?;
        let promote = || grant(&db, "mini", &id, 1, Some((2, "js")), "build", "rust");
        let select_check = |rust, js| select(&db, "mini", "build", rust, js);
        assert!(promote().is_err());
        db.execute("UPDATE attempts SET runner=? WHERE run=2", [&id])?;
        assert!(promote().is_err());
        db.execute("UPDATE attempts SET clean=1 WHERE run=2", [])?;
        assert!(promote().is_err());
        assert!(select_check(None, None).is_err());
        db.execute("UPDATE runs SET revision='a' WHERE id=2", [])?;
        db.execute("UPDATE attempts SET runner='other' WHERE run=2", [])?;
        assert!(promote().is_err());
        db.execute("UPDATE attempts SET runner=?,clean=0 WHERE run=2", [&id])?;
        assert!(promote().is_err());
        db.execute("UPDATE attempts SET clean=1 WHERE run=2", [])?;
        for status in ["failed", "cancelled"] {
            db.execute("UPDATE attempts SET state=? WHERE run=2", [status])?;
            db.execute("UPDATE runs SET state=? WHERE id=2", [status])?;
            assert!(promote().is_err());
            assert!(select_check(None, None).is_err());
            assert!(select_check(Some("rust"), Some("js")).is_err());
            assert_eq!(
                db.query_row("SELECT count(*) FROM attempts WHERE clean=0", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
        }
        db.execute_batch("UPDATE attempts SET state='passed' WHERE run=2;UPDATE runs SET state='passed' WHERE id=2;")?;
        promote()?;
        assert_eq!(select_check(Some("rust"), Some("js"))?, cert);
        assert_eq!(select_check(None, Some("js"))?, cert);
        assert!(select_check(Some("rust"), Some("different")).is_err());
        assert!(select_check(Some("different"), Some("js")).is_err());
        Ok(())
    }

    #[test]
    fn bind_worker_to_one_name_proof_environment_and_retirement() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = crate::coordinator::open(tmp.path())?;
        init(&db)?;
        let key = b"public";
        let id = inputs::digest(key);
        let name = "mini-01";
        let env = environment("build", b"vendor");
        let eligible = || select(&db, name, "build", Some(&env), None);
        let promote = || grant(&db, name, &id, 1, None, "build", &env);
        unmanaged(&db, key)?;
        start(&db, name, key)?;
        assert!(unmanaged(&db, key).is_err());
        assert!(start(&db, "other", key).is_err());
        assert!(start(&db, name, b"other").is_err());
        assert!(eligible().is_err());
        db.execute("INSERT INTO runs(id,state) VALUES(1,'passed')", [])?;
        db.execute(
            "INSERT INTO attempts(run,runner,state,clean,log,job) VALUES(1,?1,'passed',0,?2,'compiler')",
            params![id, log()],
        )?;
        assert!(promote().is_err());
        assert!(retire(&db, name).is_err());
        db.execute("UPDATE attempts SET clean=1,runner='different'", [])?;
        assert!(promote().is_err());
        db.execute("UPDATE attempts SET runner=?,log='incomplete'", [&id])?;
        assert!(promote().is_err());
        db.execute("UPDATE attempts SET log=?", [log()])?;
        promote()?;
        assert_eq!(eligible()?, key);
        assert!(select(&db, name, "build", Some(&env), Some("unproven")).is_err());
        assert!(select(&db, name, "changed", None, None).is_err());
        assert!(select(&db, name, "build", Some("changed"), None).is_err());
        assert!(promote().is_err());
        start(&db, name, key)?;
        assert!(eligible().is_err());
        assert!(promote().is_err());
        retire(&db, name)?;
        assert!(start(&db, name, key).is_err());
        assert!(unmanaged(&db, key).is_err());
        assert!(eligible().is_err());
        Ok(())
    }
}
