//! The `pr3-node` command. See `doc/development.md`, "Running pr3-node with SGLang".

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use pr3_node::Config;

mod photos;
mod workbook;

const USAGE: &str = "\
pr3-node: lends a model SGLang runs on this machine to the PR3 devices paired with it

Usage: pr3-node [--config FILE] COMMAND

Commands:
  analyze-excel INPUT.xlsx [--sheet NAME] [--model FILE.gguf] [--output COPY.xlsx] [QUESTION]   offline analysis, JSON output
  read-pdf INPUT.pdf                                extract pages as JSON with offline OCR
  photos-to-excel [--numbers] OUTPUT.xlsx IMAGE...   local PNG, JPEG or WebP conversion
  serve [--pair]   run the node (and print a pairing code once it listens)
  pair             a code to connect a phone or computer, from the running node
  devices          the phones and computers paired with this node
  forget ID        unpair a device: its sessions are refused from now on
  check            whether SGLang, the model and PR3's prompts work together

The config is FILE, $PR3_NODE_CONFIG, or ./pr3-node.toml (see example/pr3-node.toml).";

/// Both offline commands create a private file, and never replace an input
/// or leave a truncated workbook behind after a failed write.
fn save_workbook(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::fs::OpenOptions;
    use std::io::Write;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("Cannot create output: {e}"))?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e.to_string());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("pr3-node: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let mut args = args.into_iter().peekable();
    let mut config = None;
    while let Some(flag) = args.next_if(|a| a.starts_with('-')) {
        match flag.as_str() {
            "--config" | "-c" => {
                config = Some(PathBuf::from(args.next().ok_or("--config needs a file")?));
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            "--version" | "-V" => {
                println!("pr3-node {}", env!("CARGO_PKG_VERSION"));
                return Ok(ExitCode::SUCCESS);
            }
            other => return Err(format!("unknown option {other}\n\n{USAGE}")),
        }
    }
    let command = args.next().ok_or_else(|| USAGE.to_string())?;
    let rest: Vec<String> = args.collect();
    if command == "read-pdf" {
        use std::io::Read;
        let [path] = rest.as_slice() else {
            return Err("Usage: pr3-node read-pdf INPUT.pdf".into());
        };
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| {
                file.take(pr3_pdf::MAX_FILE as u64 + 1)
                    .read_to_end(&mut bytes)
            })
            .map_err(|e| format!("Could not read file: {e}"))?;
        let document = pr3_pdf::read(&bytes, |_, _| Ok(()))?;
        serde_json::to_writer(std::io::stdout().lock(), &document).map_err(|e| e.to_string())?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == "analyze-excel" {
        workbook::run(&rest)?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == "photos-to-excel" {
        photos::convert(&rest)?;
        return Ok(ExitCode::SUCCESS);
    }
    let path = config
        .or_else(|| std::env::var_os("PR3_NODE_CONFIG").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("pr3-node.toml"));
    let config = Config::load(&path)?;
    match (command.as_str(), rest.as_slice()) {
        ("serve", []) => pr3_node::serve(&config, false).map(|()| ExitCode::SUCCESS),
        ("serve", [flag]) if flag == "--pair" => {
            pr3_node::serve(&config, true).map(|()| ExitCode::SUCCESS)
        }
        ("pair", []) => pair(&config),
        ("devices", []) => devices(&config),
        ("forget", [id]) => forget(&config, id),
        ("check", []) => Ok(if pr3_node::check::run(&config) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }),
        _ => Err(format!("unknown command or arguments\n\n{USAGE}")),
    }
}

#[cfg(unix)]
fn pair(config: &Config) -> Result<ExitCode, String> {
    let dir = config.state_dir()?;
    let reply = pr3_node::control::ask(&dir, "pair")?
        .ok_or("the node is not running: start it with `pr3-node serve` first")?;
    println!(
        "{}",
        pr3_node::pairing_text(
            reply["code"].as_str().unwrap_or_default(),
            reply["expires_in_s"].as_u64().unwrap_or(120),
            reply["listen"].as_str().unwrap_or(&config.listen),
        )
    );
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(unix))]
fn pair(_config: &Config) -> Result<ExitCode, String> {
    Err("here a pairing code comes from `pr3-node serve --pair`".into())
}

fn devices(config: &Config) -> Result<ExitCode, String> {
    let dir = config.state_dir()?;
    #[cfg(unix)]
    if let Some(reply) = pr3_node::control::ask(&dir, "devices")? {
        let devices = reply["devices"].as_array().cloned().unwrap_or_default();
        if devices.is_empty() {
            println!("No devices are paired with this node.");
        }
        for device in devices {
            println!(
                "{}  {}",
                device["id"].as_str().unwrap_or_default(),
                device["name"].as_str().unwrap_or_default()
            );
        }
        return Ok(ExitCode::SUCCESS);
    }
    // Not running: the list on disk is the whole truth.
    let peers = pr3_hybrid::load_peers(&dir.join("phones.json")).map_err(|e| e.to_string())?;
    if peers.is_empty() {
        println!("No devices are paired with this node.");
    }
    for peer in peers {
        println!("{}  {}", peer.id(), peer.name);
    }
    Ok(ExitCode::SUCCESS)
}

fn forget(config: &Config, id: &str) -> Result<ExitCode, String> {
    let dir = config.state_dir()?;
    #[cfg(unix)]
    if let Some(reply) = pr3_node::control::ask(&dir, &format!("forget {id}"))? {
        return Ok(forgotten(reply["forgotten"] == true, id));
    }
    let path = dir.join("phones.json");
    let mut peers = pr3_hybrid::load_peers(&path).map_err(|e| e.to_string())?;
    let before = peers.len();
    peers.retain(|p| p.id() != id);
    if peers.len() != before {
        pr3_hybrid::save_peers(&path, &peers).map_err(|e| e.to_string())?;
    }
    Ok(forgotten(peers.len() != before, id))
}

fn forgotten(done: bool, id: &str) -> ExitCode {
    if done {
        println!("Forgot {id}: it can no longer use this node.");
        ExitCode::SUCCESS
    } else {
        eprintln!("No paired device has the id {id}; see `pr3-node devices`.");
        ExitCode::FAILURE
    }
}
