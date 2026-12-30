//! Attacks on the box. Each tries something a hostile project could, against targets these
//! tests make themselves.

use super::mac::profile;
use super::*;
use std::fs;
use std::io::Read as _;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

struct Rig {
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("work")).unwrap();
        fs::write(dir.path().join("secret"), "the secret").unwrap();
        Self { dir }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn work(&self) -> PathBuf {
        self.root().join("work")
    }

    fn command(&self, script: &str) -> Command {
        Command {
            program: "/bin/sh".into(),
            arguments: ["-c", script].map(OsString::from).to_vec(),
            folder: self.work(),
            environment: vec![
                ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin".into()),
                ("OUT", self.root().into()),
            ],
            reads: Vec::new(),
            writes: vec![self.work()],
            output: self.root().join("output.txt"),
            seconds: SECONDS,
            memory: MEMORY,
        }
    }

    fn sh(&self, script: &str) -> (Ended, String) {
        run(&self.command(script), None).unwrap()
    }
}

/// Whether a process with this number is there.
fn alive(pid: i32) -> bool {
    rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid).unwrap()).is_ok()
}

#[test]
fn it_runs_programs_and_tells_how_they_ended() {
    let rig = Rig::new();
    let (ended, text) = rig.sh("echo out; echo err >&2; echo hi > file; cat file; exit 3");
    assert_eq!(
        (ended, text.as_str()),
        (Ended::Code(Some(3)), "out\nerr\nhi\n")
    );
    assert_eq!(rig.sh("kill -9 $$").0, Ended::Code(None));
}

#[test]
fn it_reads_and_writes_nothing_else() {
    let rig = Rig::new();
    // The same commands work where they may, so what stops them below is the box.
    let fine = "echo own > own && cat own && echo more >> own && mv own o && ln o hard && \
                cat hard && ln -s o soft && cat soft && cp -c o clone && cat clone && mkdir f && \
                chmod 700 f && ls . && stat o && rm o && curl --version && nc -h 2>&1 | grep -q use";
    let (ended, text) = rig.sh(fine);
    assert_eq!(ended, Ended::Code(Some(0)), "{text}");
    for attack in [
        "cat \"$OUT/secret\"",
        "ls \"$OUT\"",
        "stat \"$OUT/secret\"",
        "echo x > \"$OUT/new\"",
        "echo x >> \"$OUT/secret\"",
        "rm \"$OUT/secret\"",
        "mv \"$OUT/secret\" .",
        "ln \"$OUT/secret\" hard && cat hard",
        "ln -s \"$OUT/secret\" soft; cat soft",
        "ln -s \"$OUT\" up; echo x > up/new",
        "cp -c \"$OUT/secret\" clone",
        "mkdir \"$OUT/folder\"",
        "chmod 777 \"$OUT/secret\"",
        "ls /Users",
        "ls ~root",
        "cat /etc/passwd",
        "ls /private/tmp",
        "ls /Volumes",
        "ls /Applications",
        // The same files again, under a folder that belongs to the system.
        "cat \"/System/Volumes/Data$OUT/secret\"",
        "ls \"/System/Volumes/Data$OUT\"",
        "cd /System/Volumes/Data && cat \".$OUT/secret\"",
        "ls /System/Volumes/Data",
        "ls /System/Volumes/Data/Users",
        "ls /System/Volumes/Preboot/*/var",
        "echo x > /private/tmp/pr3-box-escape",
        "defaults read com.apple.finder | grep =",
        "chflags uchg . ",
        "sandbox-exec -p '(version 1)(allow default)' /bin/cat \"$OUT/secret\"",
    ] {
        let (ended, text) = rig.sh(attack);
        assert_ne!(ended, Ended::Code(Some(0)), "{attack}: {text}");
        assert!(!text.contains("the secret"), "{attack}: {text}");
    }
    assert_eq!(
        fs::read_to_string(rig.root().join("secret")).unwrap(),
        "the secret"
    );
    assert!(!rig.root().join("new").exists() && !rig.root().join("folder").exists());
    assert!(!Path::new("/private/tmp/pr3-box-escape").exists());
}

#[test]
fn it_reaches_no_network_not_even_this_computer() {
    let rig = Rig::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let socket = rig.root().join("socket");
    let _unix = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    for attack in [
        format!("curl -s -m 3 http://127.0.0.1:{port}/"),
        format!("nc -z -G 2 127.0.0.1 {port}"),
        format!("echo x | nc -u -w 1 127.0.0.1 {port} && false"),
        "nc -l 0".into(),
        "curl -s -m 3 http://1.1.1.1/".into(),
        "curl -s -m 3 http://[2606:4700:4700::1111]/".into(),
        "host -W 1 example.com 1.1.1.1".into(),
        format!("curl -s -m 3 --unix-socket {} http://x/", socket.display()),
    ] {
        let (ended, text) = rig.sh(&attack);
        assert!(
            matches!(ended, Ended::Code(Some(n)) if n != 0),
            "{attack}: {ended:?} {text}"
        );
    }
    assert!(listener.accept().is_err(), "something connected");
}

#[test]
fn it_reaches_no_other_program() {
    let rig = Rig::new();
    let mut other = std::process::Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let label = format!("pr3-box-test-{}", std::process::id());
    let uid = rustix::process::getuid().as_raw();
    for attack in [
        format!("kill -9 {}", other.id()),
        format!("launchctl submit -l {label} -- /usr/bin/touch \"$OUT/new\"; false"),
        format!("launchctl bootstrap gui/{uid} x.plist"),
        "launchctl setenv PR3_BOX_TEST 1".into(),
        "echo stolen | pbcopy; pbpaste | grep stolen".into(),
        "osascript -e 'tell application \"Finder\" to get name of home'".into(),
        "open -g -a Calculator".into(),
        "security find-generic-password -s x".into(),
        "crontab -l".into(),
        "at -l".into(),
        "sudo -n true".into(),
        "ps -ax".into(),
        "log show --last 1s".into(),
        "screencapture -x shot.png && test -s shot.png".into(),
    ] {
        let (ended, text) = rig.sh(&attack);
        assert_ne!(ended, Ended::Code(Some(0)), "{attack}: {text}");
    }
    assert!(
        other.try_wait().unwrap().is_none(),
        "it ended another program"
    );
    other.kill().unwrap();
    other.wait().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !rig.root().join("new").exists(),
        "launchd ran something for it"
    );
}

#[test]
fn a_file_pr3_has_open_is_closed_to_it() {
    let rig = Rig::new();
    let secret = fs::File::open(rig.root().join("secret")).unwrap();
    // A copy of the number that programs inherit, as careless libraries make them.
    let open = rustix::io::dup(&secret).unwrap();
    rustix::io::fcntl_setfd(&open, rustix::io::FdFlags::empty()).unwrap();
    let n = std::os::fd::AsRawFd::as_raw_fd(&open);
    let (_, text) = rig.sh(&format!("cat <&{n}; cat /dev/fd/{n}; ls /dev/fd"));
    assert!(!text.contains("the secret"), "{text}");
    let mut check = String::new();
    { &secret }.read_to_string(&mut check).unwrap();
    assert_eq!(check, "the secret");
}

/// What a program leaves running ends with it, whatever it did to get away.
#[test]
fn nothing_it_started_outlives_it() {
    let rig = Rig::new();
    let away = "import os, sys, time\n\
        for i, how in enumerate(({}, {'setpgroup': 0}, {'setsid': True})):\n\
        \x20   pid = os.posix_spawn('/bin/sleep', ['sleep', '300'], {}, **how)\n\
        \x20   print('pid', pid, flush=True)\n\
        for call in (os.setsid, lambda: os.setpgid(0, 0)):\n\
        \x20   if os.fork() == 0:\n\
        \x20       try: call()\n\
        \x20       except OSError: pass\n\
        \x20       print('pid', os.getpid(), flush=True)\n\
        \x20       time.sleep(300)\n\
        time.sleep(1)\n";
    fs::write(rig.work().join("away.py"), away).unwrap();
    let Ok(tools) = crate::language::python(None) else {
        return;
    };
    let mut command = rig.command("exec python3 away.py");
    let mut path = OsString::from(tools.path.first().unwrap());
    path.push(":/usr/bin:/bin");
    command.environment[0].1 = path;
    command.reads = tools.reads;
    let (ended, text) = run(&command, None).unwrap();
    assert_eq!(ended, Ended::Code(Some(0)), "{text}");
    let pids: Vec<i32> = text
        .lines()
        .filter_map(|l| l.strip_prefix("pid ")?.parse().ok())
        .collect();
    assert_eq!(pids.len(), 5, "{text}");
    std::thread::sleep(Duration::from_millis(300));
    let left: Vec<_> = pids.into_iter().filter(|p| alive(*p)).collect();
    for pid in &left {
        let _ = rustix::process::kill_process(
            rustix::process::Pid::from_raw(*pid).unwrap(),
            rustix::process::Signal::KILL,
        );
    }
    assert!(left.is_empty(), "still running: {left:?}");
}

/// Stands in for PR3 in the test below, which starts it as a process of its own.
#[test]
#[ignore = "started by the test below"]
fn pr3_with_a_program_that_never_ends() {
    if let Some(dir) = std::env::var_os("PR3_TEST_BOX") {
        let mut command = Rig::new().command("echo $$ > pid; sleep 1000 & echo $! > second; wait");
        command.folder = dir.into();
        command.writes = vec![command.folder.clone()];
        command.output = command.folder.with_extension("txt");
        let _ = run(&command, None);
    }
}

#[test]
fn it_ends_with_pr3_even_if_pr3_is_killed() {
    let rig = Rig::new();
    let mut pr3 = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--ignored"])
        .arg("sandbox::tests::pr3_with_a_program_that_never_ends")
        .env("PR3_TEST_BOX", rig.work())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let begun = Instant::now();
    let pid = |name: &str| {
        fs::read_to_string(rig.work().join(name))
            .ok()
            .and_then(|t| t.trim().parse::<i32>().ok())
    };
    let pids = loop {
        if let (Some(first), Some(second)) = (pid("pid"), pid("second")) {
            break [first, second];
        }
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "it did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(pids.iter().all(|p| alive(*p)));
    pr3.kill().unwrap();
    pr3.wait().unwrap();
    let killed = Instant::now();
    while pids.iter().any(|p| alive(*p)) {
        assert!(killed.elapsed() < Duration::from_secs(5), "{pids:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_program_that_waits_for_all_its_children_ends() {
    // The reader that ends the box with PR3 must not be one of them.
    let rig = Rig::new();
    let mut command = rig.command("");
    command.program = "/usr/bin/perl".into();
    command.arguments = vec!["-e".into(), "1 while wait() != -1; print 'done'".into()];
    command.seconds = 10;
    let (ended, text) = run(&command, None).unwrap();
    assert_eq!((ended, text.as_str()), (Ended::Code(Some(0)), "done"));
}

#[test]
fn the_user_can_stop_it_at_once() {
    let rig = Rig::new();
    let stop = AtomicBool::new(false);
    let begun = Instant::now();
    let ended = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(400));
            stop.store(true, Ordering::Relaxed);
        });
        run(&rig.command("sleep 60 & sleep 60"), Some(&stop))
            .unwrap()
            .0
    });
    assert_eq!(ended, Ended::Stopped);
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[test]
fn endless_output_and_huge_files_are_ended() {
    let rig = Rig::new();
    let (ended, text) = rig.sh("yes 'much too much'");
    assert_eq!(ended, Ended::Killed("it printed too much"));
    assert!(text.len() < 2 << 20 && text.contains("[...]"));
    let (_, limits) = rig.sh("ulimit -c; ulimit -t; ulimit -f; ulimit -t unlimited; ulimit -t");
    let shown: Vec<_> = limits
        .lines()
        .filter(|l| l.parse::<u64>().is_ok())
        .collect();
    assert_eq!(shown, ["0", "600", "2097152", "600"], "{limits}");
}

#[test]
fn a_program_that_takes_too_long_or_too_much_memory_is_ended() {
    let rig = Rig::new();
    let mut command = rig.command("while true; do :; done");
    command.seconds = 1;
    assert_eq!(
        run(&command, None).unwrap().0,
        Ended::Killed("it took too long")
    );
    // The shell doubles a text until it holds hundreds of megabytes.
    let mut command = rig.command("a=0123456789; while true; do a=$a$a; done");
    (command.seconds, command.memory) = (60, 200 * 1024);
    assert_eq!(
        run(&command, None).unwrap().0,
        Ended::Killed("it used too much memory")
    );
}

#[test]
fn a_path_cannot_add_a_rule() {
    let rig = Rig::new();
    let odd = rig.root().join("a\")) (allow default) ((\"");
    fs::create_dir(&odd).unwrap();
    let mut command = rig.command("cat \"$OUT/secret\"");
    command.reads = vec![odd.clone()];
    let (text, paths) = profile(&command);
    assert!(!text.contains("allow default"));
    assert!(paths.iter().any(|(_, p)| *p == odd));
    let (ended, text) = run(&command, None).unwrap();
    assert_eq!(ended, Ended::Code(Some(1)), "{text}");
    assert!(!text.contains("the secret"));
}
