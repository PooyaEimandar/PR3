//! PR3's configuration (config/pr3.toml): which model each kind of device runs, the
//! pinned models it can choose from. The
//! repository's file is built into the app; a `pr3.toml` in the app's data folder
//! replaces it at runtime.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::ability::Manifest;

const BUILT_IN: &str = include_str!("../../../../config/pr3.toml");
pub const FILE_NAME: &str = "pr3.toml";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub model: ModelChoice,
    pub models: BTreeMap<String, ModelEntry>,
    #[serde(default)]
    pub traces: Traces,
    #[serde(default)]
    pub tasks: Tasks,
    // Older user configurations may contain this retired table. It is ignored,
    // cannot register tools, and does not retain an address book in memory.
    #[serde(default, rename = "actions")]
    pub _retired_actions: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    pub node: Node,
    #[serde(default)]
    pub web: Web,
    // The speech pack before tinyasr, one model for every language. An older
    // configuration that names it gets the built-in pack below instead.
    #[serde(default, rename = "speech")]
    pub _retired_speech: Option<serde::de::IgnoredAny>,
    /// PR3's speech pack; a configuration without one gets the built-in one.
    #[serde(default)]
    pub speech_pack: Option<SpeechPack>,
    /// The voice-to-voice call model (LFM3-Omni); a configuration without one gets the
    /// built-in one.
    #[serde(default)]
    pub call: Option<SpeechModel>,
    /// The abilities PR3 offers, by id (docs RFC-004); a configuration without the table
    /// gets the built-in ones.
    #[serde(default)]
    pub ability: Option<BTreeMap<String, Manifest>>,
    /// Why the data folder's `pr3.toml` was not used, if it was not.
    #[serde(skip)]
    pub problem: Option<String>,
}

/// The private hybrid (docs Sec. 6.3): a computer lends its model to paired phones.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Node {
    /// On a computer: accept paired phones. Phones ignore it.
    pub serve: bool,
    /// Where to listen, `auto:port` or an explicit `address:port`.
    pub listen: String,
}

impl Default for Node {
    fn default() -> Self {
        Self {
            serve: true,
            listen: format!("auto:{}", pr3_hybrid::DEFAULT_PORT),
        }
    }
}

/// OpenJarvis-format traces of every turn. Off unless the config turns them on: they
/// hold whole conversations in plain text.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Traces {
    pub enabled: bool,
    /// The file is rotated at this size; one older file is kept.
    pub max_mb: u64,
}

impl Default for Traces {
    fn default() -> Self {
        Self {
            enabled: false,
            max_mb: 8,
        }
    }
}

/// Reading the web pages the user links (docs RFC-002).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Web {
    /// False leaves the tool out entirely; true offers it, and the user can still turn it
    /// off in Settings.
    pub enabled: bool,
}

impl Default for Web {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// How long the user's tasks are kept (docs Sec. 4.8).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tasks {
    /// Finished tasks are erased this many days after they last changed; unfinished
    /// ones stay until they finish. 0 keeps finished tasks until the app closes.
    pub keep_days: u64,
}

impl Default for Tasks {
    fn default() -> Self {
        Self { keep_days: 30 }
    }
}

/// Which model each kind of device runs, by id.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelChoice {
    pub desktop: String,
    /// Optional intermediate tier for computers below desktop_min_memory_gb.
    #[serde(default)]
    pub desktop_medium: Option<String>,
    #[serde(default)]
    pub desktop_medium_min_memory_gb: f64,
    /// The smallest desktop tier.
    #[serde(default)]
    pub desktop_small: Option<String>,
    #[serde(default)]
    pub desktop_min_memory_gb: f64,
    pub mobile: String,
    /// For phones with less than `mobile_min_memory_gb` of memory.
    pub mobile_small: String,
    pub mobile_min_memory_gb: f64,
    /// The languages the models understand, as the first subtags of BCP 47 tags; empty
    /// when the configuration does not say.
    #[serde(default)]
    pub languages: Vec<String>,
}

/// The call model (docs Sec. 4.3): a speech model and its audio projector, both pinned
/// like the models.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechModel {
    pub model: ModelEntry,
    pub projector: ModelEntry,
}

/// PR3's speech pack (docs Sec. 4.3): recognizers of a few languages each, from one
/// Hugging Face repository at a fixed revision, and the file that tells speech from
/// silence for all of them.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechPack {
    pub repo: String,
    pub revision: String,
    /// The repository's folder the files are in.
    pub folder: String,
    /// The languages calls hear with the pack; the call model hears the others itself.
    #[serde(default)]
    pub calls: Vec<String>,
    pub detector: PackFile,
    pub recognizer: Vec<PackRecognizer>,
}

/// A gzip file of the speech pack, kept only with exactly this size and SHA-256.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackFile {
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

/// A recognizer, and the languages it is used for: BCP 47 tags, each with the code the
/// file knows it by.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackRecognizer {
    pub file: String,
    pub sha256: String,
    pub size: u64,
    pub languages: BTreeMap<String, String>,
}

/// A file to download, wherever it was configured: where it comes from, its name on this
/// device, and what it must be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub url: String,
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

impl SpeechModel {
    /// Both files, the model first.
    pub fn files(&self) -> [Pinned; 2] {
        [&self.model, &self.projector].map(|entry| Pinned {
            url: entry.url(),
            file: entry.file.clone(),
            sha256: entry.sha256.clone(),
            size: entry.size,
        })
    }
}

impl SpeechPack {
    fn pinned(&self, file: &str, sha256: &str, size: u64) -> Pinned {
        Pinned {
            url: format!(
                "https://huggingface.co/{}/resolve/{}/{}/{file}",
                self.repo, self.revision, self.folder
            ),
            file: file.to_string(),
            sha256: sha256.to_string(),
            size,
        }
    }

    pub fn detector(&self) -> Pinned {
        let PackFile { file, sha256, size } = &self.detector;
        self.pinned(file, sha256, *size)
    }

    /// Every file the pack can have, the detector first.
    pub fn files(&self) -> Vec<Pinned> {
        let recognizers = self
            .recognizer
            .iter()
            .map(|r| self.pinned(&r.file, &r.sha256, r.size));
        std::iter::once(self.detector())
            .chain(recognizers)
            .collect()
    }

    /// The recognizer for `tag`, a BCP 47 tag, and the code its file knows the language
    /// by: the tag's own, or that of the closest tag it is a kind of ("fa" for "fa-IR").
    pub fn recognizer(&self, tag: &str) -> Option<(Pinned, &str)> {
        let tag = tag.replace('_', "-");
        let mut tag = tag.as_str();
        loop {
            for r in &self.recognizer {
                if let Some((_, code)) = r
                    .languages
                    .iter()
                    .find(|(known, _)| known.eq_ignore_ascii_case(tag))
                {
                    return Some((self.pinned(&r.file, &r.sha256, r.size), code));
                }
            }
            tag = tag.rsplit_once('-')?.0;
        }
    }

    /// Whether calls in `tag` hear with the pack.
    pub fn in_calls(&self, tag: &str) -> bool {
        let base = |t: &str| t.split(['-', '_']).next().unwrap_or(t).to_ascii_lowercase();
        self.calls.iter().any(|known| base(known) == base(tag))
    }

    /// File names with no folders, a repository and a revision that stay inside the
    /// URL's path, SHA-256s in hex, and each language with one recognizer.
    fn check(&self) -> Result<(), String> {
        let repo = self.repo.split('/').collect::<Vec<_>>();
        let files = std::iter::once((
            &self.detector.file,
            &self.detector.sha256,
            self.detector.size,
        ))
        .chain(self.recognizer.iter().map(|r| (&r.file, &r.sha256, r.size)));
        let mut names = std::collections::BTreeSet::new();
        let mut tags = std::collections::BTreeSet::new();
        let fine = repo.len() == 2
            && repo.iter().all(|part| plain(part))
            && plain(&self.revision)
            && plain(&self.folder)
            && files.into_iter().all(|(file, sha, size)| {
                plain(file)
                    && file.ends_with(".gz")
                    && names.insert(file)
                    && (1..=PACK_FILE_LIMIT).contains(&size)
                    && hex_digest(sha)
            })
            && self.recognizer.iter().all(|r| {
                !r.languages.is_empty()
                    && r.languages.iter().all(|(tag, code)| {
                        plain(tag) && !code.is_empty() && tags.insert(tag.to_ascii_lowercase())
                    })
            });
        if !fine {
            return Err(
                "[speech_pack] needs a repo owner/name, a revision, a folder and .gz files, \
                 each once with a SHA-256 and a size, and each language at one recognizer"
                    .into(),
            );
        }
        match self.calls.iter().find(|tag| self.recognizer(tag).is_none()) {
            Some(tag) => Err(format!(
                "[speech_pack] calls names '{tag}', which no recognizer hears"
            )),
            None => Ok(()),
        }
    }
}

/// The largest a file of the speech pack may be: it is unpacked in memory.
const PACK_FILE_LIMIT: u64 = 256 * 1024 * 1024;

/// A name that stays one part of a path or URL.
fn plain(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn hex_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// A GGUF and any additional shards from the same Hugging Face repository at a fixed
/// revision. A download is kept only if it has exactly this size and SHA-256.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEntry {
    pub repo: String,
    pub revision: String,
    pub file: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub shards: Vec<Shard>,
    /// The context window, in tokens, of deep work on a computer (docs RFC-004). Only a
    /// model measured with it has one; without it PR3 does not offer deep work.
    #[serde(default)]
    pub deep_context: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shard {
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

impl ModelEntry {
    pub fn files(&self) -> impl Iterator<Item = (&str, u64, &str)> {
        std::iter::once((self.file.as_str(), self.size, self.sha256.as_str())).chain(
            self.shards
                .iter()
                .map(|s| (s.file.as_str(), s.size, s.sha256.as_str())),
        )
    }

    pub fn total_size(&self) -> u64 {
        // check() rejects overflow before any entry can be selected.
        self.files().map(|(_, size, _)| size).sum()
    }

    /// Cheap preflight only. The background loader verifies the pinned digests.
    pub(crate) fn files_present(&self, dir: &Path) -> bool {
        self.files().all(|(file, size, _)| {
            dir.join(file)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == size)
        })
    }

    /// Where the file is downloaded from.
    pub fn url(&self) -> String {
        self.file_url(&self.file)
    }

    pub fn file_url(&self, file: &str) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{file}",
            self.repo, self.revision
        )
    }

    /// A file name with no folders, a repository `owner/name` and a revision that stay
    /// inside the URL's path, and a SHA-256 in hex.
    fn check(&self, table: &str) -> Result<(), String> {
        let repo = self.repo.split('/').collect::<Vec<_>>();
        let fine = plain(&self.file)
            && self.file.ends_with(".gguf")
            && repo.len() == 2
            && repo.iter().all(|part| plain(part))
            && plain(&self.revision)
            && self
                .files()
                .all(|(file, size, sha)| plain(file) && size > 0 && hex_digest(sha))
            && self
                .files()
                .try_fold(0u64, |total, (_, size, _)| total.checked_add(size))
                .is_some();
        // llama.cpp infers sibling names from the first path. Never let it
        // open a sibling missing from the pinned manifest.
        let count = self.shards.len() + 1;
        let stem = self.file.trim_end_matches(".gguf");
        let split = stem.rsplit_once("-of-").and_then(|(head, n)| {
            let (base, index) = head.rsplit_once('-')?;
            (index.len() == 5
                && n.len() == 5
                && index.parse::<u32>().is_ok()
                && n.parse::<u32>().is_ok())
            .then_some(base)
        });
        if let Some(base) = split {
            if count > 99999
                || !self.files().enumerate().all(|(i, (file, _, _))| {
                    file == format!("{base}-{:05}-of-{count:05}.gguf", i + 1)
                })
            {
                return Err(format!(
                    "[{table}] must list every numbered GGUF shard in order, starting at 00001"
                ));
            }
        } else if count != 1 {
            return Err(format!(
                "[{table}] needs numbered GGUF file names for shards"
            ));
        }
        if fine {
            Ok(())
        } else {
            Err(format!(
                "[{table}] needs a repo owner/name, a revision, a .gguf file name, \
                 a SHA-256 and a size"
            ))
        }
    }
}

/// The kind of device, with its physical memory in bytes if known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Device {
    Desktop {
        memory: Option<u64>,
    },
    /// A phone or tablet.
    Mobile {
        memory: Option<u64>,
    },
}

impl Device {
    pub fn current() -> Self {
        let memory = physical_memory();
        if cfg!(any(target_os = "ios", target_os = "android")) {
            Self::Mobile { memory }
        } else {
            Self::Desktop { memory }
        }
    }
}

impl Config {
    pub fn built_in() -> Result<Self, String> {
        Self::parse(BUILT_IN)
    }

    /// The data folder's `pr3.toml` if there is one, otherwise the built-in config. A
    /// broken override still lets the app start, on the built-in config, but closed:
    /// whatever the user turned off or kept there may be what failed to read, so
    /// web reading is off, no ability is offered, no task is erased, and [`Config::problem`] says why.
    pub fn load(data_dir: Option<&Path>) -> Result<Self, String> {
        let path = data_dir.map(|dir| dir.join(FILE_NAME));
        if let Some(path) = path.filter(|p| p.is_file()) {
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| Self::parse(&text))
            {
                Ok(mut config) => {
                    if config.speech_pack.is_none()
                        || config.call.is_none()
                        || config.ability.is_none()
                    {
                        let built_in = Self::built_in()?;
                        config.speech_pack = config.speech_pack.or(built_in.speech_pack);
                        config.call = config.call.or(built_in.call);
                        config.ability = config.ability.or(built_in.ability);
                    }
                    return Ok(config);
                }
                Err(e) => {
                    eprintln!("PR3: ignoring {}: {e}", path.display());
                    let mut config = Self::built_in()?;
                    config.web.enabled = false;
                    config.tasks.keep_days = u64::MAX;
                    config.ability = None;
                    config.problem = Some(format!(
                        "{} could not be read, so PR3 runs on its built-in settings with \
                         web reading disabled, no ability offered and no task erased: {e}",
                        path.display()
                    ));
                    return Ok(config);
                }
            }
        }
        Self::built_in()
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        let choice = &config.model;
        let named = [&choice.desktop, &choice.mobile, &choice.mobile_small]
            .into_iter()
            .chain(choice.desktop_small.as_ref())
            .chain(choice.desktop_medium.as_ref());
        for id in named {
            if !config.models.contains_key(id) {
                return Err(format!(
                    "[model] names '{id}', which [models] does not list"
                ));
            }
        }
        if choice.desktop_medium.is_some()
            && !(0.0..=choice.desktop_min_memory_gb).contains(&choice.desktop_medium_min_memory_gb)
        {
            return Err("invalid desktop memory thresholds".into());
        }
        if let Some(call) = &config.call
            && !(call.model.shards.is_empty() && call.projector.shards.is_empty())
        {
            return Err("the call model requires single files".into());
        }
        for (id, entry) in &config.models {
            entry.check(&format!("models.\"{id}\""))?;
        }
        for (id, manifest) in config.ability.iter().flatten() {
            manifest.check(id)?;
        }
        if let Some(pack) = &config.speech_pack {
            pack.check()?;
        }
        if let Some(pack) = &config.call {
            pack.model.check("call.model")?;
            pack.projector.check("call.projector")?;
        }
        Ok(config)
    }

    /// The model this device should run: phones with too little (or unknown) memory get
    /// the small one.
    pub fn model_for(&self, device: Device) -> Option<(&str, &ModelEntry)> {
        let choice = &self.model;
        let gb = |n: f64| n * 1024.0 * 1024.0 * 1024.0;
        let id = match device {
            Device::Desktop { memory } => {
                let medium = choice.desktop_medium.as_ref();
                if memory.is_some_and(|m| m as f64 >= gb(choice.desktop_min_memory_gb)) {
                    &choice.desktop
                } else if let Some(id) = medium
                    && memory.is_none_or(|m| m as f64 >= gb(choice.desktop_medium_min_memory_gb))
                {
                    id
                } else if memory.is_some() {
                    choice.desktop_small.as_ref().unwrap_or(&choice.desktop)
                } else {
                    &choice.desktop
                }
            }
            // A phone whose memory is unknown gets the small one.
            Device::Mobile { memory } => {
                if memory.is_some_and(|m| m as f64 >= gb(choice.mobile_min_memory_gb)) {
                    &choice.mobile
                } else {
                    &choice.mobile_small
                }
            }
        };
        self.models.get(id).map(|entry| (id.as_str(), entry))
    }
}

/// Physical memory in bytes, from the kernel.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn physical_memory() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// Physical memory in bytes, from the kernel. The iOS simulator reports the Mac's.
#[cfg(target_vendor = "apple")]
fn physical_memory() -> Option<u64> {
    let mut bytes: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: the name is a NUL-terminated C string, and `bytes`/`len` describe a valid,
    // writable u64 that hw.memsize fills; no new value is set (null, 0).
    let status = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut bytes).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && len == std::mem::size_of::<u64>()).then_some(bytes)
}

#[cfg(target_os = "windows")]
fn physical_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: status is writable and carries the size required by Win32.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.ullTotalPhys)
}

#[cfg(not(any(
    target_os = "android",
    target_os = "linux",
    target_os = "windows",
    target_vendor = "apple"
)))]
fn physical_memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn built_in_config_is_valid_and_picks_per_device() {
        let config = Config::built_in().unwrap();
        assert_eq!(config.tasks.keep_days, 30);
        // Every language of calls is one the chat models understand; not every one the
        // speech pack hears is.
        let understood = |tag: &str| {
            let base = tag.split('-').next().unwrap();
            config.model.languages.iter().any(|known| known == base)
        };
        for (tag, _) in pr3_llamacpp::voice::LANGUAGES {
            assert!(understood(tag), "{tag}");
        }
        assert!(understood("ur") && !understood("ku") && !understood("fa"));
        assert_eq!(
            config
                .model_for(Device::Desktop { memory: None })
                .unwrap()
                .0,
            "qwen3.8-27b"
        );
        let desktop = |gb| Device::Desktop {
            memory: Some(gb * GB),
        };
        assert_eq!(config.model_for(desktop(96)).unwrap().0, "qwen4-35b-a3b");
        assert_eq!(config.model_for(desktop(48)).unwrap().0, "qwen4-35b-a3b");
        assert_eq!(config.model_for(desktop(47)).unwrap().0, "qwen3.8-27b");
        assert_eq!(config.model_for(desktop(30)).unwrap().0, "qwen3.8-27b");
        assert_eq!(config.model_for(desktop(29)).unwrap().0, "qwen3.5-4b");
        assert_eq!(config.model_for(desktop(16)).unwrap().0, "qwen3.5-4b");
        let phone = |gb| Device::Mobile {
            memory: Some(gb * GB),
        };
        assert_eq!(config.model_for(phone(8)).unwrap().0, "qwen3.5-4b");
        assert_eq!(config.model_for(phone(6)).unwrap().0, "qwen3.5-2b");
        assert_eq!(
            config.model_for(Device::Mobile { memory: None }).unwrap().0,
            "qwen3.5-2b"
        );
        for entry in config.models.values() {
            assert!(entry.file.ends_with(".gguf"));
            assert!(entry.url().starts_with("https://huggingface.co/"));
        }
    }

    #[test]
    fn a_model_must_stay_in_its_repository_and_carry_its_checksum() {
        let entry = &Config::built_in().unwrap().models["qwen3-0.6b"];
        assert_eq!(
            entry.url(),
            "https://huggingface.co/Qwen/Qwen3-0.6B-GGUF/resolve/\
             23749fefcc72300e3a2ad315e1317431b06b590a/Qwen3-0.6B-Q8_0.gguf"
        );
        for (from, to) in [
            (
                "file = \"Qwen3-0.6B-Q8_0.gguf\"",
                "file = \"../Qwen3-0.6B-Q8_0.gguf\"",
            ),
            (
                "file = \"Qwen3-0.6B-Q8_0.gguf\"",
                "file = \"Qwen3-0.6B-Q8_0.bin\"",
            ),
            ("repo = \"Qwen/Qwen3-0.6B-GGUF\"", "repo = \"Qwen/../evil\""),
            (
                "repo = \"Qwen/Qwen3-0.6B-GGUF\"",
                "repo = \"Qwen3-0.6B-GGUF\"",
            ),
            ("sha256 = \"9465e63a", "sha256 = \"zz65e63a"),
        ] {
            let text = BUILT_IN.replace(from, to);
            assert_ne!(text, BUILT_IN, "{from}");
            assert!(
                Config::parse(&text).unwrap_err().contains("qwen3-0.6b"),
                "{to}"
            );
        }
    }

    #[test]
    fn the_speech_pack_is_pinned_and_an_older_override_gets_it() {
        let pack = Config::built_in().unwrap().speech_pack.unwrap();
        let files = pack.files();
        assert_eq!(files[0], pack.detector());
        assert!(files.iter().all(|f| {
            f.url
                .starts_with("https://huggingface.co/TelegramMessenger/TinyASR/resolve/")
                && f.url.ends_with(&format!("/models/{}", f.file))
        }));
        for (from, to, why) in [
            ("file = \"fa.tzf.gz\"", "file = \"../fa.gz\"", "each once"),
            ("file = \"fa.tzf.gz\"", "file = \"ar.tzf.gz\"", "each once"),
            ("fa = \"fa\"", "ar = \"fa\"", "one recognizer"),
            ("folder = \"models\"", "folder = \"a/b\"", "a folder"),
            ("calls = [\"ar\"", "calls = [\"xx\"", "calls names 'xx'"),
        ] {
            assert!(BUILT_IN.contains(from), "{from}");
            let broken = Config::parse(&BUILT_IN.replace(from, to)).unwrap_err();
            assert!(broken.contains(why), "{to}: {broken}");
        }

        // A pr3.toml written before the speech pack still has it, and so has one that
        // names the pack PR3 had before.
        let dir = std::env::temp_dir().join(format!("pr3-config-pack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = BUILT_IN.find("# PR3's speech pack").unwrap();
        let end = BUILT_IN.find("# PR3's call model").unwrap();
        let without = format!("{}{}", &BUILT_IN[..start], &BUILT_IN[end..]);
        let before = "[speech.model]\nrepo = \"a/b\"\nfile = \"old.gguf\"\n";
        for older in [without.clone(), format!("{without}\n{before}")] {
            assert!(Config::parse(&older).unwrap().speech_pack.is_none());
            std::fs::write(dir.join(FILE_NAME), older).unwrap();
            let loaded = Config::load(Some(&dir)).unwrap();
            assert!(loaded.problem.is_none());
            assert_eq!(loaded.speech_pack.unwrap().files(), files);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_language_gets_the_recognizer_of_its_closest_tag() {
        let pack = Config::built_in().unwrap().speech_pack.unwrap();
        for (tag, file, code) in [
            ("fa", "fa.tzf.gz", "fa"),
            ("fa-IR", "fa.tzf.gz", "fa"),
            ("FA_af", "fa.tzf.gz", "fa"),
            ("en-GB", "en-es-it-pt.tzf.gz", "en"),
            ("ar", "ar.tzf.gz", "ar"),
            ("ar-AE", "ar.tzf.gz", "ar-Gulf"),
            ("ar-001", "ar.tzf.gz", "ar"),
            ("nb-NO", "nl-sv-no-da-is-af.tzf.gz", "no-Bokmål"),
            ("zh-CN", "zh.tzf.gz", "zh-Hans"),
            ("zh-Hant-TW", "zh.tzf.gz", "zh-Hant"),
            ("zh-HK", "yue.tzf.gz", "yue"),
        ] {
            let (found, as_code) = pack.recognizer(tag).unwrap();
            assert_eq!((found.file.as_str(), as_code), (file, code), "{tag}");
        }
        for tag in ["", "sw", "sw-KE", "-", "f"] {
            assert!(pack.recognizer(tag).is_none(), "{tag}");
        }
        // English calls hear with the call model, which hears it better.
        assert!(pack.in_calls("ar-SA") && pack.in_calls("tr") && !pack.in_calls("en-GB"));
    }

    #[test]
    fn the_call_model_is_pinned_and_an_older_override_gets_it() {
        let pack = Config::built_in().unwrap().call.unwrap();
        assert!(
            pack.model
                .url()
                .starts_with("https://huggingface.co/LiquidAI/LFM3-Omni-2B-GGUF/resolve/")
        );
        assert!(pack.projector.file.starts_with("mmproj-"));
        let broken = BUILT_IN.replace(
            "file = \"mmproj-LFM3-Omni-2B-Q8_0.gguf\"",
            "file = \"../mmproj.gguf\"",
        );
        assert!(
            Config::parse(&broken)
                .unwrap_err()
                .contains("call.projector")
        );

        // A pr3.toml written before calls still gets the call model.
        let dir = std::env::temp_dir().join(format!("pr3-config-call-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = BUILT_IN.find("# PR3's call model").unwrap();
        let end = BUILT_IN.find("# The models PR3 knows").unwrap();
        let older = format!("{}{}", &BUILT_IN[..start], &BUILT_IN[end..]);
        assert!(Config::parse(&older).unwrap().call.is_none());
        std::fs::write(dir.join(FILE_NAME), older).unwrap();
        let loaded = Config::load(Some(&dir)).unwrap();
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.call.unwrap().model.sha256, pack.model.sha256);
        assert!(loaded.speech_pack.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn retired_action_settings_are_ignored_without_breaking_model_selection() {
        assert!(Config::parse(&format!("{BUILT_IN}\n[actions]\nenabled = true\n[[actions.contacts]]\nname = \"Old contact\"\naddress = \"old@example.com\"\n")).is_ok());
        assert!(!BUILT_IN.contains("[actions]"));
    }

    #[test]
    fn rejects_incomplete_or_unpinned_gguf_shards() {
        let entry = &Config::built_in().unwrap().models["qwen4-35b-a3b"];
        assert_eq!(entry.files().count(), 3);
        let mut invalid = entry.clone();
        invalid.shards.pop();
        assert!(invalid.check("test").is_err());
        let mut invalid = entry.clone();
        invalid.shards.swap(0, 1);
        assert!(invalid.check("test").is_err());
        let mut invalid = entry.clone();
        invalid.shards[1].sha256.clear();
        assert!(invalid.check("test").is_err());
        let mut invalid = entry.clone();
        invalid.shards[0].size = u64::MAX;
        assert!(invalid.check("test").is_err());
        let mut invalid = entry.clone();
        invalid.shards[0].file = "../other.gguf".into();
        assert!(invalid.check("test").is_err());
    }

    #[test]
    fn unknown_model_id_is_rejected() {
        let text = BUILT_IN.replace("desktop = \"qwen4-35b-a3b\"", "desktop = \"qwen9\"");
        assert!(Config::parse(&text).unwrap_err().contains("qwen9"));
    }

    #[test]
    fn data_folder_override_wins_and_broken_one_is_ignored() {
        let dir = std::env::temp_dir().join(format!("pr3-config-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = BUILT_IN.replace(
            "desktop = \"qwen4-35b-a3b\"",
            "desktop = \"qwen3.8-27b-q8\"",
        );
        std::fs::write(dir.join(FILE_NAME), text).unwrap();
        let config = Config::load(Some(&dir)).unwrap();
        assert_eq!(
            config
                .model_for(Device::Desktop {
                    memory: Some(96 * GB)
                })
                .unwrap()
                .0,
            "qwen3.8-27b-q8"
        );

        assert!(config.problem.is_none());

        // A typo, such as `enable` for `enabled`, must not turn actions back on.
        for broken in [
            "not toml [",
            &BUILT_IN.replace("enabled = true", "enable = false"),
            &format!("{BUILT_IN}\n[action]\nenabled = false\n"),
        ] {
            std::fs::write(dir.join(FILE_NAME), broken).unwrap();
            let config = Config::load(Some(&dir)).unwrap();
            assert_eq!(
                config
                    .model_for(Device::Desktop { memory: None })
                    .unwrap()
                    .0,
                "qwen3.8-27b"
            );
            assert!(!config.web.enabled, "{broken}");
            assert_eq!(config.tasks.keep_days, u64::MAX);
            assert!(config.ability.is_none(), "{broken}");
            assert!(
                config
                    .problem
                    .as_deref()
                    .is_some_and(|p| p.contains("web reading disabled"))
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unrelated_config_error_never_reenables_web_reading() {
        let dir = std::env::temp_dir().join(format!("pr3-config-web-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let off = BUILT_IN.replace("[web]\nenabled = true", "[web]\nenabled = false");
        std::fs::write(dir.join(FILE_NAME), &off).unwrap();
        assert!(!Config::load(Some(&dir)).unwrap().web.enabled);
        std::fs::write(
            dir.join(FILE_NAME),
            format!("{off}\n[typo]\nenabled = true"),
        )
        .unwrap();
        let config = Config::load(Some(&dir)).unwrap();
        assert!(!config.web.enabled);
        assert!(config.problem.unwrap().contains("web reading disabled"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_this_macs_memory() {
        assert!(physical_memory().is_some_and(|m| m >= 4 * GB));
    }
}
