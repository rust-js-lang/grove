//! Build an offline Cargo source replacement on the coordinator. No project
//! build scripts or job commands run here. Cargo's home is empty on every stage.
use crate::{inputs, source::Source};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
    process::Command,
};

pub const GUEST: &str = include_str!("rust-inputs.txt");
const HOST: &str = include_str!("vendor-inputs.txt");
pub fn pins(data: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    data.lines().map(|line| {
        let (sha, url) = line.split_once(' ').unwrap();
        (url.rsplit('/').next().unwrap(), sha, url)
    })
}

pub fn key(src: &Source) -> Result<String> {
    let lock = src.files.get("Cargo.lock").context("missing Cargo.lock")?;
    Ok(inputs::digest(lock.as_bytes()))
}

pub fn stage(root: &Path, src: &Source, tmp: &Path) -> Result<()> {
    let key = key(src)?;
    let dir = root.join("inputs/rust");
    fs::create_dir_all(&dir)?;
    for (name, hash, url) in pins(GUEST).chain(pins(HOST)) {
        inputs::stage(&dir, name, hash, url, tmp)?;
    }
    for (name, _, _) in pins(HOST) {
        ensure!(
            crate::provision::run(
                Command::new("/usr/bin/tar")
                    .current_dir(tmp)
                    .args(["--strip-components", "2", "-xf"])
                    .arg(dir.join(name))
            )?
            .success(),
            "unpack {name}"
        );
    }
    let project = tmp.join("source");
    fs::create_dir(&project)?;
    // Only materialize ordinary project files for resolution, excluding
    // repository Cargo settings, symlinks and local credentials.
    for entry in tar::Archive::new(src.tar.as_slice()).entries()? {
        crate::provision::active()?;
        let mut entry = entry?;
        if entry.header().entry_type().is_file() && !entry.path()?.starts_with(".cargo") {
            ensure!(entry.unpack_in(&project)?, "unsafe archive entry");
        }
    }
    let vendor = tmp.join("vendor");
    fs::create_dir(&vendor)?;
    let stdout = tmp.join("cargo.out");
    let stderr = tmp.join("cargo.err");
    let status = crate::provision::run(
        Command::new(tmp.join("bin/cargo"))
            .current_dir(&project)
            .env_clear()
            .env("HOME", tmp)
            .env("CARGO_HOME", tmp.join("cargo-home"))
            .env("RUSTC", tmp.join("bin/rustc"))
            .env("PATH", "/usr/bin:/bin")
            .args(["vendor", "--locked", "--versioned-dirs", "../vendor/crates"])
            .stdout(fs::File::create_new(&stdout)?)
            .stderr(fs::File::create_new(&stderr)?),
    )?;
    ensure!(
        status.success(),
        "cargo vendor: {}",
        String::from_utf8_lossy(&fs::read(stderr)?)
    );
    let config = fs::read_to_string(stdout)?;
    ensure!(
        config.contains("directory = \"../vendor/crates\""),
        "unexpected source config"
    );
    fs::write(
        vendor.join("config.toml"),
        config.replace("../vendor/crates", "/vendor/crates"),
    )?;
    let bundle = tmp.join("vendor.tar");
    pack(&vendor, &bundle)?;
    let digest = inputs::digest(&fs::read(&bundle)?);
    fs::rename(bundle, dir.join(format!("{digest}.tar")))?;
    fs::write(tmp.join("index"), &digest)?;
    fs::rename(tmp.join("index"), dir.join(&key))?;
    println!("staged Cargo.lock={key} vendor={digest}");
    Ok(())
}

pub fn bundle(root: &Path, src: &Source) -> Result<Vec<u8>> {
    let dir = root.join("inputs/rust");
    let digest = fs::read_to_string(dir.join(key(src)?))
        .context("missing dependencies, run grove stage rust-js-compiler")?;
    ensure!(
        digest.len() == 64 && digest.bytes().all(|x| x.is_ascii_hexdigit()),
        "bad bundle index"
    );
    let data = fs::read(dir.join(format!("{digest}.tar")))?;
    ensure!(inputs::digest(&data) == digest, "corrupt Cargo bundle");
    Ok(data)
}

// Directory order, uid, timestamps and extended attributes must not
// distinguish two independently staged copies of the same resolution.
fn pack(vendor: &Path, dest: &Path) -> Result<()> {
    let mut tar = tar::Builder::new(BufWriter::new(fs::File::create_new(dest)?));
    tar.mode(tar::HeaderMode::Deterministic);
    let mut queue = vec![vendor.to_owned()];
    while let Some(dir) = queue.pop() {
        crate::provision::active()?;
        let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let ty = entry.file_type()?;
            if ty.is_dir() {
                queue.push(path);
            } else {
                ensure!(ty.is_file(), "unexpected vendor entry {}", path.display());
                tar.append_path_with_name(
                    &path,
                    Path::new("vendor").join(path.strip_prefix(vendor)?),
                )?;
            }
        }
    }
    tar.into_inner()?.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_archives_ignore_order_and_origin() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        for (name, files) in [("one", ["a", "b"]), ("two", ["b", "a"])] {
            let dir = root.join(name);
            fs::create_dir(&dir).unwrap();
            for file in files {
                fs::write(dir.join(file), file).unwrap();
            }
            pack(&dir, &root.join(format!("{name}.tar"))).unwrap();
        }
        assert_eq!(
            fs::read(root.join("one.tar")).unwrap(),
            fs::read(root.join("two.tar")).unwrap()
        );
    }

    #[test]
    fn lock_and_bundle_are_both_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("inputs/rust");
        fs::create_dir_all(&dir).unwrap();
        let mut src = Source {
            revision: "abc".into(),
            tar: vec![],
            files: [("Cargo.lock".into(), "lock".into())].into(),
        };
        let digest = inputs::digest(b"good");
        fs::write(dir.join(key(&src).unwrap()), &digest).unwrap();
        let archive = dir.join(format!("{digest}.tar"));
        fs::write(&archive, "wrong").unwrap();
        assert!(bundle(tmp.path(), &src).is_err());
        fs::write(archive, "good").unwrap();
        assert_eq!(bundle(tmp.path(), &src).unwrap(), b"good");
        src.files.insert("Cargo.lock".into(), "changed".into());
        assert!(bundle(tmp.path(), &src).is_err());
    }
}
