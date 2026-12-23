use super::*;
use std::cell::RefCell;

const ID: &str = "0123456789abcdef01234567";

struct Still;
impl Clock for Still {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH
    }
    fn sleep(&self, _: Duration) {}
}

/// What the server does with one file tab.
enum Answer {
    Bytes(Vec<u8>),
    Status(u16),
    /// The connection ends after these bytes.
    Cut(Vec<u8>),
}

struct Server {
    tabs: Vec<Value>,
    answers: Vec<Answer>,
    downloads: Vec<String>,
}
impl Server {
    /// One file tab per name, with ids 0, 1, 2, and so on.
    fn new(files: Vec<(&str, Answer)>) -> Self {
        let tabs = files
            .iter()
            .enumerate()
            .map(|(n, (name, _))| json!({"id": tab_id(n), "name": name, "elementType": "BLOB"}))
            .collect();
        Self {
            tabs,
            answers: files.into_iter().map(|(_, answer)| answer).collect(),
            downloads: Vec::new(),
        }
    }
}
impl Transport for Server {
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let id = path
            .strip_prefix(&format!("/blobelements/d/{ID}/w/{ID}/e/"))
            .unwrap_or_else(|| panic!("unexpected download {path}"));
        self.downloads.push(id.into());
        let n = usize::from_str_radix(id, 16).unwrap();
        let status = match &self.answers[n] {
            Answer::Bytes(bytes) => {
                std::io::Write::write_all(output, bytes).unwrap();
                200
            }
            Answer::Status(status) => *status,
            Answer::Cut(bytes) => {
                std::io::Write::write_all(output, bytes).unwrap();
                return Err("Onshape sent 3 of 9 bytes, so the file was not saved.".into());
            }
        };
        Ok(reply(status, String::new()))
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let text = if path == "/users/sessioninfo" {
            "{}".into()
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"}).to_string()
        } else if path.ends_with("/elements") {
            Value::Array(self.tabs.clone()).to_string()
        } else if path == format!("/documents/{ID}") {
            json!({"name": "Document"}).to_string()
        } else {
            panic!("unexpected request {path}");
        };
        Ok(reply(200, text))
    }
}
fn reply(status: u16, text: String) -> Response {
    Response {
        status,
        text,
        retry_after: None,
        remaining: None,
    }
}
fn tab_id(n: usize) -> String {
    format!("{n:024x}")
}
fn link() -> String {
    format!("https://cad.onshape.com/documents/{ID}/w/{ID}")
}
fn options(out: &Path) -> Options {
    let mut opts = Options::new(out.join("profile"), out.to_owned());
    opts.state_file = Some(out.join("state.json"));
    opts.min_interval = Duration::ZERO;
    opts
}
fn run(links: &[String], opts: &Options, server: &mut Server) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let summary = export_with_transport(
        links,
        opts,
        &|event| events.borrow_mut().push(event),
        Arc::new(AtomicBool::new(false)),
        server,
        &Still,
    )
    .unwrap();
    (summary, events.into_inner())
}
/// The names of the saved files, without this app's own bookkeeping.
fn saved_names(out: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(out)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| {
            ![
                "index.html",
                "lifeboat-onshape.log",
                FAILED_LIST,
                "state.json",
                "state.json.limits",
                "state.json.lock",
                "state.json.names",
                "state.json.recent",
            ]
            .contains(&name.as_str())
        })
        .collect();
    names.sort();
    names
}

#[test]
fn files_keep_their_names_and_bytes_and_are_skipped_next_time() {
    let out = tests::dir();
    let binary = vec![0, 0xff, 0xfe, b'\r', b'\n', 0x80, 0];
    for save_step in [true, false] {
        let mut server = Server::new(vec![
            ("manual.pdf", Answer::Bytes(binary.clone())),
            ("Manual.PDF", Answer::Bytes(b"second".to_vec())),
            ("a/b.png", Answer::Bytes(b"image".to_vec())),
            ("notes", Answer::Bytes(b"plain".to_vec())),
            ("bracket.STEP", Answer::Bytes(b"not checked".to_vec())),
        ]);
        let mut opts = options(&out);
        opts.save_step = save_step;
        let (summary, events) = run(&[link()], &opts, &mut server);
        assert_eq!((summary.saved, summary.failed), (5, 0));
        assert!(summary.not_saved.is_empty());
        let saved = events
            .iter()
            .filter(|e| matches!(e, Event::Saved { .. }))
            .count();
        assert_eq!(saved, 5);
        assert_eq!(
            saved_names(&out),
            [
                "Manual (2).PDF",
                "a_b.png",
                "bracket.STEP",
                "manual.pdf",
                "notes"
            ]
        );
        assert_eq!(std::fs::read(out.join("manual.pdf")).unwrap(), binary);
        assert_eq!(
            std::fs::read(out.join("Manual (2).PDF")).unwrap(),
            b"second"
        );
        // STEP output on also checks saved items for a missing STEP file: not for these.
        server.downloads.clear();
        for step in [true, false] {
            opts.save_step = step;
            let (summary, _) = run(&[link()], &opts, &mut server);
            assert_eq!((summary.saved, summary.skipped, summary.failed), (0, 5, 0));
        }
        assert!(server.downloads.is_empty());
        let log = std::fs::read_to_string(out.join("lifeboat-onshape.log")).unwrap();
        assert!(log.contains("\tsaved\t7\t"));
        assert!(!log.contains("anual"));
        std::fs::remove_dir_all(&out).unwrap();
        std::fs::create_dir(&out).unwrap();
    }
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn an_empty_file_is_saved_once_and_reported() {
    let out = tests::dir();
    let opts = options(&out);
    let mut server = Server::new(vec![("empty.txt", Answer::Bytes(Vec::new()))]);
    let (summary, events) = run(&[link()], &opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert_eq!(std::fs::metadata(out.join("empty.txt")).unwrap().len(), 0);
    assert!(events.iter().any(
        |e| matches!(e, Event::Step { text } if text.starts_with("empty.txt is an empty file"))
    ));
    let (summary, _) = run(&[link()], &opts, &mut server);
    assert_eq!((summary.saved, summary.skipped), (0, 1));
    assert_eq!(server.downloads.len(), 1);
    assert!(verify(&out.join("state.json")).unwrap().ok());
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn failed_downloads_leave_nothing_and_are_fetched_next_time() {
    let out = tests::dir();
    let opts = options(&out);
    let mut server = Server::new(vec![
        ("gone.pdf", Answer::Status(404)),
        ("cut.pdf", Answer::Cut(b"abc".to_vec())),
        ("good.pdf", Answer::Bytes(b"good".to_vec())),
    ]);
    let (summary, events) = run(&[link()], &opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (1, 2));
    assert!(summary.halted.is_none());
    let errors: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Error { plain } => Some(plain.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 2);
    assert!(errors[0].starts_with(fetch::NOT_FOUND));
    assert!(errors[1].contains("3 of 9 bytes"));
    // Neither a partial file nor a temporary one.
    assert_eq!(saved_names(&out), ["good.pdf"]);
    // Both are named in the window and in the local list, in order, and nowhere in the log.
    let named: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::FailedItem {
                document,
                tab,
                reason,
                link,
            } => Some([document, tab, reason, link].map(String::as_str)),
            _ => None,
        })
        .collect();
    let links = [0, 1].map(|n| format!("{}/e/{}", link(), tab_id(n)));
    assert_eq!(
        named,
        [
            ["Document", "gone.pdf", errors[0], &links[0]],
            ["Document", "cut.pdf", errors[1], &links[1]],
        ]
    );
    let list = std::fs::read_to_string(out.join(FAILED_LIST)).unwrap();
    let lines: Vec<_> = list.lines().collect();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].contains("contains the names of your documents and tabs"));
    assert_eq!(lines[1], "Document\tTab\tReason\tLink");
    assert_eq!(lines[2], named[0].join("\t"));
    assert_eq!(lines[3], named[1].join("\t"));
    let log = std::fs::read_to_string(out.join("lifeboat-onshape.log")).unwrap();
    assert!(!log.contains("Document") && !log.contains(".pdf"));

    server.downloads.clear();
    server.answers[0] = Answer::Bytes(b"back".to_vec());
    server.answers[1] = Answer::Bytes(b"abcdefghi".to_vec());
    let (summary, _) = run(&[link()], &opts, &mut server);
    assert_eq!((summary.saved, summary.skipped, summary.failed), (2, 1, 0));
    assert_eq!(server.downloads, [tab_id(0), tab_id(1)]);
    // Nothing failed this time, so no old list is left.
    assert!(!out.join(FAILED_LIST).exists());
    assert_eq!(saved_names(&out), ["cut.pdf", "gone.pdf", "good.pdf"]);
    assert_eq!(std::fs::read(out.join("cut.pdf")).unwrap(), b"abcdefghi");
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_copied_folder_goes_on_without_a_download() {
    let (first, copy) = (tests::dir(), tests::dir());
    let files = || {
        vec![
            ("part.step", Answer::Bytes(b"a step".to_vec())),
            ("manual.pdf", Answer::Bytes(b"manual".to_vec())),
        ]
    };
    let mut server = Server::new(files());
    run(&[link()], &options(&first), &mut server);
    for name in saved_names(&first)
        .iter()
        .map(String::as_str)
        .chain(["state.json"])
    {
        std::fs::copy(first.join(name), copy.join(name)).unwrap();
    }
    let kept = std::fs::read(first.join("state.json")).unwrap();
    let mut server = Server::new(files());
    let (summary, _) = run(&[link()], &options(&copy), &mut server);
    assert_eq!((summary.saved, summary.skipped, summary.failed), (0, 2, 0));
    assert!(server.downloads.is_empty());
    // The list names the files of the copy now, and nothing in the first folder changed.
    for record in resume::load(Some(&copy.join("state.json"))).unwrap().iter() {
        // Windows knows two forms of a path.
        assert!(below_folder(&record.path, &copy).is_some_and(|name| !name.contains('/')));
    }
    assert_eq!(std::fs::read(first.join("state.json")).unwrap(), kept);
    assert_eq!(saved_names(&first), ["manual.pdf", "part.step"]);
    // A file that did not come along is fetched into the copy, though the first folder has it.
    std::fs::remove_file(copy.join("manual.pdf")).unwrap();
    std::fs::write(copy.join("state.json"), &kept).unwrap();
    let (summary, _) = run(&[link()], &options(&copy), &mut server);
    assert_eq!((summary.saved, summary.skipped), (1, 1));
    assert_eq!(server.downloads.len(), 1);
    assert_eq!(std::fs::read(copy.join("manual.pdf")).unwrap(), b"manual");
    std::fs::remove_dir_all(first).unwrap();
    std::fs::remove_dir_all(copy).unwrap();
}

#[test]
fn verify_checks_size_but_never_the_contents_of_uploaded_files() {
    let out = tests::dir();
    let opts = options(&out);
    let mut server = Server::new(vec![
        ("part.step", Answer::Bytes(b"not a STEP file".to_vec())),
        ("old.onshape-bundle", Answer::Bytes(b"not a ZIP".to_vec())),
        ("manual.pdf", Answer::Bytes(b"manual".to_vec())),
    ]);
    run(&[link()], &opts, &mut server);
    let state = out.join("state.json");
    let report = verify(&state).unwrap();
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.checked, 3);
    std::fs::write(out.join("part.step"), b"short").unwrap();
    std::fs::remove_file(out.join("manual.pdf")).unwrap();
    let report = verify(&state).unwrap();
    assert_eq!((report.changed, report.missing), (1, 1));
    // Both are fetched again; the changed file is kept beside the new one.
    let (summary, _) = run(&[link()], &opts, &mut server);
    assert_eq!((summary.saved, summary.skipped), (2, 1));
    assert_eq!(std::fs::read(out.join("part.step")).unwrap(), b"short");
    assert_eq!(
        std::fs::read(out.join("part (2).step")).unwrap(),
        b"not a STEP file"
    );
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_document_with_only_other_tabs_finishes_and_counts_them() {
    let out = tests::dir();
    let mut server = Server::new(Vec::new());
    server.tabs = vec![
        json!({"id": "a", "name": "Private", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"}),
        json!({"id": "b", "name": "Private", "elementType": "DRAWING"}),
        json!({"id": "c", "name": "Private", "elementType": "VARIABLESTUDIO"}),
        json!({"id": "d", "name": "Private", "elementType": "FEATURESTUDIO"}),
        json!({"id": "e", "name": "Private", "elementType": "New;kind\t=1"}),
        json!({"id": "f", "name": "Private"}),
    ];
    // With drawings turned off, they are left out like the types this app does not save.
    let mut opts = options(&out);
    opts.save_drawings = false;
    // The same document twice counts once.
    let (summary, events) = run(&[link(), link()], &opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (0, 0));
    assert!(summary.halted.is_none());
    let expected: BTreeMap<String, usize> = [
        ("drawing".to_owned(), 2),
        ("feature_studio".to_owned(), 1),
        ("newkind1".to_owned(), 1),
        ("unknown".to_owned(), 1),
        ("variable_studio".to_owned(), 1),
    ]
    .into();
    assert_eq!(summary.not_saved, expected);
    assert!(matches!(
        events.last(),
        Some(Event::Finished { not_saved, .. }) if *not_saved == expected
    ));
    let log = std::fs::read_to_string(out.join("lifeboat-onshape.log")).unwrap();
    assert!(log.contains(
        ";not_saved=drawing:2,feature_studio:1,newkind1:1,unknown:1,variable_studio:1;finished\t"
    ));
    assert!(!log.contains("Private"));
    assert!(saved_names(&out).is_empty());
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn assemblies_left_out_without_step_output_are_counted() {
    let out = tests::dir();
    let mut server = Server::new(Vec::new());
    server.tabs = vec![json!({"id": "a", "name": "Top", "elementType": "ASSEMBLY"})];
    let mut opts = options(&out);
    opts.save_step = false;
    let (summary, _) = run(&[link()], &opts, &mut server);
    assert_eq!(
        summary.not_saved,
        BTreeMap::from([("assembly".to_owned(), 1)])
    );
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_link_to_one_file_saves_only_that_file() {
    let out = tests::dir();
    let mut server = Server::new(vec![
        ("one.pdf", Answer::Bytes(b"one".to_vec())),
        ("two.pdf", Answer::Bytes(b"two".to_vec())),
    ]);
    server
        .tabs
        .push(json!({"id": tab_id(2), "name": "Notes", "elementType": "FEATURESTUDIO"}));
    let to = |n: usize| format!("{}/e/{}", link(), tab_id(n));
    let (summary, _) = run(&[to(1)], &options(&out), &mut server);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert!(summary.not_saved.is_empty());
    assert_eq!(saved_names(&out), ["two.pdf"]);
    let (summary, _) = run(&[to(2)], &options(&out), &mut server);
    assert_eq!((summary.saved, summary.failed), (0, 1));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_file_never_takes_the_name_of_the_progress_file() {
    let out = tests::dir();
    let opts = options(&out);
    let mut server = Server::new(vec![
        ("State.json", Answer::Bytes(b"mine".to_vec())),
        ("state.json.rename", Answer::Bytes(b"mine too".to_vec())),
    ]);
    let (summary, _) = run(&[link()], &opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (2, 0));
    assert_eq!(std::fs::read(out.join("State (2).json")).unwrap(), b"mine");
    assert_eq!(
        std::fs::read(out.join("state.json (2).rename")).unwrap(),
        b"mine too"
    );
    let (summary, _) = run(&[link()], &opts, &mut server);
    assert_eq!(summary.skipped, 2);
    std::fs::remove_dir_all(out).unwrap();
}

/// The next run would take "Part.step" for the STEP file of "Part.onshape-bundle".
#[test]
fn a_file_never_takes_the_name_of_a_bundles_step_file() {
    for name in ["Part.step", "Part.step.", " part.STEP. . "] {
        let out = tests::dir();
        let mut server = Server::new(vec![
            ("Part.onshape-bundle", Answer::Bytes(b"bundle".to_vec())),
            (name, Answer::Bytes(b"file".to_vec())),
        ]);
        let (summary, _) = run(&[link()], &options(&out), &mut server);
        assert_eq!((summary.saved, summary.failed), (2, 0));
        let names = saved_names(&out);
        assert!(names.contains(&"Part.onshape-bundle".to_owned()));
        assert!(
            names
                .iter()
                .any(|saved| saved.eq_ignore_ascii_case("Part (2).step")),
            "{name:?} was saved as one of {names:?}"
        );
        std::fs::remove_dir_all(out).unwrap();
    }
}

#[test]
fn long_reserved_and_temporary_looking_names_stay_usable() {
    let out = tests::dir();
    let long = format!("{}.xlsx", "x".repeat(200));
    let mut server = Server::new(
        [long.as_str(), "CON.txt", "a.tmp-1-2", "", ".pdf"]
            .into_iter()
            .map(|name| (name, Answer::Bytes(b"x".to_vec())))
            .collect(),
    );
    let (summary, _) = run(&[link()], &options(&out), &mut server);
    assert_eq!((summary.saved, summary.failed), (5, 0));
    let mut expected = vec![
        format!("{}.xlsx", "x".repeat(80)),
        "_CON.txt".to_owned(),
        "a_tmp-1-2".to_owned(),
        "onshape".to_owned(),
        "pdf".to_owned(),
    ];
    expected.sort();
    assert_eq!(saved_names(&out), expected);
    std::fs::remove_dir_all(out).unwrap();
}
