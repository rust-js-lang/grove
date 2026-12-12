//! Synchronous assignments over a mutually authenticated outbound runner
//! connection. The VM owner never performs network I/O in the monitor loop.
use crate::{
    runner::{Attempt, Bundles, Outcome, Receipt, Runner},
    wire::{self, Blob, receive, send},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    runner: String,
    lease: String,
    script: String,
    seconds: u64,
    bun: bool,
    source: Blob,
    vendor: Option<Blob>,
    js: Option<Blob>,
    git: Option<(String, Blob)>,
}

type Payload = (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>);
impl Job {
    fn download(&self, stream: &mut impl Read) -> Result<Option<Payload>> {
        let mut parts = [None, None, None, None];
        for (slot, blob) in parts.iter_mut().zip([
            Some(&self.source),
            self.vendor.as_ref(),
            self.js.as_ref(),
            self.git.as_ref().map(|(_, blob)| blob),
        ]) {
            if let Some(blob) = blob {
                let Some(bytes) = blob.read(stream)? else {
                    return Ok(None);
                };
                *slot = Some(bytes);
            }
        }
        let [source, vendor, js, git] = parts;
        Ok(Some((source.unwrap(), vendor, js, git)))
    }
}

#[derive(Serialize, Deserialize)]
enum Request {
    Recover(Option<String>),
    Work(Box<Job>),
    Close,
}

#[derive(Serialize, Deserialize)]
enum Response {
    Ready,
    Received,
    Discarded {
        runner: String,
        lease: String,
    },
    Tick(Option<String>),
    End {
        lease: String,
        runner: String,
        status: String,
        log: String,
        prepare_ms: u64,
        execute_ms: u64,
        cleanup_ms: i64,
        cleanup_error: Option<String>,
    },
}

pub struct Remote {
    pub id: String,
    pub stream: Mutex<crate::transport::Channel>,
    pub bun: bool,
    pub rust: bool,
    pub javascript: bool,
}

impl Remote {
    fn deliver(
        &self,
        job: Attempt,
        cancel: &dyn Fn() -> bool,
        reply_limit: Duration,
    ) -> Result<Receipt> {
        let stream = &mut *self
            .stream
            .lock()
            .map_err(|_| anyhow::anyhow!("runner channel poisoned"))?;
        stream.sock.transfer();
        let bundles = job.bundles;
        let work = Job {
            runner: self.id.clone(),
            lease: job.id.into(),
            script: job.script.into(),
            seconds: job.timeout.as_secs(),
            bun: job.bun,
            source: Blob::new(job.source),
            vendor: bundles.vendor.map(Blob::new),
            js: bundles.modules.map(Blob::new),
            git: bundles.git.map(|(rev, p)| (rev.into(), Blob::new(p))),
        };
        send(stream, &Request::Work(Box::new(work)))?;
        for bytes in [
            Some(job.source),
            bundles.vendor,
            bundles.modules,
            bundles.git.map(|(_, p)| p),
        ]
        .into_iter()
        .flatten()
        {
            if !Blob::write(stream, bytes, cancel)? {
                stream.flush()?;
                let Response::Discarded { runner, lease } = receive(stream)? else {
                    bail!("missing input discard receipt")
                };
                ensure!(
                    runner == self.id && lease == job.id,
                    "unexpected discard receipt"
                );
                return Ok(Receipt {
                    runner,
                    lease,
                    result: Ok(Outcome {
                        status: "cancelled",
                        log: "Stopped before assignment".into(),
                        prepare_ms: 0,
                        execute_ms: 0,
                    }),
                    cleanup: Ok(()),
                    cleanup_ms: 0,
                });
            }
        }
        stream.flush()?;
        // A disconnect before this handshake must never start a VM. The
        // worker has now validated every blob and can check cancellation.
        ensure!(
            matches!(receive(stream)?, Response::Received),
            "worker did not acknowledge inputs"
        );
        send(stream, &cancel())?;
        let deadline = Instant::now() + job.timeout + Duration::from_secs(30);
        loop {
            let reply_by = deadline.min(Instant::now() + reply_limit);
            stream.sock.until(reply_by, false);
            let response = receive(stream)?;
            ensure!(
                Instant::now() < reply_by,
                "runner exceeded the assignment deadline"
            );
            match response {
                Response::Ready | Response::Received | Response::Discarded { .. } => {
                    bail!("unexpected runner response")
                }
                Response::Tick(log) => {
                    if let Some(data) = log {
                        (job.progress)(&data);
                    }
                    send(stream, &cancel())?;
                }
                Response::End {
                    runner,
                    lease,
                    status,
                    log,
                    prepare_ms,
                    execute_ms,
                    cleanup_ms,
                    cleanup_error,
                } => {
                    ensure!(
                        runner == self.id && lease == job.id && cleanup_ms >= 0,
                        "unexpected delivery receipt"
                    );
                    let status = match status.as_str() {
                        "passed" => "passed",
                        "failed" => "failed",
                        "cancelled" => "cancelled",
                        "error" => "error",
                        "timeout" => "timeout",
                        _ => bail!("invalid result"),
                    };
                    return Ok(Receipt {
                        runner,
                        lease,
                        result: Ok(Outcome {
                            status,
                            log,
                            prepare_ms: prepare_ms.into(),
                            execute_ms: execute_ms.into(),
                        }),
                        cleanup: match cleanup_error {
                            Some(reason) => Err(anyhow::anyhow!(reason)),
                            None => Ok(()),
                        },
                        cleanup_ms,
                    });
                }
            }
        }
    }

    pub fn close(&self) -> Result<()> {
        let stream = &mut *self
            .stream
            .lock()
            .map_err(|_| anyhow::anyhow!("runner channel poisoned"))?;
        stream.sock.exchange();
        send(stream, &Request::Close)
    }
}

impl Runner for Remote {
    fn id(&self) -> &str {
        &self.id
    }
    fn supports(&self, bun: bool, rust: bool, js: bool) -> bool {
        (!bun || self.bun) && (!rust || self.rust) && (!js || self.javascript)
    }
    fn reconcile(&self, pending: Option<&str>) -> Result<()> {
        let stream = &mut *self
            .stream
            .lock()
            .map_err(|_| anyhow::anyhow!("runner channel poisoned"))?;
        stream.sock.exchange();
        send(stream, &Request::Recover(pending.map(String::from)))?;
        ensure!(
            matches!(receive(stream)?, Response::Ready),
            "missing cleanup acknowledgment"
        );
        Ok(())
    }
    fn dispatch(&self, job: Attempt, cancel: &dyn Fn() -> bool) -> Receipt {
        let lease = job.id.to_owned();
        self.deliver(job, cancel, Duration::from_secs(10))
            .unwrap_or_else(|e| Receipt {
                runner: self.id.clone(),
                lease,
                result: Err(e),
                cleanup: Err(anyhow::anyhow!("remote teardown unconfirmed")),
                cleanup_ms: 0,
            })
    }
}

pub fn serve(
    stream: &mut crate::transport::WorkerChannel,
    local: &dyn Runner,
    pooled: bool,
) -> Result<()> {
    // Allow for a sibling transfer (300s), guest (60s), receipt and
    // final database writes. Waiting never extends an active assignment.
    let idle = if pooled { 480 } else { 60 };
    let Request::Recover(lease) = wire::next(stream, idle)? else {
        bail!("missing initial reconciliation")
    };
    local.reconcile(lease.as_deref())?;
    send(stream, &Response::Ready)?;

    loop {
        let assignment = match wire::next(stream, idle)? {
            Request::Work(job) => job,
            Request::Close => return Ok(()),
            _ => bail!("unexpected assignment"),
        };
        ensure!(
            assignment.runner == local.id() && assignment.lease.parse::<u64>()? > 0,
            "invalid runner or lease"
        );
        ensure!(
            assignment.seconds > 0 && assignment.seconds <= 86400,
            "invalid timeout"
        );
        ensure!(
            local.supports(
                assignment.bun,
                assignment.vendor.is_some(),
                assignment.js.is_some()
            ),
            "unsupported assignment"
        );
        // Each pooled workspace owner receives exactly one part. Release
        // it immediately after the receipt, even if a sibling needs an hour.
        let last = pooled && assignment.vendor.is_some();
        let Some((source, vendor, modules, git)) = assignment.download(stream)? else {
            send(
                stream,
                &Response::Discarded {
                    runner: assignment.runner,
                    lease: assignment.lease,
                },
            )?;
            if last {
                return Ok(());
            }
            continue;
        };
        let bundles = Bundles {
            vendor: vendor.as_deref(),
            modules: modules.as_deref(),
            git: assignment
                .git
                .as_ref()
                .zip(git.as_deref())
                .map(|((rev, _), p)| (rev.as_str(), p)),
        };
        send(stream, &Response::Received)?;
        let cancel = AtomicBool::new(receive::<bool>(stream)?);

        let progress = Mutex::new(None::<String>);
        let receipt = std::thread::scope(|scope| -> Result<Receipt> {
            let (done, wait) = mpsc::channel();
            let link = &mut *stream;
            let cancel = &cancel;
            let progress = &progress;
            let monitor = scope.spawn(move || -> Result<()> {
                loop {
                    match wait.recv_timeout(Duration::from_millis(250)) {
                        Ok(()) => return Ok(()),
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            bail!("runner lost VM monitor")
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    link.sock.exchange();
                    let log = progress.lock().unwrap().take();
                    let exchange =
                        send(link, &Response::Tick(log)).and_then(|_| receive::<bool>(link));
                    if !matches!(exchange, Ok(false)) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    exchange?;
                }
            });
            let receipt = local.dispatch(
                Attempt {
                    id: &assignment.lease,
                    script: &assignment.script,
                    source: &source,
                    bun: assignment.bun,
                    bundles,
                    timeout: Duration::from_secs(assignment.seconds),
                    progress: &|line| *progress.lock().unwrap() = Some(line.into()),
                },
                &|| cancel.load(Ordering::Relaxed),
            );
            let _ = done.send(());
            monitor
                .join()
                .map_err(|_| anyhow::anyhow!("runner monitor failed"))??;
            Ok(receipt)
        })?;
        let out = receipt.result.unwrap_or_else(|err| Outcome {
            status: "error",
            log: format!("{err:#}"),
            prepare_ms: 0,
            execute_ms: 0,
        });
        let cleanup_error = receipt.cleanup.err().map(|err| format!("{err:#}"));
        let clean = cleanup_error.is_none();
        stream.sock.exchange();
        send(
            stream,
            &Response::End {
                runner: receipt.runner,
                lease: receipt.lease,
                status: out.status.into(),
                log: out.log,
                prepare_ms: out.prepare_ms.try_into()?,
                execute_ms: out.execute_ms.try_into()?,
                cleanup_ms: receipt.cleanup_ms,
                cleanup_error,
            },
        )
        .context("return VM receipt")?;
        ensure!(clean, "cleanup requires reconciliation");
        if last || crate::runner::STOP.load(Ordering::Relaxed) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Identity;
    use std::{
        cell::Cell,
        net::{TcpListener, TcpStream},
        thread,
    };

    struct Stub;
    impl Runner for Stub {
        fn id(&self) -> &str {
            "mini"
        }
        fn supports(&self, _: bool, _: bool, _: bool) -> bool {
            true
        }
        fn reconcile(&self, pending: Option<&str>) -> Result<()> {
            ensure!(pending == Some("88"), "missing previous lease");
            Ok(())
        }
        fn dispatch(&self, job: Attempt, cancel: &dyn Fn() -> bool) -> Receipt {
            assert_eq!(job.source, b"revision");
            assert_eq!(job.bundles.git, Some(("commit", b"pack".as_slice())));
            assert_eq!(job.bundles.modules, Some(b"modules".as_slice()));
            assert_eq!(job.bundles.vendor, Some(b"vendor".as_slice()));
            (job.progress)("started");
            let start = Instant::now();
            if job.script == "wait" {
                while !cancel() {
                    assert!(start.elapsed() < Duration::from_secs(15));
                    thread::sleep(Duration::from_millis(10));
                }
            }
            Receipt {
                runner: self.id().into(),
                lease: job.id.into(),
                result: Ok(Outcome {
                    log: "complete".into(),
                    status: if cancel() { "cancelled" } else { "passed" },
                    prepare_ms: 0,
                    execute_ms: 0,
                }),
                cleanup: Ok(()),
                cleanup_ms: 1,
            }
        }
    }

    #[test]
    fn authenticated_assignment_and_cancellation() -> Result<()> {
        let controller = Identity::new()?;
        let worker = Identity::new()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        thread::scope(|scope| -> Result<()> {
            let handle = scope.spawn(|| -> Result<()> {
                let mut stream =
                    worker.connect(TcpStream::connect(address)?, &controller.certificate)?;
                serve(&mut stream, &Stub, false)
            });
            let stream = controller.accept(listener.accept()?.0, &worker.certificate)?;
            let remote = Remote {
                id: "mini".into(),
                stream: Mutex::new(stream),
                bun: true,
                rust: true,
                javascript: true,
            };
            remote.reconcile(Some("88"))?;
            for (id, script, expected) in [
                ("87", "discard", "cancelled"),
                ("89", "wait", "cancelled"),
                ("90", "pass", "passed"),
            ] {
                let started = Cell::new(false);
                let receipt = remote.dispatch(
                    Attempt {
                        id,
                        source: b"revision",
                        script,
                        bun: true,
                        progress: &|line| started.set(line == "started"),
                        bundles: Bundles {
                            git: Some(("commit", b"pack")),
                            vendor: Some(b"vendor"),
                            modules: Some(b"modules"),
                        },
                        timeout: Duration::from_secs(5),
                    },
                    &|| script == "discard" || (started.get() && script == "wait"),
                );
                assert_eq!(receipt.lease, id);
                let out = receipt.result?;
                assert_eq!(out.status, expected);
                if script == "discard" {
                    assert_eq!(out.log, "Stopped before assignment");
                }
                receipt.cleanup?;
            }
            remote.close()?;
            handle.join().unwrap()
        })
    }
    // A pinned peer can still send an old lease, a malformed result or
    // a valid result too late. Exercise the wire, not just the DB guard.
    #[test]
    fn reject_wrong_or_late_receipts() -> Result<()> {
        for fault in [
            "wrong runner",
            "wrong lease",
            "wrong discard",
            "late",
            "stalled",
        ] {
            let controller = Identity::new()?;
            let worker = Identity::new()?;
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            thread::scope(|scope| -> Result<()> {
                let handle = scope.spawn(|| -> Result<()> {
                    let mut peer =
                        worker.connect(TcpStream::connect(address)?, &controller.certificate)?;
                    let Request::Work(work) = receive(&mut peer)? else {
                        bail!("missing work")
                    };
                    if fault == "wrong discard" {
                        assert!(work.download(&mut peer)?.is_none());
                        return send(
                            &mut peer,
                            &Response::Discarded {
                                runner: "mini".into(),
                                lease: "old".into(),
                            },
                        );
                    }
                    assert!(work.download(&mut peer)?.is_some());
                    send(&mut peer, &Response::Received)?;
                    assert!(!receive::<bool>(&mut peer)?);
                    if fault == "stalled" {
                        peer.write_all(&[0, 0])?;
                        peer.flush()?;
                        thread::sleep(Duration::from_millis(500));
                        return Ok(());
                    }
                    if fault == "late" {
                        thread::sleep(Duration::from_millis(120));
                    }
                    send(
                        &mut peer,
                        &Response::End {
                            runner: if fault == "wrong runner" {
                                "other".into()
                            } else {
                                work.runner
                            },
                            lease: if fault == "wrong lease" {
                                "old".into()
                            } else {
                                work.lease
                            },
                            status: "passed".into(),
                            log: "pass".into(),
                            prepare_ms: 1,
                            execute_ms: 1,
                            cleanup_ms: 1,
                            cleanup_error: None,
                        },
                    )
                });
                let stream = controller.accept(listener.accept()?.0, &worker.certificate)?;
                let remote = Remote {
                    id: "mini".into(),
                    stream: Mutex::new(stream),
                    bun: false,
                    rust: false,
                    javascript: false,
                };
                let job = Attempt {
                    id: "91",
                    source: b"source",
                    bundles: Default::default(),
                    script: "true",
                    bun: false,
                    timeout: Duration::from_secs(1),
                    progress: &|_| {},
                };
                let started = Instant::now();
                let result =
                    remote.deliver(job, &|| fault == "wrong discard", Duration::from_millis(60));
                let err = result.err().context("unexpected pass")?.to_string();
                match fault {
                    "wrong discard" => assert!(err.contains("discard receipt"), "{err}"),
                    "wrong runner" | "wrong lease" => {
                        assert!(err.contains("delivery receipt"), "{err}")
                    }
                    _ => {
                        assert!(err.contains("deadline"), "{err}");
                        assert!(started.elapsed() < Duration::from_millis(450));
                    }
                }
                handle.join().unwrap()
            })?;
        }
        Ok(())
    }

    #[test]
    fn assignment_must_name_this_worker() -> Result<()> {
        let controller = Identity::new()?;
        let worker = Identity::new()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        thread::scope(|scope| -> Result<()> {
            let handle = scope.spawn(|| -> Result<()> {
                let mut peer =
                    worker.connect(TcpStream::connect(address)?, &controller.certificate)?;
                serve(&mut peer, &Stub, false)
            });
            let mut link = controller.accept(listener.accept()?.0, &worker.certificate)?;
            send(&mut link, &Request::Recover(Some("88".into())))?;
            assert!(matches!(receive(&mut link)?, Response::Ready));
            send(
                &mut link,
                &Request::Work(Box::new(Job {
                    runner: "other".into(),
                    lease: "91".into(),
                    script: "true".into(),
                    seconds: 2,
                    bun: false,
                    source: Blob::new(b""),
                    vendor: None,
                    js: None,
                    git: None,
                })),
            )?;
            assert!(
                handle
                    .join()
                    .unwrap()
                    .unwrap_err()
                    .to_string()
                    .contains("invalid runner")
            );
            Ok(())
        })
    }
}
