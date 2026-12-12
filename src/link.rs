//! Explicit single-session transport. Each side supplies the public certificate
//! of its expected peer out of band. Only the coordinator listens.
use crate::{
    inputs,
    remote::{self, Remote},
    runner::{self, Runner},
    transport::Identity,
    wire,
};
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use std::{
    io::Write,
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

pub fn keys(root: &Path) -> Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    ensure!(
        root.metadata()?.mode() & 0o077 == 0,
        "GROVE_HOME must be private for pairing"
    );
    let db = Connection::open(root.join("keys.db"))?;
    Identity::load(&db)
}
pub fn export(root: &Path) -> Result<()> {
    use std::io::IsTerminal;
    ensure!(
        !std::io::stdout().is_terminal(),
        "redirect the public certificate to a file"
    );
    let identity = keys(root)?;
    eprintln!(
        "Public certificate SHA256 {}",
        inputs::digest(&identity.certificate)
    );
    std::io::stdout().lock().write_all(&identity.certificate)?;
    Ok(())
}

pub fn peer(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(16384)
        .read_to_end(&mut bytes)?;
    ensure!(
        !bytes.is_empty() && bytes.len() < 16384,
        "expected public DER certificate"
    );
    crate::transport::roots(&bytes).context("invalid public DER certificate")?;
    Ok(bytes)
}

pub fn external_peer(root: &Path, path: &Path) -> Result<Vec<u8>> {
    let pin = peer(path)?;
    ensure!(
        keys(root)?.certificate != pin,
        "worker needs a separate identity"
    );
    Ok(pin)
}

// All file names come from the binary. No remote-supplied path is opened.
fn inventory(bun: bool, rust: bool, js: bool) -> Vec<(String, &'static str)> {
    let mut files = Vec::new();
    for &(name, hash, _) in inputs::INPUTS {
        if matches!(name, "kernel" | "base") || bun || (name != "bun" && rust) {
            files.push((name.into(), hash));
        }
    }
    for (wanted, subdir, pins) in [
        (rust, "rust", crate::compiler::GUEST),
        (js, "js", crate::javascript::NODE),
    ] {
        if wanted {
            files.extend(
                crate::compiler::pins(pins)
                    .map(|(name, hash, _)| (format!("{subdir}/{name}"), hash)),
            );
        }
    }
    files
}

// The trial installs the same signed artifact at both ends. Require
// matching VM code, protocol, guest scripts and pins before sending data.
// This is compatibility detection, not attestation of a trusted operator.
pub fn build_digest() -> Result<String> {
    Ok(inputs::digest(&std::fs::read(std::env::current_exe()?)?))
}

pub fn listen(
    root: &Path,
    address: SocketAddr,
    pin: Vec<u8>,
    plan: Option<&[crate::plan::Node]>,
) -> Result<Remote> {
    let identity = keys(root)?;
    ensure!(
        identity.certificate != pin,
        "worker needs a separate identity"
    );
    let listener = TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    eprintln!(
        "Listening on {} for runner {}",
        listener.local_addr()?,
        inputs::digest(&pin)
    );
    let start = Instant::now();
    let socket = loop {
        ensure!(
            start.elapsed() < Duration::from_secs(90),
            "runner did not connect"
        );
        ensure!(!runner::STOP.load(Ordering::Relaxed), "listener cancelled");
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Err(e) => return Err(e.into()),
        }
    };
    let stream = identity.accept(socket, &pin)?;
    assign(root, pin, stream, plan)
}

// Admit exactly the selected keys on one port in any arrival order.
// Authenticate the entire group before handing out tool or source bytes.
pub fn pool(
    root: &Path,
    address: SocketAddr,
    pins: Vec<Vec<u8>>,
    plan: &[crate::plan::Node],
) -> Result<Vec<Remote>> {
    let identity = keys(root)?;
    let mut unique = std::collections::BTreeSet::new();
    ensure!(
        pins.iter()
            .all(|p| p != &identity.certificate && unique.insert(p)),
        "duplicate or self runner"
    );
    let listener = TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    eprintln!(
        "Listening on {} for {} workers",
        listener.local_addr()?,
        pins.len()
    );
    let mut pending: Vec<_> = pins.iter().enumerate().collect();
    let mut connected = Vec::new();
    let start = Instant::now();
    while !pending.is_empty() {
        ensure!(!runner::STOP.load(Ordering::Relaxed), "pool cancelled");
        ensure!(
            start.elapsed() < Duration::from_secs(40),
            "pool admission timed out"
        );
        match listener.accept() {
            Ok((socket, _)) => {
                let allowed: Vec<_> = pending.iter().map(|(_, cert)| cert.as_slice()).collect();
                let (channel, index) = identity.accept_one_of(socket, &allowed)?;
                let (pos, pin) = pending.remove(index);
                connected.push((pos, pin, channel));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(40))
            }
            Err(e) => return Err(e.into()),
        }
    }
    drop(listener);
    connected.sort_by_key(|(pos, _, _)| *pos);
    let build = build_digest()?;
    for (_, _, stream) in &mut connected {
        stream
            .sock
            .until(Instant::now() + Duration::from_secs(10), true);
        matching_build(stream, &build)?;
    }
    // A slow recipient must not prevent another from beginning its
    // bounded transfer, and no peer is sent data before all builds match.
    std::thread::scope(|scope| {
        let uploads: Vec<_> = connected
            .into_iter()
            .map(|(_, pin, stream)| {
                scope.spawn(move || prepare(root, pin.clone(), stream, Some(plan), true))
            })
            .collect();
        uploads
            .into_iter()
            .map(|upload| {
                upload
                    .join()
                    .map_err(|_| anyhow::anyhow!("input upload panicked"))?
            })
            .collect()
    })
}

fn matching_build(stream: &mut crate::transport::Channel, build: &str) -> Result<()> {
    let version: String = wire::receive_bounded(stream, 128)?;
    ensure!(
        version == build,
        "Grove builds differ, install the same signed binary on both peers"
    );
    Ok(())
}

pub fn assign(
    root: &Path,
    pin: Vec<u8>,
    mut stream: crate::transport::Channel,
    plan: Option<&[crate::plan::Node]>,
) -> Result<Remote> {
    matching_build(&mut stream, &build_digest()?)?;
    prepare(root, pin, stream, plan, false)
}

fn prepare(
    root: &Path,
    pin: Vec<u8>,
    mut stream: crate::transport::Channel,
    plan: Option<&[crate::plan::Node]>,
    pooled: bool,
) -> Result<Remote> {
    stream.sock.transfer();
    let tools = plan.map(|nodes| {
        (
            nodes.iter().any(|n| n.bun),
            nodes.iter().any(|n| n.rust),
            nodes.iter().any(|n| n.javascript),
        )
    });
    wire::send(&mut stream, &(tools, pooled))?;
    let (bun, rust, js) = tools.unwrap_or_default();
    for (name, hash) in tools.into_iter().flat_map(|(b, r, j)| inventory(b, r, j)) {
        let data = std::fs::read(root.join("inputs").join(&name))
            .with_context(|| format!("missing {name}, stage the profile"))?;
        ensure!(inputs::digest(&data) == hash, "corrupt input {name}");
        wire::send(&mut stream, &data.len())?;
        for bytes in data.chunks(256 * 1024) {
            ensure!(
                !runner::STOP.load(Ordering::Relaxed),
                "transfer interrupted"
            );
            stream.write_all(bytes)?;
        }
        stream.flush()?;
    }
    Ok(Remote {
        id: inputs::digest(&pin),
        stream: Mutex::new(stream),
        bun,
        rust,
        javascript: js,
    })
}

// A local attempt and two different controllers can all use the same
// numeric lease. Use the authenticated coordinator fingerprint in the
// worker journal so one cannot reclaim another's attempt.
struct Slot<'a> {
    local: runner::Local<'a>,
    owner: String,
}

impl Runner for Slot<'_> {
    fn id(&self) -> &str {
        self.local.id()
    }
    fn supports(&self, b: bool, r: bool, j: bool) -> bool {
        self.local.supports(b, r, j)
    }
    fn reconcile(&self, pending: Option<&str>) -> Result<()> {
        let key = pending.map(|id| format!("{}-{id}", self.owner));
        self.local.reconcile(key.as_deref())
    }
    fn dispatch(&self, job: runner::Attempt, cancel: &dyn Fn() -> bool) -> runner::Receipt {
        let name = format!("{}-{}", self.owner, job.id);
        let mut receipt = self
            .local
            .dispatch(runner::Attempt { id: &name, ..job }, cancel);
        if receipt.lease == name {
            receipt.lease = job.id.to_owned();
        }
        receipt
    }
}

pub fn worker(root: &Path, address: SocketAddr, peer: Vec<u8>) -> Result<()> {
    let identity = keys(root)?;
    crate::pair::check_controller(&Connection::open(root.join("keys.db"))?, &peer)?;
    ensure!(
        identity.certificate != peer,
        "controller needs a separate identity"
    );
    let socket = TcpStream::connect_timeout(&address, Duration::from_secs(10))
        .context("connect to coordinator")?;

    let stream = identity.connect(socket, &peer)?;
    serve(root, identity, peer, stream, std::env::current_exe()?)
}

pub fn serve(
    root: &Path,
    identity: Identity,
    peer: Vec<u8>,
    mut stream: crate::transport::WorkerChannel,
    executable: std::path::PathBuf,
) -> Result<()> {
    use std::io::Read;
    stream.sock.transfer();
    wire::send(&mut stream, &inputs::digest(&std::fs::read(&executable)?))?;
    // The first peer may connect before the rest of the group.
    let (tools, pooled): (Option<(bool, bool, bool)>, bool) = wire::next(&mut stream, 120)?;
    let mut files = std::collections::BTreeMap::new();
    let mut budget = 1024usize * 1024 * 1024;
    for (name, hash) in tools.into_iter().flat_map(|(b, r, j)| inventory(b, r, j)) {
        let size: usize = wire::receive(&mut stream)?;
        budget = budget.checked_sub(size).context("input budget exceeded")?;
        let mut data = vec![0; size];
        for chunk in data.chunks_mut(256 * 1024) {
            ensure!(
                !runner::STOP.load(Ordering::Relaxed),
                "download interrupted"
            );
            stream.read_exact(chunk)?;
        }
        ensure!(
            inputs::digest(&data) == hash,
            "incorrect worker input {name}"
        );
        files.insert(name, data);
    }
    let slot = Slot {
        local: runner::Local {
            executable,
            root,
            id: inputs::digest(&identity.certificate),
            inputs: inputs::Store::Memory(files),
        },
        owner: inputs::digest(&peer),
    };

    remote::serve(&mut stream, &slot, pooled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_only_reclaims_the_correct_coordinator_and_lease() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let slot = Slot {
            owner: "controller".into(),
            local: runner::Local {
                executable: std::env::current_exe()?,
                root,
                id: "worker".into(),
                inputs: inputs::Store::Memory(Default::default()),
            },
        };
        let journal = root.join("lease");
        let dir = root.join("attempt");
        let image = dir.join("ramdisk");
        std::fs::create_dir(&dir)?;
        std::fs::write(&image, b"owned")?;
        for owner in ["7", "other-7", "controller-8", ""] {
            std::fs::write(&journal, owner)?;
            assert!(slot.reconcile(Some("7")).is_err());
            assert_eq!(std::fs::read_to_string(&journal)?, owner);
            assert_eq!(std::fs::read(&image)?, b"owned");
        }
        std::fs::write(&journal, "controller-7")?;
        assert!(slot.reconcile(None).is_err());
        slot.reconcile(Some("7"))?;
        assert!(!dir.exists() && !journal.exists());
        slot.reconcile(None)
    }
}
