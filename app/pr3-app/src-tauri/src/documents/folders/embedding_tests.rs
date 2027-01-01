use super::super::filesystem;
use super::*;
use crate::hybrid::Link;
use pr3_hybrid::{Generator, Node};
use pr3_protocol::{EmbeddingInput as Input, Generated};
use std::{fs, path::Path, time::Instant};

fn build(root: &Path, provider: Provider) -> Result<(Index, Progress), String> {
    let (grant, _) = filesystem::grant(root)?;
    let tree = filesystem::tree(&grant)?;
    Index::build(&*tree, Arc::default(), Some(provider))
}

fn vector(input: Input) -> Option<Vec<i16>> {
    let mut v = vec![0; 2048];
    let text = match input {
        Input::Text(s) | Input::Query(s) => s,
        _ => return None,
    };
    assert!(!text.starts_with("ID-"), "literal lookup must stay local");
    let axis = usize::from(text.contains("train") || text.contains("rail"));
    v[axis] = 32767;
    Some(v)
}

#[test]
fn hybrid_matches_meaning_and_keeps_literal_evidence() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "Check the train timetable.").unwrap();
    fs::write(dir.path().join("b.txt"), "Cooking notes ID-32815").unwrap();
    let (index, progress) = build(dir.path(), Provider::Test(vector)).unwrap();
    assert_eq!(progress.indexed, 2);
    assert_eq!(index.search("rail").unwrap()[0].0, "a.txt");
    assert_eq!(index.search("ID-32815").unwrap()[0].0, "b.txt");
    assert!(index.search("ID-32816").unwrap().is_empty());
    assert!(index.search("ID-3281").unwrap().is_empty());
    assert!(!contains_identifier("price 19.45", "19"));
    assert!(contains_identifier("ticket 19.", "19"));
    assert_eq!(
        index
            .answer(
                &crate::host::NoModel,
                SessionId(1),
                "ID-3281",
                &AtomicBool::new(false)
            )
            .unwrap(),
        "No exact match in this folder."
    );
    index.cancel.store(true, Ordering::Release);
    assert!(index.search("rail").is_err());
}

#[test]
fn unavailable_pack_leaves_the_native_index_usable() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("notes.txt"), "apricot").unwrap();
    let (index, _) = build(dir.path(), Provider::Test(|_| None)).unwrap();
    assert_eq!(index.embedding_status(), (0, true));
    assert_eq!(index.search("apricot").unwrap()[0].0, "notes.txt");
}

struct Desktop(Option<Arc<crate::vl::Runtime>>);
impl Generator for Desktop {
    fn model(&self) -> String {
        "test".into()
    }
    fn embeddings(&self) -> bool {
        self.0.as_ref().is_none_or(|r| r.enabled())
    }
    fn embed(&self, input: Input) -> Option<Vec<i16>> {
        match &self.0 {
            Some(runtime) => runtime.paired(input),
            None => vector(input),
        }
    }
    fn generate(
        &self,
        _: &InferenceRequest,
        _: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        panic!("Folder contents must never enter paired chat")
    }
}

fn paired(root: &Path, desktop: Desktop) -> Result<(Provider, Link), Box<dyn std::error::Error>> {
    let node = Node::open(&root.join("computer"), "Computer", Arc::new(desktop))?;
    let address = node.serve("127.0.0.1:0")?.to_string();
    let link = Link::default();
    link.pair(&root.join("phone"), &address, &node.start_pairing()?.code)?;
    Ok((
        Provider::Paired(link.clone(), link.client().ok_or("Missing client")?),
        link,
    ))
}

#[test]
fn paired_search_stops_on_unpair_and_never_delegates_chat() {
    let dir = tempfile::tempdir().unwrap();
    let (provider, link) = paired(dir.path(), Desktop(None)).unwrap();
    let folder = dir.path().join("selected");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), "The train timetable.").unwrap();
    let (index, _) = build(&folder, provider).unwrap();
    assert_eq!(index.embedding_status(), (1, false));
    assert_eq!(index.search("rail").unwrap()[0].0, "a.txt");
    link.unpair(&dir.path().join("phone")).unwrap();
    assert_eq!(index.search("timetable").unwrap()[0].0, "a.txt");
    assert!(index.embedding_status().1);
}

#[test]
#[ignore = "requires a local PR3_VL_HOME search pack"]
fn offline_pack_and_paired_search() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Arc::new(crate::vl::Runtime::new(
        std::env::var_os("PR3_VL_HOME").unwrap().into(),
        temp.path().join("enabled"),
    ));
    assert!(!runtime.enabled());
    runtime.set(true).unwrap();
    let folder = temp.path().join("selection");
    fs::create_dir(&folder).unwrap();
    fs::write(
        folder.join("a.txt"),
        "A mechanic replaced the brake pads and checked the oil in the car.",
    )
    .unwrap();
    fs::write(
        folder.join("b.txt"),
        "Yeast and flour are mixed with water before baking the loaf.",
    )
    .unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crate/pr3-photos/tests/portfolio.png"),
        folder.join("c.png"),
    )
    .unwrap();
    let (remote, link) = paired(temp.path(), Desktop(Some(runtime.clone()))).unwrap();
    for (mode, provider) in [
        ("desktop", Provider::Local(runtime.clone())),
        ("paired", remote),
    ] {
        let (index, _) = build(&folder, provider).unwrap();
        assert_eq!(index.embedding_status(), (3, false));
        assert_eq!(
            index.search("automobile maintenance").unwrap()[0].0,
            "a.txt"
        );
        assert_eq!(index.search("homemade bread").unwrap()[0].0, "b.txt");
        assert_eq!(index.search("0.01234567").unwrap()[0].0, "c.png");
        if let Some(base) = std::env::var_os("PR3_VL_BENCH") {
            let base = Path::new(&base);
            let queries: Vec<serde_json::Value> =
                serde_json::from_slice(&fs::read(base.join("queries.json")).unwrap()).unwrap();
            let provider = if mode == "desktop" {
                Provider::Local(runtime.clone())
            } else {
                Provider::Paired(link.clone(), link.client().unwrap())
            };
            let start = Instant::now();
            let (index, progress) = build(&base.join("corpus"), provider).unwrap();
            let index_ms = start.elapsed().as_secs_f64() * 1000.;
            let mut rows = Vec::new();
            for q in queries {
                let question = q["q"].as_str().unwrap();
                let start = Instant::now();
                let hits = index.search(question).unwrap();
                let ms = start.elapsed().as_secs_f64() * 1000.;
                let rank: Vec<_> = hits.into_iter().map(|(name, _)| name).collect();
                rows.push(serde_json::json!({"q":question,"rank":rank,"ms":ms}));
            }
            assert!(!index.embedding_status().1);
            let data = serde_json::json!({"index_ms":index_ms,"progress":progress,"vectors":index.embedding_status().0,"rows":rows});
            fs::write(
                base.join(format!("integrated-{mode}.json")),
                serde_json::to_vec_pretty(&data).unwrap(),
            )
            .unwrap();
        }
    }
    runtime.set(false).unwrap();
    assert!(!runtime.enabled());
}
