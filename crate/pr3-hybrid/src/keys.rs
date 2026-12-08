//! Long-term device keys and the peers a device has paired with.
//!
//! These X25519 keys authenticate the transport between a phone and its node. They are
//! not approval keys: approvals stay with the phone's vault (Secure Enclave, Keystore),
//! and nothing here can sign one.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::pairing::SESSION_NOISE;
use crate::{from_hex, to_hex};

/// This device's long-term transport key.
pub struct DeviceKey {
    pub(crate) private: [u8; 32],
    pub(crate) public: [u8; 32],
}

impl DeviceKey {
    /// Opens the key at `path`, creating it the first time. The file is readable only by
    /// the app, in its private, backup-excluded data folder.
    pub fn open(path: &Path) -> io::Result<Self> {
        // The app opens its key from more than one place; two first opens at once, here
        // or in another process, must not each create a different key.
        static CREATING: Mutex<()> = Mutex::new(());
        let _creating = CREATING.lock().unwrap_or_else(PoisonError::into_inner);
        let _locked = lock_beside(path);
        match fs::read_to_string(path) {
            Ok(text) if !unfinished(&text) => {
                Self::from_private(&from_hex(text.trim()).unwrap_or_default())
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "damaged device key"))
            }
            Ok(_) => Self::create(path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::create(path),
            Err(e) => Err(e),
        }
    }

    fn create(path: &Path) -> io::Result<Self> {
        let key = Self::generate()?;
        replace_file(path, to_hex(&key.private).as_bytes())?;
        Ok(key)
    }

    pub fn generate() -> io::Result<Self> {
        let params = SESSION_NOISE
            .parse()
            .map_err(|e: snow::Error| io::Error::other(e.to_string()))?;
        let pair = snow::Builder::new(params)
            .generate_keypair()
            .map_err(|e| io::Error::other(e.to_string()))?;
        Self::from_private(&pair.private)
            .filter(|key| key.public[..] == pair.public[..])
            .ok_or_else(|| io::Error::other("key generation failed"))
    }

    fn from_private(private: &[u8]) -> Option<Self> {
        let private: [u8; 32] = private.try_into().ok()?;
        let public = x25519_public(&private)?;
        Some(Self { private, public })
    }

    /// The public key, in hex: what a peer records.
    pub fn public_hex(&self) -> String {
        to_hex(&self.public)
    }
}

/// Locks a file beside `path` against other processes until the returned file is
/// dropped, so two first opens at once in different processes do not each create a key,
/// the second replacing the one the first goes on using. Where the lock cannot be had,
/// as on a file system without one, only this process is kept in step: a key that
/// exists must still open.
pub(crate) fn lock_beside(path: &Path) -> Option<fs::File> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir).ok()?;
    }
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(PathBuf::from(name)).ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Earlier builds created the key file before writing the key, so a crash in between left
/// it empty or holding the start of the key. Such a key was never handed to anyone, so
/// nothing paired with it, and a new key takes its place.
fn unfinished(text: &str) -> bool {
    let text = text.trim();
    text.len() < 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The X25519 public key for a private key, computed by snow's own implementation.
fn x25519_public(private: &[u8; 32]) -> Option<[u8; 32]> {
    use snow::params::DHChoice;
    use snow::resolvers::{CryptoResolver as _, DefaultResolver};
    let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519)?;
    dh.set(private);
    dh.pubkey().try_into().ok()
}

/// A device on the other end: a node the phone paired with, or a phone the node paired
/// with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub name: String,
    /// The peer's long-term public key, in hex.
    pub public_key: String,
    /// When it was paired, in milliseconds since the Unix epoch.
    pub paired_at: u64,
    /// Where to reach it: set for a node, empty for a phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

impl Peer {
    pub(crate) fn new(name: &str, public: &[u8; 32], address: Option<String>) -> Self {
        let paired_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        Self {
            name: clean_name(name),
            public_key: to_hex(public),
            paired_at,
            address,
        }
    }

    /// Stores the peer at `path`, replacing what was there in one step.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let _locked = lock_beside(path);
        replace_file(path, text.as_bytes())
    }

    /// A short, stable id for the UI: the start of the public key.
    pub fn id(&self) -> String {
        self.public_key.chars().take(16).collect()
    }

    pub(crate) fn key(&self) -> Option<[u8; 32]> {
        from_hex(&self.public_key)?.try_into().ok()
    }
}

/// Names come from the other device: one line, printable, short.
pub(crate) fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    let name = name.trim();
    if name.is_empty() {
        "unnamed device".to_string()
    } else {
        name.to_string()
    }
}

/// The peers stored at `path`; none if there is no file yet.
pub fn load_peers(path: &Path) -> io::Result<Vec<Peer>> {
    match fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Stores `peers` at `path`, readable only by this user, replacing what was there in one
/// step.
pub fn save_peers(path: &Path, peers: &[Peer]) -> io::Result<()> {
    let text = serde_json::to_string_pretty(peers).map_err(io::Error::other)?;
    let _locked = lock_beside(path);
    replace_file(path, text.as_bytes())
}

/// Writes `bytes` to a new owner-only file beside `path`, flushes it to disk and renames
/// it over `path`, so after a crash `path` holds the old contents or all of the new ones,
/// never part of them. Every caller holds [`lock_beside`] for `path`, so a save in
/// another process, such as `pr3-node` sharing the app's folder, cannot remove the file
/// staging this one before it is renamed.
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Two saves at once in this process must not share the file that stages them.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir)?;
    }
    let mut partial = path.as_os_str().to_os_string();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    // What a crash left behind here was never in use.
    match fs::remove_file(&partial) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&partial)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&partial, path)?;
    // The rename itself is durable only once the folder is.
    #[cfg(unix)]
    if let Some(dir) = dir {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}
