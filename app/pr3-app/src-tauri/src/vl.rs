//! Optional local embedding runtime. Only a trusted installation chosen outside
//! chat may supply the interpreter. The worker accepts bytes, never user paths.
use pr3_protocol::EmbeddingInput;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const SCRIPT: &str = include_str!("documents/folders/embedding.py");
const TIMEOUT: Duration = Duration::from_secs(90);
const UNAVAILABLE: &str = "Check the local Qwen search pack and restart PR3.";

pub(crate) struct Runtime {
    pub root: PathBuf,
    flag: PathBuf,
    enabled: AtomicBool,
    worker: Mutex<Option<Worker>>,
}

impl Runtime {
    pub fn open(dir: &Path) -> Self {
        let root = std::env::var_os("PR3_VL_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| dir.join("qwen-vl"));
        Self::new(root, dir.join("qwen-vl.enabled"))
    }

    pub(crate) fn new(root: PathBuf, flag: PathBuf) -> Self {
        let enabled = AtomicBool::new(flag.is_file());
        Self {
            root,
            flag,
            enabled,
            worker: Mutex::new(None),
        }
    }

    fn interpreter(&self) -> PathBuf {
        self.root.join(if cfg!(windows) {
            "env/Scripts/python.exe"
        } else {
            "env/bin/python"
        })
    }

    pub fn installed(&self) -> bool {
        self.interpreter().is_file() && self.root.join("qwen/model.safetensors").is_file()
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set(&self, enabled: bool) -> Result<(), String> {
        if !enabled {
            match std::fs::remove_file(&self.flag) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.to_string()),
            }
            self.enabled.store(false, Ordering::Release);
            self.worker.lock().map_err(|_| UNAVAILABLE)?.take();
            return Ok(());
        }
        if !self.installed() {
            return Err(UNAVAILABLE.into());
        }
        let mut guard = self.worker.lock().map_err(|_| UNAVAILABLE)?;
        let mut worker = Worker::start(&self.interpreter(), &self.root).ok_or(UNAVAILABLE)?;
        worker
            .encode(json!({"query":"Search"}), &|| false)
            .flatten()
            .ok_or(UNAVAILABLE)?;
        std::fs::write(&self.flag, b"1").map_err(|e| e.to_string())?;
        *guard = Some(worker);
        self.enabled.store(true, Ordering::Release);
        Ok(())
    }

    /// An unsupported item produces an empty vector. A failed runtime aborts
    /// this scan's semantic pass so that we never retry a broken pack per file.
    pub fn encode(&self, input: Value, cancelled: &dyn Fn() -> bool) -> Option<Vec<i16>> {
        let stop = || !self.enabled() || cancelled();
        if stop() {
            return None;
        }
        let mut guard = self.worker.lock().ok()?;
        if stop() {
            return None;
        }
        if guard.is_none() {
            *guard = Some(Worker::start(&self.interpreter(), &self.root)?);
        }
        let result = guard.as_mut()?.encode(input, &stop);
        if result.is_none() {
            guard.take();
        }
        result.map(Option::unwrap_or_default)
    }

    pub fn paired(&self, input: EmbeddingInput) -> Option<Vec<i16>> {
        if !input.valid() {
            return None;
        }
        let item = match input {
            EmbeddingInput::Image(jpeg) => json!({"preview":jpeg}),
            other => serde_json::to_value(other).ok()?,
        };
        self.encode(item, &|| false)
    }
}

#[tauri::command]
pub async fn set_folder_embeddings(
    runtime: tauri::State<'_, Arc<Runtime>>,
    enabled: bool,
) -> Result<(), String> {
    let runtime = runtime.inner().clone();
    tauri::async_runtime::spawn_blocking(move || runtime.set(enabled))
        .await
        .map_err(|_| UNAVAILABLE)?
}

struct Worker {
    child: Child,
    requests: mpsc::Sender<Value>,
    replies: mpsc::Receiver<Option<Vec<i16>>>,
}

impl Worker {
    fn start(interpreter: &Path, root: &Path) -> Option<Self> {
        let mut cmd = Command::new(interpreter);
        // The model process never needs login credentials or provider keys.
        cmd.env_clear();
        for name in [
            "PATH",
            "HOME",
            "TMPDIR",
            "TMP",
            "TEMP",
            "SystemRoot",
            "WINDIR",
            "USERPROFILE",
            "LOCALAPPDATA",
            "LANG",
            "CUDA_VISIBLE_DEVICES",
        ] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .current_dir(root)
            .args(["-I", "-B", "-u", "-c", SCRIPT])
            .env("HF_HUB_OFFLINE", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("TOKENIZERS_PARALLELISM", "false")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (requests, rx) = mpsc::channel::<Value>();
        let (tx, replies) = mpsc::channel();
        let mut writer = child.stdin.take()?;
        let mut reader = BufReader::new(child.stdout.take()?);
        let worker = Self {
            child,
            requests,
            replies,
        };
        // The caller can time out or cancel even if either pipe is blocked.
        std::thread::Builder::new()
            .name("folder-embeddings".into())
            .spawn(move || {
                for input in rx {
                    if serde_json::to_writer(&mut writer, &input).is_err()
                        || writer.write_all(b"\n").is_err()
                    {
                        break;
                    }
                    drop(input);
                    let mut line = String::new();
                    if reader.by_ref().take(32768).read_line(&mut line).is_err()
                        || !line.ends_with('\n')
                    {
                        break;
                    }
                    let Ok(answer) = serde_json::from_str::<Option<Vec<i16>>>(&line) else {
                        break;
                    };
                    if answer
                        .as_ref()
                        .is_some_and(|v| v.len() != 2048 || v.iter().all(|x| *x == 0))
                        || tx.send(answer).is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(worker)
    }

    fn encode(&mut self, input: Value, cancelled: &dyn Fn() -> bool) -> Option<Option<Vec<i16>>> {
        self.requests.send(input).ok()?;
        let start = Instant::now();
        while !cancelled() && start.elapsed() < TIMEOUT {
            match self.replies.recv_timeout(Duration::from_millis(100)) {
                Ok(answer) => return Some(answer),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
        }
        None
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
