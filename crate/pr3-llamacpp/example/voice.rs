//! Trial of a call with LFM3-Omni: a question said by the Mac's own voice goes in as a
//! microphone would give it, 100 ms at a time; the spoken answer is timed, saved, heard
//! back by one of the speech pack's recognizers, if given, and its pitch measured (a male
//! voice sits near 100-150 Hz, a female one near 170-250 Hz).
//!
//! cargo run -p pr3-llamacpp --features voice --release --example voice -- \
//!   [--lang ar] [--voice male] [--cpu] [--sys "…"] [--seed 7] \
//!   [--say Majed "سؤال"]… [--out folder] [--asr model/tinyasr/ar.tzf.gz]
//!
//! Each `--say VOICE TEXT` is one turn; the default is one English question.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a trial (clippy.toml)

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use pr3_llamacpp::voice::{Gender, HEARD_RATE, SPOKEN_RATE, Spoken, VoiceChat, VoiceConfig};
use pr3_speech::Transcriber;

fn said(voice: &str, text: &str, out: &Path) -> Vec<f32> {
    let path = out.join("question.wav");
    let status = Command::new("say")
        .args([
            "-v",
            voice,
            "--file-format=WAVE",
            "--data-format=LEI16@16000",
            "-o",
        ])
        .arg(&path)
        .arg(text)
        .status()
        .expect("say runs");
    assert!(status.success(), "say -v {voice}");
    let wav = std::fs::read(&path).unwrap();
    let mut at = 12;
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        if &wav[at..at + 4] == b"data" {
            return wav[at + 8..(at + 8 + size).min(wav.len())]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
                .collect();
        }
        at += 8 + size + size % 2;
    }
    panic!("no data chunk");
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

/// 24 kHz → 16 kHz, linearly.
fn to_16k(samples: &[f32]) -> Vec<f32> {
    let n = samples.len() * 2 / 3;
    (0..n)
        .map(|i| {
            let x = i as f64 * 1.5;
            let j = x as usize;
            let f = (x - j as f64) as f32;
            let a = samples[j];
            let b = samples.get(j + 1).copied().unwrap_or(a);
            a + (b - a) * f
        })
        .collect()
}

/// Median pitch of the voiced 40 ms windows, by autocorrelation.
fn pitch(samples: &[f32], rate: u32) -> Option<f64> {
    let win = rate as usize / 25;
    let (lo, hi) = (rate as usize / 400, rate as usize / 70);
    let mut found = Vec::new();
    for frame in samples.chunks_exact(win) {
        let energy: f32 = frame.iter().map(|s| s * s).sum();
        if energy / (win as f32) < 1e-4 {
            continue;
        }
        let mut best = (0.0f32, 0usize);
        for lag in lo..hi {
            let r: f32 = frame[..win - lag]
                .iter()
                .zip(&frame[lag..])
                .map(|(a, b)| a * b)
                .sum();
            if r > best.0 {
                best = (r, lag);
            }
        }
        if best.1 > 0 && best.0 / energy > 0.5 {
            found.push(f64::from(rate) / best.1 as f64);
        }
    }
    found.sort_by(f64::total_cmp);
    found.get(found.len() / 2).copied()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut lang, mut voice, mut gpu, mut sys, mut seed) =
        ("en".to_string(), Gender::Female, true, None, Some(7));
    let mut turns: Vec<(String, String)> = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = root.join("target/voice-trial");
    let mut asr = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--lang" => lang = args.next().unwrap(),
            "--voice" => {
                voice = if args.next().unwrap() == "male" {
                    Gender::Male
                } else {
                    Gender::Female
                }
            }
            "--cpu" => gpu = false,
            "--sys" => sys = Some(args.next().unwrap()),
            "--seed" => seed = Some(args.next().unwrap().parse().unwrap()),
            "--say" => turns.push((args.next().unwrap(), args.next().unwrap())),
            "--out" => out = PathBuf::from(args.next().unwrap()),
            "--asr" => asr = Some(PathBuf::from(args.next().unwrap())),
            other => panic!("unknown argument {other}"),
        }
    }
    if turns.is_empty() {
        turns.push((
            "Samantha".into(),
            "What is a good way to fall asleep faster?".into(),
        ));
    }
    std::fs::create_dir_all(&out).unwrap();

    let dir = root.join("model/lfm3-omni");
    let mut config = VoiceConfig::new(&lang, voice);
    config.gpu = gpu;
    config.seed = seed;
    if let Some(sys) = sys {
        config.instructions = sys;
    }
    println!("instructions: {}", config.instructions);
    let started = Instant::now();
    let chat = VoiceChat::open(
        &dir.join("LFM3-Omni-2B-Q4_K_M.gguf"),
        &dir.join("mmproj-LFM3-Omni-2B-Q8_0.gguf"),
        config,
    )
    .unwrap();
    println!(
        "loaded in {:.2} s (GPU: {gpu})",
        started.elapsed().as_secs_f64()
    );
    // The detector lies beside it (script/fetch-model.sh speech ar).
    let asr = asr.map(|file: PathBuf| {
        let detector = file.with_file_name("silero_vad.onnx.gz");
        Transcriber::open(&file, &detector, &lang).unwrap()
    });

    for (n, (speaker, text)) in turns.iter().enumerate() {
        let question = said(speaker, text, &out);
        let heard_s = question.len() as f64 / f64::from(HEARD_RATE);
        // As a microphone gives it: 100 ms at a time, at the pace it is spoken, so the
        // model hears the turn while it is said; the answer starts when it ends.
        let chunk = HEARD_RATE as usize / 10;
        let fed = Instant::now();
        for (i, piece) in question.chunks(chunk).enumerate() {
            chat.hear(piece.to_vec()).unwrap();
            let due = std::time::Duration::from_millis(100 * (i as u64 + 1));
            if let Some(wait) = due.checked_sub(fed.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        let asked = Instant::now();
        let answer = chat.answer().unwrap();
        let (mut first_text, mut first_audio, mut heard_at) = (None, None, None);
        let mut heard = String::new();
        let mut reply = String::new();
        let mut speech = Vec::new();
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
                    first_audio.get_or_insert_with(|| asked.elapsed());
                    speech.extend(a);
                }
                Spoken::Done { .. } => break,
            }
        }
        let took = asked.elapsed().as_secs_f64();
        let spoken_s = speech.len() as f64 / f64::from(SPOKEN_RATE);
        let path = out.join(format!("reply-{n}.wav"));
        write_wav(&path, &speech, SPOKEN_RATE);
        println!("--- turn {n}: {speaker} ({heard_s:.1} s): {text}");
        println!("heard: {heard}");
        println!("text: {}", reply.trim());
        println!(
            "heard {:.0} ms, first text {:.0} ms, first audio {:.0} ms, {spoken_s:.1} s of speech in {took:.2} s ({:.1}x real time)",
            heard_at.map_or(f64::NAN, |d| d.as_secs_f64() * 1000.0),
            first_text.map_or(f64::NAN, |d| d.as_secs_f64() * 1000.0),
            first_audio.map_or(f64::NAN, |d| d.as_secs_f64() * 1000.0),
            if took > 0.0 { spoken_s / took } else { 0.0 },
        );
        match pitch(&speech, SPOKEN_RATE) {
            Some(hz) => println!("pitch: {hz:.0} Hz"),
            None => println!("pitch: no voiced audio"),
        }
        if let Some(asr) = &asr {
            println!("heard back: {}", asr.transcribe(&to_16k(&speech)).unwrap());
        }
        println!("saved {}", path.display());
    }
}
