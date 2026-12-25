//! Frames over TCP, and the encrypted channel a finished handshake gives.
//!
//! A frame is a 4-byte big-endian length and that many bytes, at most one Noise message
//! (65535 bytes). A protocol message larger than one Noise message is split into chunks,
//! each starting with a byte that says whether more follow.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use pr3_protocol::{MAX_MESSAGE_BYTES, decode, encode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use snow::TransportState;

/// Noise's limit on one message, ciphertext included.
pub(crate) const NOISE_MAX: usize = 65535;
const TAG: usize = 16;
/// Plaintext per chunk: one flag byte, the rest data.
const CHUNK: usize = NOISE_MAX - TAG - 1;
const MORE: u8 = 1;
const LAST: u8 = 0;

pub(crate) fn write_frame(mut writer: impl Write, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len())
        .ok()
        .filter(|&n| n as usize <= NOISE_MAX)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    let mut frame = Vec::with_capacity(4 + bytes.len());
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(bytes);
    writer.write_all(&frame)
}

pub(crate) fn read_frame(mut reader: impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    reader.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > NOISE_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut bytes = vec![0u8; len];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn invalid(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// Poll for Stop at the byte stream boundary. Retrying a whole frame after a
/// timeout would discard a partial length, ciphertext or multi-frame message.
struct Interruptible<R, F> {
    reader: R,
    cancelled: F,
    idle: Duration,
}

impl<R: Read, F: Fn() -> bool> Read for Interruptible<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let started = Instant::now();
        loop {
            if (self.cancelled)() {
                // read_exact automatically retries ErrorKind::Interrupted.
                return Err(io::Error::other("request cancelled"));
            }
            match self.reader.read(buf) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) && started.elapsed() < self.idle => {}
                result => return result,
            }
        }
    }
}

/// An authenticated, encrypted connection. `send` and `recv` may run on different
/// threads at once: the Noise state is locked only while encrypting or decrypting.
pub(crate) struct Channel {
    stream: TcpStream,
    noise: Mutex<TransportState>,
    /// Keeps one message's chunks together.
    sending: Mutex<()>,
}

impl Channel {
    pub(crate) fn new(stream: TcpStream, noise: TransportState) -> Self {
        Self {
            stream,
            noise: Mutex::new(noise),
            sending: Mutex::new(()),
        }
    }

    pub(crate) fn send<T: Serialize>(&self, message: &T) -> io::Result<()> {
        let bytes = encode(message);
        // The other side would read all of it before refusing it.
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(invalid("message too large"));
        }
        let _whole = self
            .sending
            .lock()
            .map_err(|_| invalid("channel poisoned"))?;
        let chunks: Vec<&[u8]> = bytes.chunks(CHUNK).collect();
        let last = chunks.len().saturating_sub(1);
        for (i, chunk) in chunks.into_iter().enumerate() {
            let mut plain = Vec::with_capacity(chunk.len() + 1);
            plain.push(if i == last { LAST } else { MORE });
            plain.extend_from_slice(chunk);
            let mut sealed = vec![0u8; plain.len() + TAG];
            let n = self
                .noise
                .lock()
                .map_err(|_| invalid("channel poisoned"))?
                .write_message(&plain, &mut sealed)
                .map_err(invalid)?;
            write_frame(&self.stream, &sealed[..n])?;
        }
        Ok(())
    }

    /// The next message. Anything that fails to decrypt, arrives out of order or grows
    /// past the size limit ends the channel with an error.
    pub(crate) fn recv<T: DeserializeOwned>(&self) -> io::Result<T> {
        self.recv_from(&self.stream)
    }

    /// Use the actual receive handle. On Windows shutdown from another
    /// thread need not wake a pending blocking read.
    pub(crate) fn answers(&self, interval: Duration) -> io::Result<()> {
        self.stream.set_read_timeout(Some(interval))?;
        self.stream.set_write_timeout(Some(interval))
    }

    pub(crate) fn recv_until<T: DeserializeOwned>(
        &self,
        idle: Duration,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<T> {
        self.recv_from(Interruptible {
            reader: &self.stream,
            cancelled,
            idle,
        })
    }

    fn recv_from<T: DeserializeOwned>(&self, mut reader: impl Read) -> io::Result<T> {
        let mut message = Vec::new();
        loop {
            let sealed = read_frame(&mut reader)?;
            let mut plain = vec![0u8; sealed.len()];
            let n = self
                .noise
                .lock()
                .map_err(|_| invalid("channel poisoned"))?
                .read_message(&sealed, &mut plain)
                .map_err(invalid)?;
            let (flag, data) = plain[..n]
                .split_first()
                .ok_or_else(|| invalid("empty chunk"))?;
            if message.len() + data.len() > MAX_MESSAGE_BYTES {
                return Err(invalid("message too large"));
            }
            message.extend_from_slice(data);
            match *flag {
                LAST => return decode(&message).map_err(invalid),
                MORE => {}
                _ => return Err(invalid("bad chunk flag")),
            }
        }
    }

    /// Ends the connection.
    pub(crate) fn close(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_frame_survives_both_kinds_of_socket_timeout() {
        let bytes = [0, 0, 0, 3, 1, 2, 3];
        let mut pieces = bytes.into_iter().flat_map(|byte| {
            [
                Err(io::ErrorKind::TimedOut.into()),
                Err(io::ErrorKind::WouldBlock.into()),
                Ok(byte),
            ]
        });
        struct Split<I>(I);
        impl<I: Iterator<Item = io::Result<u8>>> Read for Split<I> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let Some(next) = self.0.next() else {
                    return Ok(0);
                };
                buf[0] = next?;
                Ok(1)
            }
        }
        let reader = Interruptible {
            reader: Split(&mut pieces),
            cancelled: || false,
            idle: Duration::from_secs(1),
        };
        assert_eq!(read_frame(reader).unwrap(), [1, 2, 3]);
    }
}
