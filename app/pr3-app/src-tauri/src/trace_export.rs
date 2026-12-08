//! Writes PR3 traces as OpenJarvis trace records, one JSON object per line.
//!
//! Field for field this matches OpenJarvis's `_trace_to_dict`
//! (src/openjarvis/traces/analyzer.py at 6ae98f0): float seconds for times, the same
//! `step_type` strings and step keys, `outcome` as "success"/"failure". OpenJarvis's
//! trace analysis and learning can therefore read PR3 traces unchanged, which is what
//! matched benchmarks need (docs Sec. 8.1). PR3-only details go under `metadata.pr3`.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use pr3_core::{Outcome, StepType, Timestamp, Trace};
use serde_json::{Value, json};

fn seconds(t: Timestamp) -> f64 {
    t.0 as f64 / 1000.0
}

pub fn to_openjarvis(trace: &Trace) -> Value {
    let steps: Vec<Value> = trace
        .steps
        .iter()
        .map(|s| {
            json!({
                "step_type": match s.step_type {
                    StepType::Retrieve => "retrieve",
                    StepType::Generate => "generate",
                    StepType::ToolCall => "tool_call",
                    StepType::Respond => "respond",
                },
                "timestamp": seconds(s.at),
                "duration_seconds": s.duration_ms as f64 / 1000.0,
                "input": s.input,
                "output": s.output,
                "metadata": {},
            })
        })
        .collect();
    let total_latency_ms: u64 = trace.steps.iter().map(|s| s.duration_ms).sum();
    json!({
        "trace_id": trace.trace_id,
        "query": trace.query,
        "agent": trace.agent,
        "model": trace.model,
        "engine": trace.engine,
        "result": trace.result,
        "outcome": match trace.outcome {
            Outcome::Success => "success",
            Outcome::Failure => "failure",
        },
        "feedback": Value::Null,
        "started_at": seconds(trace.started_at),
        "ended_at": seconds(trace.ended_at),
        "total_tokens": trace.total_tokens,
        "total_latency_seconds": total_latency_ms as f64 / 1000.0,
        "metadata": { "pr3": { "version": env!("CARGO_PKG_VERSION") } },
        "steps": steps,
    })
}

/// Appends one trace to a JSON Lines file, creating it and its folder if needed. Once
/// the file reaches `max_bytes` it is renamed to `<name>.1.jsonl` (replacing the older
/// one) and a new file is started. Traces hold what the user asked, so the files are
/// readable only by the user.
pub fn append(path: &Path, trace: &Trace, max_bytes: u64) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::metadata(path).is_ok_and(|m| m.len() >= max_bytes) {
        fs::rename(path, older(path))?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    writeln!(file, "{}", to_openjarvis(trace))
}

fn older(path: &Path) -> std::path::PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}.1.jsonl"))
}

/// Earlier builds created trace files readable by every account on the computer; this
/// makes both files the user's alone.
pub fn restrict(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    for file in [path.to_path_buf(), older(path)] {
        use std::os::unix::fs::PermissionsExt as _;
        match fs::metadata(&file) {
            Ok(m) if m.permissions().mode() & 0o077 != 0 => {
                fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr3_core::TraceStep;

    fn trace() -> Trace {
        Trace {
            trace_id: "pr3-1-1".to_string(),
            query: "what is 2+2?".to_string(),
            agent: "pr3".to_string(),
            model: "Qwen3-0.6B-Q8_0".to_string(),
            engine: "llama.cpp".to_string(),
            steps: vec![
                TraceStep {
                    step_type: StepType::ToolCall,
                    at: Timestamp(2_500),
                    duration_ms: 1_500,
                    input: json!({ "tool": "calculate", "arguments": "{}" }),
                    output: json!({ "success": true, "result": "4" }),
                },
                TraceStep {
                    step_type: StepType::Respond,
                    at: Timestamp(3_000),
                    duration_ms: 0,
                    input: json!({}),
                    output: json!({ "content": "4", "turns": 2 }),
                },
            ],
            result: "4".to_string(),
            outcome: Outcome::Success,
            started_at: Timestamp(1_000),
            ended_at: Timestamp(3_000),
            total_tokens: 42,
        }
    }

    #[test]
    fn matches_openjarvis_field_names_and_units() {
        let v = to_openjarvis(&trace());
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "agent",
                "ended_at",
                "engine",
                "feedback",
                "metadata",
                "model",
                "outcome",
                "query",
                "result",
                "started_at",
                "steps",
                "total_latency_seconds",
                "total_tokens",
                "trace_id"
            ]
        );
        assert_eq!(v["outcome"], "success");
        assert_eq!(v["started_at"], 1.0);
        assert_eq!(v["total_latency_seconds"], 1.5);
        assert_eq!(v["steps"][0]["step_type"], "tool_call");
        assert_eq!(v["steps"][0]["timestamp"], 2.5);
        assert_eq!(v["steps"][0]["output"]["result"], "4");
    }

    #[test]
    fn append_writes_one_line_per_trace() {
        let dir = std::env::temp_dir().join(format!("pr3-trace-test-{}", std::process::id()));
        let path = dir.join("traces.jsonl");
        append(&path, &trace(), u64::MAX).unwrap();
        append(&path, &trace(), u64::MAX).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2);

        // Past the limit, the file rotates and one older file is kept.
        append(&path, &trace(), 1).unwrap();
        append(&path, &trace(), 1).unwrap();
        let current = fs::read_to_string(&path).unwrap();
        let older = fs::read_to_string(dir.join("traces.1.jsonl")).unwrap();
        assert_eq!((current.lines().count(), older.lines().count()), (1, 1));
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn trace_files_are_readable_only_by_the_user() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = std::env::temp_dir().join(format!("pr3-trace-mode-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("traces.jsonl");
        append(&path, &trace(), u64::MAX).unwrap();
        assert_eq!(mode(&path), 0o600);

        // Files an earlier build left open to everyone are closed.
        let rotated = dir.join("traces.1.jsonl");
        fs::write(&rotated, "{}\n").unwrap();
        for file in [&path, &rotated] {
            fs::set_permissions(file, fs::Permissions::from_mode(0o644)).unwrap();
        }
        restrict(&path).unwrap();
        assert_eq!((mode(&path), mode(&rotated)), (0o600, 0o600));
        let _ = fs::remove_dir_all(dir);
    }
}
