use super::*;
use crate::store::Workspaces;
use std::sync::Arc;

/// The user's folder with a few files, and PR3's own folders beside it.
struct Rig {
    dir: tempfile::TempDir,
    spaces: Workspaces,
}

impl Rig {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            put(&dir.path().join("mine"), path, text);
        }
        let spaces = Workspaces::new(&dir.path().join("copies"), &dir.path().join("caches"));
        Self { dir, spaces }
    }

    fn mine(&self) -> PathBuf {
        self.dir.path().join("mine")
    }

    fn open(&self) -> Arc<Project> {
        self.spaces.choose(Some(1), &self.mine()).unwrap()
    }

    fn text(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.mine().join(path)).ok()
    }
}

fn put(root: &Path, path: &str, text: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, text).unwrap();
}

fn paths(project: &Project) -> Vec<String> {
    project.files().unwrap().into_keys().collect()
}

#[test]
fn the_users_folder_changes_only_when_they_apply() {
    let rig = Rig::new(&[("src/a.rs", "one\n"), ("b.txt", "two\n")]);
    let project = rig.open();
    assert!(project.write("src/a.rs", "ONE\n").unwrap());
    assert!(!project.write("new/c.txt", "three\n").unwrap());
    assert_eq!(rig.text("src/a.rs").unwrap(), "one\n");
    assert_eq!(rig.text("new/c.txt"), None);

    let changes = project.changes().unwrap();
    let kinds: Vec<_> = changes.iter().map(|c| (c.path.as_str(), c.kind)).collect();
    assert_eq!(
        kinds,
        [("new/c.txt", Kind::Added), ("src/a.rs", Kind::Changed)]
    );
    assert_eq!(project.changed().unwrap(), 2);

    assert_eq!(project.apply().unwrap(), 2);
    assert_eq!(rig.text("src/a.rs").unwrap(), "ONE\n");
    assert_eq!(rig.text("new/c.txt").unwrap(), "three\n");
    assert_eq!(project.changed().unwrap(), 0);

    assert_eq!(project.undo().unwrap(), 2);
    assert_eq!(rig.text("src/a.rs").unwrap(), "one\n");
    assert_eq!(rig.text("new/c.txt"), None);
    assert_eq!(
        project.changed().unwrap(),
        2,
        "the changes stay for another try"
    );
    assert!(!project.can_undo());

    project.discard().unwrap();
    assert_eq!(project.changed().unwrap(), 0);
    assert_eq!(project.text("src/a.rs").unwrap(), "one\n");
}

#[test]
fn a_file_the_user_changed_meanwhile_stops_the_whole_apply() {
    let rig = Rig::new(&[("a", "1"), ("b", "1"), ("c", "1")]);
    let project = rig.open();
    for file in ["a", "b", "c", "d"] {
        project.write(file, "pr3").unwrap();
    }
    put(&rig.mine(), "b", "user");
    put(&rig.mine(), "d", "user");
    let refused = project.apply().unwrap_err();
    assert!(refused.contains("b, d"), "{refused}");
    assert_eq!(rig.text("a").unwrap(), "1");
    // A file deleted meanwhile is a change too.
    put(&rig.mine(), "b", "1");
    fs::remove_file(rig.mine().join("d")).unwrap();
    fs::remove_file(rig.mine().join("c")).unwrap();
    assert!(project.apply().unwrap_err().contains('c'));
    // What already is as PR3 wants it is no conflict.
    put(&rig.mine(), "c", "pr3");
    assert_eq!(project.apply().unwrap(), 3);
}

#[test]
fn undo_keeps_what_the_user_wrote_after_the_apply() {
    let rig = Rig::new(&[("a", "1")]);
    let project = rig.open();
    project.write("a", "pr3").unwrap();
    project.apply().unwrap();
    put(&rig.mine(), "a", "user");
    assert!(project.undo().is_err());
    assert_eq!(rig.text("a").unwrap(), "user");
}

#[test]
fn the_next_message_sees_what_the_user_changed() {
    let rig = Rig::new(&[("a", "1"), ("b", "1"), ("old", "1")]);
    let project = rig.open();
    project.write("a", "pr3").unwrap();
    project.apply().unwrap();
    project.write("b", "pr3").unwrap();
    put(&rig.mine(), "a", "user");
    put(&rig.mine(), "b", "user");
    put(&rig.mine(), "deep/new", "user");
    fs::remove_file(rig.mine().join("old")).unwrap();
    project.refresh().unwrap();
    assert_eq!(project.text("a").unwrap(), "user");
    assert_eq!(project.text("deep/new").unwrap(), "user");
    assert_eq!(paths(&project), ["a", "b", "deep/new"]);
    // Both changed this one: PR3's stays, and applying it says so.
    assert_eq!(project.text("b").unwrap(), "pr3");
    assert!(project.apply().unwrap_err().contains('b'));
    // An undo now would take the user's own work back.
    assert!(!project.can_undo());
    // With nothing new, a refresh changes nothing.
    project.discard().unwrap();
    project.refresh().unwrap();
    project.refresh().unwrap();
    assert_eq!(project.changed().unwrap(), 0);
}

#[test]
fn a_file_may_become_a_folder_and_a_folder_a_file() {
    let rig = Rig::new(&[
        ("notes", "a file"),
        ("part/one.txt", "1"),
        ("part/two.txt", "2"),
    ]);
    let project = rig.open();
    fs::remove_file(rig.mine().join("notes")).unwrap();
    put(&rig.mine(), "notes/first.txt", "in a folder");
    fs::remove_dir_all(rig.mine().join("part")).unwrap();
    put(&rig.mine(), "part", "one file now");
    project.refresh().unwrap();
    assert_eq!(paths(&project), ["notes/first.txt", "part"]);
    assert_eq!(project.changed().unwrap(), 0);

    // What PR3 added to that folder is not lost.
    fs::remove_file(rig.mine().join("part")).unwrap();
    put(&rig.mine(), "part/one.txt", "1");
    project.refresh().unwrap();
    project.write("part/three.txt", "3\n").unwrap();
    fs::remove_dir_all(rig.mine().join("part")).unwrap();
    put(&rig.mine(), "part", "one file again");
    let refused = project.refresh().unwrap_err();
    assert!(refused.contains("Discard them and ask again."), "{refused}");
    assert_eq!(project.text("part/three.txt").unwrap(), "3\n");
    project.discard().unwrap();
    project.refresh().unwrap();
    assert_eq!(paths(&project), ["notes/first.txt", "part"]);
    assert_eq!(project.text("part").unwrap(), "one file again");
}

#[test]
fn secrets_history_and_builds_stay_out_of_the_copy() {
    let rig = Rig::new(&[
        (".env", "KEY=1"),
        (".env.local", "KEY=1"),
        (".env.example", "KEY="),
        ("config/server.pem", "x"),
        (".npmrc", "x"),
        ("credentials.json", "x"),
        (".git/config", "x"),
        ("target/debug/a", "x"),
        ("Cargo.toml", ""),
        ("web/target/page.html", "kept: no Rust here"),
        ("node_modules/a/index.js", "x"),
        ("src/keys.rs", "code"),
        (".gitignore", "x"),
    ]);
    let project = rig.open();
    assert_eq!(
        paths(&project),
        [
            ".env.example",
            ".gitignore",
            "Cargo.toml",
            "src/keys.rs",
            "web/target/page.html"
        ]
    );
    let left_out = project.left_out().join("\n");
    for name in [
        ".env ",
        ".env.local",
        "server.pem",
        ".npmrc",
        "credentials.json",
    ] {
        assert!(left_out.contains(name), "{name}: {left_out}");
    }
}

#[test]
fn the_model_cannot_leave_the_copy_or_write_what_runs_by_itself() {
    let rig = Rig::new(&[("a", "1")]);
    let project = rig.open();
    for bad in ["../x", "/etc/passwd", "a/../../x", "..", "x\ny", "x\0y"] {
        assert!(inside(bad).is_err(), "{bad:?}");
    }
    assert_eq!(inside("./src//a.rs/").unwrap(), "src/a.rs");
    for bad in [
        "",
        ".git/hooks/pre-commit",
        ".vscode/tasks.json",
        ".github/workflows/x.yml",
        ".envrc",
        "\u{200c}.git/hooks/pre-commit",
        "sub/\u{feff}\u{202e}.vscode/tasks.json",
        "sub/.cargo/config.toml",
        "node_modules/a.js",
        "NODE_MODULES/a.js",
        "venv/x.py",
        "id_rsa",
        "server.key",
    ] {
        assert!(project.write(bad, "x").is_err(), "{bad}");
    }
    assert!(project.write("a", "nul\0").is_err());
    assert!(
        project
            .write("big", &"x".repeat(MAX_TEXT as usize + 1))
            .is_err()
    );
    assert_eq!(project.changed().unwrap(), 0);
}

#[test]
fn the_last_line_end_comes_back_unless_the_file_had_none() {
    let rig = Rig::new(&[
        ("ends", "a\n"),
        ("dos", "a\r\n"),
        ("open", "a"),
        ("empty", ""),
    ]);
    let project = rig.open();
    for path in ["ends", "dos", "open", "empty", "new"] {
        project.write(path, "b").unwrap();
    }
    project.write("nothing", "").unwrap();
    project.apply().unwrap();
    for (path, text) in [
        ("ends", "b\n"),
        ("dos", "b\r\n"),
        ("open", "b"),
        ("empty", "b\n"),
        ("new", "b\n"),
        ("nothing", ""),
    ] {
        assert_eq!(rig.text(path).as_deref(), Some(text), "{path}");
    }
}

#[test]
fn only_a_file_pr3_added_can_be_deleted() {
    let rig = Rig::new(&[("a", "1")]);
    let project = rig.open();
    project.write("scratch", "x").unwrap();
    project.remove("scratch").unwrap();
    assert!(project.remove("a").is_err());
    assert!(project.remove("nothing").is_err());
    assert_eq!(paths(&project), ["a"]);
}

#[test]
fn line_ends_and_changed_tests_are_kept_and_shown() {
    let rig = Rig::new(&[("dos.txt", "a\r\nb\r\n"), ("test/x_test.py", "1\n")]);
    let project = rig.open();
    assert_eq!(project.text("dos.txt").unwrap(), "a\nb\n");
    project.write("dos.txt", "a\nc\n").unwrap();
    project.write("test/x_test.py", "2\n").unwrap();
    project.write("test/new_test.py", "3\n").unwrap();
    let tests: Vec<_> = project
        .changes()
        .unwrap()
        .iter()
        .map(|c| (c.path.clone(), c.test))
        .collect();
    assert_eq!(
        tests,
        [
            ("dos.txt".into(), false),
            ("test/new_test.py".into(), false),
            ("test/x_test.py".into(), true)
        ]
    );
    project.apply().unwrap();
    assert_eq!(rig.text("dos.txt").unwrap(), "a\r\nc\r\n");
}

#[test]
fn a_folder_that_is_no_project_is_refused() {
    let rig = Rig::new(&[("a", "1")]);
    let home = std::env::home_dir().unwrap();
    for (folder, why) in [
        // These two may hold PR3's data as well, which is then the reason given.
        (Path::new("/"), "Choose the project's own folder."),
        (home.as_path(), "Choose the project's own folder."),
        (rig.dir.path(), "PR3's own data"),
        (&rig.dir.path().join("copies"), "PR3's own data"),
        (&rig.dir.path().join("none"), ""),
    ] {
        let _ = fs::create_dir(rig.dir.path().join("copies"));
        let refused = rig.spaces.choose(Some(1), folder).unwrap_err();
        assert!(refused.contains(why), "{}: {refused}", folder.display());
    }
    assert!(rig.spaces.of(Some(1)).is_none());
    assert_eq!(
        fs::read_dir(rig.dir.path().join("copies")).unwrap().count(),
        0
    );
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

    #[test]
    fn links_out_of_the_folder_are_neither_read_nor_written_through() {
        let rig = Rig::new(&[("a", "1")]);
        let outside = rig.dir.path().join("outside");
        put(&outside, "secret", "s");
        symlink(outside.join("secret"), rig.mine().join("link")).unwrap();
        symlink(&outside, rig.mine().join("folder")).unwrap();
        let project = rig.open();
        assert_eq!(paths(&project), ["a"]);
        assert_eq!(project.left_out().len(), 2);
        // The same names in the copy are plain files, and never reach the target.
        project.write("link", "x").unwrap();
        assert!(project.apply().is_err());
        project.discard().unwrap();
        project.write("folder/new", "x").unwrap();
        assert!(project.apply().is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(outside.join("secret")).unwrap(), "s");
    }

    #[test]
    fn another_folder_in_its_place_is_never_written_to() {
        let rig = Rig::new(&[("a", "1")]);
        let project = rig.open();
        project.write("a", "2").unwrap();
        fs::rename(rig.mine(), rig.dir.path().join("moved")).unwrap();
        assert!(project.apply().is_err());
        put(&rig.mine(), "a", "1");
        assert!(project.apply().unwrap_err().contains("Another folder"));
        assert!(project.refresh().is_err());
        assert_eq!(rig.text("a").unwrap(), "1");
    }

    #[test]
    fn a_failed_write_puts_everything_back() {
        let rig = Rig::new(&[("a", "1"), ("locked/b", "1")]);
        let project = rig.open();
        project.write("a", "2").unwrap();
        project.write("locked/b", "2").unwrap();
        let locked = rig.mine().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = project.apply();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(failed.unwrap_err().contains("Nothing was changed"));
        assert_eq!(rig.text("a").unwrap(), "1");
        assert_eq!(
            fs::read_dir(&locked).unwrap().count(),
            1,
            "no half-written file is left"
        );
        assert_eq!(project.apply().unwrap(), 2);
    }

    #[test]
    fn permissions_survive_and_the_copy_is_private() {
        let rig = Rig::new(&[("run.sh", "1")]);
        fs::set_permissions(rig.mine().join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        let project = rig.open();
        project.write("run.sh", "2").unwrap();
        project.apply().unwrap();
        assert_eq!(
            fs::metadata(rig.mine().join("run.sh")).unwrap().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::metadata(&project.dir).unwrap().mode() & 0o777, 0o700);
    }
}

#[test]
fn a_chat_keeps_its_project_after_a_restart_and_a_cut_apply() {
    let rig = Rig::new(&[("a", "1")]);
    let (copies, caches) = (rig.dir.path().join("copies"), rig.dir.path().join("caches"));
    // Picked before the chat's first message.
    let id = rig
        .spaces
        .choose(None, &rig.mine())
        .unwrap()
        .id()
        .to_string();
    assert!(rig.spaces.of(Some(6)).is_none());
    rig.spaces.hand_to(&id, 6).unwrap();
    assert!(rig.spaces.of(None).is_none());
    // A chat that follows it up takes it along, in place of what it had itself.
    rig.spaces.choose(Some(7), &rig.mine()).unwrap();
    let project = rig.spaces.hand_to(&id, 7).unwrap();
    assert!(rig.spaces.of(Some(6)).is_none());
    assert_eq!(rig.spaces.of(Some(7)).unwrap().id(), id);
    assert!(rig.spaces.hand_to("none", 7).is_err());
    project.write("a", "2").unwrap();
    // One that no chat took up, and one without a record.
    rig.spaces.choose(None, &rig.mine()).unwrap();
    put(&copies, "broken/work/a", "x");
    fs::remove_dir_all(project.dir.join(BASE)).unwrap();

    let again = Workspaces::new(&copies, &caches);
    let project = again.of(Some(7)).unwrap();
    assert_eq!(project.text("a").unwrap(), "2");
    assert_eq!(
        (project.name(), project.source()),
        ("mine".into(), rig.mine().canonicalize().unwrap())
    );
    assert_eq!(fs::read_dir(&copies).unwrap().count(), 1);

    // Another folder for the same chat takes its place, and a deleted chat leaves nothing.
    again.choose(Some(7), &rig.mine()).unwrap();
    assert_eq!(fs::read_dir(&copies).unwrap().count(), 1);
    again.keep(|session| session != 7);
    assert!(again.of(Some(7)).is_none());
    assert_eq!(fs::read_dir(&copies).unwrap().count(), 0);
    assert_eq!(rig.text("a").unwrap(), "1");
}
