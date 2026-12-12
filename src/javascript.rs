//! Provision a Linux workspace dependency tree without running lifecycle hooks.
use crate::{compiler::pins, inputs, source::Source};
use anyhow::{Result, ensure};
use flate2::{Compression, write::GzEncoder};
use std::{
    fs,
    io::{BufWriter, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
};

pub const NODE: &str = include_str!("node-inputs.txt");
const BUN: &str = "88c398ee13212e8b189119a2bddc7d240ae4f1252c1d0ae2ac1fd44c921fdcb1 https://registry.npmjs.org/@oven/bun-darwin-aarch64/-/bun-darwin-aarch64-1.4.5.tgz";

const INSTALL: &[&str] = &[
    "install",
    "--ignore-scripts",
    "--no-cache",
    "--os=linux",
    "--cpu=arm64",
    "--libc=musl",
    "--frozen-lockfile",
];
// Bun links local workspace binaries only if their targets exist at install time.
fn manifest(path: &str) -> bool {
    matches!(
        path,
        "package.json" | "bun.lock" | "tooling/cli.js" | "tooling/check.js" | "create/index.js"
    ) || path.ends_with("/package.json")
}

fn key(src: &Source) -> Result<String> {
    let mut manifests = std::collections::BTreeMap::new();
    for item in tar::Archive::new(src.tar.as_slice()).entries()? {
        let mut item = item?;
        let path = item.path()?.to_string_lossy().into_owned();
        if manifest(&path) {
            ensure!(
                item.header().entry_type().is_file(),
                "invalid manifest {path}"
            );
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut item, &mut data)?;
            manifests.insert(path, inputs::digest(&data));
        }
    }
    ensure!(manifests.contains_key("bun.lock"), "missing bun.lock");
    Ok(inputs::digest(&serde_json::to_vec(&(
        "modules-v2",
        BUN,
        INSTALL,
        manifests,
    ))?))
}

pub fn stage(root: &Path, src: &Source, tmp: &Path) -> Result<()> {
    let key = key(src)?;
    let dir = root.join("inputs/js");
    fs::create_dir_all(&dir)?;
    for (name, hash, url) in pins(NODE).chain(pins(BUN)) {
        inputs::stage(&dir, name, hash, url, tmp)?;
    }
    let bun = tmp.join("bun");
    let archive = dir.join(pins(BUN).next().unwrap().0);
    ensure!(
        crate::provision::run(
            Command::new("/usr/bin/tar")
                .args(["-xOf"])
                .arg(archive)
                .arg("package/bin/bun")
                .stdout(fs::File::create_new(&bun)?)
        )?
        .success(),
        "extract host Bun"
    );
    fs::set_permissions(&bun, fs::Permissions::from_mode(0o700))?;
    let project = tmp.join("work");
    fs::create_dir(&project)?;
    // Isolate package resolution from checkout settings and project hooks.
    for item in tar::Archive::new(src.tar.as_slice()).entries()? {
        let mut item = item?;
        let path = item.path()?.into_owned();
        if manifest(&path.to_string_lossy()) {
            ensure!(
                !path.iter().any(|c| c == "node_modules") && item.unpack_in(&project)?,
                "invalid manifest"
            );
        }
    }
    let status = crate::provision::run(
        Command::new(bun)
            .current_dir(&project)
            .env_clear()
            .env("HOME", tmp)
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", tmp)
            .args(INSTALL),
    )?;
    ensure!(status.success(), "install frozen Bun dependencies");
    let file = tmp.join("modules.tgz");
    pack(&project, &file)?;
    let digest = inputs::publish(&file, &dir, &key)?;
    println!("staged workspace={key} modules={digest}");
    Ok(())
}

fn pack(project: &Path, file: &Path) -> Result<()> {
    let mut tar = tar::Builder::new(GzEncoder::new(
        BufWriter::new(fs::File::create_new(file)?),
        Compression::fast(),
    ));
    tar.mode(tar::HeaderMode::Deterministic);
    tar.follow_symlinks(false);
    let mut dirs = vec![project.to_owned()];
    while let Some(dir) = dirs.pop() {
        crate::provision::active()?;
        let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|x| x.file_name());
        for entry in entries {
            let path = entry.path();
            let ty = entry.file_type()?;
            let relative = path.strip_prefix(project)?;
            if ty.is_dir() {
                dirs.push(path);
                continue;
            }
            if !relative.iter().any(|c| c == "node_modules") {
                continue;
            }
            if ty.is_symlink() {
                let link = fs::read_link(&path)?;
                ensure!(
                    link.is_relative() && path.canonicalize()?.starts_with(project),
                    "invalid link {}",
                    relative.display()
                );
            } else {
                ensure!(ty.is_file(), "invalid dependency");
            }
            tar.append_path_with_name(&path, relative)?;
        }
    }
    tar.into_inner()?.finish()?.flush()?;
    Ok(())
}

pub fn bundle(root: &Path, src: &Source) -> Result<Vec<u8>> {
    let dir = root.join("inputs/js");
    inputs::bundle(&dir, &key(src)?, "JS dependencies", "rust-js-types")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    #[test]
    fn identity_covers_each_manifest_and_lock_but_ignores_edits_to_source() {
        fn snapshot(lock: &str, package: &str, source: &str) -> Source {
            let mut archive = tar::Builder::new(Vec::new());
            for (path, content) in [
                ("package.json", "{}"),
                ("bun.lock", lock),
                ("example/package.json", package),
                ("example/main.ts", source),
            ] {
                let mut header = tar::Header::new_gnu();
                header.set_size(content.len() as u64);
                archive
                    .append_data(&mut header, path, content.as_bytes())
                    .unwrap();
            }
            Source {
                revision: "abc".into(),
                files: Default::default(),
                tar: archive.into_inner().unwrap(),
            }
        }
        let original = key(&snapshot("lock", "pkg", "a")).unwrap();
        assert_eq!(original, key(&snapshot("lock", "pkg", "b")).unwrap());
        assert_ne!(original, key(&snapshot("lock", "other", "a")).unwrap());
        assert_ne!(original, key(&snapshot("new", "pkg", "a")).unwrap());
    }

    #[test]
    fn only_stage_relative_links_within_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("src");
        let modules = project.join("node_modules");
        fs::create_dir_all(&modules).unwrap();
        let package = project.join("std");
        fs::create_dir(&package).unwrap();
        fs::write(package.join("package.json"), "{}").unwrap();
        symlink("../std", modules.join("std")).unwrap();
        pack(&project, &root.join("valid.tgz")).unwrap();
        let compressed = fs::File::open(root.join("valid.tgz")).unwrap();
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(compressed));
        let mut entries = tar.entries().unwrap();
        let first = entries.next().unwrap().unwrap();
        assert_eq!(
            first.path().unwrap().as_ref(),
            Path::new("node_modules/std")
        );
        assert_eq!(
            first.link_name().unwrap().unwrap().as_ref(),
            Path::new("../std")
        );
        assert!(entries.next().is_none());
        symlink("../..", modules.join("outside")).unwrap();
        assert!(pack(&project, &root.join("outside.tgz")).is_err());
        fs::remove_file(modules.join("outside")).unwrap();
        symlink(&package, modules.join("absolute")).unwrap();
        assert!(pack(&project, &root.join("absolute.tgz")).is_err());
    }
}
