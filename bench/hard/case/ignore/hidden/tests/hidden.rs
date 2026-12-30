use ignore::Rules;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// `yes` and `no` are paths; a folder ends in `/`.
fn check(rules: &str, yes: &[&str], no: &[&str]) {
    let parsed = Rules::parse(rules);
    for (paths, want) in [(yes, true), (no, false)] {
        for path in paths {
            let folder = path.ends_with('/');
            let got = parsed.ignores(path.trim_end_matches('/'), folder);
            assert_eq!(got, want, "{path:?} with {rules:?}");
        }
    }
}

#[test]
fn lines() {
    check("", &[], &["a"]);
    check("\n   \n# a\n\na  \n", &["a"], &["# a", "b", " "]);
    check(" a\n", &[" a"], &["a"]);
    check("\\#a\n\\!b\n", &["#a", "!b"], &["a", "b", "\\#a"]);
    check("a #b\n", &["a #b"], &["a"]);
}

#[test]
fn the_last_one_decides() {
    check("*.txt\n!a.txt\na.*\n", &["a.txt", "b.txt"], &["b.md"]);
    check("!a\na\n!a\n", &[], &["a", "x/a"]);
    check("*\n!*.rs\n", &["a.md", "src/", "src/a.rs"], &["a.rs"]);
    check(
        "*\n!*/\n!*.rs\n",
        &["a.md", "src/a.md"],
        &["src/", "src/a.rs", "a/b/c.rs"],
    );
}

#[test]
fn inside_folders() {
    check(
        "a/\n!a/b\n!b\n",
        &["a/", "a/b", "a/b/c", "x/a/q"],
        &["a", "b", "x/a"],
    );
    check("a\n", &["a", "a/b/c", "x/a/b"], &["x/ab"]);
    check(
        "a/b/\n",
        &["a/b/", "a/b/c"],
        &["a/", "a/c", "x/a/b/", "a/b"],
    );
    check("a/*\n!a/b/\n", &["a/x", "a/x/y"], &["a/", "a/b/", "a/b/x"]);
}

#[test]
fn whole_paths() {
    check("/a\n", &["a", "a/"], &["x/a"]);
    check("a/b\n", &["a/b"], &["x/a/b", "b"]);
    check("/a/\n", &["a/", "a/b"], &["a", "x/a/"]);
    check("/*.c\n", &["x.c"], &["d/x.c"]);
    check("d/*.c\n", &["d/x.c", "d/.c"], &["d/e/x.c", "x.c"]);
}

#[test]
fn signs() {
    check("a?c\n", &["abc", "a?c", "aéc"], &["ac", "abbc", "a/c"]);
    check("x/a?c\n", &["x/abc"], &["x/a/c"]);
    check("*\n", &["a", ".a", "a/b"], &[]);
    check("a*b*c\n", &["abc", "axxbxxc", "abcbc"], &["ab", "acb"]);
    check("a**b\n", &["ab", "axyb"], &["a/b", "a/x/b"]);
    check("x/a**b\n", &["x/ab", "x/axyb"], &["x/a/b", "x/a/x/b"]);
    check("a\\*b\n", &["a*b"], &["axb", "a\\*b"]);
    check("a\\?\\[\\\\\n", &["a?[\\"], &["ab[\\"]);
}

#[test]
fn choices() {
    check("[abc]\n", &["a", "b", "c"], &["d", "ab", "[abc]"]);
    check("[a-cx-z]1\n", &["a1", "b1", "y1"], &["d1", "-1", "1"]);
    check("[!a-c]\n", &["d", "-", "!"], &["a", "b", "dd"]);
    check("[]a]\n", &["]", "a"], &["b", "[]a]"]);
    check("[!]a]\n", &["b"], &["]", "a"]);
    check("[-a]\n", &["-", "a"], &["b"]);
    check("[a-]\n", &["-", "a"], &["b"]);
    check("[a!]\n", &["!", "a"], &["b"]);
    check("[\\]x]\n", &["]", "x"], &["\\"]);
    check("[a\\-c]\n", &["a", "-", "c"], &["b", "\\"]);
    check("x[!a]y\n", &["xby"], &["x/y", "xay"]);
    check("d/x[!a]y\n", &["d/xby"], &["d/x/y"]);
    check("[ab\n", &[], &["a", "[ab", "b"]);
    check("*.o\n![ab.o\n", &["a.o", "[ab.o"], &[]);
    check("[*]\n", &["*"], &["a", "[*]"]);
}

#[test]
fn many_folders() {
    check("**/a\n", &["a", "x/a", "x/y/a", "x/a/b"], &["xa", "x/ya"]);
    check("**/a/b\n", &["a/b", "x/a/b", "x/y/a/b"], &["b", "a/x/b"]);
    check("a/**\n", &["a/b", "a/b/c", "a/b/"], &["a/", "a", "x/a/b"]);
    check("a/**\n!a/b/\n", &["a/b/c", "a/c"], &["a/", "a/b/"]);
    check(
        "a/**/b\n",
        &["a/b", "a/x/b", "a/x/y/b"],
        &["ab", "a/xb", "a/x/yb", "x/a/b"],
    );
    check(
        "a/**/b/**/c\n",
        &["a/b/c", "a/1/b/2/3/c"],
        &["a/c", "a/b", "a/b/xc"],
    );
    check("**/x*/**\n", &["x/a", "q/xy/a/b"], &["x", "x/", "q/xy/"]);
    check("a/**/*.c\n", &["a/x.c", "a/b/x.c"], &["x.c", "b/x.c"]);
    check("**\n", &["a", "a/b"], &[]);
    check("/**/a/\n", &["a/", "x/a/", "x/a/b"], &["a", "x/a"]);
}

#[test]
fn never_slow() {
    within(20, || {
        let path = format!("{}c", "a".repeat(2_000));
        let rules = Rules::parse(&format!("{}b\n", "a*".repeat(20)));
        assert!(!rules.ignores(&path, false));
        let path = "a/".repeat(900) + "c";
        let rules = Rules::parse(&format!("{}b\n", "**/a/".repeat(20)));
        assert!(!rules.ignores(&path, false));
    });
}

/// Fails if `work` is not done in time, without waiting for it.
fn within(seconds: u64, work: impl FnOnce() + Send + 'static) {
    let (done, wait) = mpsc::channel();
    let worker = thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    match wait.recv_timeout(Duration::from_secs(seconds)) {
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("not done after {seconds} seconds"),
        _ => worker.join().unwrap(),
    }
}
