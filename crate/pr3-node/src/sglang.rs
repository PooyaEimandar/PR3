//! SGLang's native HTTP API on this machine: `/generate` with the prompt as token ids,
//! streamed, and `/abort_request` when a device stops. Only token ids are read from the
//! stream: the node turns them into text itself, so a stop token always ends an answer
//! and never reaches it as text.

use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How often a quiet stream asks whether the device still wants the answer.
pub const POLL: Duration = Duration::from_millis(250);
/// The longest an error body is read and quoted.
const ERROR_BYTES: usize = 4_096;

pub struct Sglang {
    agent: ureq::Agent,
    url: String,
    api_key: Option<String>,
    /// How long the stream may stay silent.
    stall: Duration,
}

/// One generation.
#[derive(Debug, Clone, PartialEq)]
pub struct Request<'a> {
    pub input_ids: &'a [u32],
    pub max_new_tokens: u32,
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    pub presence_penalty: f32,
    pub stop_token_ids: &'a [u32],
    /// A GBNF grammar the answer must follow, compiled by SGLang's grammar backend.
    pub grammar: Option<&'a str>,
}

/// How a generation ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Finish {
    /// Prompt tokens SGLang already had in its cache.
    pub cached_tokens: u32,
    /// The caller stopped it. If generation was active we requested an abort.
    pub stopped: bool,
    /// It reached `max_new_tokens` before the model ended it.
    pub truncated: bool,
}

/// Whether streamed `output_ids` repeat what came before (older SGLang) or only add to
/// it: decided by the first chunk that can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ids {
    Unknown,
    Cumulative,
    Incremental,
}

enum Event {
    Stalled,
    Data(Value),
    Done,
    Failed(String),
}

impl Sglang {
    pub fn new(url: &str, api_key: Option<String>, stall: Duration) -> Self {
        let config = ureq::Agent::config_builder()
            // Prompts must never go through a proxy from the environment.
            .proxy(None)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_response(Some(stall))
            // A total body deadline would interrupt a healthy long generation.
            // Bound each idle read, including diagnostics and metadata responses.
            .timeout_per_read(Some(stall))
            .no_delay(true)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            url: url.trim_end_matches('/').to_string(),
            api_key,
            stall,
        }
    }

    fn post(&self, path: &str, body: &Value) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut request = self
            .agent
            .post(format!("{}{path}", self.url))
            .header("content-type", "application/json");
        if let Some(key) = &self.api_key {
            request = request.header("authorization", format!("Bearer {key}"));
        }
        request
            .send(body.to_string())
            .map_err(|e| format!("cannot reach SGLang: {e}"))
    }

    /// GETs `path` and reads its JSON.
    pub fn get(&self, path: &str) -> Result<Value, String> {
        let mut request = self
            .agent
            .get(format!("{}{path}", self.url))
            .config()
            .timeout_recv_body(Some(self.stall))
            .build();
        if let Some(key) = &self.api_key {
            request = request.header("authorization", format!("Bearer {key}"));
        }
        let response = request
            .call()
            .map_err(|e| format!("cannot reach SGLang: {e}"))?;
        let status = response.status();
        let text = response
            .into_body()
            .with_config()
            .limit(1 << 20)
            .read_to_string()
            .map_err(|e| format!("SGLang {path}: {status}: {e}"))?;
        if !status.is_success() {
            return Err(format!("SGLang {path}: {status}: {}", message(&text)));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|e| format!("SGLang {path}: {e}"))
    }

    /// Streams one generation. `on_ids` gets each run of new token ids, and `&[]` at
    /// least every [`POLL`] while none come; it returns `false` to stop, which aborts the
    /// request in SGLang. Any error SGLang reports, a rejected grammar included, fails the
    /// generation: it is never retried another way.
    pub fn generate(
        &self,
        request: &Request<'_>,
        on_ids: &mut dyn FnMut(&[u32]) -> bool,
    ) -> Result<Finish, String> {
        let rid = request_id()?;
        let mut sampling = json!({
            "max_new_tokens": request.max_new_tokens,
            "temperature": request.temperature,
            "top_p": request.top_p,
            "top_k": request.top_k,
            "presence_penalty": request.presence_penalty,
            "stop_token_ids": request.stop_token_ids,
            "skip_special_tokens": false,
        });
        if let Some(grammar) = request.grammar {
            sampling["ebnf"] = json!(grammar);
        }
        let body = json!({
            "rid": rid,
            "input_ids": request.input_ids,
            "sampling_params": sampling,
            "stream": true,
        });
        let response = self.post("/generate", &body)?;
        let status = response.status();
        let (events, received) = mpsc::channel();
        let reader = BufReader::new(response.into_body().into_reader());
        let stall = self.stall;
        let started = Instant::now();
        std::thread::Builder::new()
            .name("pr3-node-sglang".to_string())
            .spawn(move || {
                if status.is_success() {
                    read_events(reader, &mut |event| events.send(event).is_ok());
                } else {
                    let detail = error_detail(reader, started, stall);
                    let _ = events.send(Event::Failed(detail));
                }
            })
            .map_err(|e| format!("cannot read SGLang's answer: {e}"))?;
        if !status.is_success() {
            // A rejected request needs no abort. Preserve its status even if the
            // optional diagnostic trickles in below the socket's idle timeout.
            let detail = loop {
                let remaining = stall.saturating_sub(started.elapsed());
                match received.recv_timeout(remaining.min(POLL)) {
                    Ok(Event::Failed(text)) => break text,
                    Err(RecvTimeoutError::Timeout) if started.elapsed() < stall => {
                        if !on_ids(&[]) {
                            return Ok(Finish {
                                stopped: true,
                                ..Finish::default()
                            });
                        }
                    }
                    _ => break "no reason given".into(),
                }
            };
            return Err(format!("SGLang refused the request: {status}: {detail}"));
        }

        let mut seen: Vec<u32> = Vec::new();
        let mut mode = Ids::Unknown;
        let mut cached_tokens = 0;
        let mut heard = Instant::now();
        let mut asked = Instant::now();
        loop {
            let event = match received.recv_timeout(POLL.saturating_sub(asked.elapsed())) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    if heard.elapsed() >= self.stall {
                        self.abort(&rid);
                        return Err(format!("SGLang wrote nothing for {:?}", self.stall));
                    }
                    asked = Instant::now();
                    if !on_ids(&[]) {
                        self.abort(&rid);
                        return Ok(Finish {
                            cached_tokens,
                            stopped: true,
                            truncated: false,
                        });
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("SGLang ended the answer without finishing it".into());
                }
            };
            heard = Instant::now();
            let chunk = match event {
                Event::Stalled => {
                    self.abort(&rid);
                    return Err(format!("SGLang wrote nothing for {:?}", self.stall));
                }
                Event::Data(chunk) => chunk,
                Event::Done => {
                    return Ok(Finish {
                        cached_tokens,
                        stopped: false,
                        truncated: false,
                    });
                }
                Event::Failed(e) => return Err(e),
            };
            if let Some(error) = chunk.get("error") {
                return Err(format!("SGLang: {}", message(&error.to_string())));
            }
            let meta = &chunk["meta_info"];
            if let Some(cached) = meta["cached_tokens"].as_u64() {
                cached_tokens = u32::try_from(cached).unwrap_or(u32::MAX);
            }
            let finish = &meta["finish_reason"];
            if finish["type"] == "abort" {
                return Err(format!(
                    "SGLang stopped the answer: {}",
                    finish["message"].as_str().unwrap_or("no reason given")
                ));
            }
            let Some(ids) = chunk["output_ids"].as_array() else {
                return Err("SGLang sent no output_ids: PR3 needs its native streaming API".into());
            };
            let ids: Vec<u32> = ids
                .iter()
                .map(|id| id.as_u64().and_then(|id| u32::try_from(id).ok()))
                .collect::<Option<_>>()
                .ok_or("SGLang sent a token id that is not one")?;
            let completion = meta["completion_tokens"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok());
            let new = new_ids(&mut mode, &seen, &ids, completion)?;
            seen.extend_from_slice(new);
            let finished = !finish.is_null();
            if !new.is_empty() {
                asked = Instant::now();
                if !on_ids(new) {
                    // A stop token comes with the chunk that finishes: nothing to abort.
                    if !finished {
                        self.abort(&rid);
                    }
                    return Ok(Finish {
                        cached_tokens,
                        stopped: !finished,
                        truncated: false,
                    });
                }
            }
            if finished {
                return Ok(Finish {
                    cached_tokens,
                    stopped: false,
                    truncated: finish["type"] == "length",
                });
            }
        }
    }

    /// Asks SGLang to stop generating `rid`; it ends the request's stream.
    fn abort(&self, rid: &str) {
        if let Err(e) = self.post("/abort_request", &json!({ "rid": rid })) {
            eprintln!("PR3 node: could not abort an answer in SGLang: {e}");
        }
    }
}

/// The ids `chunk` adds to `seen`.
fn new_ids<'a>(
    mode: &mut Ids,
    seen: &[u32],
    chunk: &'a [u32],
    completion: Option<usize>,
) -> Result<&'a [u32], String> {
    if *mode == Ids::Unknown && !seen.is_empty() && !chunk.is_empty() {
        let extends = chunk.len() > seen.len() && chunk.starts_with(seen);
        *mode = match completion {
            Some(n) if n == seen.len() + chunk.len() => Ids::Incremental,
            Some(n) if n == chunk.len() && extends => Ids::Cumulative,
            // Everything so far again, and nothing new, as an older SGLang's finishing
            // chunk after a one-token answer: it adds nothing and decides nothing.
            // Without a count it cannot be told from the same tokens streamed again, which
            // it is taken for; SGLang counts every chunk.
            Some(n) if n == seen.len() && chunk == seen => return Ok(&[]),
            Some(_) => return Err("SGLang's token counts do not add up".into()),
            None if extends => Ids::Cumulative,
            None => Ids::Incremental,
        };
    }
    match *mode {
        Ids::Cumulative => chunk
            .strip_prefix(seen)
            .ok_or_else(|| "SGLang's streamed tokens changed".to_string()),
        Ids::Incremental | Ids::Unknown => Ok(chunk),
    }
}

/// Reads server-sent events: one JSON object per `data:` line, then `data: [DONE]`.
fn read_events(reader: impl BufRead, send: &mut dyn FnMut(Event) -> bool) {
    for line in reader.lines() {
        let line = match line {
            Ok(line) => line,
            Err(e) => {
                // The socket timeout may win the race with the polling loop.
                // Both paths must cancel the generation on the server.
                let timeout = e.kind() == std::io::ErrorKind::TimedOut
                    || matches!(
                        e.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()),
                        Some(ureq::Error::Timeout(_))
                    );
                send(if timeout {
                    Event::Stalled
                } else {
                    Event::Failed(format!("SGLang's answer broke off: {e}"))
                });
                return;
            }
        };
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        let event = if data == "[DONE]" {
            Event::Done
        } else {
            match serde_json::from_str(data) {
                Ok(chunk) => Event::Data(chunk),
                Err(e) => Event::Failed(format!("SGLang sent something unreadable: {e}")),
            }
        };
        let last = !matches!(event, Event::Data(_));
        if !send(event) || last {
            return;
        }
    }
}

// Limit the worker's lifetime too. A blocked read has its own socket timeout.
fn error_detail(mut reader: impl Read, started: Instant, stall: Duration) -> String {
    let mut bytes = [0; ERROR_BYTES];
    let mut count = 0;
    while count < bytes.len() && started.elapsed() < stall {
        match reader.read(&mut bytes[count..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => count += n,
        }
    }
    message(&String::from_utf8_lossy(&bytes[..count]))
}

/// What an error body says: its `message`, or the start of its text.
fn message(body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let said = parsed.as_ref().and_then(|v| {
        [
            &v["error"]["message"],
            &v["message"],
            &v["error"],
            &v["detail"],
        ]
        .into_iter()
        .find_map(Value::as_str)
        .map(str::to_string)
    });
    let text = said.unwrap_or_else(|| body.trim().to_string());
    let short: String = text.chars().filter(|c| !c.is_control()).take(300).collect();
    if short.is_empty() {
        "no reason given".to_string()
    } else {
        short
    }
}

/// A request id SGLang can abort by, not guessable by anyone else on the machine.
fn request_id() -> Result<String, String> {
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(format!(
        "pr3-{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cumulative_and_incremental_ids_both_add_up() {
        // SGLang's own: new ids only.
        let mut mode = Ids::Unknown;
        let mut seen = Vec::new();
        for (chunk, n) in [(&[1, 2][..], 2), (&[3], 3), (&[], 3), (&[1], 4)] {
            let new = new_ids(&mut mode, &seen, chunk, Some(n)).unwrap().to_vec();
            seen.extend(new);
        }
        assert_eq!((mode, seen), (Ids::Incremental, vec![1, 2, 3, 1]));
        // Older SGLang: everything so far, each time; told apart even when a chunk
        // repeats the start.
        let mut mode = Ids::Unknown;
        let mut seen = Vec::new();
        for (chunk, n) in [(&[1][..], 1), (&[1, 1], 2), (&[1, 1, 5], 3)] {
            let new = new_ids(&mut mode, &seen, chunk, Some(n)).unwrap().to_vec();
            seen.extend(new);
        }
        assert_eq!((mode, seen), (Ids::Cumulative, vec![1, 1, 5]));
        // Without counts, a chunk that extends what came is taken as cumulative.
        let mut mode = Ids::Unknown;
        assert_eq!(new_ids(&mut mode, &[1], &[1, 2], None).unwrap(), [2]);
        // Older SGLang finishing a one-token answer: the same id again, counted once.
        let mut mode = Ids::Unknown;
        let mut seen = Vec::new();
        for (chunk, n) in [(&[42][..], 1), (&[42], 1)] {
            let new = new_ids(&mut mode, &seen, chunk, Some(n)).unwrap().to_vec();
            seen.extend(new);
        }
        assert_eq!((mode, seen), (Ids::Unknown, vec![42]));
        // Without counts, the same tokens again are new ones: a run streamed one at a
        // time keeps every token, the last included.
        let mut mode = Ids::Unknown;
        let mut seen = Vec::new();
        for chunk in [&[7][..], &[7], &[7]] {
            let new = new_ids(&mut mode, &seen, chunk, None).unwrap().to_vec();
            seen.extend(new);
        }
        assert_eq!((mode, seen), (Ids::Incremental, vec![7, 7, 7]));
        let mut mode = Ids::Unknown;
        assert!(new_ids(&mut mode, &[1, 2], &[3], Some(9)).is_err());
        let mut mode = Ids::Cumulative;
        assert!(new_ids(&mut mode, &[1, 2], &[1, 3, 4], Some(3)).is_err());
    }

    #[test]
    fn events_end_at_done_or_at_the_first_unreadable_one() {
        let stream = "data: {\"output_ids\":[1]}\n\n: comment\nevent: x\ndata:{\"output_ids\":[2]}\n\ndata: [DONE]\n\ndata: {\"late\":1}\n";
        let mut got = Vec::new();
        read_events(stream.as_bytes(), &mut |event| {
            got.push(match event {
                Event::Data(v) => v.to_string(),
                Event::Done => "done".into(),
                Event::Stalled => "stalled".into(),
                Event::Failed(e) => e,
            });
            true
        });
        assert_eq!(
            got,
            [r#"{"output_ids":[1]}"#, r#"{"output_ids":[2]}"#, "done"]
        );
        let mut got = Vec::new();
        read_events("data: {oops\ndata: {}\n".as_bytes(), &mut |event| {
            got.push(matches!(event, Event::Failed(_)));
            true
        });
        assert_eq!(got, [true]);
    }

    #[test]
    fn errors_are_quoted_briefly_from_any_shape_sglang_uses() {
        assert_eq!(
            message(r#"{"error":{"message":"bad grammar"}}"#),
            "bad grammar"
        );
        assert_eq!(
            message(r#"{"object":"error","message":"too long"}"#),
            "too long"
        );
        assert_eq!(message(r#"{"detail":"Not Found"}"#), "Not Found");
        assert_eq!(message("plain\ntext"), "plaintext");
        assert_eq!(message(""), "no reason given");
        assert_eq!(message(&"x".repeat(1000)).len(), 300);
    }

    #[test]
    fn request_ids_differ() {
        let a = request_id().unwrap();
        assert!(a.starts_with("pr3-") && a.len() == 28);
        assert_ne!(a, request_id().unwrap());
    }

    #[test]
    fn stalled_error_body_respects_the_stall_setting() {
        delayed_error_body(Diagnostic::Silent);
    }

    #[test]
    fn slow_error_body_cannot_extend_the_deadline_with_single_bytes() {
        delayed_error_body(Diagnostic::Trickle);
    }

    #[test]
    fn a_rejected_request_can_be_cancelled_while_waiting_for_details() {
        delayed_error_body(Diagnostic::Cancel);
    }

    #[test]
    fn stalled_metadata_body_respects_the_stall_setting() {
        delayed_error_body(Diagnostic::Metadata);
    }

    #[derive(Clone, Copy)]
    enum Diagnostic {
        Silent,
        Trickle,
        Cancel,
        Metadata,
    }

    fn delayed_error_body(case: Diagnostic) {
        use std::{io::Write, net::TcpListener, thread};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut header = BufReader::new(&stream);
            let mut line = String::new();
            let mut len = 0;
            loop {
                line.clear();
                if header.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                    len = n.trim().parse().unwrap();
                }
            }
            header.read_exact(&mut vec![0; len]).unwrap();
            stream
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\n")
                .unwrap();
            if matches!(case, Diagnostic::Trickle) {
                for _ in 0..20 {
                    if stream.write_all(b".").is_err() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            } else {
                thread::sleep(Duration::from_millis(1100));
            }
        });
        let cancel = matches!(case, Diagnostic::Cancel);
        let stall = if cancel {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(150)
        };
        let client = Sglang::new(&url, None, stall);
        let now = Instant::now();
        if matches!(case, Diagnostic::Metadata) {
            assert!(client.get("/get_model_info").unwrap_err().contains("503"));
        } else {
            let result = client.generate(
                &Request {
                    input_ids: &[1],
                    max_new_tokens: 12,
                    temperature: 0.0,
                    top_p: 1.0,
                    top_k: 1,
                    presence_penalty: 0.0,
                    stop_token_ids: &[2],
                    grammar: None,
                },
                &mut |_| !cancel,
            );
            if cancel {
                assert!(result.unwrap().stopped);
            } else {
                assert!(result.unwrap_err().contains("503"));
            }
        }
        let elapsed = now.elapsed();
        server.join().unwrap();
        assert!(
            elapsed < Duration::from_millis(750),
            "generation waited for an unresponsive body well past its deadline"
        );
    }
}
