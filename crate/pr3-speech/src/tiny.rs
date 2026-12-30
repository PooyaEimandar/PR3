//! Speech to text with tinyasr (vendor/tinyasr): the speech pack's recognizer (docs
//! Sec. 4.3, "Speech, voice first"). A small model of a few languages hears one of them,
//! which the caller names, on the CPU and many times faster than real time. Nothing is
//! sent anywhere and no audio is kept.

use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use crate::SpeechError;

/// The most a model's file may hold once unpacked. The largest has 48 MB.
const LARGEST: u64 = 256 * 1024 * 1024;

/// A loaded recognizer, for one language.
pub struct Transcriber {
    models: tinyasr::Models,
    language: String,
}

impl Transcriber {
    /// Loads the recognizer `model` for `language`, a code its file knows, and the
    /// `detector` that tells speech from silence; both are the gzip files as downloaded.
    pub fn open(model: &Path, detector: &Path, language: &str) -> Result<Self, SpeechError> {
        let failed = |why: String| SpeechError::Unavailable(format!("the speech pack: {why}"));
        let (asr, vad) = (unpacked(model)?, unpacked(detector)?);
        let files = tinyasr::Files {
            asr: &asr,
            vad: &vad,
        };
        let mut models = tinyasr::Models::load(files).map_err(|e| failed(e.to_string()))?;
        models.set_threads(std::thread::available_parallelism().map_or(4, |n| n.get().min(4)));
        // Says now, not at the first words, that the file does not have the language.
        tinyasr::Transcription::new(&models, language, 1).map_err(failed)?;
        Ok(Self {
            models,
            language: language.to_string(),
        })
    }

    /// The text of `audio`, 16 kHz mono of any length; empty when nobody speaks in it.
    pub fn transcribe(&self, audio: &[f32]) -> Result<String, SpeechError> {
        let failed = |why: String| SpeechError::Platform(format!("the speech pack: {why}"));
        // A fault in the model's code must not end the conversation it listens to.
        catch_unwind(AssertUnwindSafe(|| {
            let beam = tinyasr::DEFAULT_BEAM;
            let mut heard = tinyasr::Transcription::new(&self.models, &self.language, beam)?;
            heard.push(audio);
            heard.finish();
            Ok(text(heard.flatten().map(|word| (word.text, word.join))))
        }))
        .unwrap_or_else(|_| Err("it stopped on this audio".to_string()))
        .map_err(failed)
    }
}

/// The words, each with whether it joins the one before without a space, as text. The
/// model ends a sentence it takes for unfinished with "...", which is no word of the
/// user's: the caller's own pauses decide what is finished.
fn text(words: impl Iterator<Item = (String, bool)>) -> String {
    let mut text = String::new();
    for (word, join) in words {
        if !join && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&word);
    }
    text.truncate(text.trim_end_matches("...").len());
    text
}

fn unpacked(path: &Path) -> Result<Vec<u8>, SpeechError> {
    let failed = |e: std::io::Error| SpeechError::Unavailable(format!("the speech pack: {e}"));
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(File::open(path).map_err(failed)?)
        .take(LARGEST)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_become_text_without_the_marks_of_an_unfinished_sentence() {
        let said = |words: &[(&str, bool)]| {
            text(words.iter().map(|&(word, join)| (word.to_string(), join)))
        };
        assert_eq!(said(&[]), "");
        assert_eq!(said(&[("Call", false), ("Ada.", false)]), "Call Ada.");
        assert_eq!(said(&[("I", false), ("meant...", false)]), "I meant");
        assert_eq!(said(&[("你", false), ("好", true), ("。", true)]), "你好。");
        assert_eq!(said(&[("...", false)]), "");
    }

    #[test]
    fn files_that_are_missing_or_broken_say_so() {
        let dir = std::env::temp_dir().join(format!("pr3-tiny-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let broken = dir.join("broken.gz");
        std::fs::write(&broken, b"not a gzip file").unwrap();
        for path in [dir.join("missing.gz"), broken] {
            let error = Transcriber::open(&path, &path, "fa").err().unwrap();
            assert!(matches!(error, SpeechError::Unavailable(_)), "{error}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
