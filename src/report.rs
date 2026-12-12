//! During execution stdout is advisory. SQLite and the exit status carry
//! the result even if a pipeline closes early or its reader stops draining.
use std::{
    fs::File,
    io::{Write, stdout},
    os::fd::AsFd,
    sync::{
        OnceLock,
        mpsc::{self, SyncSender},
    },
    time::Duration,
};
enum Message {
    Line(String),
    Finish(SyncSender<()>),
}
static SINK: OnceLock<Option<SyncSender<Message>>> = OnceLock::new();

fn start() -> Option<SyncSender<Message>> {
    // Use our own close-on-exec descriptor so an unread pipe cannot
    // hold the Rust stdout lock during process shutdown.
    let mut out = File::from(stdout().as_fd().try_clone_to_owned().ok()?);
    let (tx, rx) = mpsc::sync_channel(16);
    std::thread::Builder::new()
        .name("run-output".into())
        .spawn(move || {
            for msg in rx {
                match msg {
                    Message::Line(line) => {
                        if writeln!(out, "{line}").is_err() {
                            break;
                        }
                    }
                    Message::Finish(ack) => {
                        let _ = ack.send(());
                        break;
                    }
                }
            }
        })
        .ok()?;
    Some(tx)
}

pub fn line(text: String) {
    if let Some(tx) = SINK.get_or_init(start) {
        let _ = tx.try_send(Message::Line(text));
    }
}

pub fn finish() {
    if let Some(Some(tx)) = SINK.get() {
        let (done, rx) = mpsc::sync_channel(1);
        if tx.try_send(Message::Finish(done)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(1));
        }
    }
}
