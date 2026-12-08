//! `pr3-node`: PR3's model server. It lends a model that SGLang runs on the same machine
//! to the phones and computers paired with it, which choose it in Settings → Models.
//!
//! - **Pairing.** The devices pair with it as a phone pairs with a PR3 computer: a
//!   six-digit code, SPAKE2 and Noise, then mutually authenticated sessions (see
//!   `pr3-hybrid`). It pairs only with devices that ask for a model server, so an older
//!   phone or a PR3 computer can never take it for something else.
//! - **Prompts.** A device sends the chat it has shaped for one answer. The node writes it
//!   in the model's chat format with PR3's own renderer (`pr3-prompt`), tokenizes it piece
//!   by piece with the model's own tokenizer so message text can never become a control
//!   token, and sends SGLang the token ids. The answer goes through the same guard,
//!   grammars and filters as on the devices; it adds no instructions of its own.
//! - **What it keeps.** Its key and the devices it paired with. Nothing a device sends is
//!   stored or logged, and it never takes continuity data.

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

pub mod check;
pub mod config;
#[cfg(unix)]
pub mod control;
pub mod generator;
pub mod sglang;
pub mod tokenizer;

use std::path::Path;
use std::sync::Arc;

use pr3_hybrid::{Node, PairingKind};

pub use config::Config;
pub use generator::ServerGenerator;

/// Serves the model in `config` until the process ends; prints a pairing code first if
/// `pair`.
pub fn serve(config: &Config, pair: bool) -> Result<(), String> {
    let dir = config.state_dir()?;
    private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let generator = Arc::new(ServerGenerator::open(config)?);
    if let Err(e) = generator.sglang().get("/health") {
        eprintln!(
            "PR3 node: SGLang is not answering yet; devices answer on their own until it does: {e}"
        );
    }
    let node = Node::open(&dir, &config.node_name(), generator)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    node.set_pairing(PairingKind::ModelClients);
    // Before listening, so a second node with the same state stops here.
    #[cfg(unix)]
    let control = control::bind(&dir).map_err(|e| e.to_string())?;
    let bound = node
        .serve(&config.listen)
        .map_err(|e| format!("cannot listen on {}: {e}", config.listen))?;
    eprintln!(
        "PR3 node: {} lends {} on {bound} to {} paired device(s)",
        node.name(),
        config.model_name(),
        node.phones().len()
    );
    if pair {
        let code = node.start_pairing().map_err(|e| e.to_string())?;
        println!(
            "{}",
            pairing_text(&code.code, code.expires_in.as_secs(), &config.listen)
        );
        // Standard output is not flushed by itself when it is not a terminal, and this
        // process does not end.
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }
    #[cfg(unix)]
    control::serve(&control, &node, &config.listen);
    // The node answers on its own threads for as long as the process runs.
    loop {
        std::thread::park();
    }
}

/// What to type on the device.
pub fn pairing_text(code: &str, expires_in_s: u64, listen: &str) -> String {
    let address = match listen.parse::<std::net::SocketAddr>() {
        Ok(address) if address.ip().is_unspecified() => format!(
            "this machine's address on your network, port {}",
            address.port()
        ),
        _ => listen.to_string(),
    };
    format!(
        "On the phone or computer: Settings → Models → Connect a model…\n  \
         address: {address}\n  code:    {code}  (one try, valid for {} minutes)",
        expires_in_s.div_ceil(60)
    )
}

/// Creates `dir`, owner-only.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
