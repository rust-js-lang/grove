use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, io::Read, process::Command};

pub type Files = BTreeMap<String, String>;

pub struct Source {
    pub revision: String,
    pub tar: Vec<u8>,
    pub files: Files,
}

fn git(args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("/usr/bin/git").args(args).output()?;
    ensure!(
        out.status.success(),
        "git failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out.stdout)
}

impl Source {
    pub fn capture(profile: bool) -> Result<Self> {
        let revision = String::from_utf8(git(&["rev-parse", "--verify", "HEAD^{commit}"])?)?
            .trim()
            .to_owned();
        let tar = git(&["archive", "--format=tar", &revision])?;
        ensure!(
            tar.len() <= 512 * 1024 * 1024,
            "snapshot exceeds 512 MiB guest input budget"
        );
        let mut files = Files::new();
        for e in tar::Archive::new(tar.as_slice()).entries()? {
            let mut e = e?;
            let path = e.path()?.to_string_lossy().into_owned();
            if matches!(path.as_str(), "Cargo.lock" | "rust-toolchain.toml") {
                // Optional compiler metadata is consumed only by a Rust plan.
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
