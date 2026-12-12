//! A bounded, length-prefixed control stream. Large binary inputs are sent
//! separately, in the order declared by the assignment.
use crate::inputs;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Write};

const CONTROL_LIMIT: usize = 16 * 1024 * 1024;
const CHUNK: usize = 256 * 1024;
const INPUT_LIMIT: u64 = 512 * 1024 * 1024;

pub fn send(stream: &mut impl Write, frame: &impl Serialize) -> Result<()> {
    let data = serde_json::to_vec(frame)?;
    ensure!(data.len() <= CONTROL_LIMIT, "control frame too large");
    stream.write_all(&(data.len() as u32).to_be_bytes())?;
    stream.write_all(&data)?;
    stream.flush()?;
    Ok(())
}

pub fn receive<T: DeserializeOwned>(stream: &mut impl Read) -> Result<T> {
    receive_bounded(stream, CONTROL_LIMIT)
}

// A healthy idle worker can wait for its siblings. The first decrypted
// byte switches back to the ordinary bounded transfer window, even for
// a peer that stalls halfway through the length prefix.
pub fn next<T: DeserializeOwned>(
    stream: &mut crate::transport::WorkerChannel,
    wait_seconds: u64,
) -> Result<T> {
    use std::time::{Duration, Instant};
    stream
        .sock
        .standby(Instant::now() + Duration::from_secs(wait_seconds));
    let mut prefix = [0];
    stream.read_exact(&mut prefix)?;
    stream.sock.transfer();
    receive(&mut prefix.as_slice().chain(stream))
}

pub fn receive_bounded<T: DeserializeOwned>(stream: &mut impl Read, limit: usize) -> Result<T> {
    let mut size = [0; 4];
    stream.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size) as usize;
    ensure!(
        size > 0 && size <= limit.min(CONTROL_LIMIT),
        "invalid frame size"
    );
    let mut data = vec![0; size];
    stream.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Blob {
    length: u64,
    sha256: String,
}

impl Blob {
    pub fn new(bytes: &[u8]) -> Self {
        Self {
            length: bytes.len() as u64,
            sha256: inputs::digest(bytes),
        }
    }

    // One byte before each known-size chunk lets the sender stop at a
    // boundary and still obtain an authenticated pre-dispatch receipt.
    pub fn write(stream: &mut impl Write, bytes: &[u8], cancel: &dyn Fn() -> bool) -> Result<bool> {
        for chunk in bytes.chunks(CHUNK) {
            if cancel() {
                stream.write_all(&[0])?;
                return Ok(false);
            }
            stream.write_all(&[1])?;
            stream.write_all(chunk)?;
        }
        Ok(true)
    }
    pub fn read(&self, stream: &mut impl Read) -> Result<Option<Vec<u8>>> {
        ensure!(self.length <= INPUT_LIMIT, "input exceeds guest budget");
        let mut data = vec![0; self.length as usize];
        for chunk in data.chunks_mut(CHUNK) {
            ensure!(
                !crate::runner::STOP.load(std::sync::atomic::Ordering::Relaxed),
                "assignment download interrupted"
            );
            let mut tag = [0];
            stream.read_exact(&mut tag)?;
            match tag[0] {
                0 => return Ok(None),
                1 => stream.read_exact(chunk)?,
                _ => anyhow::bail!("invalid transfer marker"),
            }
        }
        ensure!(
            inputs::digest(&data) == self.sha256,
            "input digest mismatch"
        );
        Ok(Some(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_preserves_the_next_frame() -> Result<()> {
        let bytes = vec![42; CHUNK + 100];
        let calls = std::cell::Cell::new(0);
        let mut wire = Vec::new();
        assert!(!Blob::write(&mut wire, &bytes, &|| {
            calls.set(calls.get() + 1);
            calls.get() > 1
        })?);
        send(&mut wire, &"next")?;
        let mut reader = wire.as_slice();
        assert!(Blob::new(&bytes).read(&mut reader)?.is_none());
        assert_eq!(receive::<String>(&mut reader)?, "next");
        Ok(())
    }

    #[test]
    fn framing_rejects_bad_lengths_partial_payloads_and_corruption() {
        let mut wire = Vec::new();
        send(&mut wire, &Blob::new(b"test")).unwrap();
        let blob: Blob = receive(&mut wire.as_slice()).unwrap();
        assert_eq!(blob.read(&mut &b"\x01test"[..]).unwrap().unwrap(), b"test");
        assert!(blob.read(&mut &b"\x01tes"[..]).is_err());
        assert!(blob.read(&mut &b"\x01tEst"[..]).is_err());
        for n in 0..wire.len() {
            assert!(receive::<Blob>(&mut &wire[..n]).is_err());
        }
        assert!(receive::<Blob>(&mut &[255; 4][..]).is_err());
        assert!(
            Blob {
                length: INPUT_LIMIT + 1,
                sha256: String::new()
            }
            .read(&mut &[][..])
            .is_err()
        );
    }
}
