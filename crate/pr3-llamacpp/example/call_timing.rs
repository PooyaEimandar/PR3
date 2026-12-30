//! Times a call with LFM3-Omni on whatever runs it, a phone over `adb shell` included:
//! each WAV file (16 kHz, mono, 16-bit) is one turn, fed as a microphone would give it,
//! 100 ms at a time at the pace it was spoken, and the answer is timed from the moment
//! the turn ends. Nothing is needed beyond the model's two files and the WAVs.
//!
//! cargo run -p pr3-llamacpp --features voice --release --example call_timing -- \
//!   [--model folder] [--gpu] [--threads 4] [--lang en] [--seed 7] [--out folder] [--logs] \
//!   [--asr model/tinyasr/ar.tzf.gz] [--reply text] TURN.wav…
//!
//! For Android, build with `--target aarch64-linux-android` and, for the phone's GPU,
//! `--features vulkan` or `--features opencl` (doc/development.md, Calls, "Timing on a
//! phone").
//! Per turn it prints when the words were heard, the first text and the first sound;
//! how much speech was made in how long; and how long playback, started at the first
//! sound, would have waited for the rest (zero when speech is made faster than it is
//! played). `--logs` prints llama.cpp's own log, which names the devices it used.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a trial (clippy.toml)

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pr3_llamacpp::voice::{Gender, HEARD_RATE, SPOKEN_RATE, Spoken, VoiceChat, VoiceConfig};

/// One of the speech pack's recognizers, hearing the turns in place of the call model.
struct Ears(pr3_speech::Transcriber);

impl pr3_llamacpp::voice::Recognizer for Ears {
    fn transcribe(&self, audio: &[f32]) -> Result<String, String> {
        self.0.transcribe(audio).map_err(|e| e.to_string())
    }
}

/// The samples of a 16 kHz mono 16-bit WAV file.
fn read_wav(path: &Path) -> Vec<f32> {
    let wav = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(wav.len() > 12 && &wav[..4] == b"RIFF" && &wav[8..12] == b"WAVE");
    let mut at = 12;
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &wav[at + 8..(at + 8 + size).min(wav.len())];
        match &wav[at..at + 4] {
            b"fmt " => {
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                let bits = u16::from_le_bytes([body[14], body[15]]);
                assert!(
                    channels == 1 && rate == HEARD_RATE && bits == 16,
                    "{}: {channels} channels at {rate} Hz, {bits}-bit; want 1 at {HEARD_RATE} Hz, 16-bit",
                    path.display()
                );
            }
            b"data" => {
                return body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
                    .collect();
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    panic!("{}: no data chunk", path.display());
}

fn write_wav(path: &Path, samples: &[f32], rate: u32) {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    std::fs::write(path, wav).unwrap();
}

fn ms(d: Option<Duration>) -> f64 {
    d.map_or(f64::NAN, |d| d.as_secs_f64() * 1000.0)
}

/// A repeatable response isolates text-to-PCM latency from chat inference.
struct Reply(String);

impl pr3_llamacpp::voice::Writer for Reply {
    fn owns_conversation(&self) -> bool {
        true
    }

    fn write(
        &self,
        _: &[(String, String)],
        _: &str,
        _: pr3_llamacpp::voice::Need,
        _: &std::sync::Arc<std::sync::atomic::AtomicBool>,
        piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String> {
        piece(&self.0);
        Ok(())
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut gpu, mut lang, mut seed, mut out, mut logs, mut threads) = (
        PathBuf::from("model/lfm3-omni"),
        false,
        "en".to_string(),
        Some(7),
        None,
        false,
        None,
    );
    let mut turns = Vec::new();
    let (mut asr, mut reply) = (None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--asr" => asr = Some(PathBuf::from(args.next().unwrap())),
            "--reply" => reply = Some(Reply(args.next().unwrap())),
            "--model" => dir = PathBuf::from(args.next().unwrap()),
            "--gpu" => gpu = true,
            "--threads" => threads = Some(args.next().unwrap().parse().unwrap()),
            "--lang" => lang = args.next().unwrap(),
            "--seed" => seed = Some(args.next().unwrap().parse().unwrap()),
            "--out" => out = Some(PathBuf::from(args.next().unwrap())),
            "--logs" => logs = true,
            flag if flag.starts_with("--") => panic!("unknown argument {flag}"),
            _ => turns.push(PathBuf::from(arg)),
        }
    }
    assert!(!turns.is_empty(), "no turns: give one WAV file per turn");
    if let Some(out) = &out {
        std::fs::create_dir_all(out).unwrap();
    }

    if logs {
        // The engine sends llama.cpp's log nowhere once it starts llama.cpp, which a load
        // that fails on a file that is not a model does; then its own printer is put back.
        let _ = pr3_llamacpp::Engine::load(&turns[0], pr3_llamacpp::EngineConfig::default());
        // SAFETY: a null callback restores llama.cpp's default printer, to stderr.
        unsafe {
            llama_cpp_sys_2::llama_log_set(None, std::ptr::null_mut());
            llama_cpp_sys_2::ggml_log_set(None, std::ptr::null_mut());
            llama_cpp_sys_2::mtmd_log_set(None, std::ptr::null_mut());
        }
    }
    let mut config = VoiceConfig::new(&lang, Gender::Female);
    config.gpu = gpu;
    if let Some(file) = asr {
        let detector = file.with_file_name("silero_vad.onnx.gz");
        let ears = pr3_speech::Transcriber::open(&file, &detector, &lang).unwrap();
        config.recognizer = Some(std::sync::Arc::new(Ears(ears)));
    }
    if let Some(writer) = reply {
        config.writer = Some(std::sync::Arc::new(writer));
        config.writer_waits = !gpu;
    }
    config.seed = seed;
    if let Some(threads) = threads {
        config.threads = threads;
    }
    let threads = config.threads;
    let started = Instant::now();
    let chat = VoiceChat::open(
        &dir.join("LFM3-Omni-2B-Q4_K_M.gguf"),
        &dir.join("mmproj-LFM3-Omni-2B-Q8_0.gguf"),
        config,
    )
    .unwrap();
    let loaded = started.elapsed().as_secs_f64();
    println!(
        "loaded and warmed up in {loaded:.2} s (GPU: {gpu}, {threads} threads); warm-up speech made at {:.2}x real time",
        chat.speed()
    );

    let mut firsts = Vec::new();
    let (mut all_spoken, mut all_took, mut all_waited) = (0.0, 0.0, 0.0);
    for (n, path) in turns.iter().enumerate() {
        let question = read_wav(path);
        let heard_s = question.len() as f64 / f64::from(HEARD_RATE);
        let chunk = HEARD_RATE as usize / 10;
        let fed = Instant::now();
        for (i, piece) in question.chunks(chunk).enumerate() {
            chat.hear(piece.to_vec()).unwrap();
            let due = Duration::from_millis(100 * (i as u64 + 1));
            if let Some(wait) = due.checked_sub(fed.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        let asked = Instant::now();
        let answer = chat.answer().unwrap();
        let (mut first_text, mut first_audio, mut heard_at) = (None, None, None);
        let (mut heard, mut reply, mut speech) = (String::new(), String::new(), Vec::new());
        // When playback of what has come so far ends, and how long it stood waiting.
        let (mut plays_until, mut waited) = (Duration::ZERO, Duration::ZERO);
        loop {
            match answer.spoken.recv().unwrap().unwrap() {
                Spoken::Heard(h) => {
                    heard_at = Some(asked.elapsed());
                    heard = h;
                }
                Spoken::Text(t) => {
                    first_text.get_or_insert_with(|| asked.elapsed());
                    reply.push_str(&t);
                }
                Spoken::Audio(a) => {
                    let now = asked.elapsed();
                    first_audio.get_or_insert(now);
                    if plays_until > Duration::ZERO && now > plays_until {
                        waited += now - plays_until;
                    }
                    plays_until = plays_until.max(now)
                        + Duration::from_secs_f64(a.len() as f64 / f64::from(SPOKEN_RATE));
                    speech.extend(a);
                }
                Spoken::Done { .. } => break,
            }
        }
        let took = asked.elapsed().as_secs_f64();
        let spoken_s = speech.len() as f64 / f64::from(SPOKEN_RATE);
        println!("--- turn {n}: {} ({heard_s:.1} s)", path.display());
        println!("heard: {heard}");
        println!("said: {}", reply.trim());
        println!(
            "heard {:.0} ms, first text {:.0} ms, first sound {:.0} ms; {spoken_s:.1} s of speech in {took:.2} s ({:.2}x real time); playback waited {:.0} ms",
            ms(heard_at),
            ms(first_text),
            ms(first_audio),
            if took > 0.0 { spoken_s / took } else { 0.0 },
            waited.as_secs_f64() * 1000.0,
        );
        if let Some(out) = &out {
            write_wav(&out.join(format!("reply-{n}.wav")), &speech, SPOKEN_RATE);
        }
        if let Some(first) = first_audio {
            firsts.push(first.as_secs_f64() * 1000.0);
        }
        all_spoken += spoken_s;
        all_took += took;
        all_waited += waited.as_secs_f64() * 1000.0;
    }
    firsts.sort_by(f64::total_cmp);
    println!(
        "summary: GPU {gpu}, {threads} threads, warm-up {:.2}x, load {loaded:.2} s, first sound median {:.0} ms (min {:.0}, max {:.0}), {:.2}x real time, playback waited {all_waited:.0} ms in all",
        chat.speed(),
        firsts.get(firsts.len() / 2).copied().unwrap_or(f64::NAN),
        firsts.first().copied().unwrap_or(f64::NAN),
        firsts.last().copied().unwrap_or(f64::NAN),
        if all_took > 0.0 {
            all_spoken / all_took
        } else {
            0.0
        },
    );
}
