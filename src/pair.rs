//! A fresh Mac can download one signed build and offer a public key. The
//! controller operator must confirm the code from that exact TLS session.
use crate::{inputs, link, plan, qualification, remote::Remote, runner, transport::Identity, wire};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::fd::AsRawFd,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const LIFETIME: Duration = Duration::from_secs(600);
const LABEL: &[u8] = b"EXPORTER-Grove-pair-v1";

fn active(end: Instant) -> Result<()> {
    ensure!(!runner::STOP.load(Ordering::Relaxed), "pairing interrupted");
    ensure!(Instant::now() < end, "pairing request expired");
    Ok(())
}

fn accept(listener: &TcpListener, end: Instant) -> Result<TcpStream> {
    loop {
        active(end)?;
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false)?;
                return Ok(socket);
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn confirm(peer: &impl AsRawFd, expected: &str, end: Instant) -> Result<()> {
    eprintln!("Enter the pairing code displayed on the worker, or press Return to reject");
    let mut code = Vec::new();
    let mut input = [
        libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: peer.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    // Read only one bounded line. A partial pipe or idle terminal must not
    // outlive the invitation or suppress signal handling.
    while code.len() <= expected.len() {
        active(end)?;
        // SAFETY: input is two initialized pollfds and byte has one writable byte.
        let n = unsafe { libc::poll(input.as_mut_ptr(), 2, 100) };
        if n == 0 {
            continue;
        }
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e.into());
        }
        // No more worker data is expected until approval.
        ensure!(input[1].revents == 0, "worker left confirmation");
        let mut byte = 0u8;
        if unsafe { libc::read(0, (&mut byte as *mut u8).cast(), 1) } != 1 {
            bail!("confirmation closed")
        }
        if byte == b'\n' {
            active(end)?;
            ensure!(code == expected.as_bytes(), "pairing code mismatch");
            return Ok(());
        }
        code.push(byte);
    }
    bail!("invalid confirmation")
}

fn command(
    addr: SocketAddr,
    name: &str,
    request: &str,
    identity: &Identity,
    binary: &[u8],
) -> Result<String> {
    qualification::valid_name(name)?;
    let pin = identity.curl_pin()?;
    let digest = inputs::digest(binary);
    let controller = STANDARD.encode(&identity.certificate);
    // Every interpolated field has a restricted alphabet. No environment
    // variables, repository names or peer-supplied text enter the command.
    Ok(format!(
        r#"(set -eu; umask 077; d=$(/usr/bin/mktemp -d "$HOME/.grove-download.XXXXXXXX"); trap 'if [ -d "$d" ]; then /bin/rm -f "$d/grove"; /bin/rmdir "$d"; fi' EXIT; trap 'exit 1' HUP INT TERM; cd "$d"; /usr/bin/curl -q -kfSs --noproxy '*' --http1.1 --proto '=https' --max-time 90 --max-filesize {size} --pinnedpubkey 'sha256//{pin}' -o grove 'https://{addr}/{request}'; echo '{digest}  grove' | /usr/bin/shasum -a 256 -c -; /usr/bin/codesign --verify ./grove; /bin/chmod 700 ./grove; ./grove pair '{addr}' {name} {request} '{controller}')"#,
        size = binary.len()
    ))
}

fn download(
    identity: &Identity,
    socket: TcpStream,
    request: &str,
    binary: &[u8],
    end: Instant,
) -> Result<()> {
    let mut stream = identity.download(socket)?;
    stream
        .sock
        .until(end.min(Instant::now() + Duration::from_secs(10)), true);
    let mut header = Vec::new();
    let mut byte = [0];
    while !header.ends_with(b"\r\n\r\n") {
        ensure!(header.len() < 4096, "oversized download request");
        stream.read_exact(&mut byte)?;
        header.push(byte[0]);
    }
    ensure!(
        header.starts_with(format!("GET /{request} HTTP/1.1\r\n").as_bytes()),
        "wrong pairing request"
    );
    stream
        .sock
        .until(end.min(Instant::now() + Duration::from_secs(90)), true);
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        binary.len()
    )?;
    stream.write_all(binary)?;
    stream.conn.send_close_notify();
    stream.flush()?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    request: String,
    name: String,
    build: String,
    os: String,
    cpus: usize,
    memory: u64,
    free: u64,
}

fn inspect(home: &Path, request: String, name: String) -> Result<Offer> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(home.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: statvfs initializes the supplied struct on success.
    ensure!(
        unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } == 0,
        "cannot inspect free space"
    );
    let stat = unsafe { stat.assume_init() };
    let free = u64::from(stat.f_bavail).saturating_mul(stat.f_frsize);
    fn value(name: &std::ffi::CStr) -> Result<Vec<u8>> {
        let mut data = vec![0u8; 128];
        let mut size = data.len();
        // SAFETY: read-only sysctl with a buffer of the specified length.
        ensure!(
            unsafe {
                libc::sysctlbyname(
                    name.as_ptr(),
                    data.as_mut_ptr().cast(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            } == 0,
            "cannot inspect host"
        );
        data.truncate(size);
        Ok(data)
    }
    let os = String::from_utf8(value(c"kern.osproductversion")?)?
        .trim_end_matches('\0')
        .to_owned();
    let memory = u64::from_ne_bytes(
        value(c"hw.memsize")?
            .try_into()
            .ok()
            .context("invalid memory size")?,
    );
    let cpus = std::thread::available_parallelism()?.get();
    ensure!(
        cfg!(all(target_os = "macos", target_arch = "aarch64"))
            && value(c"kern.hv_support")?.first() == Some(&1),
        "requires Apple Silicon virtualization"
    );
    ensure!(
        memory >= 14 << 30 && cpus >= 6,
        "compiler guest needs 6 CPUs and 14 GiB"
    );
    ensure!(free >= 2 << 30, "less than 2 GiB available for guest files");
    Ok(Offer {
        request,
        name,
        build: link::build_digest()?,
        os,
        cpus,
        memory,
        free,
    })
}

fn context(offer: &Offer, controller: &[u8], worker: &[u8]) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        offer,
        inputs::digest(controller),
        inputs::digest(worker),
    ))?)
}

pub fn add(
    root: &Path,
    db: &Connection,
    name: &str,
    addr: SocketAddr,
    graph: &[plan::Node],
) -> Result<Remote> {
    qualification::valid_name(name)?;
    ensure!(
        !addr.ip().is_unspecified() && !addr.ip().is_multicast(),
        "specify the coordinator's reachable IP"
    );
    let identity = link::keys(root)?;
    let binary = fs::read(std::env::current_exe()?)?;
    let mut nonce = [0; 32];
    fs::File::open("/dev/urandom")?.read_exact(&mut nonce)?;
    let request = inputs::digest(&nonce);
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    let end = Instant::now() + LIFETIME;
    eprintln!(
        "Paste on {name} within ten minutes\n{}",
        command(listener.local_addr()?, name, &request, &identity, &binary)?
    );
    download(&identity, accept(&listener, end)?, &request, &binary, end)?;
    let mut socket = accept(&listener, end)?;
    drop(listener);
    // Only the bounded public DER proposal precedes mutual authentication.
    let mut prefix = [0; 2];
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let start = Instant::now();
    socket.read_exact(&mut prefix)?;
    let size = u16::from_be_bytes(prefix) as usize;
    ensure!((1..=4096).contains(&size), "bad certificate length");
    let mut pin = vec![0; size];
    let mut offset = 0;
    while offset < size {
        active(end.min(start + Duration::from_secs(10)))?;
        let n = socket.read(&mut pin[offset..])?;
        ensure!(n > 0, "incomplete worker certificate");
        offset += n;
    }
    ensure!(
        pin != identity.certificate,
        "worker requires a different identity"
    );
    let mut stream = identity.accept(socket, &pin)?;
    let offer: Offer = wire::receive_bounded(&mut stream, 4096)?;
    ensure!(
        offer.name == name && offer.request == request && offer.build == inputs::digest(&binary),
        "incorrect pairing request or build"
    );
    ensure!(
        offer.os.len() <= 32 && offer.os.bytes().all(|c| c.is_ascii_digit() || c == b'.'),
        "invalid OS version"
    );
    let binding = context(&offer, &identity.certificate, &pin)?;
    let code = stream
        .conn
        .export_keying_material([0; 5], LABEL, Some(&binding))?;
    eprintln!(
        "Candidate {name} macOS {} arm64 CPUs={} RAM={} MiB free={} MiB key={}",
        offer.os,
        offer.cpus,
        offer.memory >> 20,
        offer.free >> 20,
        inputs::digest(&pin)
    );
    confirm(
        &stream.sock,
        &format!(
            "{:010x}",
            code.iter().fold(0u64, |n, b| (n << 8) | *b as u64)
        ),
        end,
    )?;
    active(end)?;
    stream.sock.until(end, true);
    // The confirmed certificate is now the operator's requested pin.
    // Reject name collisions or retired keys before authorizing installation.
    qualification::start(db, name, &pin)?;
    wire::send(&mut stream, &request)?;
    let ready: String = wire::receive_bounded(&mut stream, 128)?;
    ensure!(ready == request, "worker did not acknowledge pairing");
    active(end)?;
    eprintln!("Connected {name}, preparing qualification");
    stream.sock.exchange();
    link::assign(root, pin, stream, Some(graph))
}

fn database(root: &Path, create: bool) -> Result<Connection> {
    ensure!(
        root.metadata()?.mode() & 0o077 == 0,
        "GROVE_HOME must be private for pairing"
    );
    let mut flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE;
    if create {
        flags |= rusqlite::OpenFlags::SQLITE_OPEN_CREATE;
    }
    Ok(Connection::open_with_flags(root.join("keys.db"), flags)?)
}

// A transaction rolled back before creating either table leaves an
// uninitialized database. Any existing schema must contain a real key.
fn candidate(db: &Connection, pin: &[u8]) -> Result<Option<Identity>> {
    if Identity::empty(db)? {
        return Ok(None);
    }
    // A manual identity can owe a receipt after the VM and lease have
    // disappeared. Pinning it would permanently strand the old controller.
    ensure!(
        paired(db)?,
        "manual or incomplete keys.db, use a fresh GROVE_HOME for pairing"
    );
    check_controller(db, pin)?;
    Ok(Some(
        Identity::existing(db)?.context("missing existing identity")?,
    ))
}

fn available(root: &Path) -> Result<()> {
    ensure!(
        !fs::read_dir(root)?.any(|entry| entry.map_or(true, |entry| entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(b"provision-"))),
        "recover provisioning state before pairing"
    );
    for name in ["lease", "attempt", "provision.lease"] {
        ensure!(
            !runner::present(&root.join(name))?,
            "recover outstanding worker state with the original coordinator before pairing"
        );
    }
    Ok(())
}

pub fn controller(root: &Path) -> Result<Vec<u8>> {
    let db =
        database(root, false).context("no paired controller, supply its public certificate")?;
    db.query_row(
        "SELECT certificate FROM paired_controller WHERE singleton=1",
        [],
        |r| r.get(0),
    )
    .context("no paired controller, supply its public certificate")
}

pub fn join(
    root: &Path,
    address: SocketAddr,
    name: String,
    request: String,
    controller: String,
) -> Result<()> {
    qualification::valid_name(&name)?;
    ensure!(
        request.len() == 64 && request.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid pairing request"
    );
    let pin = STANDARD.decode(controller)?;
    crate::transport::roots(&pin)?;
    ensure!(
        root.is_absolute(),
        "pairing requires an absolute GROVE_HOME"
    );
    let download = std::env::current_exe()?.canonicalize()?;
    let scratch = download.parent().context("missing download folder")?;
    let home = std::path::PathBuf::from(std::env::var_os("HOME").context("missing HOME")?)
        .canonicalize()?;
    let suffix = scratch
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix(".grove-download."))
        .context("unexpected download directory")?;
    ensure!(
        scratch.parent() == Some(home.as_path())
            && suffix.len() == 8
            && suffix.bytes().all(|c| c.is_ascii_alphanumeric())
            && download == scratch.join("grove")
            && scratch.metadata()?.mode() & 0o077 == 0,
        "invalid download location"
    );
    let parent = root.parent().context("invalid GROVE_HOME")?;
    let offer = inspect(if root.exists() { root } else { parent }, request, name)?;
    let held = if runner::present(root)? {
        ensure!(
            root.metadata()?.mode() & 0o077 == 0,
            "GROVE_HOME must be private for pairing"
        );
        Some(runner::lock(&root.join("slot.lock"))?)
    } else {
        None
    };
    let previous = if held.is_some() {
        available(root)?;
        if runner::present(&root.join("keys.db"))? {
            candidate(&database(root, false)?, &pin)?
        } else {
            None
        }
    } else {
        None
    };
    let identity = match previous {
        Some(key) => key,
        None => Identity::new()?,
    };
    ensure!(
        identity.certificate != pin,
        "separate coordinator identity required"
    );
    let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(10))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    socket.write_all(&u16::try_from(identity.certificate.len())?.to_be_bytes())?;
    socket.write_all(&identity.certificate)?;
    let mut stream = identity.connect(socket, &pin)?;
    wire::send(&mut stream, &offer)?;
    let binding = context(&offer, &pin, &identity.certificate)?;
    let code = stream
        .conn
        .export_keying_material([0; 5], LABEL, Some(&binding))?;
    eprintln!(
        "Pairing code {:010x} for {} on {}",
        code.iter().fold(0u64, |n, b| (n << 8) | *b as u64),
        offer.name,
        address
    );
    stream.sock.confirmation(Instant::now() + LIFETIME);
    let approved: String = wire::receive_bounded(&mut stream, 128)?;
    ensure!(approved == offer.request, "pairing rejected");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(root)?;
    let root = root.canonicalize()?;
    ensure!(
        root.metadata()?.mode() & 0o077 == 0,
        "GROVE_HOME must be private for pairing"
    );
    let _slot = match held {
        Some(file) => file,
        None => runner::lock(&root.join("slot.lock"))?,
    };
    // A previously absent home may have been created during confirmation.
    available(&root)?;
    let mut db = database(&root, true)?;
    let tx = db.transaction()?;
    if let Some(prior) = candidate(&tx, &pin)? {
        ensure!(
            prior.certificate == identity.certificate,
            "worker identity changed during pairing"
        );
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS paired_controller(singleton INTEGER PRIMARY KEY CHECK(singleton=1),certificate BLOB NOT NULL)")?;
    let saved = identity.persist(&tx)?;
    ensure!(
        saved.certificate == identity.certificate,
        "worker identity changed during pairing"
    );
    tx.execute(
        "INSERT OR IGNORE INTO paired_controller VALUES(1,?)",
        [&pin],
    )?;
    tx.commit()?;
    drop(db);
    // Hard-link the already verified signed executable into its versioned
    // location without an intermediate copy or replacing a user's file.
    let install = root.join(format!("grove-{}", offer.build));
    if !install.try_exists()? {
        fs::hard_link(&download, &install).context("install on same volume as worker home")?;
    }
    ensure!(
        install.symlink_metadata()?.is_file()
            && inputs::digest(&fs::read(&install)?) == offer.build,
        "worker installation mismatch"
    );
    // Launch helpers from the verified installation. Even a whole-group
    // kill during qualification now leaves no download directory.
    std::env::set_current_dir(&root)?;
    fs::remove_file(download.as_path())?;
    fs::remove_dir(scratch)?;
    eprintln!("Installed {}", install.display());
    stream.sock.exchange();
    wire::send(&mut stream, &approved)?;
    link::serve(&root, identity, pin, stream, install)
}

fn paired(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='paired_controller')",
        [],
        |r| r.get(0),
    )?)
}

pub fn check_controller(db: &Connection, cert: &[u8]) -> Result<()> {
    if !paired(db)? {
        return Ok(());
    }
    let stored = db.query_row(
        "SELECT certificate FROM paired_controller WHERE singleton=1",
        [],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    ensure!(
        stored == cert,
        "worker already paired to another controller"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitation_deadline_and_key_binding() -> Result<()> {
        let expired = Instant::now();
        assert!(active(expired).is_err());
        let mut offer = Offer {
            request: "a".repeat(64),
            name: "test-mini".into(),
            build: "b".repeat(64),
            os: "27.2".into(),
            cpus: 8,
            memory: 24 << 30,
            free: 100 << 30,
        };
        let binding = context(&offer, b"controller", b"worker")?;
        assert_ne!(binding, context(&offer, b"other", b"worker")?);
        assert_ne!(binding, context(&offer, b"controller", b"replacement")?);
        offer.request = "c".repeat(64);
        assert_ne!(binding, context(&offer, b"controller", b"worker")?);
        Ok(())
    }

    #[test]
    fn only_empty_rolled_back_schema_can_create_an_identity() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        assert!(controller(dir.path()).is_err());
        assert!(!dir.path().join("keys.db").exists());
        let mut db = database(dir.path(), true)?;
        let tx = db.transaction()?;
        Identity::new()?.persist(&tx)?;
        tx.rollback()?;
        drop(db);
        let db = database(dir.path(), false)?;
        assert!(candidate(&db, b"pin")?.is_none());
        db.execute_batch("CREATE TABLE partial (name TEXT)")?;
        assert!(candidate(&db, b"pin").is_err());
        assert!(Identity::load(&db).is_err());
        Ok(())
    }

    #[test]
    fn never_override_paired_controller() -> Result<()> {
        let db = Connection::open_in_memory()?;
        check_controller(&db, b"manual")?;
        db.execute_batch(
            "CREATE TABLE paired_controller(singleton INTEGER PRIMARY KEY,certificate BLOB)",
        )?;
        assert!(check_controller(&db, b"unclaimed").is_err());
        db.execute("INSERT INTO paired_controller VALUES(1,?)", [b"first"])?;
        check_controller(&db, b"first")?;
        assert!(check_controller(&db, b"second").is_err());
        Ok(())
    }
}
