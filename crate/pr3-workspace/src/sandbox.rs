//! The box a project's programs run in (docs `security.md`): macOS's own `sandbox-exec`
//! with a profile that denies everything it does not name.
//!
//! In it a program reads the system, the language tools and its own folders, and writes
//! only to its own folders. It has no network, not even to this computer's own services,
//! and cannot reach other programs. It ends with the check that started it, and has limits
//! on time, memory, processes and disk space.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// Longest a command may take.
pub const SECONDS: u64 = 300;
/// Memory of all its processes together, in KiB.
pub const MEMORY: u64 = 8 * 1024 * 1024;

/// A command for the box.
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "there is no box yet")
)]
#[derive(Debug)]
pub struct Command {
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    /// Where it starts, inside `writes`.
    pub folder: PathBuf,
    pub environment: Vec<(&'static str, OsString)>,
    /// Folders and files it may read besides the system's own.
    pub reads: Vec<PathBuf>,
    /// Folders it may change.
    pub writes: Vec<PathBuf>,
    /// Keeps what it prints. Outside `writes`.
    pub output: PathBuf,
    /// At most [`SECONDS`].
    pub seconds: u64,
    /// In KiB, at most [`MEMORY`].
    pub memory: u64,
}

/// How a command ended.
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "there is no box yet")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// By itself, with this code. None if a signal ended it.
    Code(Option<i32>),
    /// PR3 ended it, for this reason.
    Killed(&'static str),
    /// The user stopped the message.
    Stopped,
}

#[cfg(not(target_os = "macos"))]
pub fn run(_: &Command, _: Option<&AtomicBool>) -> Result<(Ended, String), String> {
    Err(MISSING.into())
}
#[cfg(not(target_os = "macos"))]
const MISSING: &str = "PR3 can run a project's programs only on a Mac for now.";

#[cfg(target_os = "macos")]
pub use mac::run;

#[cfg(target_os = "macos")]
mod mac {
    use std::collections::{BTreeSet, HashMap, HashSet};
    use std::fmt::Write as _;
    use std::fs;
    use std::io::{Read as _, Seek as _, SeekFrom};
    use std::path::Path;
    use std::process::{self, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};

    use super::{AtomicBool, Command, Ended, SECONDS};

    /// Processor seconds of one process, enforced by macOS even if PR3 is gone.
    const CPU_SECONDS: u64 = 2 * SECONDS;
    /// Largest file, in blocks of 512 bytes: 1 GiB.
    const FILE_BLOCKS: u64 = 2 * 1024 * 1024;
    /// Processes it may have besides the user's others.
    const PROCESSES: usize = 500;
    /// Disk space it may use up, and what always stays free.
    const DISK: u64 = 10 << 30;
    const FREE: u64 = 2 << 30;
    /// Printed text beyond this ends it.
    const PRINTED: u64 = 32 << 20;
    /// How much of the start and of the end of the printed text is kept.
    const KEPT: u64 = 512 << 10;

    /// What every program may do. Reading a folder's names and reading a file are separate
    /// from knowing that a path exists, which needs `file-read-metadata`.
    /// `/System/Volumes` also shows the whole data disk; macOS loads its own libraries from
    /// `Cryptexes` there.
    const PROFILE: &str = r#"(version 1)
(deny default)
(allow process-fork)
(allow process-exec)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))
(allow ipc-posix-sem (ipc-posix-name-prefix "/mp-"))
(allow ipc-posix-shm* (ipc-posix-name-prefix "/psm_"))
(allow sysctl-read
  (sysctl-name-prefix "hw.") (sysctl-name-prefix "machdep.cpu.") (sysctl-name-prefix "kern.os")
  (sysctl-name "kern.version") (sysctl-name "kern.hostname") (sysctl-name "kern.argmax") (sysctl-name "kern.ngroups")
  (sysctl-name "kern.maxfilesperproc") (sysctl-name "kern.secure_kernel")
  (sysctl-name "kern.usrstack64") (sysctl-name "vm.loadavg") (sysctl-name "sysctl.proc_cputype")
  (sysctl-name "security.mac.lockdown_mode_state"))
(allow file-read*
  (literal "/") (literal "/dev/null") (literal "/dev/zero") (literal "/dev/random")
  (literal "/dev/urandom") (literal "/dev/dtracehelper")
  (subpath "/usr/bin") (subpath "/usr/sbin") (subpath "/usr/lib") (subpath "/usr/libexec")
  (subpath "/usr/share") (subpath "/bin") (subpath "/sbin") (subpath "/System")
  (subpath "/private/var/db/timezone") (subpath "/private/var/db/dyld")
  (literal "/private/etc/localtime") (literal "/private/etc/ssl/openssl.cnf"))
(deny file-read* (subpath "/System/Volumes"))
(allow file-read* (subpath "/System/Volumes/Preboot/Cryptexes"))
(allow file-read-metadata (literal "/System/Volumes") (literal "/System/Volumes/Preboot"))
(allow file-read* (literal "/private/var/select/sh"))
(allow file-read-metadata (literal "/var") (literal "/tmp") (literal "/etc") (literal "/private/etc"))
(allow file-write-data (literal "/dev/null"))
(allow file-ioctl (literal "/dev/dtracehelper"))
(deny file-write-flags)
(deny syscall-unix (syscall-number SYS_setsid) (syscall-number SYS_setpgid))
"#;

    /// The profile for `command`, and the paths it names. Paths travel beside the profile,
    /// so none can be read as a rule.
    pub(super) fn profile(command: &Command) -> (String, Vec<(String, &Path)>) {
        let mut text = PROFILE.to_string();
        let mut paths = Vec::new();
        let mut above = BTreeSet::new();
        let kinds = [
            ("READ", "file-read*", &command.reads),
            ("WRITE", "file-read* file-write*", &command.writes),
        ];
        for (kind, rule, list) in kinds {
            for (i, path) in list.iter().enumerate() {
                let _ = writeln!(text, "(allow {rule} (subpath (param \"{kind}{i}\")))");
                paths.push((format!("{kind}{i}"), path.as_path()));
                above.extend(path.ancestors().skip(1));
            }
        }
        // Programs ask what they print to. It is open already.
        text.push_str("(allow file-read-metadata file-write-data (literal (param \"OUTPUT\")))\n");
        paths.push(("OUTPUT".into(), command.output.as_path()));
        // Looking a path up needs the folders above it, but not what they hold.
        for (i, path) in above.into_iter().enumerate() {
            let _ = writeln!(
                text,
                "(allow file-read-metadata (literal (param \"ABOVE{i}\")))"
            );
            paths.push((format!("ABOVE{i}"), path));
        }
        (text, paths)
    }

    /// Runs `command` in the box and waits for it: how it ended, and what it printed.
    pub fn run(command: &Command, stop: Option<&AtomicBool>) -> Result<(Ended, String), String> {
        let text = |e: std::io::Error| format!("The box could not be started: {e}");
        let out = fs::File::create(&command.output).map_err(text)?;
        let err = out.try_clone().map_err(text)?;
        let (profile, paths) = profile(command);
        let most = processes().map_err(text)?.len() + PROCESSES;
        let mut box_ = process::Command::new("/bin/bash");
        // The limits come first and cannot be raised again inside. Files PR3 has open are
        // closed, as the box asks only when a file is opened. PR3 holds the other end of
        // the input: when PR3 is gone, however it ended, the reader ends the whole group.
        // It stays outside the box, where the program cannot reach it, and is no child of
        // the program, which may wait for all of its own.
        box_.arg("-c")
            .arg(format!(
                "ulimit -c 0 && ulimit -t {CPU_SECONDS} && ulimit -f {FILE_BLOCKS} || exit 125\n\
                 ulimit -u {most} 2>/dev/null\n\
                 for f in /dev/fd/*; do f=${{f##*/}}\n\
                 [ \"$f\" -gt 2 ] && eval \"exec $f>&-\"\ndone\n\
                 ( ( read -r _; kill -9 0 ) <&0 >/dev/null 2>&1 & )\n\
                 exec /usr/bin/sandbox-exec \"$@\" </dev/null"
            ))
            .arg("box");
        for (name, path) in paths {
            let mut set = std::ffi::OsString::from(format!("{name}="));
            set.push(path);
            box_.arg("-D").arg(set);
        }
        box_.arg("-p")
            .arg(profile)
            .arg(&command.program)
            .args(&command.arguments)
            .current_dir(&command.folder)
            .env_clear()
            .envs(command.environment.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(out)
            .stderr(err);
        std::os::unix::process::CommandExt::process_group(&mut box_, 0);
        let mut child = box_.spawn().map_err(text)?;
        let pid = Pid::from_child(&child);
        let ended = watch(pid, command, stop);
        let _ = child.kill();
        let status = child.wait().map_err(text)?;
        let ended = ended.unwrap_or_else(|| Ended::Code(status.code()));
        Ok((ended, printed(&command.output).map_err(text)?))
    }

    /// Waits until the program ends or has to be ended, and then ends all it left behind.
    /// None if it ended by itself.
    fn watch(pid: Pid, command: &Command, stop: Option<&AtomicBool>) -> Option<Ended> {
        let begun = Instant::now();
        let free = || {
            rustix::fs::statvfs(&command.folder)
                .map_or(u64::MAX, |s| s.f_bavail.saturating_mul(s.f_frsize))
        };
        let first = free();
        let mut family = Family::new(pid);
        let mut round = 0u32;
        let ended = loop {
            // Leaves the ended process in place, so that its number stays its own until
            // the rest of its group is gone.
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
            if !matches!(rustix::process::waitid(WaitId::Pid(pid), options), Ok(None)) {
                break None;
            }
            if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                break Some(Ended::Stopped);
            }
            if begun.elapsed() > Duration::from_secs(command.seconds) {
                break Some(Ended::Killed("it took too long"));
            }
            if round.is_multiple_of(10) {
                if family.look() > command.memory {
                    break Some(Ended::Killed("it used too much memory"));
                }
                if fs::metadata(&command.output).is_ok_and(|m| m.len() > PRINTED) {
                    break Some(Ended::Killed("it printed too much"));
                }
                let left = free();
                if left < FREE || first.saturating_sub(left) > DISK {
                    break Some(Ended::Killed("it used too much disk space"));
                }
            }
            round += 1;
            std::thread::sleep(Duration::from_millis(if round < 20 { 10 } else { 40 }));
        };
        family.end();
        ended
    }

    /// One line of `ps`. A number is used again later, so a process is known by its number
    /// and the time it began.
    struct Process {
        pid: i32,
        parent: i32,
        group: i32,
        kib: u64,
        begun: String,
    }

    /// The user's processes.
    fn processes() -> std::io::Result<Vec<Process>> {
        let list = process::Command::new("/bin/ps")
            .args(["-xo", "pid=,ppid=,pgid=,rss=,lstart="])
            .env_clear()
            .output()?;
        Ok(String::from_utf8_lossy(&list.stdout)
            .lines()
            .filter_map(|line| {
                let mut part = line.split_whitespace();
                Some(Process {
                    pid: part.next()?.parse().ok()?,
                    parent: part.next()?.parse().ok()?,
                    group: part.next()?.parse().ok()?,
                    kib: part.next()?.parse().ok()?,
                    begun: part.collect(),
                })
            })
            .collect())
    }

    /// The program and everything it started. The box keeps a program from leaving its
    /// group in the usual ways; one that is started in another group is known by its parent.
    #[derive(Default)]
    struct Family {
        /// Groups that a member leads. A member can join a group of the user's other
        /// programs, so no other group is ended as a whole.
        groups: HashSet<i32>,
        members: HashMap<i32, String>,
    }

    impl Family {
        fn new(first: Pid) -> Self {
            Self {
                groups: HashSet::from([first.as_raw_nonzero().get()]),
                members: HashMap::new(),
            }
        }

        /// Finds who belongs to it now, and how much memory they use together, in KiB.
        fn look(&mut self) -> u64 {
            let Ok(all) = processes() else {
                return 0;
            };
            let known = std::mem::take(&mut self.members);
            for p in &all {
                if known.get(&p.pid) == Some(&p.begun) {
                    self.members.insert(p.pid, p.begun.clone());
                }
            }
            loop {
                let before = self.members.len();
                for p in &all {
                    if self.groups.contains(&p.group) || self.members.contains_key(&p.parent) {
                        self.members.insert(p.pid, p.begun.clone());
                        if p.pid == p.group {
                            self.groups.insert(p.group);
                        }
                    }
                }
                if self.members.len() == before {
                    break;
                }
            }
            all.iter()
                .filter(|p| self.members.contains_key(&p.pid))
                .map(|p| p.kib)
                .sum()
        }

        fn end(&mut self) {
            // Twice, for a process that was just being started.
            for _ in 0..2 {
                self.look();
                for group in self.groups.iter().filter_map(|g| Pid::from_raw(*g)) {
                    let _ = rustix::process::kill_process_group(group, Signal::KILL);
                }
                for pid in self.members.keys().filter_map(|p| Pid::from_raw(*p)) {
                    let _ = rustix::process::kill_process(pid, Signal::KILL);
                }
            }
        }
    }

    /// The start and the end of what was printed.
    fn printed(path: &Path) -> std::io::Result<String> {
        let mut file = fs::File::open(path)?;
        let size = file.metadata()?.len();
        let mut read = |from: u64| -> std::io::Result<String> {
            let mut bytes = Vec::new();
            file.seek(SeekFrom::Start(from))?;
            (&mut file).take(KEPT).read_to_end(&mut bytes)?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        };
        let start = read(0)?;
        if size <= KEPT {
            return Ok(start);
        }
        Ok(format!(
            "{start}\n[...]\n{}",
            read(size.saturating_sub(KEPT).max(KEPT))?
        ))
    }
}

#[cfg(test)]
#[cfg(target_os = "macos")]
mod tests;
