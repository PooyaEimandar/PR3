//! Desktop pairing. Keep the simulator socket, and open private LAN sockets only
//! while pairing or serving a paired phone. No DNS, internet probes or IP cache.
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pr3_hybrid::Node;
use tokio::task::JoinHandle;

use crate::PairingNetwork;

fn eligible(ip: IpAddr, up: bool, point_to_point: bool) -> bool {
    up && !point_to_point
        && match ip {
            IpAddr::V4(ip) => ip.is_private(),
            IpAddr::V6(ip) => ip.is_unique_local(),
        }
}

fn interfaces(port: u16) -> std::io::Result<Vec<SocketAddr>> {
    let mut addresses: Vec<_> = if_addrs::get_if_addrs()?
        .into_iter()
        .filter(|i| eligible(i.ip(), i.is_oper_up(), i.is_p2p()))
        .map(|i| SocketAddr::new(i.ip(), port))
        .collect();
    addresses.sort_unstable();
    addresses.dedup();
    Ok(addresses)
}

pub struct Network {
    bound: SocketAddr,
    automatic: bool,
    listeners: Mutex<BTreeMap<SocketAddr, JoinHandle<()>>>,
}

impl Network {
    pub fn new(node: &Arc<Node>, bound: SocketAddr, automatic: bool) -> Arc<Self> {
        let network = Arc::new(Self {
            bound,
            automatic,
            listeners: Mutex::default(),
        });
        if automatic {
            network.refresh(node);
            // DHCP can change or Wi-Fi can come up with Settings closed.
            let weak = Arc::downgrade(&network);
            let node = Arc::downgrade(node);
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let (Some(network), Some(node)) = (weak.upgrade(), node.upgrade()) else {
                        break;
                    };
                    network.refresh(&node);
                }
            });
        }
        network
    }

    pub fn refresh(&self, node: &Arc<Node>) -> PairingNetwork {
        match self.update(node, interfaces) {
            Ok(addresses) => PairingNetwork {
                addresses,
                problem: None,
            },
            Err(error) => PairingNetwork {
                addresses: vec![],
                problem: Some(error),
            },
        }
    }

    fn update(
        &self,
        node: &Arc<Node>,
        detect: impl FnOnce(u16) -> std::io::Result<Vec<SocketAddr>>,
    ) -> Result<Vec<SocketAddr>, String> {
        if !self.automatic && !self.bound.ip().is_unspecified() {
            if self.bound.ip().is_loopback() {
                return Err(format!(
                    "This computer only. For Wi-Fi pairing, set [node] listen to auto:{} and restart PR3.",
                    self.bound.port()
                ));
            }
            return Ok(vec![self.bound]);
        }
        let mut listeners = self.listeners.lock().map_err(|_| "Pairing unavailable.")?;
        let active = !self.automatic || node.pairing_active() || !node.phones().is_empty();
        let detected = if active {
            detect(self.bound.port())
        } else {
            Ok(Vec::new())
        };
        let desired = detected.as_deref().unwrap_or_default();
        listeners.retain(|addr, task| {
            if desired.contains(addr) && !task.is_finished() {
                return true;
            }
            task.abort();
            false
        });
        if !active {
            return Ok(Vec::new());
        }
        let mut addresses =
            detected.map_err(|_| "Couldn’t read this computer’s network addresses.")?;
        if !self.automatic {
            // An explicitly configured wildcard is already listening.
            addresses.retain(|addr| addr.is_ipv4() == self.bound.is_ipv4());
        }
        if addresses.is_empty() {
            return Err(
                "Connect both devices to the same private Wi-Fi or Ethernet network.".into(),
            );
        }
        if self.automatic {
            let mut last_error = None;
            for addr in &addresses {
                if let std::collections::btree_map::Entry::Vacant(entry) = listeners.entry(*addr) {
                    match listen(node.clone(), *addr) {
                        Ok(task) => {
                            entry.insert(task);
                        }
                        Err(e) => last_error = Some(e),
                    }
                }
            }
            addresses.retain(|addr| listeners.contains_key(addr));
            if addresses.is_empty()
                && let Some(e) = last_error
            {
                return Err(format!("Couldn’t listen on the local network. {e}"));
            }
        }
        Ok(addresses)
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        if let Ok(listeners) = self.listeners.get_mut() {
            for task in listeners.values() {
                task.abort();
            }
        }
    }
}

// Bind before advertising. Cancelling the accept loop releases only the listener;
// a request already authenticated on this interface can finish normally.
fn listen(node: Arc<Node>, address: SocketAddr) -> std::io::Result<JoinHandle<()>> {
    let socket = TcpListener::bind(address)?;
    socket.set_nonblocking(true)?;
    let runtime = tauri::async_runtime::handle();
    let _guard = runtime.inner().enter();
    let listener = tokio::net::TcpListener::from_std(socket)?;
    Ok(tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            if let Ok(stream) = stream.into_std()
                && stream.set_nonblocking(false).is_ok()
            {
                node.accept(stream);
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr3_hybrid::{DeviceKey, Generator, NodeClient, pair};

    struct Model;
    impl Generator for Model {
        fn model(&self) -> String {
            "test model".into()
        }

        fn generate(
            &self,
            _: &pr3_core::InferenceRequest,
            _: &mut dyn FnMut(&str) -> bool,
        ) -> Result<pr3_protocol::Generated, String> {
            Err("unused".into())
        }
    }

    fn network(bound: SocketAddr, automatic: bool) -> Network {
        Network {
            bound,
            automatic,
            listeners: Mutex::default(),
        }
    }

    #[test]
    fn only_active_private_lan_interfaces_are_candidates() {
        for address in ["192.168.3.5", "10.1.2.3", "172.21.4.6", "fd12::5"] {
            let ip = address.parse().unwrap();
            assert!(eligible(ip, true, false));
            assert!(!eligible(ip, false, false));
            assert!(!eligible(ip, true, true));
        }
        for address in [
            "0.0.0.0",
            "127.0.0.1",
            "169.254.10.2",
            "192.0.2.10",
            "::",
            "::1",
            "fe80::1",
            "2001:db8::1",
        ] {
            assert!(!eligible(address.parse().unwrap(), true, false));
        }
    }

    #[test]
    fn explicit_listener_respects_family_port_and_loopback_restriction() {
        let dir = tempfile::tempdir().unwrap();
        let node = Node::open(dir.path(), "Test", Arc::new(Model)).unwrap();
        let detect = |port| {
            Ok(vec![
                SocketAddr::new("10.9.1.3".parse().unwrap(), port),
                SocketAddr::new("fd12::1".parse().unwrap(), port),
            ])
        };
        for (bound, shown) in [
            ("0.0.0.0:8181", "10.9.1.3:8181"),
            ("[::]:5050", "[fd12::1]:5050"),
            ("192.168.1.17:4000", "192.168.1.17:4000"),
        ] {
            let host = network(bound.parse().unwrap(), false);
            assert_eq!(
                host.update(&node, detect).unwrap(),
                [shown.parse::<SocketAddr>().unwrap()]
            );
            assert!(host.listeners.lock().unwrap().is_empty());
        }
        let local = network("127.0.0.1:8181".parse().unwrap(), false);
        assert!(
            local
                .update(&node, detect)
                .unwrap_err()
                .contains("auto:8181")
        );
    }

    #[test]
    fn auto_follows_changes_and_serves_only_bound_addresses_until_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let node = Node::open(dir.path(), "Test", Arc::new(Model)).unwrap();
        // Simulate two interfaces on loopback so this also runs without a LAN.
        let reserve = || TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let unavailable = reserve();
        let busy = unavailable.local_addr().unwrap();
        let host = network(busy, true);
        assert!(
            host.update(&node, |_| panic!("idle LAN discovery"))
                .unwrap()
                .is_empty()
        );
        let code = node.start_pairing().unwrap();
        assert!(node.pairing_active());
        assert!(host.update(&node, |_| Ok(vec![busy])).is_err());
        let free = reserve().local_addr().unwrap();
        let detect = |port| {
            assert_eq!(port, busy.port());
            Ok(vec![busy, free])
        };
        assert_eq!(host.update(&node, detect).unwrap(), [free]);
        assert!(host.update(&node, |_| Ok(vec![])).is_err());
        assert!(host.listeners.lock().unwrap().is_empty());
        let next = reserve().local_addr().unwrap();
        let changed = |_| Ok(vec![next]);
        assert_eq!(host.update(&node, changed).unwrap(), [next]);
        let key = DeviceKey::open(&dir.path().join("phone.key")).unwrap();
        let peer = pair(&next.to_string(), &code.code, &key, "Phone").unwrap();
        assert!(!node.pairing_active());
        assert_eq!(host.update(&node, changed).unwrap(), [next]);
        let client = NodeClient::new(key, peer, "Phone");
        assert_eq!(client.model().unwrap(), "test model");
        let id = node.phones()[0].id();
        assert!(node.forget(&id).unwrap());
        assert!(host.update(&node, changed).unwrap().is_empty());
        assert!(host.listeners.lock().unwrap().is_empty());
    }
}
