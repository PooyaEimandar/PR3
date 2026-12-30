//! `run_check`: finds out what a project is written in, and runs its compiler and tests in
//! the box with the language tools that are already on the computer.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;

use crate::copy::{Project, Stage};
use crate::language::{self, Tools};
use crate::sandbox::{self, Command, Ended};

/// Longest result the model reads, in bytes.
const SHOWN: usize = 8_000;
const SHOWN_WARNINGS: usize = 3_000;
/// Parts of a project that are checked one after the other.
const MAX_PARTS: usize = 8;

const NO_TEST: &str = "No test ran, so nothing is proven. Write a small test of what the \
                       program should do, in the way this language's own test runner finds it, \
                       and run the check again. Tell the user that you wrote it.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Language {
    Rust,
    /// TypeScript and JavaScript.
    Node,
    Python,
}

/// A folder of the project with one language's program in it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    language: Language,
    /// Relative, and empty for the project itself.
    folder: String,
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn ending(path: &str) -> &str {
    split(path).1.rsplit_once('.').map_or("", |(_, e)| e)
}

fn below(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn joined(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// The topmost folders that hold one of the files `names`.
fn topmost(files: &BTreeMap<String, u64>, names: &[&str]) -> Vec<String> {
    let all: BTreeSet<&str> = files
        .keys()
        .map(|p| split(p))
        .filter(|(_, name)| names.contains(name))
        .map(|(folder, _)| folder)
        .collect();
    let mut found: Vec<String> = Vec::new();
    for folder in all {
        if !found.iter().any(|f| below(folder, f)) {
            found.push(folder.to_string());
        }
    }
    found
}

fn script(path: &str) -> bool {
    matches!(ending(path), "js" | "mjs" | "cjs" | "ts" | "mts" | "cts")
}

/// A file that Python's own test runner looks into.
fn python_test(path: &str) -> bool {
    let name = split(path).1;
    ending(path) == "py" && (name.starts_with("test") || name.ends_with("_test.py"))
}

fn node_test(path: &str) -> bool {
    let name = split(path).1;
    script(path)
        && !name.ends_with(".d.ts")
        && (name.contains(".test.")
            || name.contains(".spec.")
            || name.contains("_test.")
            || name.starts_with("test-")
            || name.starts_with("test."))
}

fn parts(files: &BTreeMap<String, u64>) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut add = |language, folders: Vec<String>| {
        parts.extend(folders.into_iter().map(|folder| Part { language, folder }));
    };
    add(Language::Rust, topmost(files, &["Cargo.toml"]));
    add(
        Language::Node,
        topmost(files, &["package.json", "tsconfig.json"]),
    );
    let python = topmost(
        files,
        &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "requirements.txt",
            "pytest.ini",
            "conftest.py",
        ],
    );
    let loose = python.is_empty() && files.keys().any(|p| python_test(p));
    add(
        Language::Python,
        if loose { vec![String::new()] } else { python },
    );
    // Nothing says what it is, so the files do.
    if parts.is_empty() {
        for (language, any) in [
            (Language::Python, files.keys().any(|p| ending(p) == "py")),
            (Language::Node, files.keys().any(|p| script(p))),
        ] {
            if any {
                parts.push(Part {
                    language,
                    folder: String::new(),
                });
            }
        }
    }
    parts
}

/// Checks the project as it stands in PR3's copy. An error is what the model has to fix, or
/// why the check cannot run.
pub fn check(project: &Project, stop: Option<&AtomicBool>) -> Result<String, String> {
    let _one = project
        .checking
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let files = project.files()?;
    let parts = parts(&files);
    if parts.is_empty() {
        return Err(
            "There is no Rust, Python, TypeScript or JavaScript program here yet. Write \
                    it with a test, and run the check again."
                .into(),
        );
    }
    if parts.len() > MAX_PARTS {
        return Err(format!(
            "This folder holds {} separate programs. The user has to choose the folder of one.",
            parts.len()
        ));
    }
    let stage = project
        .stage()
        .map_err(|e| format!("The project could not be made ready to run: {e}"))?;
    let run = Run {
        project,
        files: &files,
        stage: &stage,
        stop,
    };
    let mut said = Vec::new();
    for part in &parts {
        let text = match part.language {
            Language::Rust => run.rust(part),
            Language::Node => run.node(part),
            Language::Python => run.python(part),
        };
        let shown = |t: String| {
            if part.folder.is_empty() {
                t
            } else {
                format!("{}: {t}", part.folder)
            }
        };
        said.push(shown(text.map_err(shown)?));
    }
    Ok(said.join("\n\n"))
}

struct Run<'a> {
    project: &'a Project,
    files: &'a BTreeMap<String, u64>,
    stage: &'a Stage,
    stop: Option<&'a AtomicBool>,
}

/// What a finished command printed.
struct Output {
    success: bool,
    text: String,
}

impl Run<'_> {
    /// Runs a program of `tools` in the folder of `part`.
    fn run(
        &self,
        part: &Part,
        tools: &Tools,
        program: &str,
        arguments: &[&str],
    ) -> Result<Output, String> {
        // The shell makes the folders the program expects: PR3 itself writes nothing where
        // an earlier program could have left a link.
        const START: &str = "{ mkdir -p \"$TMPDIR\" && { [ -z \"$PR3_CARGO\" ] || { \
                             mkdir -p \"$CARGO_HOME/registry\" \"$CARGO_HOME/git\" && \
                             ln -sfn \"$PR3_CARGO/registry/index\" \"$CARGO_HOME/registry/index\" && \
                             ln -sfn \"$PR3_CARGO/registry/cache\" \"$CARGO_HOME/registry/cache\" && \
                             ln -sfn \"$PR3_CARGO/git/db\" \"$CARGO_HOME/git/db\"; }; }; } 2>/dev/null || \
                             exit 97; unset PR3_CARGO; exec \"$@\"";
        let Stage {
            run,
            home,
            output,
            packages,
        } = self.stage;
        let mut path = OsString::new();
        for folder in tools
            .path
            .iter()
            .chain(&[PathBuf::from("/usr/bin"), PathBuf::from("/bin")])
        {
            if !path.is_empty() {
                path.push(":");
            }
            path.push(folder);
        }
        let mut environment: Vec<(&'static str, OsString)> = vec![
            ("PATH", path),
            ("HOME", home.into()),
            ("TMPDIR", home.join("tmp").into()),
            ("CARGO_HOME", home.join("cargo").into()),
            ("CARGO_TARGET_DIR", home.join("target").into()),
            ("LC_ALL", "en_US.UTF-8".into()),
            // Test runners then run once, in plain text, and ask nothing.
            ("CI", "1".into()),
            ("TERM", "dumb".into()),
            ("NO_COLOR", "1".into()),
            ("NODE_NO_WARNINGS", "1".into()),
            ("CARGO_TERM_COLOR", "never".into()),
            ("CARGO_TERM_PROGRESS_WHEN", "never".into()),
            ("PYTHONDONTWRITEBYTECODE", "1".into()),
            ("npm_config_offline", "true".into()),
            ("npm_config_update_notifier", "false".into()),
            ("OPENSSL_CONF", "/dev/null".into()),
        ];
        environment.extend(tools.environment.iter().cloned());
        let mut command = Command {
            program: "/bin/sh".into(),
            arguments: ["-c", START, "check", program].map(OsString::from).to_vec(),
            folder: run.join(&part.folder),
            environment,
            reads: tools
                .reads
                .iter()
                .chain(packages.iter().map(|(_, from)| from))
                .cloned()
                .collect(),
            writes: vec![run.clone(), home.clone()],
            output: output.clone(),
            seconds: sandbox::SECONDS,
            memory: sandbox::MEMORY,
        };
        command
            .arguments
            .extend(arguments.iter().map(OsString::from));
        let (mut ended, mut text) = sandbox::run(&command, self.stop)?;
        if ended == Ended::Code(Some(97)) {
            // An earlier program broke its folder. A new one costs only time.
            self.project
                .clear_builds()
                .map_err(|e| format!("The build folder could not be cleared: {e}"))?;
            (ended, text) = sandbox::run(&command, self.stop)?;
        }
        for (folder, name) in [(run, ""), (home, "home/")] {
            let folder = folder.to_string_lossy();
            text = text
                .replace(&format!("{folder}/"), name)
                .replace(&*folder, ".");
        }
        match ended {
            Ended::Code(code) => Ok(Output {
                success: code == Some(0),
                text,
            }),
            Ended::Stopped => Err("The user stopped it.".into()),
            Ended::Killed(why) => {
                if why.contains("disk") {
                    let _ = self.project.clear_builds();
                }
                Err(format!(
                    "The check was ended, because {why}. One command may take 5 minutes and 8 GB of memory.\n{}",
                    shorten(&tidy(&text), SHOWN)
                ))
            }
        }
    }

    fn read(&self, path: &str) -> Option<String> {
        self.files
            .get(path)
            .and_then(|_| self.project.text(path).ok())
    }

    /// `rust-toolchain.toml` or its older form, from the part's folder upwards.
    fn channel(&self, folder: &str) -> Option<String> {
        let mut folder = folder;
        loop {
            for name in ["rust-toolchain.toml", "rust-toolchain"] {
                if let Some(text) = self.read(&joined(folder, name)) {
                    return language::channel(&text);
                }
            }
            if folder.is_empty() {
                return None;
            }
            folder = split(folder).0;
        }
    }

    fn rust(&self, part: &Part) -> Result<String, String> {
        let tools = language::rust(self.channel(&part.folder).as_deref())?;
        let host = language::HOST;
        let ran = self.run(
            part,
            &tools,
            "cargo",
            // The target keeps a project made for WebAssembly testable here.
            &[
                "test",
                "--offline",
                "--workspace",
                "--no-fail-fast",
                "--target",
                host,
            ],
        )?;
        if !ran.success {
            return Err(failed("The check fails.", &ran.text));
        }
        let passed = after_all(&ran.text, "test result: ok. ");
        if passed == 0 {
            return Err(NO_TEST.into());
        }
        let mut said = vec![format!("It builds, and all {passed} Rust tests pass.")];
        if tools.has("cargo-clippy") {
            let ran = self.run(
                part,
                &tools,
                "cargo",
                &[
                    "clippy",
                    "--offline",
                    "--workspace",
                    "--all-targets",
                    "--target",
                    host,
                ],
            )?;
            let text = tidy(&ran.text);
            if !ran.success {
                return Err(format!(
                    "The tests pass, but Clippy does not:\n{}",
                    shorten(&text, SHOWN)
                ));
            }
            said.push(if text.contains("warning") {
                format!("Clippy warns:\n{}", shorten(&text, SHOWN_WARNINGS))
            } else {
                "Clippy has no warnings.".into()
            });
        } else {
            said.push("Clippy is not on this computer, so it did not run.".into());
        }
        for folder in self.web_assembly(&part.folder) {
            if !tools.has_target("wasm32-unknown-unknown") {
                said.push(
                    "The WebAssembly build was not checked: the user has to run `rustup target \
                     add wasm32-unknown-unknown` once."
                        .into(),
                );
                break;
            }
            let part = Part {
                language: Language::Rust,
                folder,
            };
            let built = self.run(
                &part,
                &tools,
                "cargo",
                &["build", "--offline", "--target", "wasm32-unknown-unknown"],
            )?;
            if !built.success {
                return Err(format!(
                    "The tests pass, but it does not build for WebAssembly:\n{}",
                    shorten(&tidy(&built.text), SHOWN)
                ));
            }
            said.push("It builds for WebAssembly.".into());
        }
        Ok(said.join(" "))
    }

    /// The folders of `part` that are built for WebAssembly.
    fn web_assembly(&self, part: &str) -> Vec<String> {
        const TARGET: &str = "wasm32-unknown-unknown";
        let whole = [".cargo/config.toml", ".cargo/config", "rust-toolchain.toml"]
            .iter()
            .any(|name| {
                self.read(&joined(part, name))
                    .is_some_and(|t| t.contains(TARGET))
            });
        if whole {
            return vec![part.to_string()];
        }
        self.files
            .keys()
            .filter(|p| split(p).1 == "Cargo.toml" && below(p, part))
            .filter(|p| {
                self.read(p).is_some_and(|t| {
                    // A workspace names it for its members.
                    t.contains("wasm-bindgen") && t.contains("[package]")
                })
            })
            .map(|p| split(p).0.to_string())
            .collect()
    }

    fn node(&self, part: &Part) -> Result<String, String> {
        let tools = language::node()?;
        let mut said = Vec::new();
        let typed = self
            .files
            .contains_key(&joined(&part.folder, "tsconfig.json"));
        // Packages are found from a folder upwards.
        let has = |package: &str| {
            self.stage.packages.iter().find_map(|(path, from)| {
                let (folder, _) = split(path);
                (below(&part.folder, folder) && from.join(package).exists())
                    .then(|| self.stage.run.join(path).join(package))
            })
        };
        if typed {
            if let Some(compiler) = has("typescript/bin/tsc") {
                let compiler = compiler.to_string_lossy();
                let ran = self.run(part, &tools, "node", &[&compiler, "--noEmit", "-p", "."])?;
                if !ran.success {
                    return Err(failed("The types do not fit.", &ran.text));
                }
                said.push("The types fit.".to_string());
            } else {
                said.push(
                    "The types were not checked: TypeScript is not installed in this project. The \
                     user can install it there."
                        .into(),
                );
            }
        }
        let package: Option<serde_json::Value> = self
            .read(&joined(&part.folder, "package.json"))
            .and_then(|t| serde_json::from_str(&t).ok());
        let own = package
            .as_ref()
            .and_then(|p| p.pointer("/scripts/test")?.as_str())
            .is_some_and(|s| !s.contains("no test specified"));
        let tests: Vec<&str> = self
            .files
            .keys()
            .filter(|p| below(p, &part.folder) && node_test(p))
            .map(|p| {
                p.strip_prefix(&part.folder)
                    .unwrap_or(p)
                    .trim_start_matches('/')
            })
            .collect();
        let ran = if own {
            self.run(part, &tools, "npm", &["test"])?
        } else if tests.is_empty() {
            return Err(NO_TEST.into());
        } else {
            let mut arguments = vec!["--test", "--test-reporter=spec"];
            arguments.extend(tests);
            self.run(part, &tools, "node", &arguments)?
        };
        if !ran.success {
            return Err(failed("The check fails.", &ran.text));
        }
        // Node's own runner is content with nothing to do.
        let counted = ran
            .text
            .lines()
            .find_map(|l| l.trim().strip_prefix("ℹ tests "));
        match counted.map(|n| n.trim().parse::<u64>()) {
            Some(Ok(0)) => return Err(NO_TEST.into()),
            Some(Ok(n)) => said.push(format!("All {n} tests pass.")),
            _ => said.push(format!(
                "The project's own tests pass. They printed:\n{}",
                shorten(&tidy(&ran.text), 1_500)
            )),
        }
        Ok(said.join(" "))
    }

    fn python(&self, part: &Part) -> Result<String, String> {
        // pytest runs both kinds of tests; without it, Python's own runner does. The
        // folders of the tests are given, as that runner does not look into every folder.
        const START: &str = "import importlib.util, os, runpy, sys, unittest\n\
            here = os.getcwd()\n\
            sys.path[0:1] = [p for p in (here, os.path.join(here, 'src')) if os.path.isdir(p)]\n\
            if importlib.util.find_spec('pytest'):\n\
            \x20   sys.argv = ['pytest', '-q', '--color=no', '--tb=short', '-rN', '-p', 'no:cacheprovider']\n\
            \x20   runpy.run_module('pytest', run_name='__main__')\n\
            \x20   sys.exit(0)\n\
            suite = unittest.TestSuite()\n\
            for folder in sys.argv[1:]:\n\
            \x20   package = os.path.exists(os.path.join(folder, '__init__.py'))\n\
            \x20   for pattern in ('test*.py', '*_test.py'):\n\
            \x20       suite.addTest(unittest.TestLoader().discover(folder, pattern, here if package else folder))\n\
            result = unittest.TextTestRunner().run(suite)\n\
            sys.exit(0 if result.wasSuccessful() else 1)\n";
        let own = self
            .stage
            .packages
            .iter()
            .filter(|(path, _)| {
                split(path).1.contains("venv") && below(&part.folder, split(path).0)
            })
            .map(|(path, from)| (self.stage.run.join(path), from.clone()))
            .next_back();
        let tools = language::python(own)?;
        let folders: BTreeSet<&str> = self
            .files
            .keys()
            .filter(|p| below(p, &part.folder) && python_test(p))
            .map(|p| {
                split(
                    p.strip_prefix(&part.folder)
                        .unwrap_or(p)
                        .trim_start_matches('/'),
                )
                .0
            })
            .map(|f| if f.is_empty() { "." } else { f })
            .collect();
        if folders.is_empty() {
            return Err(NO_TEST.into());
        }
        let mut arguments = vec!["-c", START];
        arguments.extend(folders);
        let ran = self.run(part, &tools, "python3", &arguments)?;
        if ran.text.contains("Ran 0 tests") || ran.text.contains("no tests ran") {
            return Err(NO_TEST.into());
        }
        if !ran.success {
            return Err(failed("The check fails.", &ran.text));
        }
        // pytest ends with "3 passed in 0.01s", Python's own runner with "Ran 3 tests in".
        let last = ran.text.lines().last().unwrap_or_default();
        let words: Vec<&str> = last.split_whitespace().collect();
        let passed = words.windows(2).find_map(|w| match w {
            [n, next] if next.starts_with("passed") => n.parse::<u64>().ok(),
            _ => None,
        });
        let passed = passed.unwrap_or_else(|| after_all(&ran.text, "Ran "));
        if passed == 0 {
            return Err(NO_TEST.into());
        }
        Ok(format!("All {passed} Python tests pass."))
    }
}

/// The numbers that follow `mark` at the start of a line, added up.
fn after_all(text: &str, mark: &str) -> u64 {
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix(mark))
        .filter_map(|rest| rest.split(' ').next()?.parse::<u64>().ok())
        .sum()
}

/// A failed check for the model, with what only the user can do about it.
fn failed(what: &str, text: &str) -> String {
    let missing = [
        "--offline was specified",
        "no matching package",
        "failed to download",
        "ModuleNotFoundError",
        "ERR_MODULE_NOT_FOUND",
        "Cannot find module",
        "Cannot find package",
    ];
    let mut said = format!("{what}\n{}", shorten(&tidy(text), SHOWN));
    if missing.iter().any(|m| text.contains(m)) {
        said.push_str(
            "\n\nPrograms run without network, so a package that is not on this computer yet has \
             to be installed by the user, in their own folder. If the missing name is one of this \
             project's own files, fix that instead.",
        );
    }
    said
}

/// Drops the lines that say only that all goes well.
fn tidy(text: &str) -> String {
    const STEPS: [&str; 14] = [
        "Compiling ",
        "Checking ",
        "Finished ",
        "Running ",
        "Doc-tests ",
        "Blocking ",
        "Updating ",
        "Locking ",
        "Adding ",
        "Downloading ",
        "Downloaded ",
        "Unpacking ",
        "Fresh ",
        "Building ",
    ];
    let mut kept: Vec<&str> = Vec::new();
    for line in text.lines() {
        let start = line.trim_start();
        let step = line.starts_with("  ") && STEPS.iter().any(|s| start.starts_with(s));
        let fine = line.starts_with("test ") && line.ends_with(" ... ok")
            || line.starts_with("test result: ok. ")
            || line == "running 0 tests"
            || line.starts_with("note: run with `RUST_BACKTRACE")
            || line.starts_with("> ") && line.contains('@');
        let blank = line.trim().is_empty() && kept.last().is_none_or(|l| l.trim().is_empty());
        if !(step || fine || blank) {
            kept.push(line);
        }
    }
    kept.join("\n").trim_end().to_string()
}

/// The start and the end of a long text.
pub(crate) fn shorten(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let (mut head, mut tail) = (most * 2 / 3, text.len() - most / 3);
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    let cut = |r: Option<&str>| r.unwrap_or_default().to_string();
    format!(
        "{}\n[...]\n{}",
        cut(text.get(..head)),
        cut(text.get(tail..))
    )
}

#[cfg(test)]
mod tests;
