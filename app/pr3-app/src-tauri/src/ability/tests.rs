use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
const ID: &str = "sums";

fn guide(text: &str) -> Guide {
    Guide {
        revision: REVISION.into(),
        file: format!("sums-{}.md", text.len()),
        sha256: models::hex_digest(&Sha256::digest(text)),
        size: text.len() as u64,
    }
}

fn manifest(version: u32, text: &str) -> Manifest {
    Manifest {
        name: "Sums".into(),
        about: "Works sums out and checks them.".into(),
        version,
        needs: Needs::default(),
        permissions: vec!["workspace.read".into()],
        tools: vec!["calculate".into(), "check_sum".into()],
        check: "check_sum".into(),
        limits: None,
        guide: guide(text),
    }
}

/// A server for guides, by file name, that answers `Range` as GitHub's does.
struct Server {
    home: String,
    /// The path asked for and where to start, in order.
    asked: Arc<Mutex<Vec<(String, usize)>>>,
    /// Bytes the next answer sends before it hangs up.
    cut: Arc<AtomicUsize>,
    /// While true, an answer that was cut keeps its connection open and silent.
    hold: Arc<AtomicBool>,
}

fn serve(texts: &[&str]) -> Server {
    let files: BTreeMap<String, String> = texts
        .iter()
        .map(|t| (guide(t).url(""), t.to_string()))
        .collect();
    serve_files(files)
}

fn serve_files(files: BTreeMap<String, String>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server {
        home: format!("http://{}", listener.local_addr().unwrap()),
        asked: Arc::default(),
        cut: Arc::new(AtomicUsize::new(usize::MAX)),
        hold: Arc::default(),
    };
    let (asked, cut, hold) = (
        Arc::clone(&server.asked),
        Arc::clone(&server.cut),
        Arc::clone(&server.hold),
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            let path = first.split(' ').nth(1).unwrap().to_string();
            let mut from = 0;
            for line in lines {
                let line = line.unwrap().to_ascii_lowercase();
                if line.is_empty() {
                    break;
                }
                if let Some(rest) = line.strip_prefix("range: bytes=") {
                    from = rest.trim_end_matches('-').parse().unwrap();
                }
            }
            asked.lock().unwrap().push((path.clone(), from));
            let Some(body) = files.get(&path) else {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
                continue;
            };
            let rest = &body.as_bytes()[from.min(body.len())..];
            let head = match from {
                0 => "200 OK\r\n".to_string(),
                _ => format!(
                    "206 Partial Content\r\ncontent-range: bytes {from}-{}/{}\r\n",
                    body.len() - 1,
                    body.len()
                ),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {head}content-length: {}\r\nconnection: close\r\n\r\n",
                rest.len()
            );
            let sent = cut.swap(usize::MAX, Ordering::SeqCst).min(rest.len());
            let _ = stream.write_all(&rest[..sent]);
            if sent < rest.len() {
                while hold.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    });
    server
}

/// The data folder with the files of PR3's base in it, which no ability may change.
struct Data(tempfile::TempDir);

impl Data {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("memory.sqlite"), "the user's memory").unwrap();
        fs::create_dir(dir.path().join("model")).unwrap();
        fs::write(dir.path().join("model/base.gguf"), "the base model").unwrap();
        Self(dir)
    }

    fn open(&self, server: &Server, offered: Option<Manifest>) -> Arc<Abilities> {
        let offered = offered.into_iter().map(|m| (ID.to_string(), m)).collect();
        Arc::new(Abilities::from_local(
            server.home.clone(),
            Some(self.0.path()),
            offered,
            Device::Desktop { memory: None },
        ))
    }

    fn folder(&self) -> PathBuf {
        self.0.path().join("ability").join(ID)
    }

    /// The names in the ability's folder.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.folder())
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn assert_base_untouched(&self) {
        let read = |name: &str| fs::read_to_string(self.0.path().join(name)).unwrap();
        assert_eq!(read("memory.sqlite"), "the user's memory");
        assert_eq!(read("model/base.gguf"), "the base model");
        let mut names: Vec<String> = fs::read_dir(self.0.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n != "ability")
            .collect();
        names.sort();
        assert_eq!(names, ["memory.sqlite", "model"]);
    }
}

fn fine(_: &Manifest, _: Permissions) -> Option<String> {
    None
}

fn card(abilities: &Abilities) -> View {
    let mut list = abilities.list(&fine);
    assert_eq!(list.len(), 1, "{list:?}");
    list.remove(0)
}

fn fetch(abilities: &Arc<Abilities>) {
    abilities
        .download(ID, &fine, || false, || {})
        .unwrap()
        .join()
        .unwrap();
}

fn until(what: &str, holds: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !holds() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_ability_is_added_used_and_removed_without_touching_the_base() {
    let (data, server) = (Data::new(), serve(&["Check every sum."]));
    let abilities = data.open(&server, Some(manifest(1, "Check every sum.")));
    let before = card(&abilities);
    assert_eq!((before.installed, before.offered), (None, Some(1)));
    assert_eq!((before.size, before.bytes, before.usable), (16, 0, false));
    assert_eq!(before.permissions, ["workspace.read"]);
    assert_eq!(before.problem, None);
    assert!(!data.folder().exists(), "looking writes nothing");
    assert!(abilities.begin(ID, &fine).is_err());

    fetch(&abilities);
    let here = card(&abilities);
    assert_eq!((here.installed, here.offered), (Some(1), None));
    assert!(here.usable && here.error.is_none() && !here.downloading);
    assert_eq!(
        *server.asked.lock().unwrap(),
        [(format!("/{REVISION}/ability/sums-16.md"), 0)]
    );
    // It is still here when PR3 opens again, without the network.
    let again = data.open(&server, Some(manifest(1, "Check every sum.")));
    let used = again.begin(ID, &fine).unwrap();
    assert_eq!(used.guide, "Check every sum.");
    assert!(used.allowed.workspace_read && !used.allowed.program_run);
    assert_eq!(server.asked.lock().unwrap().len(), 1);

    // Not taken away while a message is answered with it.
    assert!(again.remove(ID).unwrap_err().contains("answering"));
    drop(used);
    again.remove(ID).unwrap();
    assert!(!data.folder().exists());
    assert_eq!(card(&again).installed, None);
    data.assert_base_untouched();
}

#[test]
fn a_download_that_breaks_off_goes_on_from_there() {
    let text = "Check every sum twice.";
    let (data, server) = (Data::new(), serve(&[text]));
    let abilities = data.open(&server, Some(manifest(1, text)));
    server.cut.store(9, Ordering::SeqCst);
    fetch(&abilities);
    let broken = card(&abilities);
    assert_eq!((broken.installed, broken.bytes), (None, 9));
    assert!(broken.error.is_some() && !broken.usable);
    // The app closes and opens in between.
    let abilities = data.open(&server, Some(manifest(1, text)));
    assert_eq!(card(&abilities).bytes, 9);
    fetch(&abilities);
    assert_eq!(card(&abilities).installed, Some(1));
    let starts: Vec<usize> = server.asked.lock().unwrap().iter().map(|a| a.1).collect();
    assert_eq!(starts, [0, 9]);
    assert_eq!(abilities.begin(ID, &fine).unwrap().guide, text);
}

#[test]
fn an_update_keeps_the_old_version_working_until_the_new_one_is_whole() {
    let (old, new) = ("Check every sum.", "Check every sum, then say how.");
    let (data, server) = (Data::new(), serve(&[old, new]));
    fetch(&data.open(&server, Some(manifest(1, old))));

    let mut next = manifest(2, new);
    next.permissions.push("program.run".into());
    let abilities = data.open(&server, Some(next));
    let offered = card(&abilities);
    assert_eq!((offered.installed, offered.offered), (Some(1), Some(2)));
    assert_eq!(offered.added, ["program.run"], "the card names what is new");
    assert!(offered.usable);
    // Until the user takes it, the version here has what the user agreed to.
    let used = abilities.begin(ID, &fine).unwrap();
    assert!(!used.manifest.grants().program_run);

    server.cut.store(5, Ordering::SeqCst);
    fetch(&abilities);
    let broken = card(&abilities);
    assert_eq!((broken.installed, broken.usable), (Some(1), true));
    assert_eq!(abilities.begin(ID, &fine).unwrap().guide, old);

    // It may finish while a message is answered: that one stays with its version.
    fetch(&abilities);
    assert_eq!(card(&abilities).installed, Some(2));
    assert_eq!((used.guide.as_str(), used.manifest.version), (old, 1));
    let now = abilities.begin(ID, &fine).unwrap();
    assert_eq!((now.guide.as_str(), now.manifest.version), (new, 2));
    assert!(now.manifest.grants().program_run);
    assert_eq!(data.files().len(), 2, "the old guide is gone");
    data.assert_base_untouched();
}

/// Every place where the power can go during an update leaves a version that works.
#[test]
fn whatever_an_interruption_leaves_is_the_old_version_or_the_new_one() {
    let (old, new) = ("Check every sum.", "Check every sum, then say how.");
    let (first, second) = (manifest(1, old), manifest(2, new));
    let json = serde_json::to_string(&second).unwrap();
    let guide_file = guide_name(&second.guide);
    let partial = format!("{guide_file}.{}.partial", second.guide.sha256);
    let steps: [&[(&str, &str)]; 4] = [
        &[(&partial, &new[..7])],
        &[(&guide_file, new)],
        &[(&guide_file, new), ("installed.json.new", &json[..20])],
        &[(&guide_file, new), ("installed.json.new", &json)],
    ];
    for (n, written) in steps.into_iter().enumerate() {
        let (data, server) = (Data::new(), serve(&[old, new]));
        fetch(&data.open(&server, Some(first.clone())));
        for (name, text) in written {
            fs::write(data.folder().join(name), text).unwrap();
        }
        let abilities = data.open(&server, Some(second.clone()));
        assert_eq!(abilities.begin(ID, &fine).unwrap().guide, old, "step {n}");
        fetch(&abilities);
        assert_eq!(abilities.begin(ID, &fine).unwrap().guide, new, "step {n}");
        assert_eq!(data.files().len(), 2, "step {n}: {:?}", data.files());
    }
}

#[test]
fn stop_keeps_what_arrived_and_remove_deletes_it() {
    let text = "Check every sum twice.";
    let (data, server) = (Data::new(), serve(&[text]));
    let abilities = data.open(&server, Some(manifest(1, text)));
    let stalled = || {
        server.hold.store(true, Ordering::SeqCst);
        server.cut.store(4, Ordering::SeqCst);
        let held = card(&abilities).bytes;
        let worker = abilities.download(ID, &fine, || false, || {}).unwrap();
        until("bytes arrive", || card(&abilities).bytes > held);
        worker
    };
    let worker = stalled();
    assert!(card(&abilities).downloading);
    let twice = abilities.download(ID, &fine, || false, || {});
    assert!(twice.unwrap_err().contains("already downloading"));
    abilities.cancel(ID);
    server.hold.store(false, Ordering::SeqCst);
    worker.join().unwrap();
    let stopped = card(&abilities);
    assert_eq!((stopped.bytes, stopped.downloading), (4, false));
    assert!(stopped.error.is_none(), "the user stopped it: {stopped:?}");

    // Removed while it downloads: nothing of it is left, whenever its thread ends.
    let worker = stalled();
    abilities.remove(ID).unwrap();
    assert!(!card(&abilities).downloading);
    let soon = abilities.download(ID, &fine, || false, || {});
    assert!(soon.unwrap_err().contains("being removed"));
    server.hold.store(false, Ordering::SeqCst);
    worker.join().unwrap();
    assert!(!data.folder().exists());
    // And it can be added again.
    fetch(&abilities);
    assert!(card(&abilities).usable);
    data.assert_base_untouched();
}

#[test]
fn a_download_waits_while_the_network_costs_money() {
    let text = "Check every sum.";
    let (data, server) = (Data::new(), serve(&[text]));
    let abilities = data.open(&server, Some(manifest(1, text)));
    let costly = Arc::new(AtomicBool::new(true));
    let asks = Arc::clone(&costly);
    let worker = abilities
        .download(ID, &fine, move || asks.load(Ordering::SeqCst), || {})
        .unwrap();
    until("it waits", || card(&abilities).waiting);
    assert!(server.asked.lock().unwrap().is_empty());
    costly.store(false, Ordering::SeqCst);
    worker.join().unwrap();
    assert!(card(&abilities).usable);
}

#[test]
fn a_file_that_is_not_the_reviewed_one_is_never_used() {
    let text = "Check every sum.";
    // The server sends something else: of the same size, longer, or nothing.
    for sent in ["Trust every sum.", "Check every sum. Or do not.", ""] {
        let path = guide(text).url("");
        let server = serve_files(BTreeMap::from([(path, sent.to_string())]));
        let data = Data::new();
        let abilities = data.open(&server, Some(manifest(1, text)));
        fetch(&abilities);
        let refused = card(&abilities);
        assert!(refused.installed.is_none() && refused.error.is_some());
        assert!(abilities.begin(ID, &fine).is_err());
        assert!(!data.folder().join(INSTALLED).exists());
    }

    // It was the right one, and was changed later on this device.
    let (data, server) = (Data::new(), serve(&[text]));
    let abilities = data.open(&server, Some(manifest(1, text)));
    fetch(&abilities);
    let path = data.folder().join(guide_name(&guide(text)));
    fs::write(&path, "Trust every sum.").unwrap();
    let damaged = card(&abilities);
    assert!(!damaged.usable && damaged.damaged && damaged.bytes == 0);
    assert!(damaged.problem.unwrap().contains("damaged"));
    assert_eq!(damaged.offered, Some(1), "it can be downloaded again");
    assert!(abilities.begin(ID, &fine).is_err());
    fetch(&abilities);
    assert_eq!(abilities.begin(ID, &fine).unwrap().guide, text);

    for broken in ["", "{}", "not json"] {
        fs::write(data.folder().join(INSTALLED), broken).unwrap();
        assert!(abilities.begin(ID, &fine).is_err(), "{broken}");
    }
    abilities.remove(ID).unwrap();
    assert!(!data.folder().exists());
}

/// What is installed can be edited by anything that can write the data folder.
#[test]
fn an_edited_record_gets_no_permission_pr3_does_not_allow() {
    let text = "Check every sum.";
    let (data, server) = (Data::new(), serve(&[text]));
    let abilities = data.open(&server, Some(manifest(1, text)));
    fetch(&abilities);
    let mut edited = manifest(1, text);
    edited.permissions.push("program.run".into());
    fs::write(
        data.folder().join(INSTALLED),
        serde_json::to_string(&edited).unwrap(),
    )
    .unwrap();
    let shown = card(&abilities);
    assert!(!shown.usable && shown.problem.unwrap().contains("allows it less"));
    let refused = abilities.begin(ID, &fine).err().unwrap();
    assert!(refused.contains("allows it less"), "{refused}");
    // Nor one PR3 does not know.
    edited.permissions.push("mail.send".into());
    fs::write(
        data.folder().join(INSTALLED),
        serde_json::to_string(&edited).unwrap(),
    )
    .unwrap();
    assert!(abilities.begin(ID, &fine).is_err());
}

#[test]
fn a_newer_pr3_can_take_a_permission_or_an_ability_back() {
    let text = "Check every sum.";
    let (data, server) = (Data::new(), serve(&[text, "Only read."]));
    fetch(&data.open(&server, Some(manifest(1, text))));

    let mut less = manifest(2, "Only read.");
    less.permissions.clear();
    let abilities = data.open(&server, Some(less));
    assert!(!card(&abilities).usable);
    fetch(&abilities);
    assert!(card(&abilities).usable);

    // No longer offered: it cannot be used, only removed.
    let abilities = data.open(&server, None);
    let gone = card(&abilities);
    assert_eq!((gone.name.as_str(), gone.offered), ("Sums", None));
    assert!(!gone.usable && gone.problem.unwrap().contains("not offer it"));
    assert!(abilities.begin(ID, &fine).is_err());
    assert!(abilities.download(ID, &fine, || false, || {}).is_err());
    abilities.remove(ID).unwrap();
    assert!(abilities.list(&fine).is_empty());

    // An older PR3 opened again does not put its older version back over a newer one.
    fetch(&data.open(&server, Some(manifest(2, "Only read."))));
    let older = data.open(&server, Some(manifest(1, text)));
    assert_eq!(card(&older).offered, None);
    assert!(older.download(ID, &fine, || false, || {}).is_err());
}

#[test]
fn a_device_or_a_pr3_that_cannot_run_it_says_so_before_the_download() {
    let text = "Check every sum.";
    let (data, server) = (Data::new(), serve(&[text]));
    let mut big = manifest(1, text);
    big.needs = Needs {
        device: Kind::Desktop,
        memory_gb: 32.0,
    };
    let gb = |n: u64| Some(n * 1024 * 1024 * 1024);
    for (device, why) in [
        (
            Device::Mobile { memory: gb(64) },
            Some("only on a computer"),
        ),
        (Device::Desktop { memory: gb(16) }, Some("32 GB of memory")),
        (Device::Desktop { memory: gb(32) }, None),
        (Device::Desktop { memory: None }, None),
    ] {
        assert_eq!(
            big.unfit(device).map(|w| w.contains(why.unwrap())),
            why.map(|_| true)
        );
    }
    // What runs programs waits for a box on the other systems.
    big.needs.device = Kind::Mac;
    let here = big.unfit(Device::Desktop { memory: gb(64) });
    assert_eq!(here.is_none(), cfg!(target_os = "macos"), "{here:?}");
    assert!(big.unfit(Device::Mobile { memory: gb(64) }).is_some());
    let abilities = data.open(&server, Some(manifest(1, text)));
    let no_tool = |_: &Manifest, _: Permissions| Some("No such tool.".to_string());
    let refused = abilities.download(ID, &no_tool, || false, || {});
    assert_eq!(refused.unwrap_err(), "No such tool.");
    assert_eq!(
        abilities.list(&no_tool)[0].problem.as_deref(),
        Some("No such tool.")
    );
    assert!(server.asked.lock().unwrap().is_empty());
}

#[test]
fn an_id_from_the_screen_cannot_leave_the_ability_folder() {
    let (data, server) = (Data::new(), serve(&[]));
    let abilities = data.open(&server, None);
    let long = "a".repeat(33);
    for id in [
        "", "..", "../model", "/etc", "a/b", "a\\b", "Sums", "1a", &long,
    ] {
        assert!(abilities.remove(id).is_err(), "{id}");
        assert!(abilities.begin(id, &fine).is_err(), "{id}");
        assert!(abilities.download(id, &fine, || false, || {}).is_err());
    }
    data.assert_base_untouched();
}

#[test]
fn only_a_complete_manifest_within_the_limits_is_accepted() {
    let good = || manifest(1, "Check every sum.");
    good().check(ID).unwrap();
    let room = Limits {
        context: 32_768,
        answer: 8_192,
        thinking: 8_192,
        rounds: 64,
        calls: 256,
    };
    let mut roomy = good();
    roomy.limits = Some(room);
    roomy.check(ID).unwrap();
    assert_eq!(room.core().max_tool_rounds, 64);

    type Change = fn(&mut Manifest);
    let changes: [(&str, Change); 22] = [
        ("name", |m| m.name = " ".into()),
        ("name", |m| m.name = "a\nb".into()),
        ("line", |m| m.about = "x".repeat(201)),
        ("version", |m| m.version = 0),
        ("memory", |m| m.needs.memory_gb = -1.0),
        ("memory", |m| m.needs.memory_gb = f64::NAN),
        ("mail.send", |m| m.permissions = vec!["mail.send".into()]),
        ("tools", |m| m.tools.clear()),
        ("check", |m| m.check = "read_file".into()),
        ("guide", |m| m.guide.revision = "main".into()),
        ("guide", |m| {
            m.guide.revision = "../../../evil/repo/main".into()
        }),
        ("guide", |m| m.guide.file = "../README.md".into()),
        ("guide", |m| m.guide.file = "a/b.md".into()),
        ("guide", |m| m.guide.file = "run.sh".into()),
        ("guide", |m| m.guide.file = ".md".into()),
        ("guide", |m| m.guide.file = "a?b.md".into()),
        ("guide", |m| m.guide.sha256.truncate(63)),
        ("guide", |m| m.guide.size = MAX_GUIDE_BYTES + 1),
        ("guide", |m| m.guide.size = 0),
        ("limits", |m| m.limits.as_mut().unwrap().rounds = 65),
        ("limits", |m| m.limits.as_mut().unwrap().calls = 257),
        ("limits", |m| m.limits.as_mut().unwrap().answer = 8_193),
    ];
    for (what, change) in changes {
        let mut bad = roomy.clone();
        change(&mut bad);
        let why = bad.check(ID).expect_err(what);
        assert!(why.contains(what), "{what}: {why}");
        assert!(why.starts_with("[ability.sums]"), "{why}");
    }
    assert!(good().check("Sums").is_err());
}

/// The form RFC-004 describes, as config/pr3.toml holds it. No field can name another
/// place to download from.
#[test]
fn a_manifest_reads_from_the_configuration_and_unknown_fields_are_refused() {
    let table = format!(
        r#"
[ability.sums]
name = "Sums"
about = "Works sums out and checks them."
version = 1
needs = {{ device = "desktop", memory_gb = 48 }}
permissions = ["workspace.read", "program.run"]
tools = ["calculate", "check_sum"]
check = "check_sum"
limits = {{ context = 65536, answer = 8192, thinking = 8192, rounds = 30, calls = 100 }}
guide = {{ revision = "{REVISION}", file = "sums.md", sha256 = "{}", size = 16 }}
"#,
        "0".repeat(64)
    );
    let built_in = include_str!("../../../../../config/pr3.toml");
    let read = |extra: &str| crate::config::Config::parse(&format!("{built_in}\n{table}{extra}"));
    let config = read("").unwrap();
    let sums = &config.ability.unwrap()[ID];
    assert_eq!(sums.needs.device, Kind::Desktop);
    assert_eq!(
        sums.guide.url(HOME),
        format!("https://raw.githubusercontent.com/PooyaEimandar/PR3/{REVISION}/ability/sums.md")
    );
    assert_eq!(
        serde_json::from_str::<Manifest>(&serde_json::to_string(sums).unwrap()).unwrap(),
        *sums
    );
    for extra in [
        "repo = \"someone/else\"",
        "url = \"https://example.org\"",
        "model = \"x\"",
    ] {
        assert!(read(extra).is_err(), "{extra}");
    }
    let unknown = table.replace("program.run", "network");
    let refused = crate::config::Config::parse(&format!("{built_in}\n{unknown}")).unwrap_err();
    assert!(refused.contains("network"), "{refused}");
}

/// The place guides come from, with PR3's own client: a file of this repository at a fixed
/// commit, from the middle on.
/// cargo test -p pr3-app --lib a_real_guide_can_be_resumed -- --ignored --nocapture
#[test]
#[ignore = "needs the network"]
fn a_real_guide_can_be_resumed() {
    let revision = "9ffb7c6";
    let agent = models::agent();
    let get = |from: usize| {
        let mut response = agent
            .get(format!("{HOME}/{revision}/config/pr3.toml"))
            .header("Range", format!("bytes={from}-"))
            .call()
            .unwrap();
        let range = response.headers().get("content-range").cloned();
        (
            response.status().as_u16(),
            range.map(|r| r.to_str().unwrap().to_string()),
            response.body_mut().read_to_string().unwrap(),
        )
    };
    let (_, _, whole) = get(0);
    let (status, range, rest) = get(100);
    println!(
        "{status} {range:?}, {} of {} bytes",
        rest.len(),
        whole.len()
    );
    assert_eq!(status, 206);
    assert!(range.unwrap().starts_with("bytes 100-"));
    assert_eq!(whole[100..], rest);
}
