//! Keep provisioning separate from VM attempts. An exclusive process group
//! fences all download, unpack and Cargo children even after supervisor loss.
use crate::{inputs, runner};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::{Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::Command,
    sync::atomic::Ordering,
    time::Duration,
};

// Start a new group before acquiring the slot. The worker owns that slot,
// so losing the forwarding CLI cannot open admission while it is active.
pub fn launch(args: impl Iterator<Item = String>) -> Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .args(args)
        .process_group(0)
        .spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "provisioning process failed ({status})");
            return Ok(());
        }
        if runner::STOP.load(Ordering::Relaxed) {
            // The child is unreaped, so its PID cannot be reused.
            unsafe {
                libc::kill(child.id() as i32, libc::SIGTERM);
            }
            child.wait()?;
            anyhow::bail!("provisioning interrupted");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn active() -> Result<()> {
    ensure!(
        !runner::STOP.load(Ordering::Relaxed),
        "provisioning interrupted"
    );
    Ok(())
}

// The supervisor retains the slot until the child is reaped. Signal only
// our own unreaped child. A surviving descendant still fences cleanup.
pub fn run(command: &mut Command) -> Result<std::process::ExitStatus> {
    active()?;
    let mut child = command.spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            active()?;
            return Ok(status);
        }
        if active().is_err() {
            let _ = child.kill();
            child.wait()?;
            anyhow::bail!("provisioning interrupted");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

pub fn leader() -> bool {
    unsafe { libc::getpgrp() == libc::getpid() }
}

fn alone() -> bool {
    let pid = std::process::id() as libc::pid_t;
    // Two entries suffice: only a group containing just this process is safe.
    let mut members = [0 as libc::pid_t; 2];
    let count = unsafe {
        libc::proc_listpgrppids(
            pid,
            members.as_mut_ptr().cast(),
            std::mem::size_of_val(&members) as i32,
        )
    };
    count == 1 && members[0] == pid
}

pub fn with_workspace(root: &Path, stage: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    ensure!(leader(), "missing provisioning process group");
    let mut token = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut token)?;
    let id = inputs::digest(&token);
    let dir = root.join(format!("provision-{id}"));
    let mut journal = fs::File::create_new(root.join("provision.lease"))?;
    writeln!(journal, "{} {id}", std::process::id())?;
    journal.sync_all()?;
    fs::create_dir(&dir)?;
    let outcome = active().and_then(|_| stage(&dir)).and_then(|_| active());
    // Even an unsuccessful command must reap its children and remove scratch
    // before returning. An uncertain group keeps the journal for recovery.
    let cleanup = if alone() {
        remove(root, &dir)
    } else {
        Err(anyhow::anyhow!(
            "quarantined: provisioning group not empty or inaccessible"
        ))
    };
    match (outcome, cleanup) {
        (Err(original), Err(cleanup)) => {
            Err(original.context(format!("provisioning cleanup: {cleanup:#}")))
        }
        (result, Ok(())) => result,
        (Ok(()), Err(cleanup)) => Err(cleanup),
    }
}

fn remove(root: &Path, dir: &Path) -> Result<()> {
    if runner::present(dir)? {
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "quarantined: invalid provisioning directory"
        );
        fs::remove_dir_all(dir)?;
    }
    ensure!(!runner::present(dir)?, "provisioning scratch still present");
    fs::remove_file(root.join("provision.lease"))?;
    Ok(())
}

pub fn recover(root: &Path) -> Result<()> {
    let marker = root.join("provision.lease");
    if runner::present(&marker)? {
        ensure!(
            marker.symlink_metadata()?.is_file(),
            "invalid provisioning marker"
        );
        let record = fs::read_to_string(&marker)?;
        let (group, id) = record
            .trim()
            .split_once(' ')
            .context("incomplete provisioning journal")?;
        let group = group.parse::<i32>()?;
        ensure!(
            group > 1 && id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid provisioning lease"
        );
        // Signal zero only probes group existence. Never terminate a reused PID.
        ensure!(
            unsafe { libc::kill(-group, 0) } == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH),
            "quarantined: provisioning process group {group} still active or inaccessible"
        );
        remove(root, &root.join(format!("provision-{id}")))?;
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        ensure!(
            !entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b"provision-"),
            "quarantined: unowned provisioning directory {}",
            entry.path().display()
        );
    }
    Ok(())
}
