//! Replay synthetic input, never open the microphone or the audio output.
use super::*;
use crate::host::Backend;
use crate::offline::{model, models, observe};
use pr3_speech::{PackRecognizer, Recognizer, Transcriber};

const HELLO: &[u8] = include_bytes!("audio/greeting.wav");
const ENGINE: &[u8] = include_bytes!("audio/engine.wav");
const DATABASE: &[u8] = include_bytes!("audio/other.wav");

fn samples(wav: &[u8]) -> Vec<f32> {
    assert_eq!(&wav[8..12], b"WAVE");
    let mut chunks = &wav[12..];
    let mut mono = false;
    loop {
        let size = u32::from_le_bytes(chunks[4..8].try_into().unwrap()) as usize;
        let data = &chunks[8..8 + size];
        match &chunks[..4] {
            b"fmt " => mono = data[..8] == [1, 0, 1, 0, 128, 62, 0, 0] && data[14..16] == [16, 0],
            b"data" => {
                let (samples, remainder) = data.as_chunks::<2>();
                assert!(mono && remainder.is_empty());
                return samples
                    .iter()
                    .map(|&pair| i16::from_le_bytes(pair) as f32 / 32768.)
                    .collect();
            }
            _ => {}
        }
        chunks = &chunks[8 + size + size % 2..];
    }
}

fn recognizer() -> Transcriber {
    let pack = crate::config::Config::built_in().unwrap().speech_pack;
    let pack = pack.unwrap();
    let (file, language) = pack.recognizer("en").unwrap();
    let dir = models().join("tinyasr");
    Transcriber::open(
        &dir.join(file.file),
        &dir.join(pack.detector().file),
        language,
    )
    .unwrap()
}

fn replay(input: &[u8], terms: &[&str], before: &[(String, String)]) -> String {
    let heard = recognizer().transcribe(&samples(input)).unwrap();
    observe("transcript", &heard);
    for term in terms {
        assert!(
            heard.to_lowercase().contains(term),
            "{heard} missing {term}"
        );
    }
    let backend = model();
    let now = Timestamp(1_796_515_200_000);
    let stop = AtomicBool::new(false);
    let answer = if conversation::effort(&heard) == Effort::Social {
        let asked = social_request("en", &heard, None, now);
        let generated = backend
            .generate_on_device(&asked, &mut |_| {}, &stop)
            .unwrap();
        assert!(generated.tool_calls.is_empty());
        generated.content
    } else {
        // Feed the transcript through the app's ordinary spoken-chat path
        // with the preceding conversation restored from the task store.
        let db = Arc::new(Mutex::new(
            pr3_memory_sqlite::SqliteMemory::open_in_memory().unwrap(),
        ));
        {
            let mut tasks = crate::task::Tasks::load(db.clone(), 30, now).unwrap();
            for (q, a) in before {
                let (id, _) = tasks.begin(q, now);
                tasks.end(id, Ok(a.clone()), now);
            }
        }
        let host = crate::compose_host(Arc::new(backend), Some(db), None, 30, None).unwrap();
        let controls = ChatControls {
            spoken: true,
            ..Default::default()
        };
        let actions = crate::bench::block_on(host.send_chat(heard, controls, 0, |_| {})).unwrap();
        actions
            .into_iter()
            .find_map(|action| match action {
                pr3_core::Action::Reply { content, .. } => Some(content),
                _ => None,
            })
            .expect("no completed spoken answer")
    };
    observe("answer", &answer);
    assert!(!answer.trim().is_empty() && !answer.contains("think>"));
    answer.to_lowercase()
}

#[test]
#[ignore = "offline evaluation needs Qwen and the speech pack"]
fn short_social_turn() {
    let answer = replay(
        HELLO,
        &["hello", "how are you"],
        &[("Explain irrigation".into(), "Use a reservoir".into())],
    );
    assert!(!answer.contains("reservoir") && !answer.contains("irrigation"));
    assert!(answer.split_whitespace().count() <= 48);
}

#[test]
#[ignore = "offline evaluation needs Qwen and the speech pack"]
fn technical_correction() {
    let answer = replay(
        ENGINE,
        &["stack", "neural network", "game engine"],
        &[(
            "I want to build a gaming gym".into(),
            "Do you mean a fitness center?".into(),
        )],
    );
    assert!(!answer.contains("gym") && !answer.contains("fitness"));
    assert!(
        [
            "libtorch",
            "pytorch",
            "tensorflow",
            "onnx",
            "cuda",
            "vulkan",
            "c++",
            "tensorrt",
            "directx",
            "jax",
            "wgpu",
            "opencl",
            "metal",
            "unity",
            "unreal"
        ]
        .iter()
        .any(|s| answer.contains(s)),
        "no concrete technology: {answer}"
    );
}

#[test]
#[ignore = "offline evaluation needs Qwen and the speech pack"]
fn topic_change() {
    let answer = replay(
        DATABASE,
        &["framework", "distributed database"],
        &[("How do I render a scene?".into(), "Try a GPU".into())],
    );
    assert!(!answer.contains("game engine") && !answer.contains("render a scene"));
    assert!(
        [
            "consensus",
            "raft",
            "paxos",
            "grpc",
            "replicated log",
            "consistent hashing",
            "write-ahead log",
            "leader election",
            "two-phase commit",
            "storage engine",
            "tikv",
            "foundationdb",
            "rocksdb",
            "etcd",
            "actor model",
            "akka",
            "orleans",
            "zookeeper"
        ]
        .iter()
        .any(|s| answer.contains(s)),
        "no implementation component or strategy: {answer}"
    );
}

struct Capture(Mutex<Vec<(String, String)>>);
impl Writer for Capture {
    fn owns_conversation(&self) -> bool {
        true
    }
    fn write(
        &self,
        before: &[(String, String)],
        _: &str,
        _: Need,
        _: &Arc<AtomicBool>,
        piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String> {
        *self.0.lock().unwrap() = before.to_vec();
        piece("Acknowledged.");
        Ok(())
    }
}

#[test]
#[ignore = "offline evaluation needs the call model"]
fn interruption_retains_only_caller_words() {
    let writer = Arc::new(Capture(Mutex::default()));
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.writer = Some(writer.clone());
    let dir = models().join("lfm3-omni");
    let chat = VoiceChat::open(
        &dir.join("LFM3-Omni-2B-Q4_K_M.gguf"),
        &dir.join("mmproj-LFM3-Omni-2B-Q8_0.gguf"),
        config,
    )
    .unwrap();
    chat.mute_output(true);
    for (index, input) in [ENGINE, DATABASE].into_iter().enumerate() {
        for frame in samples(input).chunks(640) {
            chat.hear(frame.to_vec()).unwrap();
        }
        let reply = chat.answer().unwrap();
        if index == 0 {
            reply.stop();
        }
        let mut transcript = String::new();
        let mut answer = String::new();
        loop {
            match reply
                .spoken
                .recv_timeout(Duration::from_secs(60))
                .unwrap()
                .unwrap()
            {
                Spoken::Heard(t) => transcript = t,
                Spoken::Text(t) => answer.push_str(&t),
                Spoken::Audio(_) => panic!("muted call emitted audio"),
                Spoken::Done { stopped } => {
                    assert_eq!(stopped, index == 0);
                    break;
                }
            }
        }
        observe("turn", (&transcript, &answer));
        assert!(
            transcript
                .to_lowercase()
                .contains(["game engine", "database"][index])
        );
        assert_eq!(answer.trim(), ["", "Acknowledged."][index]);
    }
    let context = writer.0.lock().unwrap();
    assert_eq!(context.len(), 1);
    assert!(context[0].0.to_lowercase().contains("game engine") && context[0].1.is_empty());
}

struct Buffer(Mutex<Vec<f32>>, AtomicBool);
impl Microphone for Buffer {
    fn start(&self) -> Result<(), SpeechError> {
        self.1.store(true, Ordering::Release);
        Ok(())
    }
    fn read(&self, timeout: Duration) -> Result<Vec<f32>, SpeechError> {
        let samples = std::mem::take(&mut *self.0.lock().unwrap());
        if samples.is_empty() {
            std::thread::sleep(timeout.min(Duration::from_millis(5)));
        }
        Ok(samples)
    }
    fn stop(&self) {
        self.1.store(false, Ordering::Release);
    }
}

#[test]
fn cancel_discards_recorded_words() {
    let mic = Arc::new(Buffer(Mutex::new(samples(HELLO)), AtomicBool::new(false)));
    let pack = PackRecognizer::new("en", mic.clone(), Arc::new(|_| Ok("a partial".into())));
    let (sent, recv) = std::sync::mpsc::channel();
    pack.start(Box::new(move |_| {
        let _ = sent.send(());
    }))
    .unwrap();
    recv.recv_timeout(Duration::from_secs(5)).unwrap();
    pack.cancel();
    assert!(!mic.1.load(Ordering::Acquire));
    assert!(pack.stop().is_err());
    pack.start(Box::new(|_| {})).unwrap();
    let next = pack.stop().unwrap();
    observe("next_transcript", &next);
    assert!(next.is_empty());
}

#[test]
fn silence_and_tap_send_nothing() {
    let mut input = vec![0.0; 32000];
    input[1024] = 0.8;
    let mic = Arc::new(Buffer(Mutex::new(input), AtomicBool::new(false)));
    let pack = PackRecognizer::new(
        "en",
        mic.clone(),
        Arc::new(|_| panic!("transcribed room noise")),
    );
    pack.start(Box::new(|_| {})).unwrap();
    let result = pack.stop().unwrap();
    observe("transcript", &result);
    assert!(result.is_empty() && !mic.1.load(Ordering::Acquire));
}
