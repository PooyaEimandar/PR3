//! The node's side: the user's computer, lending its model to the phones it paired with,
//! or a model server (`pr3-node`), completing the chats phones and computers shape for it.

use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pr3_core::InferenceRequest;
use pr3_protocol::{FromNode, Generated, ShapedChat, ToNode, VERSION};

use crate::channel::read_frame;
use crate::keys::{DeviceKey, Peer, load_peers, save_peers};
use crate::pairing::{
    PAIR_HELLO, PAIR_MODEL_HELLO, PairingKind, SESSION_HELLO, accept_session, confirm_pairing,
    pair_as_node, refuse_pairing,
};
use crate::{HybridError, to_hex};

/// How long a pairing code stays valid.
const PAIRING_WINDOW: Duration = Duration::from_secs(120);
/// Connections handled at once; more wait in the kernel's queue or are dropped.
const MAX_CONNECTIONS: usize = 8;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest a connection may take to pair or prove it is a paired phone, however
/// slowly it sends: each read may wait `HANDSHAKE_TIMEOUT`, and this bounds them all, so
/// a stranger trickling bytes cannot hold one of the `MAX_CONNECTIONS` for hours.
const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(15);
/// A paired phone that goes silent this long before its request, or stops reading the
/// answer this long, is disconnected.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// The longest a device that asked for them goes without a token while the model works
/// out of sight, well inside its wait for the answer.
const HEARTBEAT: Duration = Duration::from_secs(15);

/// What a node lends: its model.
pub trait Generator: Send + Sync {
    /// The model's name, shown on the phone.
    fn model(&self) -> String;

    fn embeddings(&self) -> bool {
        false
    }

    fn embed(&self, _input: pr3_protocol::EmbeddingInput) -> Option<Vec<i16>> {
        None
    }

    /// Answers `request`; `on_token` gets visible text as it is written and returns
    /// `false` to stop early (the phone cancelled or went away).
    fn generate(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String>;

    /// Whether it completes chats a device shaped ([`Generator::complete`]): a model
    /// server's does.
    fn shaped(&self) -> bool {
        false
    }

    /// Whether it answers whole requests ([`Generator::generate`]): a PR3 computer's
    /// does, from its own app.
    fn serves_requests(&self) -> bool {
        true
    }

    /// What runs the model, such as "llama.cpp" or "sglang", for the device to show.
    fn engine(&self) -> Option<String> {
        None
    }

    /// Completes a chat a device shaped, as [`Generator::generate`] answers a request.
    fn complete(
        &self,
        chat: &ShapedChat,
        on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        let _ = (chat, on_token);
        Err("this node answers whole requests, not shaped chats".to_string())
    }
}

/// What a device asked the node to answer.
enum Work {
    Generate(InferenceRequest),
    Complete(ShapedChat),
}

/// A code to type on the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingCode {
    pub code: String,
    pub expires_in: Duration,
}

/// Separate from model delegation: the app synchronizes selected records for a paired peer.
pub trait Continuity: Send + Sync {
    fn exchange(
        &self,
        authenticated_peer: &str,
        request: pr3_protocol::ContinuityRequest,
    ) -> Result<pr3_protocol::ContinuityReply, String>;
}

/// One of the node's `MAX_CONNECTIONS`, given back however its thread ends, a panic
/// included, or when the thread could not be started.
struct Slot(Arc<Node>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Closes a channel when dropped, unwinding included.
struct HangUp<'a>(&'a crate::channel::Channel);

impl Drop for HangUp<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Hangs up a connection still unauthenticated at its deadline; dropped, it lets go.
struct Deadline(Option<Sender<()>>);

impl Deadline {
    fn start(stream: &TcpStream, after: Duration) -> std::io::Result<Self> {
        let stream = stream.try_clone()?;
        let (met, wait) = std::sync::mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("pr3-node-deadline".to_string())
            .spawn(move || {
                if let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(after) {
                    let _ = stream.shutdown(Shutdown::Both);
                }
            })?;
        Ok(Self(Some(met)))
    }

    fn met(&mut self) {
        self.0 = None;
    }
}

pub struct Node {
    name: String,
    key: DeviceKey,
    phones_path: PathBuf,
    phones: Mutex<Vec<Peer>>,
    pairing: Mutex<Option<(String, Instant)>>,
    /// Model clients instead of phones.
    model_server: AtomicBool,
    generator: Arc<dyn Generator>,
    continuity: Mutex<Option<Arc<dyn Continuity>>>,
    connections: AtomicUsize,
    idle: Duration,
    heartbeat: Duration,
}

impl Node {
    /// Opens the node's key and its list of paired phones in `dir`.
    pub fn open(
        dir: &Path,
        name: &str,
        generator: Arc<dyn Generator>,
    ) -> std::io::Result<Arc<Self>> {
        Self::open_with(dir, name, generator, IDLE_TIMEOUT, HEARTBEAT)
    }

    pub(crate) fn open_with(
        dir: &Path,
        name: &str,
        generator: Arc<dyn Generator>,
        idle: Duration,
        heartbeat: Duration,
    ) -> std::io::Result<Arc<Self>> {
        let key = DeviceKey::open(&dir.join("device.key"))?;
        let phones_path = dir.join("phones.json");
        let phones = load_peers(&phones_path)?;
        Ok(Arc::new(Self {
            name: crate::keys::clean_name(name),
            key,
            phones_path,
            phones: Mutex::new(phones),
            pairing: Mutex::new(None),
            model_server: AtomicBool::new(false),
            generator,
            continuity: Mutex::new(None),
            connections: AtomicUsize::new(0),
            idle,
            heartbeat,
        }))
    }

    /// Which devices this node pairs with: phones, as a PR3 computer does and the default,
    /// or model clients, as a model server does. It refuses the other kind with a reason,
    /// and a model server never takes continuity.
    pub fn set_pairing(&self, kind: PairingKind) {
        self.model_server
            .store(kind == PairingKind::ModelClients, Ordering::SeqCst);
    }

    fn pairing_kind(&self) -> PairingKind {
        if self.model_server.load(Ordering::SeqCst) {
            PairingKind::ModelClients
        } else {
            PairingKind::Phones
        }
    }

    pub fn set_continuity(&self, handler: Arc<dyn Continuity>) {
        if let Ok(mut slot) = self.continuity.lock() {
            *slot = Some(handler);
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Listens on `address` (such as `127.0.0.1:7313`) on a background thread. Returns
    /// the address actually bound.
    pub fn serve(self: &Arc<Self>, address: &str) -> std::io::Result<SocketAddr> {
        let listener = TcpListener::bind(address)?;
        let bound = listener.local_addr()?;
        let node = Arc::clone(self);
        std::thread::Builder::new()
            .name("pr3-node".to_string())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    node.accept(stream);
                }
            })?;
        Ok(bound)
    }

    /// Dispatch an accepted blocking stream. Fixed and changing LAN listeners share
    /// the same connection limit, pairing code and authenticated sessions.
    pub fn accept(self: &Arc<Self>, stream: TcpStream) {
        let taken = self.connections.fetch_add(1, Ordering::SeqCst);
        let slot = Slot(Arc::clone(self));
        if taken >= MAX_CONNECTIONS {
            return;
        }
        // A thread that cannot start drops its closure, and the slot with it.
        let _ = std::thread::Builder::new()
            .name("pr3-node-connection".to_string())
            .spawn(move || {
                if let Err(e) = slot.0.handle(&stream) {
                    eprintln!("PR3 node: connection ended: {e}");
                }
            });
    }

    /// Whether a phone can still use the current one-time code.
    pub fn pairing_active(&self) -> bool {
        self.pairing.lock().is_ok_and(|pairing| {
            pairing
                .as_ref()
                .is_some_and(|(_, until)| Instant::now() < *until)
        })
    }

    /// A fresh six-digit code, valid for one pairing attempt within two minutes. Any
    /// earlier code stops working.
    pub fn start_pairing(&self) -> std::io::Result<PairingCode> {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let code = format!("{:06}", u32::from_le_bytes(bytes) % 1_000_000);
        if let Ok(mut pairing) = self.pairing.lock() {
            *pairing = Some((code.clone(), Instant::now() + PAIRING_WINDOW));
        }
        Ok(PairingCode {
            code,
            expires_in: PAIRING_WINDOW,
        })
    }

    /// The phones paired with this node.
    pub fn phones(&self) -> Vec<Peer> {
        self.phones.lock().map(|p| p.clone()).unwrap_or_default()
    }

    /// Forgets a phone: its sessions are refused from now on.
    pub fn forget(&self, id: &str) -> std::io::Result<bool> {
        let mut phones = self
            .phones
            .lock()
            .map_err(|_| std::io::Error::other("phone list unavailable"))?;
        let mut updated = phones.clone();
        updated.retain(|p| p.id() != id);
        let removed = updated.len() != phones.len();
        if removed {
            save_peers(&self.phones_path, &updated)?;
            *phones = updated;
        }
        Ok(removed)
    }

    fn handle(&self, stream: &TcpStream) -> Result<(), HybridError> {
        self.handle_within(stream, HANDSHAKE_DEADLINE)
    }

    pub(crate) fn handle_within(
        &self,
        stream: &TcpStream,
        deadline: Duration,
    ) -> Result<(), HybridError> {
        stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        stream.set_nodelay(true)?;
        let mut deadline = Deadline::start(stream, deadline)?;
        let hello = read_frame(stream)?;
        let asked = if hello == SESSION_HELLO {
            return self.session(stream, &mut deadline);
        } else if hello == PAIR_HELLO {
            PairingKind::Phones
        } else if hello == PAIR_MODEL_HELLO {
            PairingKind::ModelClients
        } else {
            return Err(HybridError::Protocol("unknown connection".to_string()));
        };
        let kind = self.pairing_kind();
        if asked != kind {
            // Before the code is taken: a device of the wrong kind does not use it up.
            refuse_pairing(stream, kind.refusal())?;
            return Err(HybridError::Refused(format!(
                "a pairing of the other kind: {}",
                kind.refusal()
            )));
        }
        self.pair(stream, kind)
    }

    fn pair(&self, stream: &TcpStream, kind: PairingKind) -> Result<(), HybridError> {
        // One attempt per code: taken before the phone proves anything, so guessing
        // means asking the user for a new code each time.
        let code = self
            .pairing
            .lock()
            .ok()
            .and_then(|mut p| p.take())
            .filter(|(_, until)| Instant::now() < *until)
            .map(|(code, _)| code)
            .ok_or_else(|| HybridError::Refused("no pairing in progress".to_string()))?;
        let (name, phone_key, channel) = pair_as_node(stream, &self.key, &code, kind)?;
        let phone = Peer::new(&name, &phone_key, None);
        {
            let mut phones = self
                .phones
                .lock()
                .map_err(|_| HybridError::Protocol("phone list unavailable".to_string()))?;
            let mut updated = phones.clone();
            updated.retain(|p| p.public_key != phone.public_key);
            updated.push(phone.clone());
            save_peers(&self.phones_path, &updated)?;
            *phones = updated;
        }
        confirm_pairing(&channel, &self.name)?;
        eprintln!("PR3 node: paired with {} ({})", phone.name, phone.id());
        Ok(())
    }

    fn session(&self, stream: &TcpStream, deadline: &mut Deadline) -> Result<(), HybridError> {
        let known = |key: &[u8; 32]| {
            let hex = to_hex(key);
            self.phones
                .lock()
                .is_ok_and(|phones| phones.iter().any(|p| p.public_key == hex))
        };
        let (phone_key, channel) = accept_session(stream, &self.key, known)?;
        // A paired phone from here: it gets the idle time, not the stranger's deadline.
        deadline.met();
        let phone = self
            .phones()
            .into_iter()
            .find(|p| p.public_key == to_hex(&phone_key))
            .map_or_else(|| "a phone".to_string(), |p| p.name);
        stream.set_read_timeout(Some(self.idle))?;
        let model_server = self.pairing_kind() == PairingKind::ModelClients;
        let keepalive = match channel.recv::<ToNode>()? {
            // The phone compares versions and hangs up on a mismatch.
            ToNode::Hello { keepalive, .. } => {
                let continuity = !model_server
                    && self
                        .continuity
                        .lock()
                        .is_ok_and(|handler| handler.is_some());
                channel.send(&FromNode::Hello {
                    version: VERSION,
                    node: self.name.clone(),
                    model: self.generator.model(),
                    continuity: Some(continuity),
                    embeddings: !model_server && self.generator.embeddings(),
                    shaped: self.generator.shaped(),
                    keepalive: true,
                    engine: self.generator.engine(),
                    build: Some(env!("CARGO_PKG_VERSION").to_string()),
                })?;
                keepalive
            }
            _ => return Err(HybridError::Protocol("expected hello".to_string())),
        };
        // One request per session; a phone that only asked for the model hangs up here.
        let (id, work) = match channel.recv::<ToNode>() {
            Ok(ToNode::Generate { id, request }) => (id, Work::Generate(request)),
            Ok(ToNode::Complete { id, chat }) => (id, Work::Complete(chat)),
            Ok(ToNode::Embed { input }) => {
                if model_server
                    || !known(&phone_key)
                    || !self.generator.embeddings()
                    || !input.valid()
                {
                    return Err(HybridError::Refused("Folder embeddings unavailable".into()));
                }
                let result = self.generator.embed(input);
                if !known(&phone_key) {
                    return Err(HybridError::Refused("Device revoked".into()));
                }
                stream.set_write_timeout(Some(self.idle))?;
                channel.send(&match result {
                    Some(vector) if vector.len() == 2048 => FromNode::Embedded { vector },
                    _ => FromNode::Failed {
                        id: 0,
                        reason: "Embedding unavailable".into(),
                    },
                })?;
                channel.close();
                return Ok(());
            }
            Ok(ToNode::Continuity { request }) => {
                // Hold the peer lock through apply, so revocation cannot race a write,
                // but not through sending the reply: a phone may take the idle time to
                // read it, and the app's commands wait on this lock.
                let answer = {
                    let peers = self
                        .phones
                        .lock()
                        .map_err(|_| HybridError::Refused("Pairing unavailable".into()))?;
                    let peer = to_hex(&phone_key);
                    if !peers.iter().any(|p| p.public_key == peer) {
                        return Err(HybridError::Refused("Device revoked".into()));
                    }
                    let handler = self.continuity.lock().ok().and_then(|h| h.clone());
                    match handler {
                        // A model server keeps nothing of anyone's, whatever it was given.
                        Some(h) if !model_server => h.exchange(&peer, request),
                        _ => Err("Continuity is unavailable on this device".into()),
                    }
                };
                stream.set_write_timeout(Some(self.idle))?;
                channel.send(&match answer {
                    Ok(reply) => FromNode::Continuity { reply },
                    Err(reason) => FromNode::Failed { id: 0, reason },
                })?;
                channel.close();
                return Ok(());
            }
            Ok(_) => return Err(HybridError::Protocol("expected a request".to_string())),
            Err(_) => return Ok(()),
        };
        // Authentication may have happened long before this request. A forgotten phone
        // must not use an idle authenticated connection to start new work after Forget
        // has returned.
        if !known(&phone_key) {
            return Err(HybridError::Refused("Device revoked".into()));
        }
        stream.set_write_timeout(Some(self.idle))?;
        let unserved = match work {
            Work::Generate(_) if !self.generator.serves_requests() => {
                Some("this is a model server: it completes the chats PR3 shapes for it")
            }
            Work::Complete(_) if !self.generator.shaped() => {
                Some("this node answers whole requests, not shaped chats")
            }
            _ => None,
        };
        if let Some(reason) = unserved {
            channel.send(&FromNode::Failed {
                id,
                reason: reason.to_string(),
            })?;
            channel.close();
            return Ok(());
        }
        // While the model runs the phone only listens, so a quiet phone has not gone:
        // the watcher waits for Cancel or a hang-up with no deadline, and closing the
        // channel after the answer ends it. A phone that stops reading is caught when a
        // token cannot be written within the idle time.
        stream.set_read_timeout(None)?;
        let cancelled = AtomicBool::new(false);
        let started = Instant::now();
        // Milliseconds after `started` that the phone last heard from the node, and
        // whether it may still: once the answer is sent, no heartbeat follows it.
        let heard = Mutex::new((Duration::ZERO, true));
        let (finished, finishing) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            // Watches for Cancel, or the phone hanging up, while the model runs.
            scope.spawn(|| {
                while let Ok(message) = channel.recv::<ToNode>() {
                    if matches!(message, ToNode::Cancel { id: c } if c == id) {
                        break;
                    }
                }
                cancelled.store(true, Ordering::Relaxed);
            });
            // Tells a phone that asked that the node is still at work while the model's
            // output is hidden, such as while it plans a tool call.
            if keepalive {
                let (heard, cancelled, channel) = (&heard, &cancelled, &channel);
                scope.spawn(move || {
                    loop {
                        let since = heard.lock().map_or(Duration::ZERO, |h| h.0);
                        let wait = (since + self.heartbeat).saturating_sub(started.elapsed());
                        match finishing.recv_timeout(wait) {
                            Err(RecvTimeoutError::Timeout) => {}
                            _ => return,
                        }
                        let Ok(mut heard) = heard.lock() else { return };
                        if !heard.1 || cancelled.load(Ordering::Relaxed) {
                            return;
                        }
                        if started.elapsed() >= heard.0 + self.heartbeat {
                            let beat = FromNode::Token {
                                id,
                                text: String::new(),
                            };
                            if channel.send(&beat).is_err() {
                                return;
                            }
                            heard.0 = started.elapsed();
                        }
                    }
                });
            }
            // "" only asks whether to go on, while the model's output is hidden.
            let mut on_token = |text: &str| {
                if cancelled.load(Ordering::Relaxed) {
                    return false;
                }
                if text.is_empty() {
                    return true;
                }
                let sent = channel
                    .send(&FromNode::Token {
                        id,
                        text: text.to_string(),
                    })
                    .is_ok();
                if sent && let Ok(mut heard) = heard.lock() {
                    heard.0 = started.elapsed();
                }
                sent
            };
            // A model that panics unwinds through here: the scope then waits for the
            // watcher, which only a closed channel ends, before the panic goes on; the
            // heartbeat ends when `finished` is dropped.
            let _hang_up = HangUp(&channel);
            let result = match &work {
                Work::Generate(request) => self.generator.generate(request, &mut on_token),
                Work::Complete(chat) => self.generator.complete(chat, &mut on_token),
            };
            let answer = match result {
                _ if cancelled.load(Ordering::Relaxed) => FromNode::Failed {
                    id,
                    reason: "cancelled".to_string(),
                },
                Ok(generated) => FromNode::Done { id, generated },
                Err(reason) => FromNode::Failed { id, reason },
            };
            match &answer {
                FromNode::Done { generated, .. } => eprintln!(
                    "PR3 node: answered {phone} with {} ({} tokens, {:.1?})",
                    generated.info.model,
                    generated.info.completion_tokens,
                    started.elapsed()
                ),
                FromNode::Failed { reason, .. } => {
                    eprintln!("PR3 node: did not answer {phone}: {reason}");
                }
                _ => {}
            }
            if let Ok(mut heard) = heard.lock() {
                heard.1 = false;
            }
            drop(finished);
            let _ = channel.send(&answer);
            // Ends the watcher's read.
            channel.close();
        });
        Ok(())
    }
}
