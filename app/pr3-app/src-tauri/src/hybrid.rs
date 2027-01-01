//! The private hybrid in the app (docs Sec. 6.3): a computer lends its model to the
//! phones it paired with, and a paired phone uses it, answering on its own whenever the
//! computer cannot be reached.
//!
//! Pairing enables generation and continuity. Per-item Share/Move selects the data;
//! tools, vault keys and approval authority always stay with the executing device. A
//! request that carries what the phone's memory holds is answered on the phone, since a
//! memory leaves it only by Share or Move.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use pr3_core::InferenceRequest;
use pr3_hybrid::{DeviceKey, Generator, HybridError, Node, NodeClient, Peer};
use pr3_protocol::Generated;
use serde::Serialize;
use tauri::Manager;

use crate::config;
use crate::host::{Backend, Generation, Host};

const NODE_FILE: &str = "node.json";
const KEY_FILE: &str = "device.key";

/// This device's name, as the other side shows it.
pub fn device_name() -> String {
    if cfg!(target_os = "ios") {
        "iPhone".to_string()
    } else if cfg!(target_os = "android") {
        "Android phone".to_string()
    } else {
        computer_name()
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn computer_name() -> String {
    let host = gethostname::gethostname().to_string_lossy().into_owned();
    let name = host.trim_end_matches(".local").replace('-', " ");
    if name.trim().is_empty() {
        "computer".to_string()
    } else {
        name
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
fn computer_name() -> String {
    "computer".to_string()
}

/// On a computer: lends the app's current model to paired phones.
struct HostGenerator {
    app: tauri::AppHandle,
}

impl Generator for HostGenerator {
    #[cfg(desktop)]
    fn embeddings(&self) -> bool {
        self.app
            .try_state::<Arc<crate::vl::Runtime>>()
            .is_some_and(|r| r.enabled() && r.installed())
    }

    #[cfg(desktop)]
    fn embed(&self, input: pr3_protocol::EmbeddingInput) -> Option<Vec<i16>> {
        self.app
            .try_state::<Arc<crate::vl::Runtime>>()?
            .paired(input)
    }

    fn model(&self) -> String {
        self.app.state::<Host>().backend_label()
    }

    fn generate(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        let backend = self.app.state::<Host>().backend();
        let generation = backend.generate_until(request, on_token)?;
        Ok(Generated {
            content: generation.content,
            tool_calls: generation.tool_calls,
            info: generation.info,
        })
    }
}

/// Starts the node if the config asks for it. Returns it for the pairing commands.
pub fn start_node(
    app: &tauri::AppHandle,
    dir: &Path,
    settings: &config::Node,
) -> Option<crate::NodeHandle> {
    if !settings.serve {
        return None;
    }
    let generator = Arc::new(HostGenerator { app: app.clone() });
    let started = Node::open(dir, &device_name(), generator).and_then(|node| {
        node.set_continuity(Arc::new(crate::continuity::NodeSync(app.clone())));
        // In auto mode keep the simulator listener, then bind the same actual port
        // on individual LAN interfaces only when a phone needs it.
        let bound = match settings.listen.strip_prefix("auto:") {
            Some(port) => node.serve(&format!("{}:{port}", std::net::Ipv4Addr::LOCALHOST))?,
            None => node.serve(&settings.listen)?,
        };
        Ok((node, bound))
    });
    match started {
        Ok((node, bound)) => {
            eprintln!(
                "PR3 node: {} lends its model on {bound} to {} paired phone(s)",
                node.name(),
                node.phones().len()
            );
            // Debug builds only: a pairing code at startup, for testing pairing from a
            // simulator or emulator without clicking through the computer's window.
            #[cfg(debug_assertions)]
            if std::env::var_os("PR3_PAIR_ON_START").is_some()
                && let Ok(code) = node.start_pairing()
            {
                eprintln!("PR3 node: pairing code {}", code.code);
            }
            Some(crate::NodeHandle {
                #[cfg(desktop)]
                network: crate::lan::Network::new(
                    &node,
                    bound,
                    settings.listen.starts_with("auto:"),
                ),
                node,
            })
        }
        Err(e) => {
            eprintln!("PR3 node: not started: {e}");
            None
        }
    }
}

/// On a phone: the computer it paired with, if any.
#[derive(Clone, Default)]
pub struct Link(Arc<RwLock<Option<Arc<NodeClient>>>>);

impl Link {
    /// Restores the pairing stored in `dir`.
    pub fn open(dir: &Path) -> Self {
        let link = Self::default();
        let restored = std::fs::read_to_string(dir.join(NODE_FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<Peer>(&text).ok())
            .and_then(|node| {
                let key = DeviceKey::open(&dir.join(KEY_FILE)).ok()?;
                Some(NodeClient::new(key, node, &device_name()))
            });
        if let Some(client) = restored {
            eprintln!("PR3: paired with {}", client.node().name);
            link.set(Some(Arc::new(client)));
        }
        link
    }

    fn get(&self) -> Option<Arc<NodeClient>> {
        self.0.read().ok().and_then(|c| c.clone())
    }

    fn set(&self, client: Option<Arc<NodeClient>>) {
        if let Ok(mut current) = self.0.write() {
            *current = client;
        }
    }

    /// Pairs with the computer at `address` and stores it.
    pub fn pair(&self, dir: &Path, address: &str, code: &str) -> Result<Peer, String> {
        let key = DeviceKey::open(&dir.join(KEY_FILE)).map_err(|e| e.to_string())?;
        let node =
            pr3_hybrid::pair(address, code, &key, &device_name()).map_err(|e| e.to_string())?;
        node.save(&dir.join(NODE_FILE)).map_err(|e| e.to_string())?;
        self.set(Some(Arc::new(NodeClient::new(
            key,
            node.clone(),
            &device_name(),
        ))));
        Ok(node)
    }

    /// Forgets the computer. It keeps this phone on its list until removed there too,
    /// but this phone no longer sends it anything.
    pub fn unpair(&self, dir: &Path) -> Result<(), String> {
        match std::fs::remove_file(dir.join(NODE_FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
        self.set(None);
        Ok(())
    }

    pub fn client(&self) -> Option<Arc<NodeClient>> {
        self.0.read().ok().and_then(|c| c.clone())
    }

    pub fn node(&self) -> Option<Peer> {
        self.get().map(|c| c.node().clone())
    }
}

/// On a phone: asks the paired computer first, and this phone's own model when the
/// computer cannot be reached or fails.
pub struct Delegating {
    link: Link,
    local: Arc<dyn Backend>,
    cancel: AtomicBool,
    /// The computer's model, once it has answered.
    remote_model: RwLock<Option<String>>,
    /// Whether the last attempt to reach the computer failed.
    unreachable: AtomicBool,
}

impl Delegating {
    pub fn new(link: Link, local: Arc<dyn Backend>) -> Self {
        Self {
            link,
            local,
            cancel: AtomicBool::new(false),
            remote_model: RwLock::new(None),
            unreachable: AtomicBool::new(false),
        }
    }
}

impl Backend for Delegating {
    fn supports_search_routing(&self) -> bool {
        self.local.supports_search_routing() || self.link.get().is_some()
    }

    fn answers_on_device(&self) -> bool {
        self.link.get().is_none()
    }

    fn workbook_reply(
        &self,
        prompt: &pr3_workbook::Prompt,
        cancel: &AtomicBool,
    ) -> Option<Result<String, String>> {
        self.local.workbook_reply(prompt, cancel)
    }

    fn generate_memory_review(
        &self,
        request: &InferenceRequest,
        cancel: &AtomicBool,
    ) -> Option<Result<Generation, String>> {
        // Never ask the paired node to inspect the phone's private memory pool.
        self.local.generate_memory_review(request, cancel)
    }

    fn label(&self) -> String {
        let local = self.local.label();
        match self.link.get() {
            Some(client) => {
                let model = self.remote_model.read().ok().and_then(|m| m.clone());
                let node = &client.node().name;
                if self.unreachable.load(Ordering::Relaxed) {
                    return format!("{local} here ({node} unreachable)");
                }
                match model {
                    Some(model) => format!("{model} on {node}, else {local}"),
                    None => format!("{node}, else {local}"),
                }
            }
            None => local,
        }
    }

    fn generate(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        self.cancel.store(false, Ordering::Relaxed);
        self.generate_cancellable(request, on_token, &self.cancel)
    }

    fn generate_cancellable(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str),
        cancel: &AtomicBool,
    ) -> Result<Generation, String> {
        if cancel.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire) {
            return Err("cancelled".to_string());
        }
        if let Some(client) = self.link.get() {
            // Once a consumer has displayed or spoken the remote answer, a
            // second generation cannot safely be appended to that same stream.
            let mut published = false;
            let mut forward = |text: &str| {
                published |= !text.is_empty();
                on_token(text);
            };
            match client.generate_with_cancellation(request, &mut forward, &|| {
                cancel.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire)
            }) {
                Ok(generated) => {
                    self.unreachable.store(false, Ordering::Relaxed);
                    if let Ok(mut model) = self.remote_model.write() {
                        *model = Some(generated.info.model.clone());
                    }
                    return Ok(Generation {
                        content: generated.content,
                        tool_calls: generated.tool_calls,
                        info: generated.info,
                    });
                }
                Err(HybridError::Cancelled) => return Err("cancelled".to_string()),
                Err(e) if published => {
                    self.unreachable.store(true, Ordering::Relaxed);
                    return Err(format!("The computer stopped mid-answer. {e}"));
                }
                // The computer is fine; this request is too large to send it.
                Err(HybridError::TooLarge) => {
                    eprintln!("PR3: request too large for the computer; answering on this phone");
                }
                // Unreachable, refused or failed: this phone answers instead.
                Err(e) => {
                    self.unreachable.store(true, Ordering::Relaxed);
                    eprintln!("PR3: {e}; answering on this phone");
                }
            }
        }
        self.local.generate_cancellable(request, on_token, cancel)
    }

    /// What the user's memory holds stays on this phone (docs Sec. 6.3).
    fn generate_on_device(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str),
        cancel: &AtomicBool,
    ) -> Result<Generation, String> {
        if cancel.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire) {
            return Err("cancelled".to_string());
        }
        self.local.generate_on_device(request, on_token, cancel)
    }

    /// Only while this phone answers itself: the computer reads its own conversation.
    fn read_ahead(&self, request: &InferenceRequest, opening: &str) -> Box<dyn FnOnce() + Send> {
        match self.link.get() {
            Some(_) => Box::new(|| {}),
            None => self.local.read_ahead(request, opening),
        }
    }

    /// Also with a computer linked: what this phone reads may be from before the link.
    fn end_reading(&self) {
        self.local.end_reading();
    }

    fn end_speech(&self) {
        self.local.end_speech();
    }

    fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.local.stop();
    }
}

#[cfg(test)]
mod memory_review_tests {
    use super::*;

    #[test]
    fn a_phone_without_a_model_can_use_its_paired_computer() {
        struct Remote;
        impl Generator for Remote {
            fn model(&self) -> String {
                "remote".into()
            }
            fn generate(
                &self,
                _: &InferenceRequest,
                _: &mut dyn FnMut(&str) -> bool,
            ) -> Result<Generated, String> {
                Ok(Generated {
                    content: "Answer from the computer".into(),
                    tool_calls: vec![],
                    info: Default::default(),
                })
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let computer = Node::open(&dir.path().join("node"), "Computer", Arc::new(Remote)).unwrap();
        let address = computer.serve("127.0.0.1:0").unwrap().to_string();
        let link = Link::default();
        link.pair(
            &dir.path().join("phone"),
            &address,
            &computer.start_pairing().unwrap().code,
        )
        .unwrap();
        let phone = Delegating::new(link, Arc::new(crate::host::NoModel));
        let request = InferenceRequest {
            id: pr3_core::RequestId(1),
            session: pr3_core::SessionId(1),
            tools: vec![],
            messages: vec![pr3_core::Message::new(
                pr3_core::Role::User,
                "Hello".into(),
                crate::host::now(),
            )],
        };
        assert_eq!(
            phone.generate(&request, &mut |_| {}).unwrap().content,
            "Answer from the computer"
        );
        // Local-only context must still stay here, even with a working peer.
        assert_eq!(
            phone
                .generate_on_device(&request, &mut |_| panic!(), &AtomicBool::new(false))
                .err()
                .as_deref(),
            Some(crate::host::MODEL_REQUIRED)
        );
        let id = computer.phones()[0].id();
        computer.forget(&id).unwrap();
        assert_eq!(
            phone.generate(&request, &mut |_| panic!()).err().as_deref(),
            Some(crate::host::MODEL_REQUIRED)
        );
    }

    #[test]
    fn fallback_is_only_allowed_before_the_first_remote_piece() {
        struct Interrupted;
        impl Generator for Interrupted {
            fn model(&self) -> String {
                "interrupted".into()
            }
            fn generate(
                &self,
                request: &InferenceRequest,
                emit: &mut dyn FnMut(&str) -> bool,
            ) -> Result<Generated, String> {
                if request.messages[0].content == "after" {
                    emit("Remote sentence.");
                }
                Err("generation interrupted".into())
            }
        }
        struct Local;
        impl Backend for Local {
            fn label(&self) -> String {
                "local".into()
            }
            fn generate(
                &self,
                _: &InferenceRequest,
                emit: &mut dyn FnMut(&str),
            ) -> Result<Generation, String> {
                emit("Local sentence.");
                Ok(Generation::default())
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "pr3-interrupted-{}-{}",
            std::process::id(),
            crate::host::now().0
        ));
        let node = Node::open(&dir.join("node"), "Computer", Arc::new(Interrupted)).unwrap();
        let address = node.serve("127.0.0.1:0").unwrap().to_string();
        let link = Link::default();
        link.pair(
            &dir.join("phone"),
            &address,
            &node.start_pairing().unwrap().code,
        )
        .unwrap();
        let backend = Delegating::new(link, Arc::new(Local));
        for (when, expected, success) in [
            ("before", "Local sentence.", true),
            ("after", "Remote sentence.", false),
        ] {
            let request = InferenceRequest {
                id: pr3_core::RequestId(1),
                session: pr3_core::SessionId(1),
                tools: vec![],
                messages: vec![pr3_core::Message::new(
                    pr3_core::Role::User,
                    when.into(),
                    crate::host::now(),
                )],
            };
            let mut heard = String::new();
            let answer = backend.generate(&request, &mut |piece| heard.push_str(piece));
            assert_eq!(heard, expected);
            assert_eq!(answer.is_ok(), success);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn paired_phones_never_delegate_private_memory_comparisons() {
        struct LocalOnly;
        impl Backend for LocalOnly {
            fn label(&self) -> String {
                "local-only fixture".into()
            }
            fn generate(
                &self,
                _: &InferenceRequest,
                _: &mut dyn FnMut(&str),
            ) -> Result<Generation, String> {
                panic!("private comparison used ordinary generation")
            }
            fn generate_memory_review(
                &self,
                request: &InferenceRequest,
                _: &AtomicBool,
            ) -> Option<Result<Generation, String>> {
                assert!(request.tools.is_empty());
                assert_eq!(request.messages[0].content, "sensitive device-only fixture");
                Some(Ok(Generation {
                    content: r#"{"matches":[]}"#.into(),
                    ..Generation::default()
                }))
            }
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let link = Link::default();
        link.set(Some(Arc::new(NodeClient::new(
            DeviceKey::generate().unwrap(),
            Peer {
                name: "paired fixture".into(),
                public_key: "00".repeat(32),
                paired_at: 1,
                address: Some(listener.local_addr().unwrap().to_string()),
            },
            "test phone",
        ))));
        let backend = Delegating::new(link, Arc::new(LocalOnly));
        let request = InferenceRequest {
            id: crate::memory::semantic::REQUEST,
            session: pr3_core::SessionId(0),
            tools: vec![],
            messages: vec![pr3_core::Message::new(
                pr3_core::Role::User,
                "sensitive device-only fixture".into(),
                crate::host::now(),
            )],
        };
        assert!(
            backend
                .generate_memory_review(&request, &AtomicBool::new(false))
                .unwrap()
                .is_ok()
        );
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(!backend.unreachable.load(Ordering::Relaxed));
    }

    #[test]
    fn paired_phones_answer_what_carries_memory_themselves() {
        struct Here;
        impl Backend for Here {
            fn label(&self) -> String {
                "this phone".into()
            }
            fn generate(
                &self,
                _: &InferenceRequest,
                _: &mut dyn FnMut(&str),
            ) -> Result<Generation, String> {
                Ok(Generation {
                    content: "answered here".into(),
                    ..Generation::default()
                })
            }
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let link = Link::default();
        link.set(Some(Arc::new(NodeClient::new(
            DeviceKey::generate().unwrap(),
            Peer {
                name: "paired fixture".into(),
                public_key: "00".repeat(32),
                paired_at: 1,
                address: Some(listener.local_addr().unwrap().to_string()),
            },
            "test phone",
        ))));
        let backend = Delegating::new(link, Arc::new(Here));
        let request = InferenceRequest {
            id: pr3_core::RequestId(1),
            session: pr3_core::SessionId(1),
            tools: vec![],
            messages: vec![pr3_core::Message::new(
                pr3_core::Role::User,
                "What you remember about the user: their name is Ada.".into(),
                crate::host::now(),
            )],
        };
        let answer = backend
            .generate_on_device(&request, &mut |_| {}, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(answer.content, "answered here");
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        // Too large to send: answered here, and the computer is not called unreachable.
        let huge = InferenceRequest {
            messages: vec![pr3_core::Message::new(
                pr3_core::Role::User,
                "x".repeat(pr3_protocol::MAX_MESSAGE_BYTES),
                crate::host::now(),
            )],
            ..request
        };
        let answer = backend.generate(&huge, &mut |_| {}).unwrap();
        assert_eq!(answer.content, "answered here");
        assert!(!backend.unreachable.load(Ordering::Relaxed));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

/// What the devices panel shows.
#[derive(Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum DevicesInfo {
    /// A computer lending its model.
    Node {
        name: String,
        network: crate::PairingNetwork,
        phones: Vec<PeerInfo>,
        pairing: bool,
    },
    /// A phone, paired or not.
    Phone { node: Option<PeerInfo> },
    /// Neither: no node configured on this computer.
    Off,
}

#[derive(Serialize)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub address: Option<String>,
    pub paired_at: u64,
}

impl From<&Peer> for PeerInfo {
    fn from(peer: &Peer) -> Self {
        Self {
            id: peer.id(),
            name: peer.name.clone(),
            address: peer.address.clone(),
            paired_at: peer.paired_at,
        }
    }
}
