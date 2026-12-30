//! Real-model check of the speech pack: its recognizers hear English and Arabic said by
//! the Mac's own voices, whole long recordings too, and nothing in silence or noise.
//! Prints each one's timing.
//! Opt-in because it needs the models and a Mac's `say`:
//! script/fetch-model.sh speech en ar
//! cargo test -p pr3-speech --release --test pack -- --ignored --nocapture
//! PR3_ASR_DIR names the folder with the files (default model/tinyasr).

#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a test (clippy.toml)

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use pr3_speech::{SAMPLE_RATE, SpeechError, Transcriber};

fn open(file: &str, language: &str) -> Result<Transcriber, SpeechError> {
    let dir = std::env::var_os("PR3_ASR_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/tinyasr"),
        PathBuf::from,
    );
    Transcriber::open(&dir.join(file), &dir.join("silero_vad.onnx.gz"), language)
}

/// `text` said by the Mac's `voice`, as 16 kHz mono samples.
fn said(voice: &str, text: &str) -> Vec<f32> {
    let path = std::env::temp_dir().join(format!("pr3-asr-{}-{voice}.wav", std::process::id()));
    let status = Command::new("say")
        .args([
            "-v",
            voice,
            "--file-format=WAVE",
            "--data-format=LEF32@16000",
            "-o",
        ])
        .arg(&path)
        .arg(text)
        .status()
        .expect("say runs");
    assert!(status.success(), "say -v {voice}");
    let wav = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    wav[data..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

#[test]
#[ignore = "needs the English and Arabic recognizers in model/tinyasr"]
fn hears_english_and_arabic_and_nothing_in_silence() {
    let cases = [
        (
            "en-es-it-pt.tzf.gz",
            "en",
            "Samantha",
            "Remind me to call my sister at five tomorrow.",
            "sister",
        ),
        (
            "ar.tzf.gz",
            "ar-Gulf",
            "Majed",
            "أريد أن أحجز موعدا مع الطبيب يوم الثلاثاء.",
            "موعد",
        ),
    ];
    for (file, language, voice, text, word) in cases {
        let started = Instant::now();
        let ears = open(file, language).unwrap();
        println!("{file} loaded in {:.2} s", started.elapsed().as_secs_f64());
        let audio = said(voice, text);
        let seconds = audio.len() as f64 / SAMPLE_RATE as f64;
        let started = Instant::now();
        let heard = ears.transcribe(&audio).unwrap();
        let took = started.elapsed().as_secs_f64();
        println!("{voice} ({seconds:.1} s of audio): {took:.2} s: {heard}");
        assert!(heard.contains(word), "{voice} heard {heard:?}");

        // Longer than the model hears at once: every part comes back.
        let mut long = Vec::new();
        for _ in 0..12 {
            long.extend_from_slice(&audio);
            long.extend(vec![0.0; SAMPLE_RATE / 2]);
        }
        let heard = ears.transcribe(&long).unwrap();
        assert!(heard.matches(word).count() >= 11, "{heard}");

        // Silence, a hum, and audio too short or not audio at all say nothing.
        let hum = |i: usize| (i as f32 * 0.02).sin() * 0.05;
        for quiet in [
            Vec::new(),
            vec![0.2; 10],
            vec![0.0; SAMPLE_RATE * 2],
            (0..SAMPLE_RATE * 2).map(hum).collect(),
            vec![f32::NAN; SAMPLE_RATE],
        ] {
            let heard = ears.transcribe(&quiet).unwrap();
            assert!(heard.is_empty(), "{} samples: {heard:?}", quiet.len());
        }
    }
    let unknown = open("ar.tzf.gz", "fa").err().unwrap().to_string();
    assert!(unknown.contains("does not have the language"), "{unknown}");
}
