//! The language tools that are already on this Mac. PR3 installs none: it finds them where
//! their usual installers put them, and says which one is missing. Only those folders are
//! opened to the box, never the user's home around them.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// This Mac, as Rust names it.
pub const HOST: &str = if cfg!(target_arch = "x86_64") {
    "x86_64-apple-darwin"
} else {
    "aarch64-apple-darwin"
};

/// Where installers in the user's home keep a version, and how many folders deep.
const MANAGED: [(&str, usize); 10] = [
    (".local/share/fnm/node-versions", 2),
    (".fnm/node-versions", 2),
    ("Library/Application Support/fnm/node-versions", 2),
    (".nvm/versions/node", 1),
    (".volta/tools/image/node", 1),
    (".pyenv/versions", 1),
    (".local/share/uv/python", 1),
    (".asdf/installs/nodejs", 1),
    (".asdf/installs/python", 1),
    (".local/share/mise/installs", 2),
];

/// The tools of one language.
#[derive(Debug, Default)]
pub struct Tools {
    pub path: Vec<PathBuf>,
    pub reads: Vec<PathBuf>,
    pub environment: Vec<(&'static str, OsString)>,
}

impl Tools {
    pub fn has(&self, program: &str) -> bool {
        self.path.iter().any(|p| p.join(program).exists())
    }

    pub fn has_target(&self, target: &str) -> bool {
        self.reads
            .iter()
            .any(|r| r.join("lib/rustlib").join(target).is_dir())
    }

    /// Adds the packages of Homebrew, but not its settings and databases.
    fn with_brew(mut self) -> Self {
        for base in ["/opt/homebrew", "/usr/local"] {
            let base = Path::new(base);
            if base.join("bin").is_dir() {
                self.path.push(base.join("bin"));
                for part in [
                    "bin",
                    "lib",
                    "opt",
                    "Cellar",
                    "include",
                    "share",
                    "Frameworks",
                ] {
                    if base.join(part).is_dir() {
                        self.reads.push(base.join(part));
                    }
                }
            }
        }
        self
    }
}

fn home() -> Option<PathBuf> {
    std::env::home_dir()?.canonicalize().ok()
}

fn folder(name: &str, usual: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home().map(|h| h.join(usual)))
}

/// Apple's compiler and linker: their folder, or none.
fn apple() -> Option<PathBuf> {
    let printed = Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .env_clear()
        .output()
        .ok()?;
    let path = PathBuf::from(String::from_utf8(printed.stdout).ok()?.trim());
    (path.is_absolute() && path.is_dir()).then_some(path)
}

/// Adds Apple's compiler, which Rust links with and Python builds with.
fn with_apple(mut tools: Tools, apple: &Path) -> Tools {
    let xcode = apple.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    let (path, sdk) = if xcode.is_dir() {
        (xcode, "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk")
    } else {
        (apple.join("usr/bin"), "SDKs/MacOSX.sdk")
    };
    tools.path.push(path);
    tools.environment.push(("SDKROOT", apple.join(sdk).into()));
    tools.environment.push(("DEVELOPER_DIR", apple.into()));
    // Xcode keeps shared frameworks beside its developer folder.
    let whole = apple
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"));
    tools.reads.push(whole.unwrap_or(apple).to_path_buf());
    tools
}

/// The folder of an installed tool that the box has to read, if it is one PR3 knows: a tool
/// that lies loose in the user's home would open the folders around it.
fn root(program: &Path) -> Option<PathBuf> {
    for base in [
        "/opt/homebrew/Cellar",
        "/usr/local/Cellar",
        "/usr/local/bin",
    ] {
        if program.starts_with(base) {
            return Some(PathBuf::from(base));
        }
    }
    let python = Path::new("/Library/Frameworks/Python.framework");
    if program.starts_with(python) {
        return Some(python.to_path_buf());
    }
    let home = home()?;
    MANAGED.iter().find_map(|(base, depth)| {
        let base = home.join(base).canonicalize().ok()?;
        let rest = program.strip_prefix(&base).ok()?;
        let version: PathBuf = rest.components().take(*depth).collect();
        (rest.components().count() > depth + 1).then(|| base.join(version))
    })
}

/// Numbers in a version's name, so that v22 comes after v9.
fn version(path: &Path) -> Vec<u32> {
    path.to_string_lossy()
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// Finds `program`: where the user's shell finds it, in the usual places, or as the newest
/// that a version manager keeps. Returns the folder it is started from and its root.
fn find(program: &str) -> Option<(PathBuf, PathBuf)> {
    let shell = std::env::var_os("PATH").unwrap_or_default();
    let usual = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/Library/Frameworks/Python.framework/Versions/Current/bin",
    ];
    let mut folders: Vec<PathBuf> = std::env::split_paths(&shell)
        .filter(|p| p.is_absolute() && !p.starts_with("/usr/bin"))
        .chain(usual.map(PathBuf::from))
        .collect();
    if let Some(home) = home() {
        for (base, depth) in MANAGED {
            let mut found = vec![home.join(base)];
            for _ in 0..depth {
                found = found
                    .iter()
                    .filter_map(|f| fs::read_dir(f).ok())
                    .flat_map(|entries| entries.flatten().map(|e| e.path()))
                    .collect();
            }
            found.sort_by_key(|p| std::cmp::Reverse(version(p)));
            folders.extend(found.into_iter().map(|f| f.join("bin")));
        }
    }
    folders.into_iter().find_map(|folder| {
        let real = folder.join(program).canonicalize().ok()?;
        let root = root(&real)?;
        // A shell's own folder of links may be gone when the program starts.
        let bin = if real.file_name().is_some_and(|n| n == program) {
            real.parent()?.to_path_buf()
        } else {
            folder.canonicalize().ok()?
        };
        Some((bin, root))
    })
}

/// The toolchain a `rust-toolchain` file asks for.
pub fn channel(text: &str) -> Option<String> {
    let named = match toml::from_str::<toml::Table>(text) {
        Ok(table) => table
            .get("toolchain")?
            .get("channel")?
            .as_str()?
            .to_string(),
        Err(_) => text.trim().to_string(),
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    (!named.is_empty() && !named.starts_with('.') && named.chars().all(plain)).then_some(named)
}

pub fn rust(channel: Option<&str>) -> Result<Tools, String> {
    const NONE: &str = "Rust is not on this computer. The user can install it from \
                        https://rustup.rs, and then the check can run.";
    let apple = apple().ok_or(
        "Apple's command line tools, which Rust needs to build a program, are not on this \
         computer. The user can install them with `xcode-select --install`.",
    )?;
    let installed = folder("RUSTUP_HOME", ".rustup").map(|r| r.join("toolchains"));
    let default = || {
        let settings =
            fs::read_to_string(installed.as_ref()?.parent()?.join("settings.toml")).ok()?;
        let table: toml::Table = toml::from_str(&settings).ok()?;
        Some(table.get("default_toolchain")?.as_str()?.to_string())
    };
    let name = channel.map(str::to_string).or_else(default);
    // Only a toolchain that rustup itself keeps: a linked one can lead anywhere.
    let toolchain = installed
        .as_ref()
        .zip(name.as_ref())
        .and_then(|(installed, name)| {
            [name.clone(), format!("{name}-{HOST}")]
                .iter()
                .map(|n| installed.join(n))
                .find(|p| {
                    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
                        && p.join("bin/cargo").exists()
                })
        });
    let mut tools = Tools::default();
    if let Some(toolchain) = toolchain {
        let toolchain = toolchain.canonicalize().map_err(|e| e.to_string())?;
        tools.path.push(toolchain.join("bin"));
        tools.reads.push(toolchain);
    } else if let (Some(channel), true) = (channel, installed.is_some_and(|i| i.is_dir())) {
        return Err(format!(
            "This project asks for Rust {channel}, which is not on this computer. The user can \
             install it with `rustup toolchain install {channel}`."
        ));
    } else {
        let (bin, root) = find("cargo").ok_or(NONE)?;
        tools.path.push(bin);
        tools.reads.push(root);
    }
    // Packages fetched earlier, but none of cargo's settings or passwords.
    if let Some(cargo) = folder("CARGO_HOME", ".cargo").and_then(|c| c.canonicalize().ok()) {
        for part in ["registry/index", "registry/cache", "git/db"] {
            let part = cargo.join(part);
            if fs::symlink_metadata(&part).is_ok_and(|m| m.is_dir()) {
                tools.reads.push(part);
            }
        }
        tools.environment.push(("PR3_CARGO", cargo.into()));
    }
    let jobs = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8));
    tools
        .environment
        .push(("CARGO_BUILD_JOBS", jobs.to_string().into()));
    Ok(with_apple(tools, &apple).with_brew())
}

pub fn node() -> Result<Tools, String> {
    let (bin, root) = find("node").ok_or(
        "Node.js, which runs TypeScript and JavaScript, is not on this computer. The user can \
         install it from https://nodejs.org, and then the check can run.",
    )?;
    let mut tools = Tools::default();
    tools.path.push(bin);
    tools.reads.push(root);
    Ok(tools.with_brew())
}

/// Python, with the project's own packages if it has a virtual environment: where the
/// program sees that, and the user's own folder.
pub fn python(own: Option<(PathBuf, PathBuf)>) -> Result<Tools, String> {
    const NONE: &str = "Python 3 is not on this computer. The user can install it from \
                        https://www.python.org, and then the check can run.";
    let mut tools = Tools::default();
    if let Some((seen, own)) = own {
        // It only links to the Python it was made with.
        let root = own
            .join("bin/python3")
            .canonicalize()
            .ok()
            .and_then(|real| root(&real).or_else(|| apple().filter(|a| real.starts_with(a))));
        if let Some(root) = root {
            tools.path.push(seen.join("bin"));
            tools.reads.push(root);
            return Ok(tools.with_brew());
        }
    }
    if let Some((bin, root)) = find("python3") {
        tools.path.push(bin);
        tools.reads.push(root);
        return Ok(tools.with_brew());
    }
    // The one that comes with Apple's tools.
    let apple = apple()
        .filter(|a| a.join("usr/bin/python3").exists())
        .ok_or(NONE)?;
    tools.path.push(apple.join("usr/bin"));
    Ok(with_apple(tools, &apple))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toolchain_file_can_only_name_a_toolchain() {
        let toml = "[toolchain]\nchannel = \"1.99.0\"\ncomponents = [\"clippy\"]";
        assert_eq!(channel(toml).as_deref(), Some("1.99.0"));
        assert_eq!(
            channel("nightly-2026-01-01\n").as_deref(),
            Some("nightly-2026-01-01")
        );
        for bad in [
            "",
            "../../evil",
            "[toolchain]\npath = \"/tmp/evil\"",
            "a b",
            ".",
        ] {
            assert_eq!(channel(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_tool_loose_in_the_home_folder_is_not_used() {
        let Some(home) = home() else { return };
        for loose in [
            "bin/node",
            ".local/bin/node",
            ".cargo/bin/cargo",
            "Documents/node",
        ] {
            assert_eq!(root(&home.join(loose)), None, "{loose}");
        }
        assert_eq!(root(Path::new("/tmp/node")), None);
        assert!(root(Path::new("/opt/homebrew/Cellar/node/1/bin/node")).is_some());
    }
}
