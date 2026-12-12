//! Both sides pin the enrolled peer. No ambient system or public trust roots.
use anyhow::{Context, Result, ensure};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    server::WebPkiClientVerifier,
};
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    sync::Arc,
    time::{Duration, Instant},
};

const NAME: &str = "grove.invalid";
const PROTOCOL: &[u8] = b"grove/1";
pub struct Identity {
    pub certificate: Vec<u8>,
    key: Vec<u8>,
}

impl Identity {
    pub fn empty(db: &rusqlite::Connection) -> Result<bool> {
        Ok(db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master)",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn load(db: &rusqlite::Connection) -> Result<Self> {
        // Never create a replacement key over a partial or pinned identity.
        let tx = db.unchecked_transaction()?;
        let identity = if Self::empty(&tx)? {
            Self::new()?.persist(&tx)?
        } else {
            Self::existing(&tx)?.context("incomplete keys.db")?
        };
        tx.commit()?;
        Ok(identity)
    }

    pub fn existing(db: &rusqlite::Connection) -> Result<Option<Self>> {
        use rusqlite::OptionalExtension;
        Ok(db
            .query_row(
                "SELECT certificate,secret FROM link_identity WHERE singleton=1",
                [],
                |row| {
                    Ok(Self {
                        certificate: row.get(0)?,
                        key: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn persist(&self, db: &rusqlite::Connection) -> Result<Self> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS link_identity (singleton INTEGER PRIMARY KEY CHECK(singleton=1), certificate BLOB NOT NULL, secret BLOB NOT NULL)")?;
        db.execute(
            "INSERT OR IGNORE INTO link_identity VALUES(1,?,?)",
            rusqlite::params![&self.certificate, &self.key],
        )?;
        Self::existing(db)?.context("missing worker identity")
    }

    pub fn new() -> Result<Self> {
        let pair = rcgen::generate_simple_self_signed(vec![NAME.into()])?;
        Ok(Self {
            certificate: pair.cert.der().to_vec(),
            key: pair.signing_key.serialize_der(),
        })
    }

    fn private(&self) -> PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key.clone()).into()
    }

    fn chain(&self) -> Vec<CertificateDer<'static>> {
        vec![self.certificate.clone().into()]
    }

    pub fn curl_pin(&self) -> Result<String> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use rcgen::PublicKeyData;
        use sha2::{Digest, Sha256};
        let pair = rcgen::KeyPair::try_from(self.key.as_slice())?;
        Ok(STANDARD.encode(Sha256::digest(pair.subject_public_key_info())))
    }

    // Only the signed, public executable can be served over this channel.
    // The job protocol always requires an exact client certificate.
    pub fn download(&self, socket: TcpStream) -> Result<Channel> {
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_no_client_auth()
            .with_single_cert(self.chain(), self.private())?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let mut session =
            StreamOwned::new(ServerConnection::new(Arc::new(config))?, configure(socket)?);
        session.conn.complete_io(&mut session.sock)?;
        Ok(session)
    }

    pub fn accept(&self, socket: TcpStream, worker: &[u8]) -> Result<Channel> {
        Ok(self.accept_one_of(socket, &[worker])?.0)
    }

    pub fn accept_one_of(&self, socket: TcpStream, allowed: &[&[u8]]) -> Result<(Channel, usize)> {
        let mut trust = RootCertStore::empty();
        for cert in allowed {
            trust.add(CertificateDer::from(*cert))?;
        }
        let verifier =
            WebPkiClientVerifier::builder_with_provider(trust.into(), provider()).build()?;
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(verifier)
            .with_single_cert(self.chain(), self.private())?;
        config.alpn_protocols = vec![PROTOCOL.into()];
        let mut session =
            StreamOwned::new(ServerConnection::new(Arc::new(config))?, configure(socket)?);
        session.conn.complete_io(&mut session.sock)?;
        let index = allowed
            .iter()
            .position(|pin| verify_peer(&session.conn, pin).is_ok())
            .context("unexpected pool certificate or protocol")?;
        Ok((session, index))
    }

    pub fn connect(&self, socket: TcpStream, coordinator: &[u8]) -> Result<WorkerChannel> {
        let mut config = ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots(coordinator)?)
            .with_client_auth_cert(self.chain(), self.private())?;
        config.alpn_protocols = vec![PROTOCOL.into()];
        let mut session = StreamOwned::new(
            ClientConnection::new(Arc::new(config), NAME.try_into()?)?,
            configure(socket)?,
        );
        session.conn.complete_io(&mut session.sock)?;
        verify_peer(&session.conn, coordinator)?;
        Ok(session)
    }
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}
pub(crate) fn roots(peer: &[u8]) -> Result<RootCertStore> {
    let mut trust = RootCertStore::empty();
    trust.add(CertificateDer::from(peer))?;
    Ok(trust)
}
pub type Channel = StreamOwned<ServerConnection, Socket>;
pub type WorkerChannel = StreamOwned<ClientConnection, Socket>;

// Check wall time beneath TLS. A trickle of bytes must not keep a
// partially received frame, handshake or assignment alive indefinitely.
pub struct Socket {
    tcp: TcpStream,
    end: Instant,
    interruptible: bool,
    idle: Duration,
}
impl std::os::fd::AsRawFd for Socket {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.tcp.as_raw_fd()
    }
}
impl Socket {
    pub fn until(&mut self, deadline: Instant, interruptible: bool) {
        self.idle = Duration::from_secs(60);
        self.end = deadline;
        self.interruptible = interruptible;
    }
    pub fn standby(&mut self, deadline: Instant) {
        self.until(deadline, true);
        self.idle = deadline.saturating_duration_since(Instant::now());
    }
    pub fn transfer(&mut self) {
        self.until(Instant::now() + Duration::from_secs(300), true);
    }
    pub fn exchange(&mut self) {
        self.until(Instant::now() + Duration::from_secs(10), false);
    }
    fn attempt(
        &mut self,
        mut action: impl FnMut(&mut TcpStream) -> io::Result<usize>,
    ) -> io::Result<usize> {
        let idle = Instant::now() + self.idle;
        loop {
            if self.interruptible && crate::runner::STOP.load(std::sync::atomic::Ordering::Relaxed)
            {
                return Err(io::Error::other("runner transfer interrupted"));
            }
            if Instant::now() >= self.end.min(idle) {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "runner link deadline expired",
                ));
            }
            match action(&mut self.tcp) {
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                result => return result,
            }
        }
    }
}
impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.attempt(|tcp| tcp.read(buf))
    }
}
impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.attempt(|tcp| tcp.write(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}
fn configure(socket: TcpStream) -> Result<Socket> {
    socket.set_nonblocking(false)?;
    let poll = Some(Duration::from_millis(200));
    socket.set_read_timeout(poll)?;
    socket.set_write_timeout(poll)?;
    socket.set_nodelay(true)?;
    Ok(Socket {
        tcp: socket,
        end: Instant::now() + Duration::from_secs(10),
        interruptible: true,
        idle: Duration::from_secs(60),
    })
}
fn verify_peer(state: &rustls::CommonState, expected: &[u8]) -> Result<()> {
    let peer = state
        .peer_certificates()
        .and_then(|chain| chain.first())
        .context("missing peer certificate")?;
    ensure!(peer.as_ref() == expected, "peer certificate changed");
    ensure!(
        state.alpn_protocol() == Some(PROTOCOL),
        "incompatible runner protocol"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    fn exchange(wrong_server: bool, wrong_worker: bool) -> Result<()> {
        let server = Identity::new()?;
        let worker = Identity::new()?;
        let other = Identity::new()?;
        let server_pin = if wrong_server { &other } else { &server };
        let worker_pin = if wrong_worker { &other } else { &worker };
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        std::thread::scope(|scope| {
            let service = scope.spawn(|| -> Result<()> {
                let mut stream = server.accept(listener.accept()?.0, &worker_pin.certificate)?;
                stream.write_all(b"lease")?;
                stream.flush()?;
                Ok(())
            });
            let mut channel = worker.connect(TcpStream::connect(addr)?, &server_pin.certificate)?;
            let mut data = [0; 5];
            channel.read_exact(&mut data)?;
            assert_eq!(&data, b"lease");
            service.join().unwrap()
        })
    }
    #[test]
    fn authenticated_child_process() {
        if let Ok(address) = std::env::var("GROVE_TEST_LOOPBACK") {
            let local = Identity::new().unwrap();
            let addr: std::net::SocketAddr = address.parse().unwrap();
            assert!(addr.ip().is_loopback());
            let mut bootstrap = TcpStream::connect(addr).unwrap();
            let server: Vec<u8> = crate::wire::receive(&mut bootstrap).unwrap();
            crate::wire::send(&mut bootstrap, &local.certificate).unwrap();
            let mut channel = local.connect(bootstrap, &server).unwrap();
            let message: String = crate::wire::receive(&mut channel).unwrap();
            assert_eq!(message, "probe");
            crate::wire::send(&mut channel, &std::process::id()).unwrap();
            return;
        }
        // The loopback test exchanges public fixtures before TLS. No such
        // unauthenticated enrollment is offered by the production CLI.
        let server = Identity::new().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "transport::tests::authenticated_child_process"])
            .env(
                "GROVE_TEST_LOOPBACK",
                listener.local_addr().unwrap().to_string(),
            )
            .spawn()
            .unwrap();
        let (mut bootstrap, _) = listener.accept().unwrap();
        crate::wire::send(&mut bootstrap, &server.certificate).unwrap();
        let worker: Vec<u8> = crate::wire::receive(&mut bootstrap).unwrap();
        let mut channel = server.accept(bootstrap, &worker).unwrap();
        crate::wire::send(&mut channel, &"probe").unwrap();
        let pid: u32 = crate::wire::receive(&mut channel).unwrap();
        assert_eq!(pid, child.id());
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn only_enrolled_peers_exchange_work() {
        exchange(false, false).unwrap();
        assert!(exchange(true, false).is_err());
        assert!(exchange(false, true).is_err());
    }

    #[test]
    fn pool_admits_each_selected_key_only_once() -> Result<()> {
        let server = Identity::new()?;
        let first = Identity::new()?;
        let second = Identity::new()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        std::thread::scope(|scope| -> Result<()> {
            let service = scope.spawn(|| -> Result<()> {
                let allowed = [first.certificate.as_slice(), second.certificate.as_slice()];
                let (mut channel, index) = server.accept_one_of(listener.accept()?.0, &allowed)?;
                assert_eq!(index, 1);
                channel.write_all(b"ok")?;
                channel.flush()?;
                assert!(
                    server
                        .accept_one_of(listener.accept()?.0, &allowed[..1])
                        .is_err()
                );
                Ok(())
            });
            let mut client = second.connect(TcpStream::connect(addr)?, &server.certificate)?;
            client.read_exact(&mut [0; 2])?;
            if let Ok(mut duplicate) =
                second.connect(TcpStream::connect(addr)?, &server.certificate)
            {
                assert!(duplicate.read_exact(&mut [0; 1]).is_err());
            }
            service.join().unwrap()
        })
    }

    #[test]
    fn pool_wait_ends_at_first_decrypted_byte() -> Result<()> {
        let server = Identity::new()?;
        let first = Identity::new()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        std::thread::scope(|scope| -> Result<()> {
            let service = scope.spawn(|| -> Result<()> {
                let mut channel = server.accept(listener.accept()?.0, &first.certificate)?;
                channel.write_all(&[0])?;
                channel.flush()?;
                // Delay the remaining bytes beyond the shortened idle
                // allowance, but within the new transfer window.
                std::thread::sleep(Duration::from_millis(1250));
                channel.write_all(b"\0\0\x04true")?;
                channel.flush()?;
                Ok(())
            });
            let mut client = first.connect(TcpStream::connect(addr)?, &server.certificate)?;
            assert!(crate::wire::next::<bool>(&mut client, 1)?);
            assert_eq!(client.sock.idle, Duration::from_secs(60));
            service.join().unwrap()
        })
    }
}
