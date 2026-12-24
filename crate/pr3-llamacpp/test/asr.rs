//! Real-model check of the speech pack: Qwen3-ASR hears English and Arabic said by the
//! Mac's own voices, names each language, and hears nothing in silence. Prints each
//! call's timing.
//! Opt-in because it needs the model and a Mac's `say`:
//! cargo test -p pr3-llamacpp --features audio --release --test asr -- --ignored --nocapture
//! PR3_ASR_DIR names the folder with the two GGUFs (default model/qwen3-asr);
//! PR3_TEST_GPU_LAYERS=0 runs on the CPU, as phones do.

#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a test (clippy.toml)

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use pr3_llamacpp::{SAMPLE_RATE, Transcriber};

const MODEL: &str = "Qwen3-ASR-0.6B.Q4_K_M.gguf";
const PROJECTOR: &str = "Qwen3-ASR-0.6B.mmproj-Q8_0.gguf";

fn folder() -> PathBuf {
    std::env::var_os("PR3_ASR_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/qwen3-asr"),
        PathBuf::from,
    )
}

/// `text` said by the Mac's `voice`, as 16 kHz mono samples.
fn said(voice: &str, text: &str) -> Vec<f32> {
    let path = std::env::temp_dir().join(format!("pr3-asr-{voice}.wav"));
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
    let _ = std::fs::remove_file(&path);
    samples(&wav)
}

/// The 16-bit samples of a WAVE file's `data` chunk, as floats.
fn samples(wav: &[u8]) -> Vec<f32> {
    let mut at = 12;
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        if &wav[at..at + 4] == b"data" {
            let data = &wav[at + 8..(at + 8 + size).min(wav.len())];
            return data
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

#[test]
#[ignore = "needs the speech model in model/qwen3-asr"]
fn hears_english_and_arabic_and_nothing_in_silence() {
    let dir = folder();
    let gpu = std::env::var("PR3_TEST_GPU_LAYERS").map_or(true, |v| v != "0");
    let started = Instant::now();
    let asr = Transcriber::open(&dir.join(MODEL), &dir.join(PROJECTOR), gpu).unwrap();
    println!(
        "loaded in {:.2} s (GPU: {gpu})",
        started.elapsed().as_secs_f64()
    );

    let cases = [
        (
            "Samantha",
            "Remind me to call my sister at five tomorrow.",
            "en",
            "sister",
        ),
        (
            "Majed",
            "أريد أن أحجز موعدا مع الطبيب يوم الثلاثاء.",
            "ar",
            "موعد",
        ),
    ];
    for (voice, text, language, word) in cases {
        let audio = said(voice, text);
        let seconds = audio.len() as f64 / f64::from(SAMPLE_RATE);
        let started = Instant::now();
        let heard = asr.transcribe(audio).unwrap();
        println!(
            "{voice} ({seconds:.1} s of audio): {:.2} s, {:?}: {}",
            started.elapsed().as_secs_f64(),
            heard.language,
            heard.text
        );
        assert_eq!(heard.language.as_deref(), Some(language), "{voice}");
        assert!(heard.text.contains(word), "{voice} heard {:?}", heard.text);
    }

    let silence = vec![0.0; SAMPLE_RATE as usize * 2];
    let heard = asr.transcribe(silence).unwrap();
    println!("silence: {heard:?}");
    assert!(
        heard.text.chars().filter(|c| c.is_alphabetic()).count() < 4,
        "{heard:?}"
    );
}
