//! Pairing, sessions, revocation and cancellation over real sockets on localhost.

use std::io::Write as _;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pr3_core::{GenerationInfo, InferenceRequest, Message, RequestId, Role, SessionId, Timestamp};
use pr3_protocol::{FromNode, Generated, ShapedChat, ShapedMessage, ToNode, VERSION};

use super::*;

/// Answers with the question's words, one token each, slowly enough to cancel.
struct Echo {
    calls: Mutex<u32>,
}

impl Generator for Echo {
    fn model(&self) -> String {
        "echo".to_string()
    }

    fn generate(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        *self.calls.lock().unwrap() += 1;
        let question = request.messages.last().map_or("", |m| m.content.as_str());
        let mut said = String::new();
        for word in question.split_inclusive(' ') {
            std::thread::sleep(Duration::from_millis(20));
            if !on_token(word) {
                return Err("stopped".to_string());
            }
            said.push_str(word);
        }
        Ok(Generated {
            content: said,
            tool_calls: Vec::new(),
            info: GenerationInfo::default(),
        })
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pr3-hybrid-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn request(text: &str) -> InferenceRequest {
    InferenceRequest {
        id: RequestId(1),
        session: SessionId(1),
        messages: vec![Message::new(Role::User, text.to_string(), Timestamp(1))],
        tools: Vec::new(),
    }
}

/// A node on a free localhost port, and its address.
fn node(name: &str) -> (Arc<Node>, String, PathBuf) {
    let dir = temp(name);
    let generator = Arc::new(Echo {
        calls: Mutex::new(0),
    });
    let node = Node::open(&dir.join("node"), "Test Mac", generator).unwrap();
    let address = node.serve("127.0.0.1:0").unwrap().to_string();
    (node, address, dir)
}

#[test]
fn a_paired_phone_gets_answers_streamed_from_the_node() {
    let (node, address, dir) = node("pair");
    let phone_key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let paired = pair(&address, &code, &phone_key, "Test phone").unwrap();
    assert_eq!(paired.name, "Test Mac");
    assert_eq!(paired.address.as_deref(), Some(address.as_str()));
    let phones = node.phones();
    assert_eq!(phones.len(), 1);
    assert_eq!(phones[0].name, "Test phone");
    assert_eq!(phones[0].public_key, phone_key.public_hex());

    let client = NodeClient::new(phone_key, paired, "Test phone");
    assert_eq!(client.model().unwrap(), "echo");
    let mut streamed = String::new();
    let answer = client
        .generate(
            &request("hello from the phone"),
            &mut |t| streamed.push_str(t),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(answer.content, "hello from the phone");
    assert_eq!(streamed, answer.content);

    // The node's list survives a restart.
    let reopened = Node::open(
        &dir.join("node"),
        "Test Mac",
        Arc::new(Echo {
            calls: Mutex::new(0),
        }),
    );
    assert_eq!(reopened.unwrap().phones().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_code_works_once_wrong_codes_fail_and_nothing_pairs_without_one() {
    let (node, address, dir) = node("codes");
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();

    let refused = pair(&address, "123456", &key, "phone").unwrap_err();
    assert!(
        matches!(
            refused,
            HybridError::Refused(_) | HybridError::Unreachable(_)
        ),
        "{refused}"
    );

    let code = node.start_pairing().unwrap().code;
    let wrong = if code == "000000" { "000001" } else { "000000" };
    let refused = pair(&address, wrong, &key, "phone").unwrap_err();
    assert!(
        refused.to_string().contains("wrong") || matches!(refused, HybridError::Unreachable(_)),
        "{refused}"
    );
    // The right code no longer works either: one attempt per code.
    assert!(pair(&address, &code, &key, "phone").is_err());
    assert!(node.phones().is_empty());
    assert!(
        pair(&address, "12345", &key, "phone").is_err(),
        "codes have six digits"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unknown_and_forgotten_phones_are_refused() {
    let (node, address, dir) = node("revoke");
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let paired = pair(&address, &code, &key, "phone").unwrap();

    // Another device that claims to be paired is turned away.
    let stranger = NodeClient::new(DeviceKey::generate().unwrap(), paired.clone(), "stranger");
    assert!(matches!(stranger.model(), Err(HybridError::Refused(_))));

    let client = NodeClient::new(key, paired.clone(), "phone");
    assert!(client.model().is_ok());
    assert!(node.forget(&paired_phone_id(&node)).unwrap());
    assert!(matches!(client.model(), Err(HybridError::Refused(_))));
    let _ = std::fs::remove_dir_all(dir);
}

fn paired_phone_id(node: &Node) -> String {
    node.phones()[0].id()
}

#[test]
fn cancelling_stops_the_node_mid_answer() {
    let (node, address, dir) = node("cancel");
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let client = NodeClient::new(
        DeviceKey::open(&dir.join("phone/device.key")).unwrap(),
        pair(&address, &code, &key, "phone").unwrap(),
        "phone",
    );
    let long = "word ".repeat(200);
    let cancel = AtomicBool::new(false);
    let mut tokens = 0;
    let result = client.generate(
        &request(&long),
        &mut |_| {
            tokens += 1;
            if tokens == 3 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );
    assert!(matches!(result, Err(HybridError::Cancelled)), "{result:?}");
    assert!(tokens < 50, "the node kept going: {tokens} tokens");
    // A per-task stop and a host shutdown must both cancel the remote request.
    let task_cancel = AtomicBool::new(false);
    let shutdown = AtomicBool::new(false);
    let mut tokens = 0;
    let result = client.generate_with_cancellation(
        &request(&long),
        &mut |_| {
            tokens += 1;
            if tokens == 3 {
                shutdown.store(true, Ordering::Release);
            }
        },
        &|| task_cancel.load(Ordering::Acquire) || shutdown.load(Ordering::Acquire),
    );
    assert!(matches!(result, Err(HybridError::Cancelled)), "{result:?}");
    assert!(tokens < 50);
    // Cancellation of one attempt must leave the node usable by the next.
    let next = client
        .generate(&request("back again"), &mut |_| {}, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(next.content, "back again");
    let _ = std::fs::remove_dir_all(dir);
}

/// Thinks for a long time without a word and never looks at whether to stop, as a node
/// that ignores Cancel or hangs would.
struct Deaf;

impl Generator for Deaf {
    fn model(&self) -> String {
        "deaf".to_string()
    }

    fn generate(
        &self,
        _: &InferenceRequest,
        _: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        std::thread::sleep(Duration::from_secs(20));
        Err("woke up".to_string())
    }
}

#[test]
fn a_node_that_ignores_cancel_does_not_hold_the_phone() {
    let dir = temp("deaf");
    let node = Node::open(&dir.join("node"), "Test Mac", Arc::new(Deaf)).unwrap();
    let address = node.serve("127.0.0.1:0").unwrap().to_string();
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let client = NodeClient::new(
        DeviceKey::open(&dir.join("phone/device.key")).unwrap(),
        pair(&address, &code, &key, "phone").unwrap(),
        "phone",
    );
    let cancel = AtomicBool::new(false);
    let started = std::time::Instant::now();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::Relaxed);
        });
        client.generate(&request("hello"), &mut |_| {}, &cancel)
    });
    assert!(matches!(result, Err(HybridError::Cancelled)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "Stop waited {:?} for the node",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_answer_may_take_longer_than_the_idle_time() {
    let dir = temp("long");
    let generator = Arc::new(Echo {
        calls: Mutex::new(0),
    });
    let idle = Duration::from_millis(200);
    let node = Node::open_with(
        &dir.join("node"),
        "Test Mac",
        generator,
        idle,
        Duration::from_secs(15),
    )
    .unwrap();
    let address = node.serve("127.0.0.1:0").unwrap().to_string();
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let client = NodeClient::new(
        DeviceKey::open(&dir.join("phone/device.key")).unwrap(),
        pair(&address, &code, &key, "phone").unwrap(),
        "phone",
    );
    // 25 words at 20 ms each: the phone says nothing for half a second while it waits.
    let long = "word ".repeat(25);
    let answer = client
        .generate(&request(&long), &mut |_| {}, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(answer.content.split_whitespace().count(), 25);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn garbage_and_silent_connections_do_not_disturb_the_node() {
    let (node, address, dir) = node("garbage");
    let mut junk = TcpStream::connect(&address).unwrap();
    junk.write_all(&[0, 0, 0, 5, 1, 2, 3, 4, 5]).unwrap();
    let mut huge = TcpStream::connect(&address).unwrap();
    huge.write_all(&u32::MAX.to_be_bytes()).unwrap();
    let _silent = TcpStream::connect(&address).unwrap();

    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let client = NodeClient::new(
        DeviceKey::open(&dir.join("phone/device.key")).unwrap(),
        pair(&address, &code, &key, "phone").unwrap(),
        "phone",
    );
    assert_eq!(client.model().unwrap(), "echo");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_unreachable_node_is_reported_as_such() {
    let dir = temp("unreachable");
    let key = DeviceKey::open(&dir.join("device.key")).unwrap();
    let node = Peer::new("gone", &[7u8; 32], Some("127.0.0.1:1".to_string()));
    let client = NodeClient::new(key, node, "phone");
    assert!(matches!(client.model(), Err(HybridError::Unreachable(_))));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_stranger_trickling_a_handshake_is_hung_up_on_at_the_deadline() {
    let dir = temp("trickle");
    let echo = Arc::new(Echo {
        calls: Mutex::new(0),
    });
    let node = Node::open(&dir.join("node"), "Test Mac", echo).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    // The longest frame, a byte at a time: every read is well inside its own timeout.
    std::thread::spawn(move || {
        let mut stream = TcpStream::connect(address).unwrap();
        let _ = stream.write_all(&65_535u32.to_be_bytes());
        for _ in 0..80 {
            std::thread::sleep(Duration::from_millis(50));
            if stream.write_all(&[0]).is_err() {
                break;
            }
        }
    });
    let (stream, _) = listener.accept().unwrap();
    let started = std::time::Instant::now();
    assert!(
        node.handle_within(&stream, Duration::from_millis(300))
            .is_err()
    );
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "held for {:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A model that crashes the thread answering.
struct Crashes;

impl Generator for Crashes {
    fn model(&self) -> String {
        "crashes".to_string()
    }

    fn generate(
        &self,
        _: &InferenceRequest,
        _: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        panic!("the model crashed")
    }
}

#[test]
fn a_connection_that_panics_gives_its_slot_back() {
    let dir = temp("panic");
    let node = Node::open(&dir.join("node"), "Test Mac", Arc::new(Crashes)).unwrap();
    let address = node.serve("127.0.0.1:0").unwrap().to_string();
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let client = NodeClient::new(
        DeviceKey::open(&dir.join("phone/device.key")).unwrap(),
        pair(&address, &code, &key, "phone").unwrap(),
        "phone",
    );
    // More crashes than the node has connections.
    for _ in 0..10 {
        let crashed = client.generate(&request("hello"), &mut |_| {}, &AtomicBool::new(false));
        assert!(crashed.is_err());
    }
    // The last crash's slot comes back just after its connection closes.
    let model = (0..20).find_map(|_| {
        client.model().ok().or_else(|| {
            std::thread::sleep(Duration::from_millis(50));
            None
        })
    });
    assert_eq!(model.as_deref(), Some("crashes"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_unreachable_node_is_not_tried_again_at_once() {
    let dir = temp("away");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let key = DeviceKey::open(&dir.join("device.key")).unwrap();
    let client = NodeClient::new(
        key,
        Peer::new("away", &[7u8; 32], Some(address.clone())),
        "phone",
    );
    let first = client.model().unwrap_err().to_string();
    assert!(!first.contains("trying again"), "{first}");
    // Back on its address, it is still not asked until the wait is over.
    if let Ok(back) = std::net::TcpListener::bind(&address) {
        back.set_nonblocking(true).unwrap();
        let result = client.generate(&request("hello"), &mut |_| {}, &AtomicBool::new(false));
        let Err(HybridError::Unreachable(again)) = result else {
            panic!("{result:?}")
        };
        assert!(again.to_string().contains("trying again in"), "{again}");
        assert_eq!(
            back.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_request_too_large_to_send_is_refused_before_connecting() {
    let dir = temp("large");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let key = DeviceKey::open(&dir.join("device.key")).unwrap();
    let client = NodeClient::new(key, Peer::new("node", &[7u8; 32], Some(address)), "phone");
    let huge = request(&"x".repeat(pr3_protocol::MAX_MESSAGE_BYTES));
    let result = client.generate(&huge, &mut |_| {}, &AtomicBool::new(false));
    assert!(matches!(result, Err(HybridError::TooLarge)), "{result:?}");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn continuity_is_separate_from_generation_authenticated_and_revocable() {
    use pr3_protocol::{ContinuityPage, ContinuityReply, ContinuityRequest};
    struct Handler(Mutex<Vec<String>>);
    impl Continuity for Handler {
        fn exchange(
            &self,
            peer: &str,
            request: ContinuityRequest,
        ) -> Result<ContinuityReply, String> {
            self.0.lock().unwrap().push(peer.into());
            Ok(ContinuityReply {
                acknowledged: 0,
                page: request.page,
            })
        }
    }
    let (node, address, dir) = node("continuity");
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let public = key.public_hex();
    let paired = pair(
        &address,
        &node.start_pairing().unwrap().code,
        &key,
        "Test phone",
    )
    .unwrap();
    let client = NodeClient::new(key, paired, "untrusted display name");
    let request = ContinuityRequest {
        version: 1,
        cursor: 0,
        page: ContinuityPage::default(),
    };
    // A host without a continuity handler cannot service synchronization requests.
    assert!(client.continuity(request.clone()).is_err());
    let handler = Arc::new(Handler(Mutex::new(Vec::new())));
    node.set_continuity(handler.clone());
    client.continuity(request.clone()).unwrap();
    assert_eq!(*handler.0.lock().unwrap(), vec![public.clone()]);
    node.forget(&public[..16]).unwrap();
    assert!(client.continuity(request).is_err());
    assert_eq!(handler.0.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn forgetting_a_phone_retries_a_failed_save() {
    let (node, address, dir) = node("retry-revocation");
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    pair(&address, &node.start_pairing().unwrap().code, &key, "phone").unwrap();
    let id = paired_phone_id(&node);
    let staging = dir.join("node/phones.json.partial");
    std::fs::create_dir(&staging).unwrap();
    assert!(node.forget(&id).is_err());
    assert_eq!(paired_phone_id(&node), id);
    std::fs::remove_dir(staging).unwrap();
    assert!(node.forget(&id).unwrap());
    assert!(
        crate::keys::load_peers(&dir.join("node/phones.json"))
            .unwrap()
            .is_empty()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn forgetting_a_phone_refuses_generation_on_an_authenticated_idle_connection() {
    let dir = temp("revoke-idle-session");
    let generator = Arc::new(Echo {
        calls: Mutex::new(0),
    });
    let node = Node::open(&dir.join("node"), "Test Mac", generator.clone()).unwrap();
    let address = node.serve("127.0.0.1:0").unwrap().to_string();
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = node.start_pairing().unwrap().code;
    let paired = pair(&address, &code, &key, "phone").unwrap();
    let stream = TcpStream::connect(&address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let channel = crate::pairing::open_session(&stream, &key, &paired.key().unwrap()).unwrap();
    channel
        .send(&ToNode::Hello {
            version: VERSION,
            device: "phone".into(),
            keepalive: false,
        })
        .unwrap();
    assert!(matches!(
        channel.recv::<FromNode>().unwrap(),
        FromNode::Hello { .. }
    ));
    assert!(node.forget(&paired_phone_id(&node)).unwrap());
    channel
        .send(&ToNode::Generate {
            id: 1,
            request: request("after revocation"),
        })
        .unwrap();
    assert!(channel.recv::<FromNode>().is_err());
    assert_eq!(*generator.calls.lock().unwrap(), 0);
    channel.close();
    // Fresh authentication is refused too; no work was admitted by either route.
    assert!(NodeClient::new(key, paired, "phone").model().is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_device_key_a_crash_left_unwritten_is_replaced_and_damage_is_still_reported() {
    let dir = temp("unfinished-key");
    let path = dir.join("device.key");
    // Earlier builds created the file, then wrote the key: a crash left one of these.
    for left in ["", "\n", "3f9a0c"] {
        std::fs::write(&path, left).unwrap();
        let key = DeviceKey::open(&path).unwrap();
        assert_eq!(
            DeviceKey::open(&path).unwrap().public_hex(),
            key.public_hex()
        );
        #[cfg(unix)]
        assert_eq!(mode(&path), 0o600);
    }
    std::fs::write(&path, "not a key").unwrap();
    assert!(DeviceKey::open(&path).is_err());
    assert!(!dir.join("device.key.partial").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn first_opens_at_the_same_time_agree_on_one_device_key() {
    let dir = temp("first-opens");
    let path = dir.join("device.key");
    let start = std::sync::Barrier::new(16);
    let keys: Vec<String> = std::thread::scope(|s| {
        let opens: Vec<_> = (0..16)
            .map(|_| {
                s.spawn(|| {
                    start.wait();
                    DeviceKey::open(&path).unwrap().public_hex()
                })
            })
            .collect();
        opens.into_iter().map(|open| open.join().unwrap()).collect()
    });
    assert!(keys.iter().all(|key| *key == keys[0]));
    assert_eq!(DeviceKey::open(&path).unwrap().public_hex(), keys[0]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_node_address_gets_the_default_port_only_where_it_names_none() {
    let port = crate::DEFAULT_PORT;
    for (address, expected) in [
        ("mac.local", format!("mac.local:{port}")),
        ("192.168.1.5", format!("192.168.1.5:{port}")),
        ("192.168.1.5:9000", "192.168.1.5:9000".to_string()),
        (" mac.local:9000 ", "mac.local:9000".to_string()),
        // Bare, the last group of an IPv6 address is not a port.
        ("fe80::1", format!("[fe80::1]:{port}")),
        ("::1", format!("[::1]:{port}")),
        ("2001:db8::7313", format!("[2001:db8::7313]:{port}")),
        ("[::1]", format!("[::1]:{port}")),
        ("[fe80::1]:9000", "[fe80::1]:9000".to_string()),
    ] {
        let with_port = crate::client::with_port(address);
        assert_eq!(with_port, expected, "{address}");
        assert!(
            with_port.parse::<std::net::SocketAddr>().is_ok() || with_port.contains("local"),
            "{with_port}"
        );
    }
}

/// While another process creates the key it holds the lock: an open waits, then takes
/// that key instead of writing its own over it.
#[test]
fn an_open_waits_for_the_device_key_another_process_is_creating() {
    let dir = temp("other-process");
    let path = dir.join("device.key");
    let Some(other) = crate::keys::lock_beside(&path) else {
        return;
    };
    let opening = std::thread::spawn({
        let path = path.clone();
        move || DeviceKey::open(&path).map(|key| key.public_hex())
    });
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !opening.is_finished(),
        "opened while the key was being made"
    );
    let theirs = DeviceKey::generate().unwrap();
    std::fs::write(&path, to_hex(&theirs.private)).unwrap();
    drop(other);
    assert_eq!(opening.join().unwrap().unwrap(), theirs.public_hex());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Another process saving the same peers file holds the lock beside it; a save here waits
/// for it instead of removing the file that stages the other's.
#[test]
fn a_save_waits_for_another_process_saving_the_same_peers() {
    let dir = temp("peers-other-process");
    let path = dir.join("phones.json");
    let Some(other) = crate::keys::lock_beside(&path) else {
        return;
    };
    // What the other process is staging.
    std::fs::write(dir.join("phones.json.partial"), "[]").unwrap();
    let saving = std::thread::spawn({
        let path = path.clone();
        move || crate::save_peers(&path, &[Peer::new("Phone", &[9u8; 32], None)])
    });
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !saving.is_finished(),
        "saved while another process was saving"
    );
    assert!(dir.join("phones.json.partial").exists());
    drop(other);
    saving.join().unwrap().unwrap();
    assert_eq!(crate::load_peers(&path).unwrap()[0].name, "Phone");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_saved_node_reads_back_whole_and_private() {
    let dir = temp("saved-node");
    let path = dir.join("node.json");
    let node = Peer::new("Mac", &[7u8; 32], Some("10.0.0.2:7878".to_string()));
    // What a crash left mid-save is cleared by the next save.
    std::fs::write(dir.join("node.json.partial"), "{\"na").unwrap();
    node.save(&path).unwrap();
    let back: Peer = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(back, node);
    assert!(!dir.join("node.json.partial").exists());
    #[cfg(unix)]
    assert_eq!(mode(&path), 0o600);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A model server's generator: completes a shaped chat with its last message's words, one
/// token each, after `quiet` without a word, and answers no whole requests.
struct Server {
    quiet: Duration,
}

impl Generator for Server {
    fn model(&self) -> String {
        "Qwen4-35B-A3B".to_string()
    }

    fn generate(
        &self,
        _: &InferenceRequest,
        _: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        Err("a model server answers no whole requests".to_string())
    }

    fn shaped(&self) -> bool {
        true
    }

    fn serves_requests(&self) -> bool {
        false
    }

    fn engine(&self) -> Option<String> {
        Some("test".to_string())
    }

    fn complete(
        &self,
        chat: &ShapedChat,
        on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        // Out of sight, as while the model plans a tool call: it only asks whether to go on.
        let until = std::time::Instant::now() + self.quiet;
        while std::time::Instant::now() < until {
            if !on_token("") {
                return Err("stopped".to_string());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let last = chat.messages.last().map_or("", |m| m.content.as_str());
        let mut said = String::new();
        for word in last.split_inclusive(' ') {
            std::thread::sleep(Duration::from_millis(20));
            if !on_token(word) {
                return Err("stopped".to_string());
            }
            said.push_str(word);
        }
        Ok(Generated {
            content: said,
            tool_calls: Vec::new(),
            info: GenerationInfo::default(),
        })
    }
}

/// A model server on a free localhost port, and its address.
fn server(name: &str, quiet: Duration, heartbeat: Duration) -> (Arc<Node>, String, PathBuf) {
    let dir = temp(name);
    let node = Node::open_with(
        &dir.join("server"),
        "GPU server",
        Arc::new(Server { quiet }),
        Duration::from_secs(120),
        heartbeat,
    )
    .unwrap();
    node.set_pairing(PairingKind::ModelClients);
    let address = node.serve("127.0.0.1:0").unwrap().to_string();
    (node, address, dir)
}

fn chat(text: &str) -> ShapedChat {
    ShapedChat {
        messages: vec![ShapedMessage {
            role: Role::User,
            content: text.to_string(),
            tool_calls: Vec::new(),
            saved_evidence: false,
        }],
        ..ShapedChat::default()
    }
}

/// Opens a session by hand and says hello, as a device of any age would.
fn session(
    address: &str,
    key: &DeviceKey,
    node: &Peer,
    keepalive: bool,
) -> (TcpStream, crate::channel::Channel, FromNode) {
    let stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let channel = crate::pairing::open_session(&stream, key, &node.key().unwrap()).unwrap();
    channel
        .send(&ToNode::Hello {
            version: VERSION,
            device: "phone".into(),
            keepalive,
        })
        .unwrap();
    let hello = channel.recv::<FromNode>().unwrap();
    (stream, channel, hello)
}

#[test]
fn each_kind_of_node_refuses_the_other_kinds_pairing_with_its_reason() {
    let (computer, computer_at, dir) = node("kinds");
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let code = computer.start_pairing().unwrap().code;
    let refused = pair_model(&computer_at, &code, &key, "phone").unwrap_err();
    assert!(
        matches!(&refused, HybridError::Refused(why) if why.contains("PR3 computer")),
        "{refused}"
    );
    // The wrong kind did not use the code up.
    pair(&computer_at, &code, &key, "phone").unwrap();
    assert_eq!(computer.phones().len(), 1);

    let (server, server_at, server_dir) =
        server("kinds-server", Duration::ZERO, Duration::from_secs(15));
    let code = server.start_pairing().unwrap().code;
    let refused = pair(&server_at, &code, &key, "phone").unwrap_err();
    assert!(
        matches!(&refused, HybridError::Refused(why) if why.contains("model server")),
        "{refused}"
    );
    assert!(server.phones().is_empty());
    let paired = pair_model(&server_at, &code, &key, "phone").unwrap();
    assert_eq!(paired.name, "GPU server");
    assert_eq!(server.phones().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(server_dir);
}

#[test]
fn a_pairing_whose_first_frame_was_swapped_on_the_way_fails() {
    use crate::pairing::{pair_as_node, pair_as_phone};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let dir = temp("swapped");
    let node_key = DeviceKey::open(&dir.join("node.key")).unwrap();
    let phone_key = DeviceKey::open(&dir.join("phone.key")).unwrap();
    let node = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        // Someone on the way made the phone's pairing a model pairing.
        crate::channel::read_frame(&stream).unwrap();
        pair_as_node(&stream, &node_key, "123456", PairingKind::ModelClients).map(|_| ())
    });
    let stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let phone = pair_as_phone(&stream, &phone_key, "123456", "phone", PairingKind::Phones);
    assert!(phone.is_err());
    drop(stream);
    assert!(node.join().unwrap().is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_model_server_completes_shaped_chats_and_keeps_a_device_that_asked_posted() {
    let (server, address, dir) = server(
        "complete",
        Duration::from_millis(400),
        Duration::from_millis(50),
    );
    let key_path = dir.join("phone/device.key");
    let key = DeviceKey::open(&key_path).unwrap();
    let paired = pair_model(
        &address,
        &server.start_pairing().unwrap().code,
        &key,
        "phone",
    )
    .unwrap();
    let client = NodeClient::new(key, paired.clone(), "phone");
    assert_eq!(
        client.hello().unwrap(),
        NodeInfo {
            node: "GPU server".into(),
            model: "Qwen4-35B-A3B".into(),
            continuity: Some(false),
            embeddings: false,
            shaped: true,
            engine: Some("test".into()),
            build: Some(env!("CARGO_PKG_VERSION").into()),
        }
    );
    let mut streamed = Vec::new();
    let answer = client
        .complete_with_cancellation(
            &chat("hello from the phone"),
            &mut |t| streamed.push(t.to_string()),
            &|| false,
        )
        .unwrap();
    assert_eq!(answer.content, "hello from the phone");
    // Heartbeats keep the connection, and never reach the host as text.
    assert!(streamed.iter().all(|t| !t.is_empty()), "{streamed:?}");
    assert_eq!(streamed.concat(), answer.content);

    // A Stop while the model works out of sight ends it at once.
    let started = std::time::Instant::now();
    let result = client.complete_with_cancellation(&chat("never said"), &mut |_| {}, &|| {
        started.elapsed() > Duration::from_millis(100)
    });
    assert!(matches!(result, Err(HybridError::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(2));

    // Heartbeats go only to a device that asked: one from before them gets none.
    let key = DeviceKey::open(&key_path).unwrap();
    for keepalive in [true, false] {
        let (_stream, channel, hello) = session(&address, &key, &paired, keepalive);
        assert!(matches!(
            hello,
            FromNode::Hello {
                shaped: true,
                continuity: Some(false),
                ..
            }
        ));
        channel
            .send(&ToNode::Complete {
                id: 9,
                chat: chat("quiet then this"),
            })
            .unwrap();
        let mut beats = 0;
        loop {
            match channel.recv::<FromNode>().unwrap() {
                FromNode::Token { id: 9, text } if text.is_empty() => beats += 1,
                FromNode::Token { id: 9, .. } => {}
                FromNode::Done { id: 9, .. } => break,
                other => panic!("{other:?}"),
            }
        }
        if keepalive {
            assert!(beats >= 3, "{beats} heartbeats in 400 ms of silence");
        } else {
            assert_eq!(beats, 0);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_model_server_answers_no_whole_requests_and_a_computer_no_shaped_chats() {
    let (server, address, dir) = server("work", Duration::ZERO, Duration::from_secs(15));
    let key = DeviceKey::open(&dir.join("phone/device.key")).unwrap();
    let paired = pair_model(
        &address,
        &server.start_pairing().unwrap().code,
        &key,
        "phone",
    )
    .unwrap();
    let client = NodeClient::new(key, paired, "phone");
    let refused = client
        .generate(&request("hello"), &mut |_| {}, &AtomicBool::new(false))
        .unwrap_err();
    assert!(
        matches!(&refused, HybridError::NodeFailed(why) if why.contains("model server")),
        "{refused}"
    );

    let (computer, computer_at, computer_dir) = node("work-computer");
    let key = DeviceKey::open(&computer_dir.join("phone/device.key")).unwrap();
    let paired = pair(
        &computer_at,
        &computer.start_pairing().unwrap().code,
        &key,
        "phone",
    )
    .unwrap();
    let client = NodeClient::new(key, paired, "phone");
    let info = client.hello().unwrap();
    assert!(!info.shaped);
    assert_eq!(info.continuity, Some(false));
    let refused = client
        .complete_with_cancellation(&chat("hello"), &mut |_| {}, &|| false)
        .unwrap_err();
    assert!(
        matches!(&refused, HybridError::Refused(why) if why.contains("not a model server")),
        "{refused}"
    );
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(computer_dir);
}

#[test]
fn a_model_server_takes_no_continuity_even_with_a_handler() {
    use pr3_protocol::{ContinuityPage, ContinuityReply, ContinuityRequest};
    struct Handler(AtomicBool);
    impl Continuity for Handler {
        fn exchange(&self, _: &str, request: ContinuityRequest) -> Result<ContinuityReply, String> {
            self.0.store(true, Ordering::SeqCst);
            Ok(ContinuityReply {
                acknowledged: 0,
                page: request.page,
            })
        }
    }
    let (server, address, dir) = server("no-continuity", Duration::ZERO, Duration::from_secs(15));
    let handler = Arc::new(Handler(AtomicBool::new(false)));
    server.set_continuity(handler.clone());
    let key_path = dir.join("phone/device.key");
    let key = DeviceKey::open(&key_path).unwrap();
    let paired = pair_model(
        &address,
        &server.start_pairing().unwrap().code,
        &key,
        "phone",
    )
    .unwrap();
    let client = NodeClient::new(key, paired.clone(), "phone");
    let request = ContinuityRequest {
        version: 1,
        cursor: 0,
        page: ContinuityPage::default(),
    };
    // The device does not offer it.
    let refused = client.continuity(request.clone()).unwrap_err();
    assert!(matches!(refused, HybridError::Refused(_)), "{refused}");
    // Offered anyway, the server refuses it.
    let key = DeviceKey::open(&key_path).unwrap();
    let (_stream, channel, _) = session(&address, &key, &paired, true);
    channel.send(&ToNode::Continuity { request }).unwrap();
    assert!(matches!(
        channel.recv::<FromNode>().unwrap(),
        FromNode::Failed { .. }
    ));
    assert!(!handler.0.load(Ordering::SeqCst));
    let _ = std::fs::remove_dir_all(dir);
}
