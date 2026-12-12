use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, io::Read, process::Command};

pub type Files = BTreeMap<String, String>;

pub struct Source {
    pub revision: String,
    pub tar: Vec<u8>,
    pub files: Files,
}

// The Git child inherits the same flock as the supervisor. If SIGKILL
// interrupts a snapshot, admission and recovery stay blocked until Git
// closes it. Unlocked plan inspection never reserves a runner.
pub(crate) fn git(slot: Option<&std::fs::File>, args: &[&str], ids: &[u8]) -> Result<Vec<u8>> {
    use std::{
        io::Write,
        os::{fd::AsRawFd, unix::process::CommandExt},
        process::Stdio,
    };
    let mut command = Command::new("/usr/bin/git");
    // Never pass the inherited reservation on to a configured file monitor.
    // Read only local objects and never let a replace ref substitute
    // another tree for the revision recorded in the receipt.
    command.args([
        "--no-replace-objects",
        "--no-lazy-fetch",
        "-c",
        "core.fsmonitor=false",
    ]);
    if let Some(file) = slot {
        let fd = file.as_raw_fd();
        // Only alter the child's descriptor table. fcntl is async-signal-safe.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut pack = command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    const MAX: u64 = 512 * 1024 * 1024;
    let mut input = pack.stdin.take().unwrap();
    let output = pack.stdout.take().unwrap();
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(ids));
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            output.take(MAX + 1).read_to_end(&mut bytes)?;
            Ok::<_, std::io::Error>(bytes)
        });
        let status = loop {
            if let Some(status) = pack.try_wait()? {
                break status;
            }
            if crate::runner::STOP.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = pack.kill();
                pack.wait()?;
                anyhow::bail!("snapshot interrupted");
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        };
        writer
            .join()
            .map_err(|_| anyhow::anyhow!("snapshot writer failed"))??;
        let bytes = reader
            .join()
            .map_err(|_| anyhow::anyhow!("snapshot reader failed"))??;
        ensure!(
            bytes.len() as u64 <= MAX,
            "git {} output exceeds 512 MiB",
            args[0]
        );
        ensure!(status.success(), "git {} failed ({status})", args[0]);
        Ok(bytes)
    })
}

pub fn revision(slot: Option<&std::fs::File>, requested: Option<&str>) -> Result<String> {
    let target = match requested {
        Some(sha) => {
            ensure!(
                matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                "--sha requires a full commit object ID"
            );
            format!("{sha}^{{commit}}")
        }
        None => "HEAD^{commit}".to_owned(),
    };
    let resolved = String::from_utf8(git(slot, &["rev-parse", "--verify", &target], &[])?)?
        .trim()
        .to_owned();
    if let Some(sha) = requested {
        // Reject abbreviations in a SHA-256 repository, tag peeling,
        // and resolution via a branch named after an absent object.
        ensure!(
            resolved.eq_ignore_ascii_case(sha),
            "--sha must identify the commit itself"
        );
    }
    Ok(resolved)
}

impl Source {
    pub fn pack(&self, slot: &std::fs::File) -> Result<Vec<u8>> {
        let ids = git(
            Some(slot),
            &[
                "rev-list",
                "--objects",
                "--no-walk",
                "--no-object-names",
                &self.revision,
            ],
            &[],
        )?;
        git(
            Some(slot),
            &[
                "pack-objects",
                "-q",
                "--stdout",
                "--threads=1",
                "--no-reuse-object",
            ],
            &ids,
        )
    }

    pub fn capture(
        profile: bool,
        slot: Option<&std::fs::File>,
        requested: Option<&str>,
    ) -> Result<Self> {
        let revision = revision(slot, requested)?;
        // Git archive otherwise strips the caller's directory prefix and
        // omits siblings. Bind the discovered repository explicitly and
        // set an empty traversal prefix without changing process cwd.
        // The archive reads attributes from the commit, not the worktree.
        let dir = String::from_utf8(git(slot, &["rev-parse", "--absolute-git-dir"], &[])?)?;
        let dir = dir.strip_suffix('\n').context("missing Git directory")?;
        ensure!(
            std::path::Path::new(dir).is_absolute(),
            "invalid Git directory"
        );
        let tar = git(
            slot,
            &[
                &format!("--git-dir={dir}"),
                "--work-tree=.",
                "archive",
                "--format=tar",
                &revision,
            ],
            &[],
        )?;
        let mut files = Files::new();
        for e in tar::Archive::new(tar.as_slice()).entries()? {
            let mut e = e?;
            let path = e.path()?.to_string_lossy().into_owned();
            if matches!(
                path.as_str(),
                "Cargo.lock" | "rust-toolchain.toml" | "serde/Cargo.toml" | "serde/Cargo.lock"
            ) {
                // Optional compiler metadata is consumed only by a Rust plan.
                // Keep an invalid serde entry distinguishable from an absent
                // workspace, even if both inputs are symlinks or malformed.
                if path.starts_with("serde/") {
                    files.insert(path.clone(), String::new());
                }
                if e.header().entry_type().is_file() {
                    let mut bytes = Vec::new();
                    e.read_to_end(&mut bytes)?;
                    if let Ok(text) = String::from_utf8(bytes) {
                        files.insert(path, text);
                    }
                }
                continue;
            }
            if path == "package.json"
                || (!profile && path.starts_with(".grove/") && !e.header().entry_type().is_dir())
            {
                ensure!(
                    e.header().entry_type().is_file() && e.size() < 1024 * 1024,
                    "invalid definition {path}"
                );
                let mut s = String::new();
                e.read_to_string(&mut s).with_context(|| path.clone())?;
                files.insert(path, s);
            }
        }
        if profile {
            for (name, contents) in [
                (
                    ".grove/workflows/tests.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/tests.yml"),
                ),
                (
                    ".grove/workflows/corpus.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/corpus.yml"),
                ),
                (
                    ".grove/workflows/cases.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/cases.yml"),
                ),
                (
                    ".grove/actions/build-workspace/action.yml",
                    include_str!("../profiles/rust-js/.grove/actions/build-workspace/action.yml"),
                ),
                (
                    ".grove/workflows/shards.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/shards.yml"),
                ),
                (
                    ".grove/actions/standalone/action.yml",
                    include_str!("../profiles/rust-js/.grove/actions/standalone/action.yml"),
                ),
                (
                    ".grove/workflows/development.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/development.yml"),
                ),
                (
                    ".grove/workflows/types.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/types.yml"),
                ),
                (
                    ".grove/workflows/compiler.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/compiler.yml"),
                ),
                (
                    ".grove/workflows/check.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/check.yml"),
                ),
                (
                    ".grove/workflows/verify.yml",
                    include_str!("../profiles/rust-js/.grove/workflows/verify.yml"),
                ),
                (
                    ".grove/actions/verify-node/action.yml",
                    include_str!("../profiles/rust-js/.grove/actions/verify-node/action.yml"),
                ),
                (
                    ".grove/actions/prepare/action.yml",
                    include_str!("../profiles/rust-js/.grove/actions/prepare/action.yml"),
                ),
            ] {
                files.insert(name.into(), contents.into());
            }
        }
        Ok(Self {
            revision,
            tar,
            files,
        })
    }
}
