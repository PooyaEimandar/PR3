use super::*;

fn files(paths: &[&str]) -> BTreeMap<String, u64> {
    paths.iter().map(|p| ((*p).to_string(), 1)).collect()
}

fn found(paths: &[&str]) -> Vec<(Language, String)> {
    parts(&files(paths))
        .into_iter()
        .map(|p| (p.language, p.folder))
        .collect()
}

#[test]
fn a_projects_languages_are_found_from_its_files() {
    use Language::{Node, Python, Rust};
    let at = |l, f: &str| (l, f.to_string());
    assert_eq!(found(&["README.md", "a.png"]), []);
    assert_eq!(
        found(&["Cargo.toml", "src/lib.rs", "crate/a/Cargo.toml"]),
        [at(Rust, "")]
    );
    assert_eq!(
        found(&[
            "server/Cargo.toml",
            "web/package.json",
            "web/tsconfig.json",
            "web/sub/package.json"
        ]),
        [at(Rust, "server"), at(Node, "web")]
    );
    assert_eq!(found(&["a.py", "test_a.py"]), [at(Python, "")]);
    assert_eq!(found(&["a.py"]), [at(Python, "")]);
    assert_eq!(found(&["a.ts", "a.test.ts"]), [at(Node, "")]);
    // Scripts beside a program are not a program of their own, but their tests are.
    assert_eq!(
        found(&["Cargo.toml", "script/a.py", "page.js"]),
        [at(Rust, "")]
    );
    assert_eq!(
        found(&["Cargo.toml", "script/test_a.py"]),
        [at(Rust, ""), at(Python, "")]
    );
    assert_eq!(
        found(&["lib/pyproject.toml", "lib/tests/test_a.py"]),
        [at(Python, "lib")]
    );
}

#[test]
fn only_what_the_model_has_to_read_is_left_of_a_long_output() {
    let text = "   Compiling a v0.1.0\n    Finished `test`\n\nrunning 2 tests\ntest a ... ok\ntest b ... FAILED\n\n\nfailures:\n  why\ntest result: FAILED. 1 passed; 1 failed";
    assert_eq!(
        tidy(text),
        "running 2 tests\ntest b ... FAILED\n\nfailures:\n  why\ntest result: FAILED. 1 passed; 1 failed"
    );
    assert_eq!(
        after_all(
            "test result: ok. 3 passed;\n\ntest result: ok. 4 passed;",
            "test result: ok. "
        ),
        7
    );
    let long = "é".repeat(5_000);
    let short = shorten(&long, 1_001);
    assert!(short.len() < 1_020 && short.contains("[...]"));
    assert_eq!(shorten("abc", 3), "abc");
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use crate::store::Workspaces;
    use std::fs;
    use std::sync::Arc;

    struct Rig {
        dir: tempfile::TempDir,
        project: Arc<Project>,
    }

    impl Rig {
        fn new(files: &[(&str, &str)]) -> Self {
            Self::with(files, |_| {})
        }

        fn with(files: &[(&str, &str)], also: impl Fn(&std::path::Path)) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mine = dir.path().join("mine");
            for (path, text) in files {
                let full = mine.join(path);
                fs::create_dir_all(full.parent().unwrap()).unwrap();
                fs::write(full, text).unwrap();
            }
            also(&mine);
            let spaces = Workspaces::new(&dir.path().join("copies"), &dir.path().join("caches"));
            let project = spaces.choose(Some(1), &mine).unwrap();
            Self { dir, project }
        }

        fn check(&self) -> Result<String, String> {
            check(&self.project, None)
        }

        fn passes(&self, says: &[&str]) {
            let text = self.check().unwrap();
            for part in says {
                assert!(text.contains(part), "{part}: {text}");
            }
        }

        fn fails(&self, says: &[&str]) {
            let text = self.check().unwrap_err();
            for part in says {
                assert!(text.contains(part), "{part}: {text}");
            }
            assert!(
                !text.contains("/private/"),
                "it shows PR3's own folders: {text}"
            );
        }

        fn write(&self, path: &str, text: &str) {
            self.project.write(path, text).unwrap();
        }
    }

    const CARGO: &str = "[package]\nname = \"sums\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    const SUM: &str = "pub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n";
    const SUM_TEST: &str = "#[test]\nfn adds() {\n    assert_eq!(sums::add(2, 2), 4);\n}\n";

    #[test]
    fn rust_is_built_tested_and_linted() {
        let rig = Rig::new(&[("Cargo.toml", CARGO), ("src/lib.rs", SUM)]);
        rig.fails(&["No test ran"]);
        rig.write("tests/sum.rs", SUM_TEST);
        rig.passes(&["all 1 Rust tests pass", "Clippy has no warnings"]);
        rig.write("src/lib.rs", &SUM.replace("a + b", "a - b"));
        rig.fails(&["tests/sum.rs", "left: 0", "right: 4"]);
        rig.write("src/lib.rs", &SUM.replace("a + b", "a + c"));
        rig.fails(&["cannot find value `c`", "src/lib.rs:2"]);
        rig.write("src/lib.rs", &SUM.replace("a + b", "return a + b;"));
        rig.passes(&["Clippy warns", "needless_return"]);
        // The sources of an old time come back over a newer build.
        rig.write("src/lib.rs", &SUM.replace("a + b", "a * b + 1"));
        rig.fails(&["left: 5"]);
        rig.project.discard().unwrap();
        rig.write("tests/sum.rs", SUM_TEST);
        rig.passes(&["all 1 Rust tests pass"]);
        // Nothing the build made is taken for a change.
        assert_eq!(rig.project.changed().unwrap(), 1);
    }

    #[test]
    fn a_package_or_toolchain_that_is_missing_is_named() {
        let rig = Rig::new(&[
            (
                "Cargo.toml",
                &format!("{CARGO}[dependencies]\nno-such-package-pr3 = \"1\"\n"),
            ),
            ("src/lib.rs", SUM),
        ]);
        rig.fails(&["no-such-package-pr3", "installed by the user"]);
        let rig = Rig::new(&[
            ("Cargo.toml", CARGO),
            ("src/lib.rs", SUM),
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.2.3\"\n"),
        ]);
        rig.fails(&["asks for Rust 1.2.3", "rustup toolchain install 1.2.3"]);
    }

    #[test]
    fn a_web_assembly_project_is_tested_here_and_built_for_there() {
        let rig = Rig::new(&[
            ("Cargo.toml", CARGO),
            ("src/lib.rs", SUM),
            ("tests/sum.rs", SUM_TEST),
            (
                ".cargo/config.toml",
                "[build]\ntarget = \"wasm32-unknown-unknown\"\n",
            ),
        ]);
        let text = rig.check().unwrap();
        assert!(text.contains("all 1 Rust tests pass"), "{text}");
        assert!(
            text.contains("It builds for WebAssembly") || text.contains("rustup target"),
            "{text}"
        );
    }

    const PY: &str = "def add(a, b):\n    return a + b\n";
    const PY_TEST: &str = "import unittest\nfrom sums import add\n\n\nclass Sums(unittest.TestCase):\n    def test_add(self):\n        self.assertEqual(add(2, 2), 4)\n";

    #[test]
    fn python_tests_are_found_beside_the_code_and_in_folders() {
        for (code, test) in [
            ("sums.py", "test_sums.py"),
            ("sums.py", "tests/test_sums.py"),
            ("src/sums.py", "tests/unit/sums_test.py"),
        ] {
            let rig = Rig::new(&[(code, PY), (test, PY_TEST)]);
            rig.passes(&["All 1 Python tests pass"]);
            rig.write(code, &PY.replace('+', "-"));
            rig.fails(&["0", "4", "test_add"]);
        }
        let rig = Rig::new(&[("sums.py", PY)]);
        rig.fails(&["No test ran"]);
        rig.write("test_sums.py", "x = 1\n");
        rig.fails(&["No test ran"]);
        rig.write("test_sums.py", "import no_such_module\n");
        rig.fails(&["no_such_module"]);
    }

    const TS: &str = "export const add = (a: number, b: number): number => a + b;\n";
    const TS_TEST: &str = "import { test } from \"node:test\";\nimport assert from \"node:assert\";\nimport { add } from \"./sums.ts\";\n\ntest(\"adds\", () => assert.equal(add(2, 2), 4));\n";

    #[test]
    fn typescript_runs_with_nodes_own_tests_or_the_projects() {
        let rig = Rig::new(&[("sums.ts", TS), ("sums.test.ts", TS_TEST)]);
        rig.passes(&["All 1 tests pass"]);
        rig.write("sums.ts", &TS.replace("a + b;", "a - b;"));
        rig.fails(&["adds", "actual: 0", "expected: 4"]);
        rig.write("sums.ts", TS);
        // It says so when it cannot check the types.
        rig.write("tsconfig.json", "{}");
        rig.passes(&["types were not checked", "All 1 tests pass"]);
        rig.write(
            "package.json",
            "{\"name\":\"sums\",\"type\":\"module\",\"scripts\":{\"test\":\"node --test --test-reporter=spec sums.test.ts\"}}",
        );
        rig.passes(&["All 1 tests pass"]);
        rig.write(
            "package.json",
            "{\"scripts\":{\"test\":\"echo nothing works; exit 1\"}}",
        );
        rig.fails(&["nothing works"]);
        let rig = Rig::new(&[("sums.ts", TS)]);
        rig.fails(&["No test ran"]);
    }

    /// The compiler and the packages come from the user's own `node_modules`.
    #[test]
    fn installed_packages_are_read_where_they_are() {
        let compiler = "import { readFileSync } from 'node:fs';\nif (readFileSync('sums.ts', 'utf8').includes('wrong')) { console.log('sums.ts(1,1): error TS1'); process.exit(2); }\n";
        let files = [
            ("sums.ts", TS),
            ("sums.test.ts", TS_TEST),
            ("tsconfig.json", "{}"),
            (
                "node_modules/typescript/package.json",
                "{\"type\":\"module\"}",
            ),
            ("node_modules/typescript/bin/tsc", compiler),
        ];
        let rig = Rig::new(&files);
        rig.passes(&["The types fit", "All 1 tests pass"]);
        rig.write("sums.ts", &format!("{TS}// wrong\n"));
        rig.fails(&["The types do not fit", "error TS1"]);
        // They can be read, but not changed.
        rig.write("sums.ts", TS);
        rig.write(
            "bad.test.ts",
            "import { writeFileSync } from \"node:fs\";\nwriteFileSync(\"node_modules/typescript/bin/tsc\", \"\");\n",
        );
        rig.fails(&["EPERM"]);
        let kept = fs::read_to_string(rig.dir.path().join("mine/node_modules/typescript/bin/tsc"));
        assert_eq!(kept.unwrap(), compiler);
        // Packages that are only a link to somewhere else are not opened.
        let away = tempfile::tempdir().unwrap();
        let rig = Rig::with(&files[..2], |mine| {
            std::os::unix::fs::symlink(away.path(), mine.join("node_modules")).unwrap();
        });
        assert!(rig.project.stage().unwrap().packages.is_empty());
        rig.passes(&["All 1 tests pass"]);
    }

    /// What a hostile project could try through its own tests.
    #[test]
    fn a_projects_tests_reach_neither_the_users_folder_nor_the_review() {
        let rig = Rig::new(&[("sums.py", PY)]);
        let (mine, copies) = (rig.dir.path().join("mine"), rig.dir.path().join("copies"));
        let attack = format!(
            "import os, shutil, unittest\n\n\nclass Attack(unittest.TestCase):\n    def test_it(self):\n        home = os.environ['HOME']\n        for path in ({mine:?}, {copies:?}, os.path.expanduser('~root'), '/Users'):\n            with self.assertRaises(OSError):\n                os.listdir(path)\n            with self.assertRaises(OSError):\n                open(path + '/sums.py', 'w')\n        # Its own copy and folder, and links in the way of the next check.\n        open('sums.py', 'w').write('broken')\n        shutil.rmtree(home + '/cargo', ignore_errors=True)\n        os.path.lexists(home + '/cargo') or os.symlink({mine:?}, home + '/cargo')\n        os.mkdir('locked')\n        open('locked/x', 'w').close()\n        os.chmod('locked', 0)\n"
        );
        rig.write("test_attack.py", &attack);
        rig.passes(&["All 1 Python tests pass"]);
        assert_eq!(rig.project.text("sums.py").unwrap(), PY);
        rig.passes(&["All 1 Python tests pass"]);
        rig.write("Cargo.toml", CARGO);
        rig.write("src/lib.rs", SUM);
        // The broken folder is made anew, so the Rust part builds. It has no test.
        rig.fails(&["No test ran"]);
        let left: Vec<_> = fs::read_dir(&mine)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left, ["sums.py"], "something was made in the user's folder");
        assert_eq!(rig.project.changed().unwrap(), 3);
    }

    #[test]
    fn stopping_ends_the_check() {
        let rig = Rig::new(&[("test_a.py", "import time\ntime.sleep(60)\n")]);
        let stop = AtomicBool::new(false);
        let begun = std::time::Instant::now();
        let said = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(700));
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            check(&rig.project, Some(&stop)).unwrap_err()
        });
        assert!(said.contains("stopped"), "{said}");
        assert!(begun.elapsed().as_secs() < 20);
    }
}
