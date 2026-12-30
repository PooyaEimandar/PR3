//! PR3's log on this device: what it did, how long that took, how much memory it had, and
//! why it closed, so that a fault can be found after it happened (doc/development.md,
//! "The log on the device").
//!
//! It never holds what anyone said, wrote or stored. That is by construction: an
//! [`Event`] has fields for numbers and for PR3's own fixed words only, and events of
//! libraries, which may name an address or a file, are left out. Each event is written
//! at once, so the last one before a sudden end is there. The log stays on the device
//! until the user shares it, and never takes more than [`FILES`] times [`FILE_BYTES`].

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tauri::{AppHandle, WebviewWindow};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt;

/// Only events with this target are logged.
const TARGET: &str = "pr3::event";
const FILES: usize = 3;
const FILE_BYTES: u64 = 1024 * 1024;
/// The most of the log that Settings shows, from its end.
const SHOWN_BYTES: u64 = 32 * 1024;

static LOG: OnceLock<Arc<Mutex<Rotating>>> = OnceLock::new();

/// What PR3 logs. A new kind takes numbers, or words written in PR3's source; never text
/// from the user, a model, a file or the network.
#[derive(Debug, PartialEq)]
pub enum Event {
    Opened {
        cores: usize,
    },
    /// The app was closed the ordinary way. A phone usually ends it without one.
    Closed,
    /// What the system says about an earlier end of PR3.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Ended(Ended),
    ModelLoading {
        mb: u64,
    },
    ModelReady {
        took: Duration,
    },
    ModelFailed,
    AnswerBegan {
        on: Place,
    },
    AnswerDone {
        took: Duration,
        read: u32,
        wrote: u32,
    },
    AnswerFailed {
        took: Duration,
    },
    ListeningBegan,
    CallOpening,
    CallModelReady {
        took: Duration,
        /// Speech made per second.
        speed: f64,
        speech_pack: bool,
    },
    CallConnected,
    CallFailed,
    /// Milliseconds to hear, to answer and to begin speaking.
    CallTurn {
        heard: u128,
        answered: u128,
        spoke: u128,
    },
    CallEnded,
    /// Where PR3's own code failed. Never the message, which may quote what it handled.
    Fault {
        file: Source,
        line: u32,
    },
}

/// Which model was asked. A paired phone's own one answers if the computer cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    ThisDevice,
    PairedComputer,
}

/// How the system ended PR3 (Android's `ApplicationExitInfo`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct Ended {
    /// Milliseconds since 1970.
    pub at: u64,
    pub reason: i32,
    /// The signal, or what the app exited with.
    pub status: i32,
    /// Memory in use then, in MB.
    pub mb: u64,
    pub in_front: bool,
}

/// The name of one of PR3's or a library's source files, without its folders: a release
/// holds those of the computer it was built on.
#[derive(Debug, PartialEq, Eq)]
pub struct Source(String);

impl Source {
    fn new(path: &str) -> Self {
        Self(
            path.rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_string(),
        )
    }
}

impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The constants of android.app.ApplicationExitInfo.
        let reason = match self.reason {
            1 => "PR3 exited by itself",
            2 => "ended by a signal",
            3 => "the phone ran short of memory",
            4 => "a fault in PR3's Android code",
            5 => "a fault in PR3's native code",
            6 => "PR3 did not respond",
            7 => "PR3 could not start",
            8 => "a permission changed",
            9 => "PR3 used too much of the phone",
            10 | 11 => "closed by the user",
            12 => "something it depends on ended",
            13 => "ended by the system",
            14 => "frozen by the system",
            15 | 16 => "PR3 was updated",
            _ => "no reason given",
        };
        let place = if self.in_front {
            "in front"
        } else {
            "in the background"
        };
        write!(
            f,
            "earlier end at {}: {reason} (code {}, status {}), {place}",
            pr3_tool::clock::minute(pr3_core::Timestamp(self.at), 0),
            self.reason,
            self.status,
        )?;
        // Android samples the memory now and then, so a short run has no number.
        if self.mb > 0 {
            write!(f, ", using {} MB", self.mb)?;
        }
        Ok(())
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Opened { cores } => write!(
                f,
                "PR3 {} opened on {} with {cores} cores",
                option_env!("PR3_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")),
                std::env::consts::OS
            ),
            Self::Closed => f.write_str("closed"),
            Self::Ended(ended) => ended.fmt(f),
            Self::ModelLoading { mb } => write!(f, "chat model loading, {mb} MB"),
            Self::ModelReady { took } => {
                write!(f, "chat model ready after {} ms", took.as_millis())
            }
            Self::ModelFailed => f.write_str("chat model failed to load"),
            Self::AnswerBegan { on } => f.write_str(match on {
                Place::ThisDevice => "model asked, on this device",
                Place::PairedComputer => "model asked, on the paired computer first",
            }),
            Self::AnswerDone { took, read, wrote } => write!(
                f,
                "model answered after {} ms, {read} tokens read, {wrote} written",
                took.as_millis()
            ),
            Self::AnswerFailed { took } => {
                write!(f, "model stopped or failed after {} ms", took.as_millis())
            }
            Self::ListeningBegan => f.write_str("microphone opened for a spoken message"),
            Self::CallOpening => f.write_str("call opening"),
            Self::CallModelReady {
                took,
                speed,
                speech_pack,
            } => write!(
                f,
                "call model ready after {} ms, speech at {speed:.2} times real time, speech pack {}",
                took.as_millis(),
                if *speech_pack { "on" } else { "off" }
            ),
            Self::CallConnected => f.write_str("call connected"),
            Self::CallFailed => f.write_str("call could not start"),
            Self::CallTurn {
                heard,
                answered,
                spoke,
            } => write!(
                f,
                "call turn: heard in {heard} ms, answered in {answered} ms, spoke after {spoke} ms"
            ),
            Self::CallEnded => f.write_str("call ended"),
            Self::Fault { file, line } => write!(f, "fault in {} line {line}", file.0),
        }
    }
}

/// Starts the log in `dir`, and logs faults in PR3's own code from now on.
pub fn start(dir: &Path) {
    let log = Arc::new(Mutex::new(Rotating::new(dir.join("log"), FILE_BYTES)));
    if LOG.set(Arc::clone(&log)).is_err() {
        return;
    }
    let layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_level(false)
        .with_ansi(false)
        .with_writer(move || Shared(Arc::clone(&log)));
    let only_ours = Targets::new().with_target(TARGET, tracing::Level::INFO);
    let subscriber = tracing_subscriber::registry().with(only_ours).with(layer);
    if tracing::subscriber::set_global_default(subscriber).is_err() {
        eprintln!("PR3: the log could not start");
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(at) = info.location() {
            record(Event::Fault {
                file: Source::new(at.file()),
                line: at.line(),
            });
        }
        before(info);
    }));
    record(Event::Opened {
        cores: std::thread::available_parallelism().map_or(0, usize::from),
    });
}

/// Writes `event` to the log with the memory PR3 uses and the device has left.
pub fn record(event: Event) {
    if LOG.get().is_none() {
        return;
    }
    let Memory { used, free } = Memory::now();
    tracing::info!(target: TARGET, used_mb = used, free_mb = free, "{event}");
}

/// In MB; none where the system does not say.
#[derive(Default)]
struct Memory {
    used: Option<u64>,
    free: Option<u64>,
}

impl Memory {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    fn now() -> Self {
        let kb = |file: &str, key: &str| -> Option<u64> {
            let text = fs::read_to_string(file).ok()?;
            let line = text.lines().find_map(|l| l.strip_prefix(key))?;
            line.split_whitespace().next()?.parse().ok()
        };
        Self {
            used: kb("/proc/self/status", "VmRSS:").map(|kb| kb / 1024),
            free: kb("/proc/meminfo", "MemAvailable:").map(|kb| kb / 1024),
        }
    }

    #[cfg(target_vendor = "apple")]
    fn now() -> Self {
        // SAFETY: `info` is a writable struct of plain numbers, and `count` its size in
        // natural words, as task_info asks for this flavour; it is read only on success.
        let used = unsafe {
            let mut info: libc::mach_task_basic_info = std::mem::zeroed();
            let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
            #[allow(deprecated)] // libc points to another crate for this one call.
            let status = libc::task_info(
                libc::mach_task_self(),
                libc::MACH_TASK_BASIC_INFO,
                (&raw mut info).cast(),
                &mut count,
            );
            (status == libc::KERN_SUCCESS).then_some(info.resident_size)
        };
        Self {
            used: used.map(|bytes| bytes / (1024 * 1024)),
            free: None,
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "linux", target_vendor = "apple")))]
    fn now() -> Self {
        Self::default()
    }
}

/// The log's files, newest first: `pr3.log`, `pr3.1.log`, `pr3.2.log`. Once the newest
/// is full the others move on by one, and the oldest goes.
struct Rotating {
    dir: PathBuf,
    most: u64,
    /// The newest file and how much is in it.
    open: Option<(File, u64)>,
}

impl Rotating {
    fn new(dir: PathBuf, most: u64) -> Self {
        Self {
            dir,
            most,
            open: None,
        }
    }

    fn path(&self, age: usize) -> PathBuf {
        self.dir.join(match age {
            0 => "pr3.log".to_string(),
            n => format!("pr3.{n}.log"),
        })
    }

    fn append(&mut self, line: &[u8]) -> io::Result<()> {
        let len = line.len() as u64;
        if self
            .open
            .as_ref()
            .is_some_and(|(_, size)| size.saturating_add(len) > self.most)
        {
            self.open = None;
            for age in (1..FILES).rev() {
                match fs::rename(self.path(age - 1), self.path(age)) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
        }
        if self.open.is_none() {
            fs::create_dir_all(&self.dir)?;
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let file = options.open(self.path(0))?;
            let size = file.metadata()?.len();
            let full = size.saturating_add(len) > self.most;
            self.open = Some((file, size));
            if full && size > 0 {
                return self.append(line);
            }
        }
        if let Some((file, size)) = &mut self.open {
            file.write_all(line)?;
            *size = size.saturating_add(len);
        }
        Ok(())
    }

    /// The last `most` bytes of the log, oldest first, from the start of a line.
    fn tail(&self, most: u64) -> io::Result<String> {
        let mut left = most;
        let mut parts = Vec::new();
        for age in 0..FILES {
            let mut file = match File::open(self.path(age)) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e),
            };
            let size = file.metadata()?.len();
            let skipped = size.saturating_sub(left);
            file.seek(SeekFrom::Start(skipped))?;
            let mut bytes = Vec::new();
            file.take(left).read_to_end(&mut bytes)?;
            left -= bytes.len() as u64;
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            if skipped > 0 {
                text = text
                    .split_once('\n')
                    .map(|(_, rest)| rest.to_string())
                    .unwrap_or_default();
            }
            parts.push(text);
            if left == 0 || skipped > 0 {
                break;
            }
        }
        parts.reverse();
        Ok(parts.concat())
    }

    fn delete(&mut self) -> io::Result<()> {
        self.open = None;
        for age in 0..FILES {
            match fs::remove_file(self.path(age)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

/// The open log, as the writer of one event.
struct Shared(Arc<Mutex<Rotating>>);

impl Write for Shared {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        // A fault elsewhere must still be logged, so a poisoned lock is no reason to stop.
        let mut log = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        log.append(line)?;
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn with_log<T>(act: impl FnOnce(&mut Rotating) -> io::Result<T>) -> Result<T, String> {
    let log = LOG.get().ok_or("PR3 keeps no log here.")?;
    let mut log = log
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    act(&mut log).map_err(|e| format!("The log could not be opened: {e}"))
}

/// The end of the log, for Settings.
#[tauri::command(async)]
pub fn read_log() -> Result<String, String> {
    with_log(|log| log.tail(SHOWN_BYTES))
}

/// Hands the whole log to the system's share sheet, or on a computer saves it where the
/// user chooses.
#[tauri::command]
pub async fn share_log(app: AppHandle, window: WebviewWindow) -> Result<Option<String>, String> {
    let text = with_log(|log| log.tail(u64::MAX))?;
    let dir = crate::task::export::dir(&app)?;
    crate::task::export::clear(&dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("PR3 log.txt");
    fs::write(&file, text).map_err(|e| e.to_string())?;
    crate::share::files(&app, &window, &[file]).await
}

#[tauri::command(async)]
pub fn delete_log() -> Result<(), String> {
    with_log(Rotating::delete)
}

/// Asks Android why PR3 ended before, and logs the ends it has not logged yet.
#[cfg(target_os = "android")]
pub use android::{log_earlier_ends, plugin};

#[cfg(target_os = "android")]
mod android {
    use serde::Deserialize;
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
    use tauri::{AppHandle, Manager, Wry};

    use super::{Ended, Event, record, with_log};

    struct Ends(PluginHandle<Wry>);

    pub fn plugin() -> TauriPlugin<Wry> {
        Builder::new("pr3-ended")
            .setup(|app, api| {
                app.manage(Ends(
                    api.register_android_plugin("ai.pooya.pr3", "EndedPlugin")?,
                ));
                Ok(())
            })
            .build()
    }

    #[derive(Deserialize)]
    struct Reply {
        ends: Vec<End>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct End {
        at: u64,
        reason: i32,
        status: i32,
        mb: u64,
        in_front: bool,
    }

    pub fn log_earlier_ends(app: &AppHandle) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let Some(ends) = app.try_state::<Ends>() else {
                return;
            };
            let Ok(reply) = ends.0.run_mobile_plugin_async::<Reply>("list", ()).await else {
                return;
            };
            let seen = with_log(|log| log.seen()).unwrap_or_default();
            let mut new: Vec<End> = reply.ends.into_iter().filter(|e| e.at > seen).collect();
            new.sort_by_key(|e| e.at);
            for end in &new {
                record(Event::Ended(Ended {
                    at: end.at,
                    reason: end.reason,
                    status: end.status,
                    mb: end.mb,
                    in_front: end.in_front,
                }));
            }
            if let Some(last) = new.last() {
                let _ = with_log(|log| log.set_seen(last.at));
            }
        });
    }
}

#[cfg(any(target_os = "android", test))]
impl Rotating {
    /// When the latest end of PR3 that is already logged was, in milliseconds.
    fn seen(&self) -> io::Result<u64> {
        match fs::read_to_string(self.dir.join("seen")) {
            Ok(text) => Ok(text.trim().parse().unwrap_or(0)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e),
        }
    }

    fn set_seen(&self, at: u64) -> io::Result<()> {
        fs::write(self.dir.join("seen"), at.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_never_grows_past_its_files_and_keeps_the_newest_lines() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = Rotating::new(dir.path().join("log"), 100);
        for n in 0..200 {
            log.append(format!("line {n:03}\n").as_bytes()).unwrap();
            // Another start goes on in the same file.
            if n % 7 == 0 {
                log = Rotating::new(dir.path().join("log"), 100);
            }
        }
        let files: Vec<_> = fs::read_dir(dir.path().join("log"))
            .unwrap()
            .map(|f| f.unwrap())
            .collect();
        assert_eq!(files.len(), FILES);
        assert!(files.iter().all(|f| f.metadata().unwrap().len() <= 100));
        let all = log.tail(u64::MAX).unwrap();
        let lines: Vec<&str> = all.lines().collect();
        assert_eq!(*lines.last().unwrap(), "line 199");
        assert!(lines.is_sorted() && lines.len() > 20, "{lines:?}");
        // Settings shows whole lines only.
        assert_eq!(log.tail(25).unwrap(), "line 198\nline 199\n");
        log.delete().unwrap();
        assert_eq!(log.tail(u64::MAX).unwrap(), "");
        log.append(b"again\n").unwrap();
        assert_eq!(log.tail(u64::MAX).unwrap(), "again\n");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_the_log() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let mut log = Rotating::new(dir.path().join("log"), 100);
        log.append(b"line\n").unwrap();
        let mode = fs::metadata(log.path(0)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn an_earlier_end_is_told_in_words_and_logged_once() {
        let end = Ended {
            at: 1_798_554_660_000,
            reason: 3,
            status: 0,
            mb: 6200,
            in_front: true,
        };
        let line = Event::Ended(end).to_string();
        assert!(
            line.contains("the phone ran short of memory") && line.contains("6200 MB"),
            "{line}"
        );
        let unmeasured = Event::Ended(Ended { mb: 0, ..end }).to_string();
        assert!(!unmeasured.contains("MB"), "{unmeasured}");
        let dir = tempfile::tempdir().unwrap();
        let mut log = Rotating::new(dir.path().join("log"), 100);
        assert_eq!(log.seen().unwrap(), 0);
        log.append(b"line\n").unwrap();
        log.set_seen(end.at).unwrap();
        assert_eq!(log.seen().unwrap(), end.at);
    }

    #[test]
    fn a_fault_is_logged_without_folders_or_its_message() {
        let file = Source::new("/Users/ada/.cargo/registry/src/some-crate/src/lib.rs");
        let line = Event::Fault { file, line: 7 }.to_string();
        assert_eq!(line, "fault in lib.rs line 7");
        assert_eq!(Source::new(r"C:\Users\ada\main.rs").0, "main.rs");
    }

    #[cfg(any(target_os = "android", target_os = "linux", target_vendor = "apple"))]
    #[test]
    fn the_memory_in_use_is_known() {
        assert!(Memory::now().used.is_some_and(|mb| mb > 0));
    }
}
