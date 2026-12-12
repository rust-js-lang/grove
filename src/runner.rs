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
    fn grove_boot(parent: i32) -> i32;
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

// Executed on the main thread of the single-purpose VM owner. Acquire
// the lifetime lock before touching any attempt files, then check parentage.
pub fn helper(parent: i32) -> Result<()> {
    let _owner = lock(Path::new("../guest.lock"))?;
    ensure!(
        parent > 1 && unsafe { libc::getppid() } == parent,
        "supervisor gone"
    );
    // The framework dispatches until VM shutdown or the parent disappears.
    let code = unsafe { grove_boot(parent) };
    bail!("guest startup failed ({code})")
}

pub fn recover(root: &Path) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(5);
    let _owner = loop {
        match lock(&root.join("guest.lock")) {
            Ok(f) => break f,
            Err(_) if Instant::now() < until => thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.context("quarantined: VM owner still active")),
        }
    };
    let dir = root.join("attempt");
    if dir.try_exists()? {
        let marker = root.join("lease");
        ensure!(
            marker.is_file() && dir.symlink_metadata()?.is_dir(),
            "quarantined: unknown attempt owner"
        );
        for file in fs::read_dir(&dir)? {
            let file = file?;
            ensure!(
                file.file_type()?.is_file()
                    && matches!(file.file_name().to_str(), Some("Image" | "ramdisk")),
                "quarantined: unexpected file"
            );
        }
        fs::remove_dir_all(&dir)?;
    }
    ensure!(!dir.try_exists()?, "attempt still present");
    if root.join("lease").try_exists()? {
        fs::remove_file(root.join("lease"))?;
    }
    Ok(())
}

pub struct Attempt<'a> {
    pub id: &'a str,
    pub source: &'a [u8],
    pub script: &'a str,
    pub bun: bool,
    pub timeout: Duration,
}

pub struct Outcome {
    pub status: &'static str,
    pub log: String,
    pub prepare_ms: u128,
    pub execute_ms: u128,
}

pub fn execute(root: &Path, job: Attempt, cancel: impl Fn() -> bool) -> Result<Outcome> {
    let start = Instant::now();
    let dir = root.join("attempt");
    let mut journal = File::create_new(root.join("lease"))?;
    std::io::Write::write_all(&mut journal, job.id.as_bytes())?;
    journal.sync_all()?;
    fs::create_dir(&dir)?;
    let mut token = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut token)?;
    let nonce = format!("grove-{}", inputs::digest(&token));
    boot::prepare(
        &root.join("inputs"),
        &dir,
        job.source,
        job.script,
        job.bun,
        &nonce,
    )?;
    let prepare_ms = start.elapsed().as_millis();
    let boot = Instant::now();
    let mut child = Command::new(std::env::current_exe()?)
        .current_dir(&dir)
        .arg("__vm")
        .arg(std::process::id().to_string())
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let output = thread::spawn(move || {
        let mut data = Vec::new();
        stdout.take(2 * 1024 * 1024 + 1).read_to_end(&mut data)?;
        Ok::<_, std::io::Error>(data)
    });
    let (status, forced) = loop {
        if let Some(exit) = child.try_wait()? {
            break (exit, None);
        }
        let cause = if STOP.load(Ordering::Relaxed) || cancel() {
            Some("cancelled")
        } else if start.elapsed() >= job.timeout {
            Some("timeout")
        } else {
            None
        };
        if cause.is_some() {
            let _ = child.kill();
            break (child.wait()?, cause);
        }
        thread::sleep(Duration::from_millis(40));
    };
    let data = output
        .join()
        .map_err(|_| anyhow::anyhow!("console reader failed"))??;
    ensure!(data.len() <= 2 * 1024 * 1024, "console limit exceeded");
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
