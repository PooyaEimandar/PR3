//! `pr3-node.toml`: where the node listens, which model it lends, and the SGLang server
//! on this machine that runs it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

/// The node's settings. Unknown keys are refused, so a misspelled one is not silently
/// ignored.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Shown on the devices that connect; the machine's host name if unset.
    #[serde(default)]
    pub name: Option<String>,
    /// Where devices reach the node. Another port than a PR3 computer's on the same
    /// machine.
    #[serde(default = "listen")]
    pub listen: String,
    /// The node's key, its paired devices and its control socket; created owner-only.
    /// Systemd's `StateDirectory` (`$STATE_DIRECTORY`) or `~/.local/state/pr3-node` if
    /// unset.
    #[serde(default)]
    pub state: Option<PathBuf>,
    pub model: Model,
    #[serde(default)]
    pub sampling: Sampling,
    pub sglang: Sglang,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// The model's folder, as SGLang loads it: `tokenizer.json`, its chat template
    /// (`chat_template.jinja` or in `tokenizer_config.json`) and `generation_config.json`.
    pub path: PathBuf,
    /// Shown on the devices; the folder's name if unset.
    #[serde(default)]
    pub name: Option<String>,
    /// The context window in tokens, prompt and answer together: at most what SGLang
    /// was started with.
    #[serde(default = "context")]
    pub context: u32,
    /// An answer's usual length in tokens, kept free in the window; a device may ask for
    /// a longer one, as for a canvas program.
    #[serde(default = "answer")]
    pub answer: u32,
    /// The longest answer any device may ask for.
    #[serde(default = "answer_limit")]
    pub answer_limit: u32,
    /// Lets the model reason before it answers. Off, as on the devices: the same prompts
    /// get the same kind of answer wherever they run.
    #[serde(default)]
    pub thinking: bool,
}

/// How answers are sampled unless a device asks otherwise: Qwen's non-thinking settings,
/// as PR3 uses on the devices.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Sampling {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    pub presence_penalty: f32,
}

impl Default for Sampling {
    fn default() -> Self {
        Self {
            temperature: 0.7,
            top_p: 0.8,
            top_k: 20,
            presence_penalty: 1.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sglang {
    /// SGLang's HTTP server on this machine, such as `http://127.0.0.1:30000`. Plain HTTP
    /// carries every prompt in the clear, so only a loopback address is accepted.
    pub url: String,
    /// A file holding SGLang's `--api-key`, readable only by the node's user.
    #[serde(default)]
    pub api_key_file: Option<PathBuf>,
    /// Seconds SGLang may go without writing anything, queued or reading a prompt
    /// included, before the answer fails and the device answers on its own.
    #[serde(default = "stall")]
    pub stall: u64,
}

fn listen() -> String {
    format!("0.0.0.0:{}", pr3_hybrid::DEFAULT_PORT + 1)
}
const fn context() -> u32 {
    32_768
}
const fn answer() -> u32 {
    2_048
}
const fn answer_limit() -> u32 {
    8_192
}
const fn stall() -> u64 {
    120
}

impl Config {
    /// Reads and checks the config at `path`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let config = Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(config)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        config.check()?;
        Ok(config)
    }

    fn check(&self) -> Result<(), String> {
        loopback_http(&self.sglang.url)?;
        let model = &self.model;
        if model.context < 512 {
            return Err("model.context must be at least 512 tokens".into());
        }
        if model.answer == 0 || model.answer_limit < model.answer {
            return Err("model.answer must be at least 1 and at most model.answer_limit".into());
        }
        if self.sglang.stall == 0 {
            return Err("sglang.stall must be at least one second".into());
        }
        let sampling = &self.sampling;
        if !(sampling.temperature >= 0.0
            && sampling.top_p > 0.0
            && sampling.top_p <= 1.0
            && sampling.presence_penalty.is_finite())
        {
            return Err("sampling: temperature ≥ 0, 0 < top_p ≤ 1, finite presence_penalty".into());
        }
        Ok(())
    }

    /// The node's name on the devices.
    pub fn node_name(&self) -> String {
        self.name.clone().unwrap_or_else(host_name)
    }

    /// The model's name on the devices.
    pub fn model_name(&self) -> String {
        self.model.name.clone().unwrap_or_else(|| {
            self.model.path.file_name().map_or_else(
                || "model".to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
        })
    }

    pub fn stall(&self) -> Duration {
        Duration::from_secs(self.sglang.stall)
    }

    /// The state folder, from the config or the environment.
    pub fn state_dir(&self) -> Result<PathBuf, String> {
        if let Some(dir) = &self.state {
            return Ok(dir.clone());
        }
        let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        // Systemd may list several folders, separated by colons; the first is ours.
        if let Some(dirs) = env("STATE_DIRECTORY")
            && let Some(first) = dirs.to_string_lossy().split(':').next()
        {
            return Ok(PathBuf::from(first));
        }
        if let Some(state) = env("XDG_STATE_HOME") {
            return Ok(PathBuf::from(state).join("pr3-node"));
        }
        env("HOME")
            .map(|home| PathBuf::from(home).join(".local/state/pr3-node"))
            .ok_or_else(|| "set `state` in the config: there is no home folder".to_string())
    }

    /// SGLang's API key, if one is configured: the file must be readable by this user
    /// only.
    pub fn api_key(&self) -> Result<Option<String>, String> {
        let Some(path) = &self.sglang.api_key_file else {
            return Ok(None);
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .permissions()
                .mode();
            if mode & 0o077 != 0 {
                return Err(format!(
                    "{} can be read by other users; chmod 600 it",
                    path.display()
                ));
            }
        }
        let key = std::fs::read_to_string(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .trim()
            .to_string();
        if key.is_empty() || key.chars().any(|c| c.is_control() || c == ' ') {
            return Err(format!("{} holds no usable key", path.display()));
        }
        Ok(Some(key))
    }
}

/// Accepts only `http://` to this machine: `127.0.0.0/8`, `[::1]` or `localhost`.
fn loopback_http(url: &str) -> Result<(), String> {
    let refuse = || {
        Err(format!(
            "sglang.url must be plain HTTP on this machine, such as http://127.0.0.1:30000, not {url}"
        ))
    };
    let Some(rest) = url.strip_prefix("http://") else {
        return refuse();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return refuse();
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        let Some((host, port)) = v6.split_once(']') else {
            return refuse();
        };
        if !(port.is_empty() || port.strip_prefix(':').is_some_and(is_port)) {
            return refuse();
        }
        host
    } else {
        match authority.split_once(':') {
            Some((host, port)) if is_port(port) => host,
            Some(_) => return refuse(),
            None => authority,
        }
    };
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if loopback { Ok(()) } else { refuse() }
}

fn is_port(port: &str) -> bool {
    !port.is_empty() && port.parse::<u16>().is_ok_and(|p| p != 0)
}

fn host_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "PR3 node".to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_example_config_reads_with_its_defaults() {
        let config = Config::parse(include_str!("../example/pr3-node.toml")).unwrap();
        assert_eq!(config.sglang.url, "http://127.0.0.1:30000");
        assert_eq!(config.sampling, Sampling::default());
        assert_eq!(config.model.context, 32_768);
        assert!(!config.model.thinking);
        assert_eq!(config.model_name(), "Qwen4-35B-A3B-NVFP4");
        let minimal = Config::parse(
            "[model]\npath = \"/m/Qwen\"\n[sglang]\nurl = \"http://localhost:30000\"\n",
        )
        .unwrap();
        assert_eq!(minimal.listen, "0.0.0.0:7314");
        assert_eq!(minimal.model.answer, 2_048);
        assert_eq!(minimal.stall(), Duration::from_secs(120));
    }

    #[test]
    fn unknown_keys_and_bad_limits_are_refused() {
        let base = "[model]\npath = \"/m\"\n[sglang]\nurl = \"http://127.0.0.1:1\"\n";
        assert!(Config::parse(base).is_ok());
        assert!(Config::parse(&format!("lisen = \"0.0.0.0:1\"\n{base}")).is_err());
        assert!(Config::parse(&base.replace("[model]", "[model]\ncontext = 100")).is_err());
        assert!(
            Config::parse(&base.replace("[model]", "[model]\nanswer = 9000\nanswer_limit = 10"))
                .is_err()
        );
        assert!(Config::parse(&format!("{base}stall = 0\n")).is_err());
        assert!(Config::parse(&format!("{base}[sampling]\ntop_p = 0.0\n")).is_err());
    }

    #[test]
    fn only_plain_http_on_this_machine_is_accepted_for_sglang() {
        for url in [
            "http://127.0.0.1:30000",
            "http://127.0.0.2:30000/",
            "http://localhost:30000",
            "http://LOCALHOST",
            "http://[::1]:30000",
        ] {
            assert!(loopback_http(url).is_ok(), "{url}");
        }
        for url in [
            "https://127.0.0.1:30000",
            "http://10.0.0.5:30000",
            "http://gpu.local:30000",
            "http://127.0.0.1.evil.example:30000",
            "http://user@127.0.0.1:30000",
            "http://127.0.0.1:0",
            "http://127.0.0.1:x",
            "http://[::1]x",
            "127.0.0.1:30000",
            "http://0.0.0.0:30000",
        ] {
            assert!(loopback_http(url).is_err(), "{url}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_api_key_others_can_read_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::tests::Temp::new("api-key");
        let path = dir.path().join("sglang.key");
        std::fs::write(&path, "sk-test\n").unwrap();
        let mut config = Config::parse(include_str!("../example/pr3-node.toml")).unwrap();
        config.sglang.api_key_file = Some(path.clone());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(config.api_key().unwrap_err().contains("chmod 600"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(config.api_key().unwrap().as_deref(), Some("sk-test"));
    }
}
