//! Authoritative, content-pinned boot and toolchain inputs. No job writes here.
use anyhow::{Context, Result, ensure};
use flate2::read::MultiGzDecoder;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

pub const BUN: &str = "1.4.5";
pub const INPUTS: &[(&str, &str, &str)] = &[
    (
        "kernel",
        "ebf299aa6829b15166008db24b076ac0a8b3e778c72ed66be488742aaf05d741",
        "https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/aarch64/netboot/vmlinuz-virt",
    ),
    (
        "base",
        "0f7da92ca19e6b87b8f0a250e3ce84cc8335c16b2369b18d96f68cc486d638b8",
        "https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/aarch64/netboot/initramfs-virt",
    ),
    (
        "bun",
        "757b29290cccdd98b0ddf66f765f7371b8696c00cf450b982b35fe004dc82069",
        "https://registry.npmjs.org/@oven/bun-linux-aarch64-musl/-/bun-linux-aarch64-musl-1.4.5.tgz",
    ),
    (
        "gcc",
        "ba1835eec3ad8a120efd3d5020e561d53553a0513763a08f509e3ce6d4baa9ca",
        "https://dl-cdn.alpinelinux.org/alpine/v3.22/main/aarch64/libgcc-14.2.0-r6.apk",
    ),
    (
        "cpp",
        "0d2f054057a4f932e985a129eccb79908b40964185139a0a609aed3032aba064",
        "https://dl-cdn.alpinelinux.org/alpine/v3.22/main/aarch64/libstdc++-14.2.0-r6.apk",
    ),
];
pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn install(dir: &Path, tmp: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    for &(name, hash, url) in INPUTS {
        stage(dir, name, hash, url, tmp)?;
    }
    Ok(())
}
pub fn stage(dir: &Path, name: &str, hash: &str, url: &str, tmp: &Path) -> Result<()> {
    crate::provision::active()?;
    let path = dir.join(name);
    if !path.exists() {
        eprintln!("Staging {name}");
        let tmp = tmp.join("download.part");
        let status = crate::provision::run(
            Command::new("/usr/bin/curl")
                .args([
                    "-q",
                    "-fsSL",
                    "--proto",
                    "=https",
                    "--max-time",
                    "180",
                    "--retry",
                    "2",
                    "-o",
                ])
                .arg(&tmp)
                .arg(url),
        )?;
        ensure!(status.success(), "download failed for {name}");
        ensure!(
            digest(&fs::read(&tmp)?) == hash,
            "digest mismatch for {name}, refusing changed upstream"
        );
        fs::rename(tmp, &path)?;
    }
    ensure!(digest(&fs::read(path)?) == hash, "bad checksum for {name}");
    Ok(())
}
pub enum Store {
    Disk(std::path::PathBuf),
    Memory(std::collections::BTreeMap<String, Vec<u8>>),
}
impl Store {
    pub fn contains(&self, name: &str) -> bool {
        match self {
            Self::Disk(dir) => dir.join(name).is_file(),
            Self::Memory(files) => files.contains_key(name),
        }
    }
    pub fn bytes(&self, name: &str) -> Result<std::borrow::Cow<'_, [u8]>> {
        Ok(match self {
            Self::Disk(dir) => std::borrow::Cow::Owned(fs::read(dir.join(name))?),
            Self::Memory(files) => {
                std::borrow::Cow::Borrowed(files.get(name).context("missing assigned input")?)
            }
        })
    }
}
pub fn read(dir: &Store, name: &str) -> Result<Vec<u8>> {
    let (_, hash, _) = INPUTS
        .iter()
        .find(|v| v.0 == name)
        .context("unknown input")?;
    let data = dir
        .bytes(name)
        .with_context(|| format!("missing {name}, run grove dev"))?;
    ensure!(digest(&data) == *hash, "bad checksum for {name}");
    Ok(data.into_owned())
}
pub fn member(dir: &Store, name: &str, path: &str) -> Result<Vec<u8>> {
    let input = read(dir, name)?;
    let mut tar = tar::Archive::new(MultiGzDecoder::new(&input[..]));
    tar.set_ignore_zeros(true);
    for entry in tar.entries()? {
        let mut entry = entry?;
        if entry.path()?.as_ref() == Path::new(path) {
            let mut out = vec![];
            std::io::Read::read_to_end(&mut entry, &mut out)?;
            return Ok(out);
        }
    }
    anyhow::bail!("{name} lacks {path}")
}

// Publish the archive and its verification metadata in a single rename.
// A restage of the same recipe replaces exactly one file. A crash before
// the rename leaves only the journaled staging workspace to recover.
pub fn publish(file: &Path, dir: &Path, key: &str) -> Result<String> {
    use std::io::Write;
    let hash = digest(&fs::read(file)?);
    let mut output = fs::OpenOptions::new().append(true).open(file)?;
    write!(output, "{key}{hash}")?;
    output.sync_all()?;
    crate::provision::active()?;
    fs::rename(file, dir.join(format!("{key}.bundle")))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(hash)
}

pub fn bundle(dir: &Path, key: &str, name: &str, hint: &str) -> Result<Vec<u8>> {
    let mut bytes = fs::read(dir.join(format!("{key}.bundle")))
        .with_context(|| format!("missing {name}, run grove stage {hint}"))?;
    ensure!(bytes.len() > 128, "corrupt {name}");
    let len = bytes.len() - 128;
    ensure!(
        &bytes[len..len + 64] == key.as_bytes()
            && bytes[len + 64..] == *digest(&bytes[..len]).as_bytes(),
        "corrupt {name}"
    );
    bytes.truncate(len);
    Ok(bytes)
}

// An offline preflight for the local Mac integration harness. Run alone
// because source capture resolves the fixture repository relative to cwd.
#[test]
#[ignore = "requires a staged Mac installation"]
fn staged_installation() -> Result<()> {
    use crate::{compiler, javascript, source::Source};
    let root = std::path::PathBuf::from(std::env::var("GROVE_HOME")?).canonicalize()?;
    let dir = root.join("inputs");
    let store = Store::Disk(dir.clone());
    for (name, _, _) in INPUTS {
        read(&store, name)?;
    }
    if let Ok(fixture) = std::env::var("GROVE_TEST_FIXTURE") {
        std::env::set_current_dir(fixture)?;
        let src = Source::capture(true, None, Some(&std::env::var("GROVE_TEST_REVISION")?))?;
        for (subdir, pins) in [
            ("rust", compiler::GUEST),
            ("rust", include_str!("vendor-inputs.txt")),
            ("js", javascript::NODE),
            ("js", javascript::BUN),
        ] {
            for (name, hash, _) in compiler::pins(pins) {
                ensure!(
                    digest(&fs::read(dir.join(subdir).join(name))?) == hash,
                    "invalid staged {name}"
                );
            }
        }
        println!("Cargo {}", digest(&compiler::bundle(&root, &src)?));
        println!("JavaScript {}", digest(&javascript::bundle(&root, &src)?));
    }
    println!("Verified staged installation");
    Ok(())
}
