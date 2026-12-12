use crate::{boot, inputs};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn interrupt(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}
pub fn signals() {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // Signal handler only sets a lock-free flag.
        unsafe {
            libc::signal(signal, interrupt as *const () as usize);
        }
    }
}

unsafe extern "C" {
    fn grove_boot(parent: i32, large: i32) -> i32;
}

pub fn lock(path: &Path) -> Result<File> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    f.try_lock()
        .context("another process owns the local slot")?;
    Ok(f)
}

// Distinct homes on one Mac can be in the same pool. The VM owner
// holds this account-wide lock through shutdown, even if its parent dies.
// The supervisor still enforces cancellation and the original deadline.
fn large_slot(parent: i32) -> Result<File> {
    use std::os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    };
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // The helper has an empty environment. Ask Darwin for the login's
    // private directory rather than accepting a caller-selected TMPDIR.
    let n = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    ensure!(
        n > 1 && n <= buf.len(),
        "no private macOS temporary directory"
    );
    let dir = Path::new(std::ffi::OsStr::from_bytes(&buf[..n - 1]));
    let uid = unsafe { libc::geteuid() };
    let meta = dir.symlink_metadata()?;
    ensure!(
        dir.is_absolute() && meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
        "unsafe large guest directory"
    );
    let path = dir.join("grove-large-guest.lock");
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open(&path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.nlink() == 1
            && meta.uid() == uid
            && meta.mode() & 0o077 == 0
            && meta.len() == 0,
        "invalid large guest lock"
    );
    let mut waiting = false;
    loop {
        ensure!(unsafe { libc::getppid() } == parent, "supervisor gone");
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                if !waiting {
                    println!("Waiting for large guest slot");
                    waiting = true;
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e.into()),
        }
    }
    let current = path.symlink_metadata()?;
    ensure!(
        current.dev() == meta.dev() && current.ino() == meta.ino(),
        "large guest lock changed"
    );
    Ok(file)
}

// Executed on the main thread of the single-purpose VM owner. Acquire
// the lifetime lock before touching any attempt files, then check parentage.
pub fn helper(parent: i32, large: bool) -> Result<()> {
    let _owner = lock(Path::new("../guest.lock"))?;
    ensure!(
        parent > 1 && unsafe { libc::getppid() } == parent,
        "supervisor gone"
    );
    let _large = large.then(|| large_slot(parent)).transpose()?;
    ensure!(unsafe { libc::getppid() } == parent, "supervisor gone");
    // The framework dispatches until VM shutdown or the parent disappears.
    let code = unsafe { grove_boot(parent, large.into()) };
    bail!("guest startup failed ({code})")
}

pub(crate) fn present(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

// The coordinator supplies the only outstanding lease under the slot lock.
// No journal is normal before reservation or after an interrupted commit.
pub fn recover(root: &Path, expected: Option<&str>) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(5);
    let _owner = loop {
        match lock(&root.join("guest.lock")) {
            Ok(f) => break f,
            Err(_) if Instant::now() < until => thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.context("quarantined: VM owner still active")),
        }
    };
    let dir = root.join("attempt");
    let marker = root.join("lease");
    let recorded = present(&marker)?;
    if recorded {
        ensure!(
            marker.symlink_metadata()?.is_file(),
            "quarantined: invalid journal"
        );
        let lease = fs::read_to_string(&marker)?;
        ensure!(
            (expected.is_none() && lease == "qualification")
                || Some(lease.as_str()) == expected
                || (lease.is_empty() && !present(&dir)?),
            "quarantined: unknown attempt owner"
        );
    }
    if present(&dir)? {
        ensure!(
            recorded && dir.symlink_metadata()?.is_dir(),
            "quarantined: unknown attempt directory"
        );
        for file in fs::read_dir(&dir)? {
            let file = file?;
            ensure!(
                file.file_type()?.is_file()
                    && matches!(file.file_name().to_str(), Some("Image" | "ramdisk")),
                "quarantined: unexpected file"
            );
        }
        // Never recursively delete files outside the inventory.
        for name in ["Image", "ramdisk"] {
            let file = dir.join(name);
            if present(&file)? {
                fs::remove_file(file)?;
            }
        }
        fs::remove_dir(&dir)?;
    }
    ensure!(!present(&dir)?, "attempt still present");
    if recorded {
        fs::remove_file(&marker)?;
        ensure!(!present(&marker)?, "journal still present");
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
pub struct Bundles<'a> {
    pub git: Option<(&'a str, &'a [u8])>,
    pub vendor: Option<&'a [u8]>,
    pub modules: Option<&'a [u8]>,
}

pub struct Attempt<'a> {
    pub progress: &'a dyn Fn(&str),
    pub id: &'a str,
    pub source: &'a [u8],
    pub script: &'a str,
    pub bun: bool,
    pub bundles: Bundles<'a>,
    pub timeout: Duration,
}

pub struct Outcome {
    pub status: &'static str,
    pub log: String,
    pub prepare_ms: u128,
    pub execute_ms: u128,
}

pub struct Receipt {
    pub runner: String,
    pub lease: String,
    pub result: Result<Outcome>,
    pub cleanup: Result<()>,
    pub cleanup_ms: i64,
}

// All M1 runners support Linux ARM64. A runner can lack the pinned Bun
// inputs. Coordinator paths and database handles never enter an assignment.
pub trait Runner: Sync {
    fn id(&self) -> &str;
    fn supports(&self, bun: bool, rust: bool, js: bool) -> bool;
    fn dispatch(&self, job: Attempt, cancel: &dyn Fn() -> bool) -> Receipt;
    fn reconcile(&self, pending: Option<&str>) -> Result<()>;
}

pub struct Local<'a> {
    pub executable: std::path::PathBuf,
    pub root: &'a Path,
    pub inputs: inputs::Store,
    pub id: String,
}

impl Runner for Local<'_> {
    fn id(&self) -> &str {
        &self.id
    }
    fn supports(&self, bun: bool, rust: bool, js: bool) -> bool {
        if js
            && !crate::compiler::pins(crate::javascript::NODE)
                .all(|(name, _, _)| self.inputs.contains(&format!("js/{name}")))
        {
            return false;
        }
        if rust
            && !crate::compiler::pins(crate::compiler::GUEST)
                .all(|(name, _, _)| self.inputs.contains(&format!("rust/{name}")))
        {
            return false;
        }
        inputs::INPUTS.iter().all(|(name, _, _)| {
            (!bun && (!rust || *name == "bun") && !matches!(*name, "kernel" | "base"))
                || self.inputs.contains(name)
        })
    }
    fn reconcile(&self, pending: Option<&str>) -> Result<()> {
        recover(self.root, pending)?;
        crate::provision::recover(self.root)
    }
    fn dispatch(&self, job: Attempt, cancel: &dyn Fn() -> bool) -> Receipt {
        let root = self.root;
        let runner = self.id.clone();
        let lease = job.id.to_owned();
        let result = execute(&self.executable, root, &self.inputs, job, cancel);
        let start = Instant::now();
        let cleanup = recover(root, Some(&lease));
        Receipt {
            runner,
            lease,
            result,
            cleanup,
            cleanup_ms: start.elapsed().as_millis() as i64,
        }
    }
}

fn execute(
    executable: &Path,
    root: &Path,
    inputs: &inputs::Store,
    job: Attempt,
    cancel: impl Fn() -> bool,
) -> Result<Outcome> {
    let start = Instant::now();
    let dir = root.join("attempt");
    let mut journal = File::create_new(root.join("lease"))?;
    std::io::Write::write_all(&mut journal, job.id.as_bytes())?;
    journal.sync_all()?;
    fs::create_dir(&dir)?;
    let mut token = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut token)?;
    let nonce = format!("grove-{}", inputs::digest(&token));
    let stop_reason = || {
        if STOP.load(Ordering::Relaxed) || cancel() {
            Some("cancelled")
        } else if start.elapsed() >= job.timeout {
            Some("timeout")
        } else {
            None
        }
    };
    let prepared = boot::prepare(inputs, &dir, &job, &nonce, &|| stop_reason().is_some());
    let prepare_ms = start.elapsed().as_millis();
    if let Some(status) = stop_reason() {
        return Ok(Outcome {
            status,
            log: "Stopped before VM launch".into(),
            prepare_ms,
            execute_ms: 0,
        });
    }
    prepared?;
    let boot = Instant::now();
    let mut child = Command::new(executable)
        .current_dir(&dir)
        .arg("__vm")
        .arg(std::process::id().to_string())
        .arg(
            if job.bundles.vendor.is_some() || job.bundles.modules.is_some() {
                "large"
            } else {
                "small"
            },
        )
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    const LIMIT: usize = 2 * 1024 * 1024;
    let buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let console = buffer.clone();
    let output = thread::spawn(move || {
        let mut block = [0; 8192];
        loop {
            let n = stdout.read(&mut block)?;
            if n == 0 {
                break;
            }
            let mut data = console.lock().unwrap();
            data.extend_from_slice(&block[..n]);
            if data.len() > LIMIT {
                break;
            }
        }
        Ok::<_, std::io::Error>(())
    });
    let mut published = 0;
    let mut update = Instant::now();
    let (status, forced) = loop {
        if let Some(exit) = child.try_wait()? {
            break (exit, None);
        }
        let size = buffer.lock().unwrap().len();
        if size > LIMIT {
            let _ = child.kill();
            break (child.wait()?, None);
        }
        if size > published && update.elapsed() >= Duration::from_millis(250) {
            let data = buffer.lock().unwrap().clone();
            let partial = String::from_utf8_lossy(&data).replace('\r', "");
            // Only publish complete lines. The final receipt replaces this provisional log.
            if let Some((lines, _)) = partial.rsplit_once('\n') {
                (job.progress)(lines);
            }
            published = data.len();
            update = Instant::now();
        }
        let cause = stop_reason();
        if cause.is_some() {
            let _ = child.kill();
            break (child.wait()?, cause);
        }
        thread::sleep(Duration::from_millis(40));
    };
    output
        .join()
        .map_err(|_| anyhow::anyhow!("console reader failed"))??;
    let data = buffer.lock().unwrap();
    ensure!(data.len() <= LIMIT, "console limit exceeded");
    let mut log = String::from_utf8_lossy(&data).replace('\r', "");
    let state = if let Some(s) = forced {
        s
    } else {
        ensure!(status.success(), "VM exited {status}: {log}");
        let (body, tail) = log
            .rsplit_once(&format!("\n{nonce}="))
            .context("missing guest result")?;
        let code = tail
            .lines()
            .next()
            .context("missing exit status")?
            .parse::<u8>()?;
        log = body.to_owned();
        if code == 0 { "passed" } else { "failed" }
    };
    Ok(Outcome {
        status: state,
        log,
        prepare_ms,
        execute_ms: boot.elapsed().as_millis(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reclaim_matching_partial_attempt() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("attempt");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("Image"), "partial").unwrap();
        fs::write(root.join("lease"), "42").unwrap();
        for id in [None, Some("43")] {
            assert!(recover(root, id).is_err());
            assert!(dir.join("Image").exists());
        }
        recover(root, Some("42")).unwrap();
        recover(root, None).unwrap();
        assert!(!dir.exists() && !root.join("lease").exists());
        std::os::unix::fs::symlink("missing", &dir).unwrap();
        assert!(recover(root, None).is_err());
    }
}
