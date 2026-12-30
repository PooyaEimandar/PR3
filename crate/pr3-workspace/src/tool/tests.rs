use super::*;
use pr3_core::{SessionId, Timestamp};
use serde_json::json;

struct Rig {
    dir: tempfile::TempDir,
    spaces: Arc<Workspaces>,
}

impl Rig {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        for (path, text) in files {
            let full = mine.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }
        let spaces = Workspaces::new(&dir.path().join("copies"), &dir.path().join("caches"));
        spaces.choose(Some(1), &mine).unwrap();
        Self {
            dir,
            spaces: Arc::new(spaces),
        }
    }

    fn of(&self, session: u64, name: &str, arguments: Value) -> Result<String, String> {
        let tool = tools(&self.spaces)
            .into_iter()
            .find(|t| t.spec().name == name)
            .unwrap();
        let ctx = ToolContext {
            now: Timestamp(0),
            utc_offset_minutes: 0,
            session: SessionId(session),
            utterance: String::new(),
            earlier: Vec::new(),
            read_untrusted: false,
        };
        tool.run(arguments.as_object().unwrap(), &ctx)
    }

    fn call(&self, name: &str, arguments: Value) -> Result<String, String> {
        self.of(1, name, arguments)
    }
}

#[test]
fn every_tool_needs_a_permission_and_none_a_confirmation() {
    let rig = Rig::new(&[]);
    let mut seen = Vec::new();
    for tool in tools(&rig.spaces) {
        let spec = tool.spec();
        assert!(
            !spec.requires_confirmation && spec.untrusted_output,
            "{}",
            spec.name
        );
        assert_eq!(spec.required_capabilities.len(), 1);
        let schema: Value = serde_json::from_str(&spec.parameters).unwrap();
        for name in schema["required"].as_array().unwrap() {
            assert!(
                schema["properties"][name.as_str().unwrap()].is_object(),
                "{}",
                spec.name
            );
        }
        // Whoever writes is never repeated as if it only read.
        assert_eq!(
            spec.read_only,
            spec.required_capabilities[0] != "workspace.write"
        );
        seen.push(spec.name);
    }
    assert_eq!(
        seen,
        [
            "list_files",
            "search_files",
            "read_file",
            "replace_text",
            "write_file",
            "delete_file",
            "run_check"
        ]
    );
}

#[test]
fn a_chat_reaches_only_its_own_project() {
    let rig = Rig::new(&[("a", "1")]);
    assert!(rig.call("read_file", json!({"path": "a"})).is_ok());
    for (name, arguments) in [
        ("list_files", json!({})),
        ("read_file", json!({"path": "a"})),
        ("write_file", json!({"path": "a", "content": "x"})),
        ("run_check", json!({})),
    ] {
        assert!(
            rig.of(2, name, arguments)
                .unwrap_err()
                .contains("No project folder")
        );
    }
    let _ = &rig.dir;
}

#[test]
fn files_are_listed_searched_and_read_in_pieces() {
    let long: String = (1..=500).map(|n| format!("line {n}\n")).collect();
    let rig = Rig::new(&[
        ("src/a.rs", "fn one() {}\n  fn two() {}\n"),
        ("src/b.rs", "fn two() {}\n"),
        ("srcs", "fn two"),
        ("long.txt", &long),
        (".env", "KEY=1"),
        ("empty", ""),
    ]);
    let listed = rig.call("list_files", json!({})).unwrap();
    assert!(listed.starts_with("empty (0 bytes)\nlong.txt"), "{listed}");
    assert!(
        listed.contains("Not in your copy: .env (may hold secrets)"),
        "{listed}"
    );
    let listed = rig.call("list_files", json!({"folder": "./src/"})).unwrap();
    assert_eq!(listed.lines().count(), 2, "{listed}");
    assert_eq!(
        rig.call("search_files", json!({"text": "fn two", "folder": "src"}))
            .unwrap(),
        "src/a.rs:2: fn two() {}\nsrc/b.rs:1: fn two() {}"
    );
    let many = rig.call("search_files", json!({"text": "line"})).unwrap();
    assert!(many.ends_with("[60 of 500 lines]"), "{many}");
    assert_eq!(
        rig.call("search_files", json!({"text": "KEY"})).unwrap(),
        "No line contains it."
    );

    let read = |arguments| rig.call("read_file", arguments);
    let first = read(json!({"path": "long.txt"})).unwrap();
    assert!(first.starts_with("line 1\n") && first.ends_with("line 200\n[lines 1-200 of 500]"));
    let last = read(json!({"path": "long.txt", "start": 499, "lines": 9_999})).unwrap();
    assert_eq!(last, "line 499\nline 500\n[lines 499-500 of 500]");
    assert_eq!(read(json!({"path": "empty"})).unwrap(), "[lines 1-0 of 0]");
    assert!(read(json!({"path": "long.txt", "start": 501})).is_err());
    assert!(
        read(json!({"path": "nothing"}))
            .unwrap_err()
            .contains("list_files")
    );
    assert!(read(json!({"path": "../mine/long.txt"})).is_err());
}

#[test]
fn a_piece_is_replaced_only_when_it_is_certain_which() {
    let rig = Rig::new(&[("a.py", "def f():\n    return 1\n\ndef g():\n    return 1\n")]);
    let replace = |old: &str, new: &str| {
        rig.call(
            "replace_text",
            json!({"path": "a.py", "old": old, "new": new}),
        )
    };
    assert!(
        replace("return 1", "return 2")
            .unwrap_err()
            .contains("2 times")
    );
    assert!(replace("", "x").is_err());
    let spaces = replace("def g():\n  return 1", "x").unwrap_err();
    assert!(spaces.contains("Line 4"), "{spaces}");
    assert!(
        replace("def h():", "x")
            .unwrap_err()
            .contains("Read the file again")
    );
    replace("def g():\n    return 1", "def g():\n    return 2").unwrap();
    let text = rig.call("read_file", json!({"path": "a.py"})).unwrap();
    assert!(
        text.starts_with("def f():\n    return 1\n\ndef g():\n    return 2\n"),
        "{text}"
    );
}
