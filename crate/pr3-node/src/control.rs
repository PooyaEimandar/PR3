//! The running node's control socket, `control.sock` in its owner-only state folder: how
//! `pr3-node pair`, `devices` and `forget` reach the daemon, which holds the pairing code
//! and the paired devices. One command per connection, one JSON line back.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use pr3_hybrid::Node;
use serde_json::{Value, json};

pub const SOCKET: &str = "control.sock";
const TIMEOUT: Duration = Duration::from_secs(5);

/// Binds the socket in `dir`, replacing one a stopped node left; fails if a node is
/// running there.
pub fn bind(dir: &Path) -> io::Result<UnixListener> {
    let path = dir.join(SOCKET);
    if UnixStream::connect(&path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("another pr3-node is running with {}", dir.display()),
        ));
    }
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Answers commands for `node`, listening on `address`, until the process ends.
pub fn serve(listener: &UnixListener, node: &Node, address: &str) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if let Err(e) = handle(&stream, node, address) {
            eprintln!("PR3 node: control: {e}");
        }
    }
}

fn handle(stream: &UnixStream, node: &Node, address: &str) -> io::Result<()> {
    // A connection that is gone before it asks anything, such as another node checking
    // whether this one runs, needs no answer.
    if stream.set_read_timeout(Some(TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(TIMEOUT)).is_err()
    {
        return Ok(());
    }
    let mut line = String::new();
    BufReader::new(stream.take(256)).read_line(&mut line)?;
    if line.is_empty() {
        return Ok(());
    }
    let reply = answer(line.trim(), node, address);
    let mut stream = stream;
    stream.write_all(format!("{reply}\n").as_bytes())
}

fn answer(command: &str, node: &Node, address: &str) -> Value {
    let failed = |e: io::Error| json!({ "ok": false, "error": e.to_string() });
    match command.split_once(' ').unwrap_or((command, "")) {
        ("pair", "") => match node.start_pairing() {
            Ok(code) => json!({
                "ok": true,
                "code": code.code,
                "expires_in_s": code.expires_in.as_secs(),
                "listen": address,
            }),
            Err(e) => failed(e),
        },
        ("devices", "") => {
            let devices: Vec<Value> = node
                .phones()
                .iter()
                .map(|p| json!({ "id": p.id(), "name": p.name, "paired_at": p.paired_at }))
                .collect();
            json!({ "ok": true, "devices": devices })
        }
        ("forget", id) if !id.is_empty() => match node.forget(id.trim()) {
            Ok(forgotten) => json!({ "ok": true, "forgotten": forgotten }),
            Err(e) => failed(e),
        },
        _ => json!({ "ok": false, "error": "unknown command" }),
    }
}

/// Sends `command` to the node running with state folder `dir`: `None` if none is.
pub fn ask(dir: &Path, command: &str) -> Result<Option<Value>, String> {
    let path: PathBuf = dir.join(SOCKET);
    let mut stream = match UnixStream::connect(&path) {
        Ok(stream) => stream,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let io = |e: io::Error| format!("the running node: {e}");
    stream.set_read_timeout(Some(TIMEOUT)).map_err(io)?;
    stream
        .write_all(format!("{command}\n").as_bytes())
        .map_err(io)?;
    let mut line = String::new();
    BufReader::new(stream.take(1 << 20))
        .read_line(&mut line)
        .map_err(io)?;
    let reply: Value = serde_json::from_str(&line).map_err(|e| format!("the running node: {e}"))?;
    if reply["ok"] == true {
        Ok(Some(reply))
    } else {
        Err(reply["error"]
            .as_str()
            .unwrap_or("the running node refused")
            .to_string())
    }
}
