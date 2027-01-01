//! The phone's side: pairing with a node, and asking it to generate. A computer takes this
//! side too when it connects to a model server.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pr3_core::InferenceRequest;
use pr3_protocol::{FromNode, Generated, ShapedChat, ToNode, VERSION};

use crate::channel::Channel;
use crate::keys::{DeviceKey, Peer};
use crate::pairing::{PairingKind, open_session, pair_as_phone};
use crate::{DEFAULT_PORT, HybridError};

/// How long to try reaching the node before answering on the phone instead.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// A handshake step slower than this means something is wrong.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest silence while the node generates: its first token can take a while on a
/// long conversation, later ones come quickly.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);
/// Bound the wait for Stop even if the node never sends another byte.
const STOP_POLL: Duration = Duration::from_millis(100);
/// The most text one answer may stream; a node that goes on past it is cut off.
const MAX_ANSWER_BYTES: usize = 1 << 20;
/// After the node cannot be reached, the phone answers itself without trying again for
/// this long, doubling on each miss up to `LAST_RETRY`: a turn can ask the model several
/// times, and each try costs `CONNECT_TIMEOUT` per address.
const FIRST_RETRY: Duration = Duration::from_secs(10);
const LAST_RETRY: Duration = Duration::from_secs(120);
/// The one request of a session.
const ID: u64 = 1;

/// `address` with the node's port where it names none. It may be `host`, `host:port`, an
/// IPv6 address alone or in brackets, or `[v6]:port`; the colons of a bare IPv6 address
/// name no port.
pub(crate) fn with_port(address: &str) -> String {
    let address = address.trim();
    if address.parse::<std::net::Ipv6Addr>().is_ok() {
        return format!("[{address}]:{DEFAULT_PORT}");
    }
    let has_port = address.rsplit_once(':').is_some_and(|(host, port)| {
        port.parse::<u16>().is_ok()
            && (!host.contains(':') || (host.starts_with('[') && host.ends_with(']')))
    });
    if has_port {
        address.to_string()
    } else {
        format!("{address}:{DEFAULT_PORT}")
    }
}

fn connect(address: &str) -> Result<TcpStream, HybridError> {
    let targets: Vec<SocketAddr> = with_port(address).to_socket_addrs()?.collect();
    let mut last = None;
    for target in targets {
        match TcpStream::connect_timeout(&target, CONNECT_TIMEOUT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(HybridError::Unreachable(last.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "no such address")
    })))
}

/// Pairs this device with the node at `address`, using the code the node shows. Returns
/// the node, with its address, for the caller to store.
pub fn pair(address: &str, code: &str, key: &DeviceKey, device: &str) -> Result<Peer, HybridError> {
    pair_as(address, code, key, device, PairingKind::Phones)
}

/// Pairs this device, a phone or a computer, with the model server at `address`, using
/// the code it shows. Returns the server, with its address, for the caller to store; a PR3
/// computer refuses.
pub fn pair_model(
    address: &str,
    code: &str,
    key: &DeviceKey,
    device: &str,
) -> Result<Peer, HybridError> {
    pair_as(address, code, key, device, PairingKind::ModelClients).map_err(|e| match e {
        // A PR3 computer from before the kinds hangs up on a hello it does not know.
        HybridError::Unreachable(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            HybridError::Refused(
                "the node hung up: it may be a PR3 computer rather than a model server".into(),
            )
        }
        other => other,
    })
}

fn pair_as(
    address: &str,
    code: &str,
    key: &DeviceKey,
    device: &str,
    kind: PairingKind,
) -> Result<Peer, HybridError> {
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    if code.len() != 6 {
        return Err(HybridError::Refused("the code has six digits".to_string()));
    }
    let stream = connect(address)?;
    let (name, node_key) = pair_as_phone(&stream, key, &code, device, kind)?;
    Ok(Peer::new(
        &name,
        &node_key,
        Some(address.trim().to_string()),
    ))
}

/// What a node says of itself when a session opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    /// The name the node gives itself.
    pub node: String,
    /// The model it lends.
    pub model: String,
    /// Whether it takes continuity. `None` from a node too old to say: a PR3 computer.
    pub continuity: Option<bool>,
    pub embeddings: bool,
    /// It completes shaped chats: a model server.
    pub shaped: bool,
    /// What runs its model, such as "llama.cpp" or "sglang".
    pub engine: Option<String>,
    /// The node's own version.
    pub build: Option<String>,
}

/// A paired node, ready to generate for this device.
pub struct NodeClient {
    key: DeviceKey,
    node: Peer,
    device: String,
    /// Since the node last could not be reached: when to try again, and the wait after.
    away: Mutex<Option<(Instant, Duration)>>,
}

impl NodeClient {
    pub fn new(key: DeviceKey, node: Peer, device: &str) -> Self {
        Self {
            key,
            node,
            device: device.to_string(),
            away: Mutex::new(None),
        }
    }

    /// Connects, unless the node was unreachable a moment ago.
    fn reach(&self, address: &str) -> Result<TcpStream, HybridError> {
        let started = Instant::now();
        if let Some((retry_at, _)) = *self.away()?
            && started < retry_at
        {
            return Err(HybridError::Unreachable(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!(
                    "unreachable a moment ago; trying again in {} s",
                    retry_at.duration_since(started).as_secs().max(1)
                ),
            )));
        }
        // Not held while connecting, which can take a while: a status check or a sync on
        // another thread goes on meanwhile.
        let connected = connect(address);
        let mut away = self.away()?;
        match connected {
            Ok(stream) => {
                *away = None;
                Ok(stream)
            }
            Err(e) => {
                // One that failed meanwhile has set the wait already.
                if !away.is_some_and(|(retry_at, _)| retry_at > started) {
                    let wait = away.map_or(FIRST_RETRY, |(_, wait)| (wait * 2).min(LAST_RETRY));
                    *away = Some((Instant::now() + wait, wait));
                }
                Err(e)
            }
        }
    }

    fn away(&self) -> Result<MutexGuard<'_, Option<(Instant, Duration)>>, HybridError> {
        self.away
            .lock()
            .map_err(|_| HybridError::Protocol("connection state unavailable".into()))
    }

    pub fn continuity(
        &self,
        request: pr3_protocol::ContinuityRequest,
    ) -> Result<pr3_protocol::ContinuityReply, HybridError> {
        let (channel, info) = self.session()?;
        // A model server keeps nothing of the user's: it is not even offered.
        if info.continuity == Some(false) {
            channel.close();
            return Err(HybridError::Refused(
                "Continuity is unavailable on this device".into(),
            ));
        }
        channel.send(&ToNode::Continuity { request })?;
        let result = match channel.recv::<FromNode>()? {
            FromNode::Continuity { reply } => Ok(reply),
            FromNode::Failed { reason, .. } => Err(HybridError::Refused(reason)),
            _ => Err(HybridError::Protocol("Expected continuity reply".into())),
        };
        channel.close();
        result
    }

    pub fn node(&self) -> &Peer {
        &self.node
    }

    /// Connects, authenticates both ways and says hello. Returns the channel and what the
    /// node says of itself.
    fn session(&self) -> Result<(Channel, NodeInfo), HybridError> {
        let address = self
            .node
            .address
            .as_deref()
            .ok_or_else(|| HybridError::Refused("the node has no address".to_string()))?;
        let node_key = self
            .node
            .key()
            .ok_or_else(|| HybridError::Protocol("damaged node key".to_string()))?;
        let stream = self.reach(address)?;
        let channel = open_session(&stream, &self.key, &node_key)?;
        channel.send(&ToNode::Hello {
            version: VERSION,
            device: self.device.clone(),
            keepalive: true,
        })?;
        let info = match channel.recv::<FromNode>()? {
            FromNode::Hello {
                version,
                node,
                model,
                continuity,
                embeddings,
                shaped,
                engine,
                build,
                ..
            } if version == VERSION => NodeInfo {
                node,
                model,
                continuity,
                embeddings,
                shaped,
                engine,
                build,
            },
            FromNode::Hello { version, .. } => {
                return Err(HybridError::Refused(format!(
                    "the node speaks protocol {version}, this device {VERSION}"
                )));
            }
            _ => return Err(HybridError::Protocol("expected hello".to_string())),
        };
        stream.set_read_timeout(Some(ANSWER_TIMEOUT))?;
        Ok((channel, info))
    }

    /// Send a single input only after authenticating an embedding-capable peer.
    pub fn embed(
        &self,
        input: pr3_protocol::EmbeddingInput,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Vec<i16>, HybridError> {
        if !input.valid() {
            return Err(HybridError::TooLarge);
        }
        if cancelled() {
            return Err(HybridError::Cancelled);
        }
        let (channel, info) = self.session()?;
        if !info.embeddings || info.shaped {
            return Err(HybridError::Refused("Folder embeddings unavailable".into()));
        }
        if cancelled() {
            return Err(HybridError::Cancelled);
        }
        channel.send(&ToNode::Embed { input })?;
        channel.answers(STOP_POLL)?;
        let result = channel.recv_until::<FromNode>(ANSWER_TIMEOUT, cancelled);
        channel.close();
        if cancelled() {
            return Err(HybridError::Cancelled);
        }
        match result? {
            FromNode::Embedded { vector } if vector.len() == 2048 => Ok(vector),
            FromNode::Failed { reason, .. } => Err(HybridError::NodeFailed(reason)),
            _ => Err(HybridError::Protocol("Invalid embedding reply".into())),
        }
    }

    /// What the node says of itself, asked over a fresh session.
    pub fn hello(&self) -> Result<NodeInfo, HybridError> {
        let (channel, info) = self.session()?;
        channel.close();
        Ok(info)
    }

    /// The model the node lends, asked over a fresh session.
    pub fn model(&self) -> Result<String, HybridError> {
        self.hello().map(|info| info.model)
    }

    /// Runs `request` on the node, streaming its text to `on_token`. Setting `cancel`
    /// asks the node to stop; the call then returns [`HybridError::Cancelled`].
    pub fn generate(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str),
        cancel: &AtomicBool,
    ) -> Result<Generated, HybridError> {
        self.generate_with_cancellation(request, on_token, &|| cancel.load(Ordering::Relaxed))
    }

    /// Like `generate`, with a predicate so a host can combine task cancellation
    /// and shutdown without letting one task cancel another's inference.
    pub fn generate_with_cancellation(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str),
        cancelled: &(impl Fn() -> bool + Sync),
    ) -> Result<Generated, HybridError> {
        if cancelled() {
            return Err(HybridError::Cancelled);
        }
        let message = ToNode::Generate {
            id: ID,
            request: request.clone(),
        };
        self.run(&message, |_| Ok(()), on_token, cancelled)
    }

    /// Has the model server complete `chat`, which this device shaped, streaming its text
    /// to `on_token`, as [`NodeClient::generate_with_cancellation`] does for a request.
    /// A node that does not complete shaped chats is refused before anything is sent.
    pub fn complete_with_cancellation(
        &self,
        chat: &ShapedChat,
        on_token: &mut dyn FnMut(&str),
        cancelled: &(impl Fn() -> bool + Sync),
    ) -> Result<Generated, HybridError> {
        if cancelled() {
            return Err(HybridError::Cancelled);
        }
        let message = ToNode::Complete {
            id: ID,
            chat: chat.clone(),
        };
        let shaped = |info: &NodeInfo| {
            if info.shaped {
                Ok(())
            } else {
                Err(HybridError::Refused(format!(
                    "{} is not a model server",
                    info.node
                )))
            }
        };
        self.run(&message, shaped, on_token, cancelled)
    }

    /// Sends one request and streams the answer; `accept` may refuse the node first.
    fn run(
        &self,
        message: &ToNode,
        accept: impl FnOnce(&NodeInfo) -> Result<(), HybridError>,
        on_token: &mut dyn FnMut(&str),
        cancelled: &(impl Fn() -> bool + Sync),
    ) -> Result<Generated, HybridError> {
        // Refused before connecting: the node would read all of it, then hang up.
        if pr3_protocol::encode(message).len() > pr3_protocol::MAX_MESSAGE_BYTES {
            return Err(HybridError::TooLarge);
        }
        let (channel, info) = self.session()?;
        if let Err(e) = accept(&info) {
            channel.close();
            return Err(e);
        }
        // Connecting can take seconds; a Stop meanwhile ends the attempt here.
        if cancelled() {
            channel.close();
            return Err(HybridError::Cancelled);
        }
        channel.send(message)?;
        channel.answers(STOP_POLL)?;
        let mut streamed = 0usize;
        let result = loop {
            let message = channel.recv_until::<FromNode>(ANSWER_TIMEOUT, cancelled);
            if cancelled() {
                let _ = channel.send(&ToNode::Cancel { id: ID });
                break Err(HybridError::Cancelled);
            }
            match message {
                // The node is still at work, out of sight.
                Ok(FromNode::Token { id: ID, text }) if text.is_empty() => {}
                Ok(FromNode::Token { id: ID, text }) => {
                    streamed = streamed.saturating_add(text.len());
                    if streamed > MAX_ANSWER_BYTES {
                        break Err(HybridError::Protocol(
                            "the node's answer is too long".to_string(),
                        ));
                    }
                    on_token(&text);
                }
                Ok(FromNode::Done { id: ID, generated }) => break Ok(generated),
                Ok(FromNode::Failed { id: ID, reason }) => {
                    break Err(HybridError::NodeFailed(reason));
                }
                Ok(_) => break Err(HybridError::Protocol("unexpected message".to_string())),
                Err(e) => break Err(HybridError::Unreachable(e)),
            }
        };
        channel.close();
        result
    }
}
