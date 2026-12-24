//! Interruptible waits for blocking, read-only network requests. Only the
//! waiting turn owns the task and can commit results to its evidence store.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

// A transport already in flight may live until its own timeout. Bound those
// workers even across rapid interruptions and newly opened calls.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
const LIMIT: usize = 8;
const STOPPED: &str = "Web request stopped";

struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Pending<T> {
    receiver: mpsc::Receiver<T>,
    result: Option<T>,
}

impl<T: Send + 'static> Pending<T> {
    pub fn start(
        stop: &Arc<AtomicBool>,
        request: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Self, &'static str> {
        if stop.load(Ordering::Acquire) {
            return Err(STOPPED);
        }
        let active = ACTIVE.fetch_add(1, Ordering::Relaxed);
        let slot = Slot;
        if active >= LIMIT {
            return Err("Too many web requests still in progress");
        }
        let (sender, receiver) = mpsc::channel();
        let cancelled = Arc::clone(stop);
        std::thread::Builder::new()
            .name("pr3-web-read".into())
            .spawn(move || {
                let _slot = slot;
                if !cancelled.load(Ordering::Acquire) {
                    let _ = sender.send(request());
                }
            })
            .map_err(|_| "Cannot start web request")?;
        Ok(Self {
            receiver,
            result: None,
        })
    }

    /// An adjacent voice turn can check a completed public lookup without
    /// blocking or paying for a second request.
    pub fn ready(&mut self) -> Option<&T> {
        if self.result.is_none() {
            self.result = self.receiver.try_recv().ok();
        }
        self.result.as_ref()
    }

    pub fn wait(&mut self, stop: &AtomicBool) -> Result<&T, &'static str> {
        while !stop.load(Ordering::Acquire) {
            if let Some(ref result) = self.result {
                return Ok(result);
            }
            match self.receiver.recv_timeout(Duration::from_millis(40)) {
                Ok(result) => self.result = Some(result),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        Err(STOPPED)
    }

    pub(crate) fn run(
        stop: Option<&Arc<AtomicBool>>,
        request: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, &'static str> {
        let Some(stop) = stop else {
            return Ok(request());
        };
        let mut pending = Self::start(stop, request)?;
        pending.wait(stop)?;
        pending.result.ok_or(STOPPED)
    }
}
