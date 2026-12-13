//! Provision a Linux workspace dependency tree without running lifecycle hooks.
use crate::{compiler::pins, inputs, source::Source};
use anyhow::{Context, Result, ensure};
use flate2::{Compression, write::GzEncoder};
use std::{
    fs,
    io::{BufWriter, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
};

pub const NODE: &str = include_str!("node-inputs.txt");
pub(crate) const BUN: &str = "88c398ee13212e8b189119a2bddc7d240ae4f1252c1d0ae2ac1fd44c921fdcb1 https://registry.npmjs.org/@oven/bun-darwin-aarch64/-/bun-darwin-aarch64-1.4.5.tgz";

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
fn bin_targets(package: &Path, data: &[u8]) -> Result<Vec<std::path::PathBuf>> {
    use serde_json::Value;
    use std::path::Component;
    let manifest: Value = serde_json::from_slice(data)?;
    let Some(bin) = manifest.get("bin") else {
        return Ok(vec![]);
    };
    let targets: Vec<_> = match bin {
        Value::String(_) => vec![bin],
        Value::Object(map) => map.values().collect(),
        _ => anyhow::bail!("invalid package bin"),
    };
    targets
        .into_iter()
        .map(|value| {
            let path = Path::new(value.as_str().context("expected a bin path")?);
            let mut target = std::path::PathBuf::new();
            for part in path.components() {
                match part {
                    Component::CurDir => {}
                    Component::Normal(name) if name != "node_modules" => target.push(name),
                    _ => anyhow::bail!("invalid bin target {}", path.display()),
                }
            }
            ensure!(!target.as_os_str().is_empty(), "empty bin target");
            Ok(package.parent().unwrap().join(target))
        })
        .collect()
}

fn recipe(src: &Source, project: Option<&Path>) -> Result<String> {
    let mut selected = std::collections::BTreeMap::new();
    let mut bins = std::collections::BTreeSet::new();
    for executables in [false, true] {
        for item in tar::Archive::new(src.tar.as_slice()).entries()? {
            let mut item = item?;
            let path = item.path()?.into_owned();
            if executables {
                if !bins.remove(&path) {
                    continue;
                }
            } else if path != Path::new("bun.lock") && !path.ends_with("package.json") {
                continue;
            }
            ensure!(
                item.header().entry_type().is_file() && !path.iter().any(|c| c == "node_modules"),
                "invalid package input {}",
                path.display()
            );
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut item, &mut data)?;
            if !executables && path.ends_with("package.json") {
                bins.extend(
                    bin_targets(&path, &data)
                        .with_context(|| format!("read {}", path.display()))?,
                );
            }
            let mode = item.header().mode()? & 0o777;
            if let Some(root) = project {
                ensure!(
                    path.components()
                        .all(|c| matches!(c, std::path::Component::Normal(_))),
                    "unsafe package path"
                );
                let dest = root.join(&path);
                fs::create_dir_all(dest.parent().unwrap())?;
                fs::write(&dest, &data)?;
                fs::set_permissions(dest, fs::Permissions::from_mode(mode))?;
            }
            selected.insert(path, (mode, inputs::digest(&data)));
        }
    }
    ensure!(bins.is_empty(), "missing workspace executable {bins:?}");
    ensure!(
        selected.contains_key(Path::new("bun.lock")),
        "missing bun.lock"
    );
    Ok(inputs::digest(&serde_json::to_vec(&(
        "modules-v3",
        BUN,
        INSTALL,
        selected,
    ))?))
}

fn key(src: &Source) -> Result<String> {
    recipe(src, None)
}

pub fn stage(root: &Path, src: &Source, tmp: &Path) -> Result<()> {
    let project = tmp.join("work");
    fs::create_dir(&project)?;
    let key = recipe(src, Some(&project))?;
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
    fn workspace_bins_are_confined_to_their_package() {
        let file = Path::new("tools/package.json");
        for json in [r#"{"bin":"./cli.js"}"#, r#"{"bin":{"tool":"cli.js"}}"#] {
            assert_eq!(
                bin_targets(file, json.as_bytes()).unwrap(),
                vec![Path::new("tools/cli.js")]
            );
        }
        for path in [
            "",
            "./",
            "../escape",
            "/absolute",
            "node_modules/fake",
            "./bin/../../escape",
        ] {
            let data = serde_json::to_vec(&serde_json::json!({"bin":path})).unwrap();
            assert!(bin_targets(file, &data).is_err());
        }
    }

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
                header.set_mode(0o644);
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
        let original = key(&snapshot("lock", "{}", "a")).unwrap();
        assert_eq!(original, key(&snapshot("lock", "{}", "b")).unwrap());
        assert_ne!(
            original,
            key(&snapshot("lock", r#"{"version":"1"}"#, "a")).unwrap()
        );
        assert_ne!(original, key(&snapshot("new", "{}", "a")).unwrap());
    }

    #[test]
    fn workspace_bin_materialization_and_recipe() {
        fn snapshot(target: Option<(&str, u32)>) -> Source {
            let mut archive = tar::Builder::new(Vec::new());
            let files = [
                ("package.json", r#"{"bin":{"tool":"./tool.js"}}"#, 0o644),
                ("bun.lock", "lock", 0o644),
            ];
            for (path, data, mode) in files
                .into_iter()
                .chain(target.map(|(data, mode)| ("tool.js", data, mode)))
            {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(mode);
                archive
                    .append_data(&mut header, path, data.as_bytes())
                    .unwrap();
            }
            Source {
                tar: archive.into_inner().unwrap(),
                revision: "test".into(),
                files: Default::default(),
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let original = snapshot(Some(("one", 0o755)));
        let staged = recipe(&original, Some(tmp.path())).unwrap();
        assert_eq!(key(&original).unwrap(), staged);
        let tool = tmp.path().join("tool.js");
        assert_eq!(fs::read_to_string(&tool).unwrap(), "one");
        assert_eq!(tool.metadata().unwrap().permissions().mode() & 0o777, 0o755);
        for changed in [("one", 0o644), ("two", 0o755)] {
            assert_ne!(key(&snapshot(Some(changed))).unwrap(), staged);
        }
        assert!(
            key(&snapshot(None))
                .unwrap_err()
                .to_string()
                .contains("missing workspace executable")
        );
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
