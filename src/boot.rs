use crate::inputs;
use anyhow::{Result, ensure};
use flate2::read::GzDecoder;
use std::{
    fs,
    io::{BufWriter, Read, Write},
    path::Path,
};

// A Linux newc archive consists of four-byte aligned records. Append to
// Alpine's compressed initramfs, keeping source paths inside the guest.
struct Archive<W: Write>(W);
impl<W: Write> Archive<W> {
    fn pad(&mut self, n: usize) -> Result<()> {
        self.0.write_all(&[0; 3][..(4 - n % 4) % 4])?;
        Ok(())
    }
    fn file(&mut self, name: &str, data: &[u8], mode: u32) -> Result<()> {
        self.0.write_all(b"070701")?;
        for v in [
            0,
            mode,
            0,
            0,
            1,
            0,
            data.len().try_into()?,
            0,
            0,
            0,
            0,
            (name.len() + 1).try_into()?,
            0,
        ] {
            write!(self.0, "{v:08x}")?;
        }
        self.0.write_all(name.as_bytes())?;
        self.0.write_all(&[0])?;
        self.pad(111 + name.len())?;
        self.0.write_all(data)?;
        self.pad(data.len())
    }
}

pub fn prepare(
    inputs: &inputs::Store,
    dir: &Path,
    job: &crate::runner::Attempt<'_>,
    nonce: &str,
    stopped: &dyn Fn() -> bool,
) -> Result<()> {
    let (source, script, bun, bundles) = (job.source, job.script, job.bun, job.bundles);
    let check = || -> Result<()> {
        ensure!(!stopped(), "guest preparation interrupted");
        Ok(())
    };
    check()?;
    let image = inputs::read(inputs, "kernel")?;
    ensure!(
        &image[4..8] == b"zimg" && &image[24..28] == b"gzip",
        "unexpected kernel"
    );
    let offset = u32::from_le_bytes(image[8..12].try_into()?) as usize;
    let mut raw = Vec::new();
    GzDecoder::new(&image[offset..]).read_to_end(&mut raw)?;
    ensure!(raw.get(56..60) == Some(b"ARMd"), "invalid kernel image");
    fs::write(dir.join("Image"), raw)?;
    let mut init = Archive(BufWriter::new(fs::File::create(dir.join("ramdisk"))?));
    check()?;
    let base = inputs::read(inputs, "base")?;
    init.0.write_all(&base)?;
    init.pad(base.len())?;
    check()?;
    if let Some((revision, pack)) = bundles.git {
        init.file("snapshot.pack", pack, 0o100400)?;
        init.file("revision", revision.as_bytes(), 0o100400)?;
    }
    check()?;
    if let Some(data) = bundles.modules {
        init.file("modules.tgz", data, 0o100400)?;
        for (name, hash, _) in crate::compiler::pins(crate::javascript::NODE) {
            check()?;
            let bytes = inputs.bytes(&format!("js/{name}"))?;
            ensure!(inputs::digest(&bytes) == hash, "corrupt Node input {name}");
            init.file(&format!("node-{name}"), &bytes, 0o100400)?;
        }
    }
    check()?;
    if let Some(data) = bundles.vendor {
        init.file("vendor.tar", data, 0o100400)?;
        for (name, hash, _) in crate::compiler::pins(crate::compiler::GUEST) {
            check()?;
            let bytes = inputs.bytes(&format!("rust/{name}"))?;
            ensure!(
                inputs::digest(&bytes) == hash,
                "corrupt compiler input {name}"
            );
            init.file(name, &bytes, 0o100400)?;
        }
    }
    if bun || bundles.vendor.is_some() {
        for (package, path, dest) in [
            ("bun", "package/bin/bun", "grove-bun"),
            (
                "cpp",
                "usr/lib/libstdc++.so.6.0.33",
                "usr/lib/libstdc++.so.6",
            ),
            ("gcc", "usr/lib/libgcc_s.so.1", "usr/lib/libgcc_s.so.1"),
        ] {
            if package == "bun" && !bun {
                continue;
            }
            init.file(dest, &inputs::member(inputs, package, path)?, 0o100755)?;
        }
    }
    check()?;
    let start = include_str!("guest.sh").replace("@RESULT@", nonce);
    init.file("grove-init", start.as_bytes(), 0o100755)?;
    init.file("grove-job", script.as_bytes(), 0o100600)?;
    init.file("source.tar", source, 0o100400)?;
    init.file("TRAILER!!!", b"", 0)?;
    init.0.flush()?;
    Ok(())
}
