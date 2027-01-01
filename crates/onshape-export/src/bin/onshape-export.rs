//! `--json` writes one JSON object per stdout line, tagged by `type` with snake_case
//! event names. `paused.until` is UTC in `YYYY-MM-DDTHH:MM:SSZ` format, for example
//! `{"type":"paused","until":"2026-11-29T12:00:00Z"}`.
use onshape_export::{Choice, DrawingFormats, Event, NamedVersions, Options, ShapeFormats};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
static STOP: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
extern "C" fn interrupt(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}
#[cfg(unix)]
fn install() {
    unsafe {
        extern "C" {
            fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
        }
        signal(2, interrupt);
    }
}
#[cfg(windows)]
unsafe extern "system" fn interrupt(_: u32) -> i32 {
    STOP.store(true, Ordering::Relaxed);
    1
}
#[cfg(windows)]
fn install() {
    unsafe {
        #[link(name = "Kernel32")]
        extern "system" {
            fn SetConsoleCtrlHandler(
                handler: unsafe extern "system" fn(u32) -> i32,
                add: i32,
            ) -> i32;
        }
        SetConsoleCtrlHandler(interrupt, 1);
    }
}
#[cfg(not(any(unix, windows)))]
fn install() {}
const STATE_FILE: &str = ".onshape-export-state.json";
fn profile() -> Result<PathBuf, String> {
    let home = || {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .ok_or("Pass --profile DIR when the user data folder is unavailable.".to_owned())
    };
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .ok_or("Pass --profile DIR when APPDATA is unavailable.")?
    } else if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else {
        match std::env::var_os("XDG_DATA_HOME") {
            Some(p) => PathBuf::from(p),
            None => home()?.join(".local/share"),
        }
    };
    Ok(base.join("onshape-export/profile"))
}

const HELP: &str = "Usage: onshape-export --out DIR [--profile DIR] [--keep-browser] [--sign-in-again] [--state FILE] [--json] [--no-step | --shape-formats LIST] [--no-drawings | --drawing-formats LIST] [--configurations] [--versions N|all] [--linked-documents] [--folders | --flat] [--all [--all-workspaces] [--only-documents FILE] [--company-documents] [--host NAME.onshape.com] | --links-file FILE | LINK...]
       onshape-export --verify DIR [--state FILE] [--json]
       onshape-export --history-pages DIR [--state FILE] [--json]
--verify checks the saved files in DIR against the state file (default: the app's
state file in DIR) and prints counts. Exit 0 all good, 1 problems found.
--history-pages makes the page to read each history already saved in DIR, NAME.history.html
beside NAME.onshape-bundle, without a browser or a sign-in. An export makes them by itself.
Pages that are there and up to date stay, and so do pages you changed. Exit 0 all good, 1 some
pages were not made.
FILE contains one Onshape document link per line; blank lines are ignored.
--all exports every document you own on cad.onshape.com, instead of links. It prints
their number first. The workspace Onshape opens by default is saved of each document.
--all-workspaces, with --all, also saves the other workspaces (branches) of each document,
after the default ones. It costs one more request for each document, two for each other
workspace, and what all tabs of a workspace with changes of its own need.
--only-documents FILE, with --all, exports only the documents that FILE names, with a document
id or link on each line.
--company-documents, with --all, also saves the documents in that list that a company or
school owns and you can open. Ask your company first if you are not sure you may keep copies.
--host NAME.onshape.com, with --all, reads the list at your company's or school's own Onshape
address instead of cad.onshape.com. You sign in there.
A large account can take several days of Onshape's daily allowance: add --wait-for-allowance
to carry on by itself. The state file defaults to the app's in DIR.
Missing output folders are created. -- ends options before links.
--help (-h) and --version (-V) exit successfully anywhere before --.
Items that failed are listed by name in lifeboat-onshape-failed.txt in the output folder.
Exit codes: 0 done, 1 not everything was exported (a failed item, a folder that did not open),
2 invalid arguments or output folder, 3 sign-in did not complete, 4 browser not found,
5 other export error, 130 stopped (Ctrl-C, or the program reading the output closed it).
Sign-in waits until completed, the browser is closed, or Ctrl-C is pressed.
--wait-for-allowance waits for the request allowance or a lost connection, opens a closed
browser window again, and continues automatically. It also waits while the output disk is full or
not connected, and goes on by itself when the same folder can be used again.
--keep-browser leaves the browser window open at the end, and uses one that is already open.
--sign-in-again signs in with the password that this browser window has saved, once per sign-out. It is never read.
Closing it can end the sign-in, so the next export would ask for it again.
--versions N|all also saves the named versions of each document, the newest N or all: their
STEP files, drawings, studios, and uploaded files, after everything current, and before the histories.
No histories of versions are saved: they use up Onshape's slow limits.
--linked-documents also saves the tabs of other documents that your assemblies and Part Studios
use, at the revision they use, and what those use in turn. A document that you have no access to
is named on the overview page, and is not a failure.
--no-step leaves out separate STEP copies and assemblies.
--no-drawings leaves out drawing PDFs, which cost several requests each.
--folders sorts the files into folders: one for each document, with --all inside your Onshape
folders. --flat puts new files straight into DIR. Without either, DIR keeps its last choice; a new
DIR gets folders, and one with saved files stays flat. Saved files never move.
--drawing-formats pdf,dwg,dxf also saves each drawing as DWG, DXF, or both. The list always
includes pdf. Each extra format is one more translation per drawing.
--configurations also saves one STEP file for each configuration of a Part Studio or assembly,
at most 50 for each tab. Each is one more translation. They are saved as STEP only.
--shape-formats step,parasolid also saves each Part Studio and assembly as Parasolid (.x_t),
one more translation each.
--json prints library events as JSON lines. Output is intended for your own terminal.";

#[derive(Debug)]
enum Command {
    Help,
    Version,
    Verify {
        out: PathBuf,
        state: Option<PathBuf>,
        json: bool,
    },
    HistoryPages {
        out: PathBuf,
        state: Option<PathBuf>,
        json: bool,
    },
    Export {
        out: PathBuf,
        profile: Option<PathBuf>,
        /// The browser window stays open, and one that is open is used.
        keep_browser: bool,
        sign_in_again: bool,
        state: Option<PathBuf>,
        json: bool,
        save_step: bool,
        save_drawings: bool,
        drawing_formats: DrawingFormats,
        configurations: bool,
        shape_formats: ShapeFormats,
        wait_for_allowance: bool,
        /// Every document the account owns; `links` is then empty.
        all: bool,
        /// With `all`: also the workspaces beside the default one of each document.
        all_workspaces: bool,
        /// With `all`: only these documents, by id.
        only: Option<BTreeSet<String>>,
        /// `--folders` or `--flat`; without one, the output folder decides.
        folders: Option<bool>,
        /// With `all`: also the documents a company or school owns.
        company_documents: bool,
        /// Also the tabs of other documents that saved designs use.
        linked_documents: bool,
        /// With `all`: the Onshape address of the list, when it is not cad.onshape.com.
        host: Option<String>,
        named_versions: NamedVersions,
        links: Vec<String>,
    },
}
fn validate_lines(input: &str, links: &mut Vec<String>) -> Result<(), String> {
    for (n, line) in input
        .strip_prefix('\u{feff}')
        .unwrap_or(input)
        .lines()
        .enumerate()
    {
        if line.trim().is_empty() {
            continue;
        }
        if onshape_export::parse_link(line).is_none() {
            return Err(format!("Invalid Onshape document link on line {}.", n + 1));
        }
        links.push(line.trim().to_owned());
    }
    Ok(())
}
// Reject unsupported encodings before parsing, without echoing file contents.
fn links_file_text(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|error| {
        let line = bytes[..error.valid_up_to()]
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
            + 1;
        format!("Invalid text encoding on line {line}. Save the links file as UTF-8.")
    })
}
/// Makes a path from the command line a full path without touching the disk; a path that is
/// already full comes back unchanged. An empty value is an argument error.
fn full_path(value: String, option: &str) -> Result<PathBuf, String> {
    if value.is_empty() {
        return Err(format!("{option} needs a path."));
    }
    std::path::absolute(&value).map_err(|_| format!("{option} needs a usable path."))
}
fn parse_args(args: impl Iterator<Item = String>) -> Result<Command, String> {
    let (mut out, mut profile, mut state, mut file) = (None, None, None, None);
    let (mut verify, mut history_pages) = (None, None);
    let mut only_file = None;
    let mut wait_for_allowance = false;
    let mut keep_browser = false;
    let mut sign_in_again = false;
    let mut all = false;
    let mut all_workspaces = false;
    let mut company_documents = false;
    let mut linked_documents = false;
    let mut host = None;
    let (mut json, mut save_step, mut links) = (false, true, Vec::new());
    let mut save_drawings = true;
    let mut folders = None;
    let mut drawing_formats = None;
    let mut configurations = false;
    let mut shape_formats = None;
    let mut named_versions = NamedVersions::None;
    let args: Vec<_> = args.collect();
    for arg in args.iter().take_while(|arg| arg.as_str() != "--") {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            _ => {}
        }
    }
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--" => {
                links.extend(args);
                break;
            }
            "--out" | "--profile" | "--state" | "--links-file" | "--verify" | "--history-pages"
            | "--only-documents" => {
                let value = args
                    .next()
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| format!("{a} needs a path."))?;
                let slot = match a.as_str() {
                    "--out" => &mut out,
                    "--profile" => &mut profile,
                    "--state" => &mut state,
                    "--verify" => &mut verify,
                    "--history-pages" => &mut history_pages,
                    "--only-documents" => &mut only_file,
                    _ => &mut file,
                };
                if slot.replace(full_path(value, &a)?).is_some() {
                    return Err(format!("Pass {a} only once."));
                }
            }
            "--drawing-formats" => {
                let list = args
                    .next()
                    .filter(|v| !v.starts_with('-'))
                    .ok_or("--drawing-formats needs a list, such as pdf,dwg.")?;
                if drawing_formats
                    .replace(DrawingFormats::parse(&list)?)
                    .is_some()
                {
                    return Err("Pass --drawing-formats only once.".into());
                }
            }
            "--shape-formats" => {
                let list = args
                    .next()
                    .filter(|v| !v.starts_with('-'))
                    .ok_or("--shape-formats needs a list, such as step,parasolid.")?;
                if shape_formats.replace(ShapeFormats::parse(&list)?).is_some() {
                    return Err("Pass --shape-formats only once.".into());
                }
            }
            "--versions" if named_versions != NamedVersions::None => {
                return Err("Pass --versions only once.".into())
            }
            "--versions" => {
                named_versions = args
                    .next()
                    .and_then(|value| NamedVersions::parse(&value))
                    .ok_or("--versions needs a number from 1, or all.")?;
            }
            "--wait-for-allowance" => wait_for_allowance = true,
            "--keep-browser" if keep_browser => return Err("Pass --keep-browser only once.".into()),
            "--keep-browser" => keep_browser = true,
            "--sign-in-again" => sign_in_again = true,
            "--all" if all => return Err("Pass --all only once.".into()),
            "--all" => all = true,
            "--all-workspaces" if all_workspaces => {
                return Err("Pass --all-workspaces only once.".into())
            }
            "--all-workspaces" => all_workspaces = true,
            "--company-documents" if company_documents => {
                return Err("Pass --company-documents only once.".into())
            }
            "--company-documents" => company_documents = true,
            "--linked-documents" if linked_documents => {
                return Err("Pass --linked-documents only once.".into())
            }
            "--linked-documents" => linked_documents = true,
            "--host" => {
                let value = args
                    .next()
                    .and_then(|v| onshape_export::valid_host(&v))
                    .ok_or("Use --host NAME.onshape.com.")?;
                if host.replace(value).is_some() {
                    return Err("Pass --host only once.".into());
                }
            }
            "--json" if json => return Err("Pass --json only once.".into()),
            "--json" => json = true,
            "--no-step" if !save_step => return Err("Pass --no-step only once.".into()),
            "--no-step" => save_step = false,
            "--no-drawings" if !save_drawings => return Err("Pass --no-drawings only once.".into()),
            "--no-drawings" => save_drawings = false,
            "--configurations" if configurations => {
                return Err("Pass --configurations only once.".into())
            }
            "--configurations" => configurations = true,
            "--folders" | "--flat" if folders.is_some() => {
                return Err("Pass --folders or --flat only once.".into())
            }
            "--folders" => folders = Some(true),
            "--flat" => folders = Some(false),
            _ if a.starts_with('-') => return Err(format!("Unknown option: {a:?}. Use --help.")),
            _ => links.push(a),
        }
    }
    if verify.is_some() || history_pages.is_some() {
        let more = out.is_some()
            || profile.is_some()
            || file.is_some()
            || !links.is_empty()
            || !save_step
            || !save_drawings
            || drawing_formats.is_some()
            || configurations
            || shape_formats.is_some()
            || wait_for_allowance
            || keep_browser
            || sign_in_again
            || all
            || all_workspaces
            || only_file.is_some()
            || folders.is_some()
            || company_documents
            || linked_documents
            || host.is_some()
            || named_versions != NamedVersions::None;
        return match (verify, history_pages) {
            (Some(out), None) if !more => Ok(Command::Verify { out, state, json }),
            (None, Some(out)) if !more => Ok(Command::HistoryPages { out, state, json }),
            (Some(_), _) => Err("Use --verify DIR only with --state FILE and --json.".into()),
            _ => Err("Use --history-pages DIR only with --state FILE and --json.".into()),
        };
    }
    if drawing_formats.is_some() && !save_drawings {
        return Err("Use either --no-drawings or --drawing-formats.".into());
    }
    if configurations && !save_step {
        return Err("Use either --no-step or --configurations.".into());
    }
    if shape_formats.is_some() && !save_step {
        return Err("Use either --no-step or --shape-formats.".into());
    }
    let out = out.ok_or("Use --out DIR to choose where to save the files.")?;
    if all && (file.is_some() || !links.is_empty()) {
        return Err("Use either --all or document links.".into());
    }
    if all_workspaces && !all {
        return Err("Use --all-workspaces only with --all. A link names its workspace.".into());
    }
    if only_file.is_some() && !all {
        return Err("Use --only-documents only with --all.".into());
    }
    let only = match only_file {
        Some(file) => Some(only_documents(&file)?),
        None => None,
    };
    if company_documents && !all {
        return Err("Use --company-documents only with --all. A link names its document.".into());
    }
    if host.is_some() && !all {
        return Err("Use --host only with --all. A link names its address.".into());
    }
    if let Some(file) = file {
        if !links.is_empty() {
            return Err("Use either --links-file or command-line links.".into());
        }
        let input =
            std::fs::read(file).map_err(|_| "Use --links-file with a readable text file.")?;
        validate_lines(links_file_text(&input)?, &mut links)?;
    } else {
        let mut validated = Vec::new();
        validate_lines(&links.join("\n"), &mut validated)?;
        links = validated;
    }
    if links.is_empty() && !all {
        return Err("Provide at least one Onshape document link.".into());
    }
    // A run this long is meant to be repeated, and without a state file every repeat would
    // export all assemblies again. Links keep having no default.
    if all && state.is_none() {
        state = Some(out.join(STATE_FILE));
    }
    Ok(Command::Export {
        out,
        profile,
        keep_browser,
        sign_in_again,
        state,
        json,
        save_step,
        save_drawings,
        drawing_formats: drawing_formats.unwrap_or_default(),
        configurations,
        shape_formats: shape_formats.unwrap_or_default(),
        wait_for_allowance,
        all,
        all_workspaces,
        only,
        folders,
        company_documents,
        linked_documents,
        host,
        named_versions,
        links,
    })
}
/// The documents of an --only-documents file: a document id or a link on each line.
fn only_documents(file: &std::path::Path) -> Result<BTreeSet<String>, String> {
    let input = std::fs::read(file)
        .map_err(|_| "Use --only-documents with a readable text file.".to_owned())?;
    let text = links_file_text(&input)?;
    let mut ids = BTreeSet::new();
    for (n, line) in text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .enumerate()
    {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let id = if line.len() == 24 && line.bytes().all(|c| c.is_ascii_hexdigit()) {
            line.to_owned()
        } else {
            onshape_export::parse_link(line)
                .ok_or_else(|| format!("Invalid document id or link on line {}.", n + 1))?
                .document_id
        };
        ids.insert(id.to_ascii_lowercase());
    }
    if ids.is_empty() {
        return Err("The --only-documents file names no document.".into());
    }
    Ok(ids)
}
fn prepare_output(out: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(out)
        .map_err(|_| "Choose a writable folder with --out DIR, not a file.".into())
}
/// The arguments of `--check-account OUT`, a command for maintainers: see `docs/account-check.md`.
/// The help leaves it out. None: another command.
fn check_account_args(args: &[String]) -> Result<Option<(Options, bool)>, String> {
    const USE: &str = "Use --check-account DIR only with --with-history, --keep-browser, --profile DIR, --state FILE, and --host NAME.onshape.com.";
    let mut before_links = args.iter().take_while(|arg| arg.as_str() != "--");
    if !before_links.any(|arg| arg == "--check-account") {
        return Ok(None);
    }
    let (mut out, mut profile_dir, mut state, mut host) = (None, None, None, None);
    let (mut with_history, mut keep_browser) = (false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let slot = match arg.as_str() {
            "--with-history" if !with_history => {
                with_history = true;
                continue;
            }
            "--keep-browser" if !keep_browser => {
                keep_browser = true;
                continue;
            }
            "--check-account" => &mut out,
            "--profile" => &mut profile_dir,
            "--state" => &mut state,
            "--host" => {
                let name = args
                    .next()
                    .and_then(|name| onshape_export::valid_host(name));
                if host.replace(name.ok_or(USE)?).is_some() {
                    return Err(USE.into());
                }
                continue;
            }
            _ => return Err(USE.into()),
        };
        let value = args.next().filter(|value| !value.starts_with('-'));
        let path = full_path(value.ok_or(USE)?.clone(), arg)?;
        if slot.replace(path).is_some() {
            return Err(USE.into());
        }
    }
    let out = out.ok_or(USE)?;
    let profile_dir = profile_dir.map_or_else(profile, Ok)?;
    let state = state.unwrap_or_else(|| out.join(STATE_FILE));
    let mut opts = Options::new(profile_dir, out);
    opts.state_file = Some(state);
    opts.host = host;
    opts.keep_browser_open = keep_browser;
    Ok(Some((opts, with_history)))
}
/// 0 when everything that is there is as expected, 130 when it was stopped, 1 otherwise.
fn check_account(opts: &Options, with_history: bool) -> i32 {
    install();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    // It ends with the program.
    std::thread::spawn(move || loop {
        if STOP.load(Ordering::Relaxed) {
            flag.store(true, Ordering::Relaxed);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    });
    let output_failed = std::cell::Cell::new(false);
    let say = |line: &str| {
        if write_line(&mut io::stdout().lock(), line).is_err() {
            output_failed.set(true);
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let result = onshape_export::check_account(opts, with_history, &say, cancel.clone());
    if STOP.load(Ordering::Relaxed) {
        return 130;
    }
    if let Err(error) = &result {
        let _ = write_line(&mut io::stderr().lock(), error);
    }
    i32::from(output_failed.get() || result != Ok(true))
}
fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn plain_event(e: &Event) -> String {
    match e {
        Event::Step { text } => text.clone(),
        // The total is unknown until every document was looked at.
        Event::Progress { n, total: 0 } => format!("{n} tabs done"),
        Event::Progress { n, total } => format!("{n}/{total} tabs done"),
        Event::Request { count } => format!("Request {count}"),
        Event::Allowance { remaining, .. } => {
            format!("Onshape requests of this kind left for now: {remaining}")
        }
        Event::SignInNeeded => "Sign in to Onshape in the browser window.".into(),
        Event::Listed {
            documents,
            company,
            not_owned,
            trashed,
            folders,
            folders_not_opened,
            ..
        } => {
            let own = documents.saturating_sub(company.unwrap_or(0));
            let mut text = format!("Documents you own: {own}.");
            if let Some(company) = company {
                text.push_str(&format!(" Documents a company or school owns: {company}."));
            }
            for (count, what) in [
                (not_owned, "owned by another account"),
                (trashed, "in the trash"),
            ] {
                if *count > 0 {
                    text.push_str(&format!(" Left out, {what}: {count}."));
                }
            }
            let read = folders.saturating_sub(*folders_not_opened);
            if read > 0 {
                text.push_str(&format!(" Folders read: {read}."));
            }
            if *folders_not_opened > 0 {
                text.push_str(&format!(
                    " Folders that could not be opened: {folders_not_opened}. Documents in them may be missing."
                ));
            }
            text
        }
        Event::Paused { until } => format!("Paused until {until}"),
        // For a window, or inside the export only: never printed.
        Event::Overview(_)
        | Event::Now(_)
        | Event::Idle(_)
        | Event::Held { .. }
        | Event::BrowserOpened
        | Event::Limits(_)
        | Event::Waiting { .. }
        | Event::LongBreak => String::new(),
        Event::Saved { path } => format!("Saved {}", path.display()),
        Event::Checked {
            checked,
            not_right,
            not_repaired,
        } => {
            let files = plural(*checked, "saved file");
            match (*not_right, *not_repaired) {
                (0, _) => format!("Checked {files}: all are right."),
                (wrong, 0) => format!("Checked {files}: {wrong} not right, and saved again."),
                (wrong, left) => format!(
                    "Checked {files}: {wrong} not right. Still not right after saving again: {}.",
                    plural(left, "tab")
                ),
            }
        }
        Event::NoStep { part_studio } => format!("No STEP file for {part_studio}."),
        Event::EndMark {
            document,
            tab,
            step,
            steps,
            link,
        } => format!(
            "{document}, {tab}: {}",
            onshape_export::end_mark_text(*step, *steps, onshape_export::never_changes(link))
        ),
        Event::Error { plain } => plain.clone(),
        // The reason follows in the error.
        Event::FailedItem { document, tab, .. } if tab.is_empty() => {
            format!("Not saved: {document}.")
        }
        Event::FailedItem { document, tab, .. } => format!("Not saved: {document}, {tab}."),
        Event::Finished {
            saved,
            failed,
            stopped,
            folders_not_opened,
            not_saved,
            empty_tabs,
            same_shape_tabs,
            linked_documents,
            configurations,
            ..
        } => {
            let mut line = format!("Finished: {saved} saved, {failed} failed, stopped: {stopped}");
            if *folders_not_opened > 0 {
                line += &format!(", folders not opened: {folders_not_opened}");
            }
            if !not_saved.is_empty() {
                line += &format!(", not saved: {}", onshape_export::not_saved_text(not_saved));
            }
            if *empty_tabs > 0 {
                line += &format!(", {}", onshape_export::empty_tabs_text(*empty_tabs));
            }
            if *same_shape_tabs > 0 {
                line += &format!(", tabs without their configurations: {same_shape_tabs}");
            }
            // Each note is a sentence, or more, with its period.
            let linked = linked_documents
                .as_ref()
                .map(|linked| format!("{}.", onshape_export::linked_documents_text(linked)));
            let more = configurations
                .as_ref()
                .map(onshape_export::more_configurations_text);
            for (n, note) in linked.into_iter().chain(more).enumerate() {
                line += if n == 0 { ". " } else { " " };
                line += &note;
            }
            line
        }
    }
}
fn exit_code(
    failed: bool,
    stopped: bool,
    sign_in: bool,
    browser_missing: bool,
    error: bool,
) -> i32 {
    if stopped {
        130
    } else if browser_missing {
        4
    } else if sign_in {
        3
    } else if error {
        5
    } else if failed {
        1
    } else {
        0
    }
}
/// A halt (daily allowance, refusals, disk) leaves items unexported, and documents in a folder that
/// could not be opened are not even counted: not a success.
fn incomplete(summary: &onshape_export::Summary) -> bool {
    summary.failed > 0 || summary.halted.is_some() || summary.folders_not_opened > 0
}
fn write_line(writer: &mut impl Write, line: &str) -> io::Result<()> {
    writeln!(writer, "{line}")
}

// Keep the library's event schema unchanged for app consumers.
fn error_line(reason: &str, message: &str) -> String {
    serde_json::json!({"type": "error", "reason": reason, "message": message}).to_string()
}

fn json_event(event: &Event) -> String {
    match event {
        // `plain` stays for existing readers; `reason` and `message` match the CLI's own errors.
        Event::Error { plain } => serde_json::json!({
            "type": "error", "plain": plain, "reason": "export_error", "message": plain,
        })
        .to_string(),
        _ => serde_json::json!(event).to_string(),
    }
}

fn finished_line(event: &Event, code: i32) -> String {
    let mut value = serde_json::json!(event);
    value["exit_code"] = code.into();
    value.to_string()
}

struct CliError {
    reason: &'static str,
    message: String,
}
impl CliError {
    fn new(reason: &'static str, message: String) -> Self {
        Self { reason, message }
    }
}

fn run(terminal: &std::cell::RefCell<Option<Event>>) -> Result<i32, CliError> {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string().map_err(|_| {
                CliError::new(
                    "invalid_arguments",
                    "Use valid Unicode paths and links. See --help.".into(),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let check = check_account_args(&args).map_err(|e| CliError::new("invalid_arguments", e))?;
    if let Some((opts, with_history)) = check {
        return Ok(check_account(&opts, with_history));
    }
    let command =
        parse_args(args.into_iter()).map_err(|e| CliError::new("invalid_arguments", e))?;
    let command = match command {
        Command::Verify { out, state, json } => return verify_folder(&out, state, json),
        Command::HistoryPages { out, state, json } => {
            return make_history_pages(&out, state, json);
        }
        other => other,
    };
    let Command::Export {
        out,
        profile: prof,
        keep_browser,
        sign_in_again,
        state,
        json,
        save_step,
        save_drawings,
        drawing_formats,
        configurations,
        shape_formats,
        wait_for_allowance,
        all,
        all_workspaces,
        only,
        folders,
        company_documents,
        linked_documents,
        host,
        named_versions,
        links,
    } = command
    else {
        let line = match command {
            Command::Help => HELP.to_owned(),
            Command::Version => format!("onshape-export {}", env!("CARGO_PKG_VERSION")),
            _ => unreachable!(),
        };
        let _ = write_line(&mut io::stdout().lock(), &line);
        return Ok(0);
    };
    prepare_output(&out).map_err(|e| CliError::new("output_unwritable", e))?;
    let mut opts = Options::new(
        prof.map(Ok)
            .unwrap_or_else(profile)
            .map_err(|e| CliError::new("profile_unavailable", e))?,
        out,
    );
    opts.state_file = state;
    opts.save_step = save_step;
    opts.assembly_definitions = true;
    opts.part_properties = true;
    opts.save_drawings = save_drawings;
    opts.drawing_formats = drawing_formats;
    opts.configurations = configurations;
    opts.shape_formats = shape_formats;
    opts.all_workspaces = all_workspaces;
    opts.document_info = true;
    opts.documents = Choice {
        only,
        ..Choice::default()
    };
    opts.folders = folders.into();
    opts.company_documents = company_documents;
    opts.linked_documents = linked_documents;
    opts.host = host;
    opts.named_versions = named_versions;
    opts.wait_for_allowance = wait_for_allowance;
    opts.keep_browser_open = keep_browser;
    opts.saved_sign_in = sign_in_again;
    // An export that ends at the limit would leave the first documents without their histories.
    opts.shapes_first = all && wait_for_allowance;
    let cancel = Arc::new(AtomicBool::new(false));
    install();
    let flag = cancel.clone();
    let finished = Arc::new(AtomicBool::new(false));
    let done = finished.clone();
    let watcher = std::thread::spawn(move || {
        while !done.load(Ordering::Relaxed) {
            if STOP.load(Ordering::Relaxed) {
                flag.store(true, Ordering::Relaxed);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
    let sign_in = std::cell::Cell::new(false);
    let output_error = std::cell::Cell::new(None);
    let output_cancel = cancel.clone();
    let on_event = |e: Event| {
        // Snapshots for a window; the other events say the same line by line.
        if matches!(&e, Event::Overview(_) | Event::Now(_)) {
            return;
        }
        match &e {
            Event::SignInNeeded => sign_in.set(true),
            Event::Progress { .. } | Event::Saved { .. } | Event::Listed { .. } => {
                sign_in.set(false)
            }
            _ => {}
        }
        if matches!(&e, Event::Finished { .. }) {
            *terminal.borrow_mut() = Some(e);
            return;
        }
        if output_error.get().is_none() {
            let line = if json {
                json_event(&e)
            } else {
                plain_event(&e)
            };
            let written = if json {
                write_line(&mut io::stdout().lock(), &line)
            } else {
                write_line(&mut io::stderr().lock(), &line)
            };
            if let Err(error) = written {
                output_error.set(Some(error.kind()));
                output_cancel.store(true, Ordering::Relaxed);
            }
        }
    };
    let result = if all {
        onshape_export::export_all(&opts, &on_event, cancel, &|_| true)
    } else {
        onshape_export::export(&links, &opts, &on_event, cancel)
    };
    finished.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    if let Some(kind) = output_error.get() {
        // The export was stopped halfway: not a success. Use stderr because stdout failed.
        if json {
            let (reason, message) = output_failure(kind);
            let _ = write_line(&mut io::stderr().lock(), &error_line(reason, message));
        }
        return Ok(if kind == io::ErrorKind::BrokenPipe {
            130
        } else {
            5
        });
    }
    let stopped = STOP.load(Ordering::Relaxed) || result.as_ref().is_ok_and(|s| s.stopped);
    // The library exposes startup failures as plain strings.
    let browser_missing = result.as_ref().err().is_some_and(|e| {
        e == "Install Google Chrome, or use Microsoft Edge, then open this app again."
    });
    let failed = result.as_ref().is_ok_and(incomplete);
    Ok(exit_code(
        failed,
        stopped,
        sign_in.get() && (failed || result.is_err()),
        browser_missing,
        result.is_err(),
    ))
}
/// Set once `--verify` or `--history-pages` has printed its own summary, so `main` adds no second
/// one.
static VERIFIED: AtomicBool = AtomicBool::new(false);

const RENAME_PENDING: &str = "A rename was interrupted. Run the export again to finish it.";
fn verify_folder(
    out: &std::path::Path,
    state: Option<PathBuf>,
    json: bool,
) -> Result<i32, CliError> {
    let state = state.unwrap_or_else(|| out.join(STATE_FILE));
    let report = onshape_export::verify_folder(out, &state)
        .map_err(|e| CliError::new("state_unreadable", e))?;
    let code = i32::from(!report.ok());
    let line = if json {
        serde_json::json!({
            "type": "finished", "checked": report.checked, "missing": report.missing,
            "changed": report.changed, "bad_bundles": report.bad_bundles,
            "bad_step": report.bad_step, "bad_pdf": report.bad_pdf,
            "bad_parasolid": report.bad_parasolid, "bad_formats": report.bad_formats,
            "rename_pending": report.rename_pending,
            "lists_unreadable": report.lists_unreadable,
            "short_histories": report.short_histories,
            "short_older_histories": report.short_older_histories,
            "exit_code": code,
        })
        .to_string()
    } else {
        format!(
            "Verified: {} checked, {} missing, {} changed, {} bad bundles, {} bad STEP, {} bad PDF, {} bad Parasolid",
            report.checked,
            report.missing,
            report.changed,
            report.bad_bundles,
            report.bad_step,
            report.bad_pdf,
            report.bad_parasolid
        )
    };
    VERIFIED.store(true, Ordering::Relaxed);
    if report.bad_formats > 0 && !json {
        let _ = write_line(
            &mut io::stderr().lock(),
            "A saved file in an additional format has a damaged header.",
        );
    }
    if report.lists_unreadable > 0 && !json {
        let _ = write_line(
            &mut io::stderr().lock(),
            "A list of saved files could not be read. Not everything could be checked.",
        );
    }
    if report.short_histories > 0 && !json {
        let _ = write_line(
            &mut io::stderr().lock(),
            &format!(
                "Histories without a picture of the design after its last step: {}. An export into this folder with this version completes those of designs that did not change since.",
                report.short_histories
            ),
        );
    }
    if report.rename_pending && !json {
        let _ = write_line(&mut io::stderr().lock(), RENAME_PENDING);
    }
    Ok(print_summary(&line, json, code))
}
/// Prints the only line of a command that does not export. The exit code is `code`, unless the
/// line cannot be written.
fn print_summary(line: &str, json: bool, code: i32) -> i32 {
    let Err(error) = write_line(&mut io::stdout().lock(), line) else {
        return code;
    };
    let (reason, message) = output_failure(error.kind());
    let line = if json {
        error_line(reason, message)
    } else {
        message.into()
    };
    let _ = write_line(&mut io::stderr().lock(), &line);
    if error.kind() == io::ErrorKind::BrokenPipe {
        130
    } else {
        5
    }
}
const OVERVIEW_WAITS: &str =
    "The overview page does not link to the new pages yet. The next export into this folder adds the links.";
fn make_history_pages(
    out: &std::path::Path,
    state: Option<PathBuf>,
    json: bool,
) -> Result<i32, CliError> {
    let state = state.unwrap_or_else(|| out.join(STATE_FILE));
    // Ctrl+C ends the command at once: a page appears whole or not at all.
    let never = AtomicBool::new(false);
    let report = onshape_export::make_history_pages(out, &state, &never, &mut |_, _| {})
        .map_err(|e| CliError::new("folder_unreadable", e))?;
    let code = i32::from(!report.not_made.is_empty() || report.folders_not_opened > 0);
    let line = if json {
        serde_json::json!({
            "type": "finished", "histories": report.histories, "made": report.made,
            "already_there": report.already_there, "kept": report.kept,
            "not_made": report.not_made, "folders_not_opened": report.folders_not_opened,
            "overview_waits": report.overview_waits, "exit_code": code,
        })
        .to_string()
    } else {
        format!(
            "History pages: {} made, {} already there, {} of your own kept, {} not made",
            report.made,
            report.already_there,
            report.kept,
            report.not_made.len()
        )
    };
    VERIFIED.store(true, Ordering::Relaxed);
    if !json {
        let mut error = io::stderr().lock();
        for history in &report.not_made {
            // A file name can hold characters that steer a terminal.
            let file: String = history
                .file
                .chars()
                .map(|c| if c.is_control() { '\u{fffd}' } else { c })
                .collect();
            let _ = write_line(&mut error, &format!("{file}: {}", history.reason));
        }
        if report.folders_not_opened > 0 {
            let folders = report.folders_not_opened;
            let text = format!("Folders that could not be opened: {folders}");
            let _ = write_line(&mut error, &text);
        }
        if report.overview_waits {
            let _ = write_line(&mut error, OVERVIEW_WAITS);
        }
    }
    Ok(print_summary(&line, json, code))
}
fn output_failure(kind: io::ErrorKind) -> (&'static str, &'static str) {
    if kind == io::ErrorKind::BrokenPipe {
        (
            "output_closed",
            "Keep the program reading the output open, then run again.",
        )
    } else {
        (
            "output_error",
            "Check where the command output is being written, then run again.",
        )
    }
}

fn main() {
    // Detect JSON before parsing so option errors also obey the requested format.
    let json = std::env::args_os().skip(1).any(|arg| arg == "--json");
    if json {
        std::panic::set_hook(Box::new(|_| {
            let _ = write_line(
                &mut io::stderr().lock(),
                &error_line(
                    "internal_error",
                    "Run the command again. If it fails again, report the problem.",
                ),
            );
        }));
    }
    let terminal = std::cell::RefCell::new(None);
    let code = match run(&terminal) {
        Ok(code) => code,
        Err(error) => {
            let line = if json {
                let action = match error.reason {
                    "invalid_arguments" => "Check the options and links with --help.",
                    "output_unwritable" => "Choose a writable output folder with --out DIR.",
                    "state_unreadable" => "Check the saved progress file with --state FILE.",
                    "folder_unreadable" => "Check the backup folder with --history-pages DIR.",
                    _ => "Choose a writable browser profile folder with --profile DIR.",
                };
                error_line(error.reason, &format!("{action} {}", error.message))
            } else {
                error.message
            };
            let _ = write_line(&mut io::stderr().lock(), &line);
            2
        }
    };
    // Help and version return success without an export summary.
    if VERIFIED.load(Ordering::Relaxed) {
        std::process::exit(code);
    }
    if (json && code != 0) || terminal.borrow().is_some() {
        let event = terminal.into_inner().unwrap_or(Event::Finished {
            saved: 0,
            failed: 0,
            skipped: 0,
            renamed: 0,
            stopped: false,
            halted: None,
            folders_not_opened: 0,
            not_saved: Default::default(),
            empty_tabs: 0,
            same_shape_tabs: 0,
            linked_documents: None,
            configurations: None,
        });
        let line = if json {
            finished_line(&event, code)
        } else {
            plain_event(&event)
        };
        if let Err(error) = write_line(&mut io::stdout().lock(), &line) {
            let (reason, message) = output_failure(error.kind());
            let line = if json {
                error_line(reason, message)
            } else {
                message.into()
            };
            let _ = write_line(&mut io::stderr().lock(), &line);
            std::process::exit(if error.kind() == io::ErrorKind::BrokenPipe {
                130
            } else {
                5
            });
        }
    }
    std::process::exit(code);
}
#[cfg(test)]
mod tests {
    use super::*;
    fn args(values: &[&str]) -> Result<Command, String> {
        parse_args(values.iter().map(|v| v.to_string()))
    }
    const LINK: &str =
        "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";
    #[test]
    fn finished_line_carries_a_failing_exit_code() {
        // Release builds abort on panic, so no exit code is caught; any failing code is carried.
        let code = 101;
        let event = Event::Finished {
            saved: 0,
            failed: 0,
            skipped: 0,
            renamed: 0,
            stopped: false,
            halted: None,
            folders_not_opened: 0,
            not_saved: Default::default(),
            empty_tabs: 0,
            same_shape_tabs: 0,
            linked_documents: None,
            configurations: None,
        };
        let mut stdout = Vec::new();
        write_line(&mut stdout, &finished_line(&event, code)).unwrap();
        let text = String::from_utf8(stdout).unwrap();
        assert_eq!(text.lines().count(), 1);
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["type"], "finished");
        assert_eq!(value["exit_code"], 101);
    }
    #[test]
    fn event_schema_matches_documentation_and_preserves_unicode() {
        let name = "部品 café 🛟\n\"quoted\"";
        let events = [
            Event::Step { text: name.into() },
            Event::Progress { n: 1, total: 2 },
            Event::Request { count: 3 },
            Event::SignInNeeded,
            Event::Listed {
                documents: 4,
                company: None,
                host: None,
                not_owned: 3,
                trashed: 2,
                folders: 1,
                folders_not_opened: 1,
            },
            Event::Paused {
                until: "2026-12-16T12:00:00Z".into(),
            },
            Event::Saved {
                path: PathBuf::from(name),
            },
            Event::NoStep {
                part_studio: name.into(),
            },
            Event::Error { plain: name.into() },
            Event::FailedItem {
                document: name.into(),
                tab: name.into(),
                reason: name.into(),
                link: LINK.into(),
            },
            Event::Finished {
                saved: 1,
                failed: 2,
                skipped: 3,
                renamed: 0,
                stopped: true,
                halted: Some("limit"),
                folders_not_opened: 1,
                not_saved: [("drawing".to_owned(), 2)].into(),
                empty_tabs: 0,
                same_shape_tabs: 0,
                linked_documents: Some(onshape_export::LinkedDocuments {
                    designs: 3,
                    documents: 2,
                    other_revision: 1,
                }),
                configurations: None,
            },
        ];
        let doc = include_str!("../../../../docs/cli.md");
        for event in events {
            let line = if matches!(&event, Event::Finished { .. }) {
                finished_line(&event, 130)
            } else {
                json_event(&event)
            };
            assert_eq!(line.lines().count(), 1);
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            let kind = value["type"].as_str().unwrap();
            let row = doc
                .lines()
                .find(|row| row.starts_with(&format!("| `{kind}` |")))
                .unwrap();
            for key in value
                .as_object()
                .unwrap()
                .keys()
                .filter(|key| *key != "type")
            {
                assert!(row.contains(&format!("`{key}`")), "{kind}: {key}");
            }
            for key in ["text", "path", "part_studio", "plain", "message"] {
                if let Some(text) = value.get(key) {
                    assert_eq!(text, name);
                }
            }
            if kind == "finished" {
                assert_eq!(value["exit_code"], 130);
                assert_eq!(value["halted"], "limit");
                assert_eq!(value["not_saved"]["drawing"], 2);
                assert_eq!(value["folders_not_opened"], 1);
                assert!(plain_event(&event).contains(
                    ", folders not opened: 1, not saved: 2 drawing tabs. 3 designs use parts"
                ));
            }
        }
    }
    #[test]
    fn error_events_keep_plain_and_add_reason() {
        let event = Event::Error {
            plain: "Could not save \"file\".\nTry again.".into(),
        };
        let line = json_event(&event);
        assert_eq!(line.lines().count(), 1);
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["reason"], "export_error");
        assert_eq!(value["message"], "Could not save \"file\".\nTry again.");
        assert_eq!(value["plain"], value["message"]);
    }
    #[test]
    fn output_and_internal_errors_have_machine_readable_messages() {
        for (reason, message) in [
            output_failure(io::ErrorKind::BrokenPipe),
            output_failure(io::ErrorKind::PermissionDenied),
            (
                "internal_error",
                "Run the command again. If it fails again, report the problem.",
            ),
        ] {
            let value: serde_json::Value =
                serde_json::from_str(&error_line(reason, message)).unwrap();
            assert_eq!(value["reason"], reason);
            assert_eq!(value["message"], message);
        }
        assert_eq!(output_failure(io::ErrorKind::BrokenPipe).0, "output_closed");
        assert_eq!(
            output_failure(io::ErrorKind::PermissionDenied).0,
            "output_error"
        );
    }
    #[test]
    fn the_account_check_is_a_command_of_its_own_and_not_in_the_help() {
        let check = |values: &[&str]| {
            let values: Vec<String> = values.iter().map(|v| v.to_string()).collect();
            check_account_args(&values)
        };
        let (opts, with_history) = check(&["--check-account", "out", "--profile", "p"])
            .unwrap()
            .unwrap();
        assert!(!with_history && opts.out_dir.ends_with("out"));
        assert!(!opts.keep_browser_open);
        assert_eq!(opts.state_file, Some(opts.out_dir.join(STATE_FILE)));
        let all = [
            "--with-history",
            "--keep-browser",
            "--host",
            "acme.onshape.com",
            "--state",
            "s",
            "--profile",
            "p",
            "--check-account",
            "out",
        ];
        let (opts, with_history) = check(&all).unwrap().unwrap();
        assert!(with_history && opts.keep_browser_open);
        assert!(opts.state_file.unwrap().ends_with("s"));
        assert_eq!(opts.host.as_deref(), Some("acme.onshape.com"));
        for bad in [
            vec!["--check-account"],
            vec!["--check-account", "--with-history"],
            vec!["--check-account", "a", "--check-account", "b"],
            vec!["--check-account", "a", "--out", "b"],
            vec!["--check-account", "a", "--json"],
            vec!["--check-account", "a", "--host", "example.com"],
            vec!["--check-account", "a", LINK],
        ] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
        assert!(check(&["--out", "out", LINK]).unwrap().is_none());
        assert!(check(&["--out", "out", "--", "--check-account"])
            .unwrap()
            .is_none());
        assert!(!HELP.contains("--check-account"));
        // Alone, it is no option of an export.
        assert!(args(&["--with-history", "--out", "out", LINK]).is_err());
    }
    #[test]
    fn verify_takes_a_folder_and_only_state_and_json() {
        assert!(matches!(
            args(&["--verify", "out", "--state", "s", "--json"]).unwrap(),
            Command::Verify {
                json: true,
                state: Some(_),
                ..
            }
        ));
        assert!(matches!(
            args(&["--verify", "out"]).unwrap(),
            Command::Verify {
                json: false,
                state: None,
                ..
            }
        ));
        for bad in [
            vec!["--verify"],
            vec!["--verify", "a", "--verify", "b"],
            vec!["--verify", "a", "--out", "b"],
            vec!["--verify", "a", "--no-step"],
            vec!["--verify", "a", "--no-drawings"],
            vec!["--verify", "a", "--drawing-formats", "pdf,dwg"],
            vec!["--verify", "a", "--configurations"],
            vec!["--verify", "a", "--profile", "p"],
            vec!["--verify", "a", LINK],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
    }
    #[test]
    fn history_pages_take_a_folder_and_only_state_and_json() {
        assert!(matches!(
            args(&["--history-pages", "out", "--state", "s", "--json"]).unwrap(),
            Command::HistoryPages {
                json: true,
                state: Some(_),
                ..
            }
        ));
        assert!(matches!(
            args(&["--history-pages", "out"]).unwrap(),
            Command::HistoryPages {
                json: false,
                state: None,
                ..
            }
        ));
        for bad in [
            vec!["--history-pages"],
            vec!["--history-pages", ""],
            vec!["--history-pages", "a", "--history-pages", "b"],
            vec!["--history-pages", "a", "--verify", "b"],
            vec!["--history-pages", "a", "--out", "b"],
            vec!["--history-pages", "a", "--all"],
            vec!["--history-pages", "a", "--no-step"],
            vec!["--history-pages", "a", "--keep-browser"],
            vec!["--history-pages", "a", "--versions", "all"],
            vec!["--history-pages", "a", LINK],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        assert!(HELP.contains("--history-pages"));
    }
    #[test]
    fn configurations_are_opt_in_and_need_step_files() {
        for (values, wanted) in [
            (vec!["--out", "out", LINK], false),
            (vec!["--out", "out", "--configurations", LINK], true),
        ] {
            assert!(matches!(
                args(&values).unwrap(),
                Command::Export { configurations, .. } if configurations == wanted
            ));
        }
        assert!(args(&["--out", "out", "--no-step", "--configurations", LINK]).is_err());
        assert!(HELP.contains("--configurations"));
    }
    #[test]
    fn drawings_are_on_unless_turned_off() {
        assert!(matches!(
            args(&["--out", "out", LINK]).unwrap(),
            Command::Export {
                save_drawings: true,
                ..
            }
        ));
        assert!(matches!(
            args(&["--out", "out", "--no-drawings", LINK]).unwrap(),
            Command::Export {
                save_drawings: false,
                save_step: true,
                ..
            }
        ));
    }
    #[test]
    fn shape_formats_always_include_step() {
        let formats = |values: &[&str]| match args(values) {
            Ok(Command::Export { shape_formats, .. }) => Some(shape_formats),
            _ => None,
        };
        let out = |list: &'static str| formats(&["--out", "out", "--shape-formats", list, LINK]);
        assert_eq!(formats(&["--out", "out", LINK]), Some(Default::default()));
        assert_eq!(out("step"), Some(Default::default()));
        assert_eq!(
            out("STEP, parasolid"),
            Some(ShapeFormats { parasolid: true })
        );
        for bad in ["parasolid", "step,stl", "step,", ""] {
            assert_eq!(out(bad), None, "{bad}");
        }
        let both = ["--out", "out", "--no-step", "--shape-formats", "step", LINK];
        assert_eq!(formats(&both), None);
    }
    #[test]
    fn drawing_formats_always_include_pdf() {
        let formats = |values: &[&str]| match args(values) {
            Ok(Command::Export {
                drawing_formats, ..
            }) => Some(drawing_formats),
            _ => None,
        };
        let out = |list: &'static str| formats(&["--out", "out", "--drawing-formats", list, LINK]);
        assert_eq!(formats(&["--out", "out", LINK]), Some(Default::default()));
        assert_eq!(out("pdf"), Some(Default::default()));
        assert_eq!(
            out("pdf,DXF, dwg"),
            Some(DrawingFormats {
                dwg: true,
                dxf: true
            })
        );
        for bad in ["dwg", "pdf,step", "pdf,", ""] {
            assert_eq!(out(bad), None, "{bad}");
        }
        for bad in [
            vec!["--out", "out", LINK, "--drawing-formats"],
            vec![
                "--out",
                "out",
                "--no-drawings",
                "--drawing-formats",
                "pdf",
                LINK,
            ],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
    }
    #[test]
    fn named_versions_are_opt_in() {
        let export = |values: &[&str]| match args(values).unwrap() {
            Command::Export { named_versions, .. } => named_versions,
            _ => panic!("export"),
        };
        assert_eq!(export(&["--out", "out", LINK]), NamedVersions::None);
        assert_eq!(
            export(&["--versions", "3", "--out", "out", LINK]),
            NamedVersions::Last(3)
        );
        assert_eq!(
            export(&["--versions", "all", "--out", "out", LINK]),
            NamedVersions::All
        );
        for bad in [
            vec!["--out", "out", LINK, "--versions"],
            vec!["--versions", "0", "--out", "out", LINK],
            vec!["--versions", "all", "--versions", "1", "--out", "out", LINK],
            vec!["--verify", "out", "--versions", "all"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        assert!(HELP.contains("--versions N|all"));
    }
    #[test]
    fn allowance_waiting_is_opt_in() {
        assert!(matches!(
            args(&["--out", "out", LINK]).unwrap(),
            Command::Export {
                wait_for_allowance: false,
                ..
            }
        ));
        assert!(matches!(
            args(&["--out", "out", "--wait-for-allowance", LINK]).unwrap(),
            Command::Export {
                wait_for_allowance: true,
                ..
            }
        ));
    }

    #[test]
    fn the_browser_stays_open_only_when_asked_for() {
        for (values, kept) in [
            (vec!["--out", "out", LINK], false),
            (vec!["--out", "out", "--keep-browser", LINK], true),
            (vec!["--out", "out", "--all", "--keep-browser"], true),
        ] {
            let Command::Export { keep_browser, .. } = args(&values).unwrap() else {
                panic!("{values:?}")
            };
            assert_eq!(keep_browser, kept, "{values:?}");
        }
        for bad in [
            vec!["--out", "out", "--keep-browser", "--keep-browser", LINK],
            vec!["--verify", "out", "--keep-browser"],
            vec!["--verify", "out", "--sign-in-again"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        assert!(HELP.contains("--keep-browser"));
    }

    #[test]
    fn only_documents_takes_ids_and_links_with_all() {
        let file = std::env::temp_dir().join(format!("onshape-only-{}", std::process::id()));
        std::fs::write(&file, format!("\u{feff}{}\n\n  {LINK}  \n", "A".repeat(24))).unwrap();
        let path = file.to_str().unwrap();
        let only = match args(&["--all", "--out", "out", "--only-documents", path]).unwrap() {
            Command::Export { only, .. } => only.unwrap(),
            _ => panic!("export"),
        };
        let linked = onshape_export::parse_link(LINK).unwrap().document_id;
        assert_eq!(
            only,
            BTreeSet::from(["a".repeat(24), linked.to_ascii_lowercase()])
        );
        for bad in [
            vec!["--out", "out", "--only-documents", path, LINK],
            vec!["--verify", "out", "--only-documents", path],
            vec!["--all", "--out", "out", "--only-documents", "absent"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        for text in ["", "not a document\n"] {
            std::fs::write(&file, text).unwrap();
            assert!(args(&["--all", "--out", "out", "--only-documents", path]).is_err());
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn all_documents_takes_no_links_and_keeps_progress_in_the_folder() {
        let cwd = std::env::current_dir().unwrap();
        let export = |values: &[&str]| match args(values).unwrap() {
            Command::Export {
                all, links, state, ..
            } => (all, links.len(), state),
            _ => panic!("export"),
        };
        assert_eq!(
            export(&["--all", "--out", "out"]),
            (true, 0, Some(cwd.join("out").join(STATE_FILE)))
        );
        assert_eq!(
            export(&["--out", "out", "--state", "s", "--all"]),
            (true, 0, Some(cwd.join("s")))
        );
        assert_eq!(export(&["--out", "out", LINK]), (false, 1, None));
        assert!(matches!(
            args(&["--all", "--no-drawings", "--out", "out"]).unwrap(),
            Command::Export {
                all: true,
                save_drawings: false,
                ..
            }
        ));
        for bad in [
            vec!["--all"],
            vec!["--all", "--all", "--out", "out"],
            vec!["--all", "--out", "out", LINK],
            vec!["--all", "--out", "out", "--", LINK],
            vec!["--all", "--out", "out", "--links-file", "absent"],
            vec!["--verify", "out", "--all"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        let error = args(&["--all", "--out", "out", LINK]).unwrap_err();
        assert!(error.contains("--all"));
    }

    #[test]
    fn other_workspaces_are_opt_in_and_need_all() {
        let export = |values: &[&str]| match args(values).unwrap() {
            Command::Export {
                all,
                all_workspaces,
                ..
            } => (all, all_workspaces),
            _ => panic!("export"),
        };
        assert_eq!(export(&["--all", "--out", "out"]), (true, false));
        assert_eq!(export(&["--out", "out", LINK]), (false, false));
        for order in [["--all", "--all-workspaces"], ["--all-workspaces", "--all"]] {
            let values = [&order[..], &["--out", "out"][..]].concat();
            assert_eq!(export(&values), (true, true));
        }
        for bad in [
            vec!["--all-workspaces", "--out", "out"],
            vec!["--all-workspaces", "--out", "out", LINK],
            vec![
                "--all",
                "--all-workspaces",
                "--all-workspaces",
                "--out",
                "out",
            ],
            vec!["--verify", "out", "--all-workspaces"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        let error = args(&["--all-workspaces", "--out", "out", LINK]).unwrap_err();
        assert!(error.contains("only with --all"), "{error}");
        assert!(HELP.contains("--all-workspaces"));
    }

    #[test]
    fn folders_follow_the_output_folder_unless_chosen() {
        let folders = |values: &[&str]| match args(values).unwrap() {
            Command::Export { folders, .. } => folders,
            _ => panic!("export"),
        };
        assert_eq!(folders(&["--out", "out", LINK]), None);
        assert_eq!(folders(&["--folders", "--out", "out", LINK]), Some(true));
        assert_eq!(folders(&["--all", "--flat", "--out", "out"]), Some(false));
        for bad in [
            vec!["--folders", "--flat", "--out", "out", LINK],
            vec!["--flat", "--flat", "--out", "out", LINK],
            vec!["--verify", "out", "--folders"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        assert!(HELP.contains("--folders") && HELP.contains("--flat"));
    }

    #[test]
    fn company_documents_and_another_address_need_all() {
        let export = |values: &[&str]| match args(values).unwrap() {
            Command::Export {
                company_documents,
                host,
                ..
            } => (company_documents, host),
            _ => panic!("export"),
        };
        assert_eq!(export(&["--all", "--out", "out"]), (false, None));
        assert_eq!(
            export(&[
                "--all",
                "--company-documents",
                "--host",
                "Acme.onshape.com",
                "--out",
                "out"
            ]),
            (true, Some("acme.onshape.com".into()))
        );
        for bad in [
            vec!["--company-documents", "--out", "out", LINK],
            vec!["--host", "acme.onshape.com", "--out", "out", LINK],
            vec!["--all", "--host", "example.com", "--out", "out"],
            vec![
                "--all",
                "--host",
                "https://acme.onshape.com",
                "--out",
                "out",
            ],
            vec!["--all", "--out", "out", "--host"],
            vec!["--verify", "out", "--company-documents"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn linked_documents_are_off_by_default_and_go_with_links_and_with_all() {
        let export = |values: &[&str]| match args(values).unwrap() {
            Command::Export {
                linked_documents, ..
            } => linked_documents,
            _ => panic!("export"),
        };
        assert!(!export(&["--all", "--out", "out"]));
        assert!(export(&["--all", "--linked-documents", "--out", "out"]));
        assert!(export(&["--linked-documents", "--out", "out", LINK]));
        for bad in [
            vec![
                "--linked-documents",
                "--linked-documents",
                "--out",
                "out",
                LINK,
            ],
            vec!["--verify", "out", "--linked-documents"],
        ] {
            assert!(args(&bad).is_err(), "{bad:?}");
        }
        assert!(HELP.contains("--linked-documents"));
    }

    #[test]
    fn the_last_line_notes_documents_that_designs_use_and_the_backup_lacks() {
        let finished = |linked_documents, configurations| Event::Finished {
            saved: 4,
            failed: 0,
            skipped: 0,
            renamed: 0,
            stopped: false,
            halted: None,
            folders_not_opened: 0,
            not_saved: Default::default(),
            empty_tabs: 0,
            same_shape_tabs: 0,
            linked_documents,
            configurations,
        };
        let line = "Finished: 4 saved, 0 failed, stopped: false";
        assert_eq!(plain_event(&finished(None, None)), line);
        let linked = onshape_export::LinkedDocuments {
            designs: 3,
            documents: 2,
            other_revision: 0,
        };
        assert_eq!(
            plain_event(&finished(Some(linked), None)),
            format!("{line}. 3 designs use parts from 2 documents that aren't in this backup.")
        );
        let json: serde_json::Value =
            serde_json::from_str(&finished_line(&finished(Some(linked), None), 0)).unwrap();
        assert_eq!(json["linked_documents"]["designs"], 3);
        // Configurations that are not saved have a sentence of their own. It can stand alone or follow this one.
        let more = onshape_export::MoreConfigurations {
            tabs: 1,
            in_all: 8,
            saved: 0,
            not_known: 0,
        };
        let said = "1 tab has more configurations in Onshape (8 in all), and only the default one is saved.";
        assert_eq!(
            plain_event(&finished(None, Some(more.clone()))),
            format!("{line}. {said}")
        );
        assert_eq!(
            plain_event(&finished(Some(linked), Some(more))),
            format!(
                "{line}. 3 designs use parts from 2 documents that aren't in this backup. {said}"
            )
        );
        assert_eq!(json["exit_code"], 0);
    }

    #[test]
    fn listed_text_names_only_what_was_left_out() {
        let text = |not_owned, trashed, folders, folders_not_opened| {
            plain_event(&Event::Listed {
                documents: 7,
                company: None,
                host: None,
                not_owned,
                trashed,
                folders,
                folders_not_opened,
            })
        };
        assert_eq!(text(0, 0, 0, 0), "Documents you own: 7.");
        let company = plain_event(&Event::Listed {
            documents: 7,
            company: Some(3),
            host: Some("acme.onshape.com".into()),
            not_owned: 0,
            trashed: 0,
            folders: 0,
            folders_not_opened: 0,
        });
        assert_eq!(
            company,
            "Documents you own: 4. Documents a company or school owns: 3."
        );
        assert_eq!(
            text(2, 0, 3, 1),
            "Documents you own: 7. Left out, owned by another account: 2. Folders read: 2. Folders that could not be opened: 1. Documents in them may be missing."
        );
    }

    #[test]
    fn relative_paths_become_full_paths_and_full_ones_stay() {
        let cwd = std::env::current_dir().unwrap();
        let Command::Export {
            out,
            profile,
            state,
            ..
        } = args(&["--out", "out", "--profile", "p", "--state", "s.json", LINK]).unwrap()
        else {
            panic!("export")
        };
        assert_eq!(out, cwd.join("out"));
        assert_eq!(profile.unwrap(), cwd.join("p"));
        assert_eq!(state.unwrap(), cwd.join("s.json"));
        let Command::Verify { out, state, .. } = args(&["--verify", "v", "--state", "s"]).unwrap()
        else {
            panic!("verify")
        };
        assert_eq!(out, cwd.join("v"));
        assert_eq!(state.unwrap(), cwd.join("s"));
        let full = cwd.join("already").join("full");
        let full_text = full.to_str().unwrap();
        let Command::Export { out, .. } = args(&["--out", full_text, LINK]).unwrap() else {
            panic!("export")
        };
        assert_eq!(out, full);
    }
    #[cfg(windows)]
    #[test]
    fn windows_shared_and_verbatim_paths_are_unchanged() {
        for path in [
            r"\\server\share\out",
            r"\\?\C:\out",
            r"\\?\UNC\server\share\out",
        ] {
            let Command::Export { out, .. } = args(&["--out", path, LINK]).unwrap() else {
                panic!("export")
            };
            assert_eq!(out, PathBuf::from(path));
        }
    }
    #[test]
    fn empty_path_values_are_argument_errors() {
        for option in ["--out", "--profile", "--state", "--links-file", "--verify"] {
            assert!(args(&["--out", "o", option, "", LINK]).is_err(), "{option}");
        }
    }
    #[test]
    fn help_and_version_without_export_arguments() {
        assert!(matches!(args(&["--help"]).unwrap(), Command::Help));
        assert!(matches!(args(&["--version"]).unwrap(), Command::Version));
    }
    #[test]
    fn missing_and_unknown_options_are_errors() {
        for values in [
            vec![],
            vec!["--out"],
            vec!["--out", "--json"],
            vec!["--unknown"],
        ] {
            assert!(args(&values).is_err());
        }
    }
    #[test]
    fn invalid_links_report_line_without_echoing_input() {
        let error = validate_lines("\nsecret\n", &mut Vec::new()).unwrap_err();
        assert!(error.contains("line 2"));
        assert!(!error.contains("secret"));
        assert!(args(&["--out", "exports", "invalid"])
            .unwrap_err()
            .contains("line 1"));
    }
    #[test]
    fn unusual_file_text_keeps_line_numbers() {
        let mut links = Vec::new();
        validate_lines(&format!("\u{feff}{LINK}\r\n{LINK}\r\n"), &mut links).unwrap();
        assert_eq!(links.len(), 2);
        for suffix in [" # note", " notes", ">", "\"", ")"] {
            let input = format!("{LINK}\r\n{LINK}{suffix}");
            // Trailing punctuation may be trimmed by the link parser; a refusal names the line.
            if let Err(error) = validate_lines(&input, &mut Vec::new()) {
                assert!(error.contains("line 2"));
                assert_eq!(error.lines().count(), 1);
            }
        }
        for wrapped in [
            format!("<{LINK}>"),
            format!("\"{LINK}\""),
            format!("[text]({LINK})"),
        ] {
            if let Err(error) = validate_lines(&wrapped, &mut Vec::new()) {
                assert!(error.contains("line 1"));
                assert_eq!(error.lines().count(), 1);
            }
        }
        let mut windows = format!("{LINK}\r\n{LINK} # ").into_bytes();
        windows.push(0x96);
        for (bytes, line) in [
            (windows, 2),
            (vec![0xff, 0xfe, b'h', 0], 1),
            (vec![0xfe, 0xff, 0, b'h'], 1),
        ] {
            let error = links_file_text(&bytes).unwrap_err();
            assert!(error.contains(&format!("line {line}")));
            assert_eq!(error.lines().count(), 1);
        }
    }

    #[test]
    fn large_links_file_accepts_499_unique_links() {
        let input = (0..100_000)
            .map(|n| {
                format!(
                    "https://cad.onshape.com/documents/{:024x}/w/{:024x}\r\n",
                    n % 499,
                    1
                )
            })
            .collect::<String>();
        let mut links = Vec::new();
        validate_lines(links_file_text(input.as_bytes()).unwrap(), &mut links).unwrap();
        assert_eq!(links.len(), 100_000);
        assert_eq!(
            links.iter().collect::<std::collections::HashSet<_>>().len(),
            499
        );
    }

    #[test]
    fn links_file_and_inline_links_are_exclusive() {
        assert!(args(&["--out", "exports", "--links-file", "links.txt", LINK]).is_err());
        let mut links = Vec::new();
        validate_lines(&format!("\n{LINK}\n\n{LINK}\n"), &mut links).unwrap();
        assert_eq!(links.len(), 2);
    }
    #[test]
    fn output_folder_is_created_and_files_are_rejected() {
        let root = std::env::temp_dir().join(format!(
            "onshape-cli-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let folder = root.join("nested");
        prepare_output(&folder).unwrap();
        assert!(folder.is_dir());
        let file = root.join("file");
        std::fs::write(&file, b"keep").unwrap();
        assert!(prepare_output(&file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"keep");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn exit_codes_distinguish_outcomes() {
        assert_eq!(exit_code(false, false, false, false, false), 0);
        assert_eq!(exit_code(true, false, false, false, false), 1);
        assert_eq!(exit_code(true, true, false, false, false), 130);
        assert_eq!(exit_code(true, false, true, false, false), 3);
        assert_eq!(exit_code(true, false, false, true, false), 4);
        assert_eq!(exit_code(true, false, false, false, true), 5);
    }
    #[test]
    fn a_failure_a_halt_or_a_folder_not_opened_is_not_a_success() {
        use onshape_export::Summary;
        assert!(!incomplete(&Summary::default()));
        for summary in [
            Summary {
                failed: 1,
                ..Default::default()
            },
            Summary {
                halted: Some("limit".into()),
                ..Default::default()
            },
            Summary {
                folders_not_opened: 1,
                ..Default::default()
            },
        ] {
            assert!(incomplete(&summary));
        }
    }
    #[test]
    fn progress_and_failed_items_read_well_in_plain_output() {
        let progress = |n, total| plain_event(&Event::Progress { n, total });
        assert_eq!(progress(3, 0), "3 tabs done");
        assert_eq!(progress(3, 7), "3/7 tabs done");
        let failed = |tab: &str| {
            plain_event(&Event::FailedItem {
                document: "Gearbox".into(),
                tab: tab.into(),
                reason: "No access.".into(),
                link: LINK.into(),
            })
        };
        assert_eq!(failed(""), "Not saved: Gearbox.");
        assert_eq!(failed("Housing"), "Not saved: Gearbox, Housing.");
    }
    #[test]
    fn closed_pipe_is_an_error_instead_of_a_panic() {
        struct Closed;
        impl io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(
            write_line(&mut Closed, "event").unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }
    #[test]
    fn all_events_have_plain_output() {
        let events = [
            Event::Step {
                text: "Reading documents".into(),
            },
            Event::Progress { n: 1, total: 2 },
            Event::Request { count: 3 },
            Event::SignInNeeded,
            Event::Listed {
                documents: 4,
                company: None,
                host: None,
                not_owned: 3,
                trashed: 2,
                folders: 1,
                folders_not_opened: 1,
            },
            Event::Paused {
                until: "later".into(),
            },
            Event::Saved {
                path: PathBuf::from("part.step"),
            },
            Event::NoStep {
                part_studio: "Sketch".into(),
            },
            Event::EndMark {
                document: "Document 1".into(),
                tab: "Part Studio 1".into(),
                step: 2,
                steps: 4,
                link: "https://cad.onshape.com/documents/x".into(),
            },
            Event::Error {
                plain: "Could not save".into(),
            },
            Event::FailedItem {
                document: "Gearbox".into(),
                tab: String::new(),
                reason: "Could not save".into(),
                link: LINK.into(),
            },
            Event::Finished {
                renamed: 2,
                skipped: 0,
                saved: 1,
                failed: 0,
                stopped: false,
                halted: None,
                folders_not_opened: 0,
                not_saved: Default::default(),
                empty_tabs: 0,
                same_shape_tabs: 0,
                linked_documents: None,
                configurations: None,
            },
        ];
        let types = [
            "step",
            "progress",
            "request",
            "sign_in_needed",
            "listed",
            "paused",
            "saved",
            "no_step",
            "end_mark",
            "error",
            "failed_item",
            "finished",
        ];
        for (event, kind) in events.into_iter().zip(types) {
            assert!(!plain_event(&event).is_empty());
            let mut output = Vec::new();
            write_line(&mut output, &serde_json::to_string(&event).unwrap()).unwrap();
            let text = String::from_utf8(output).unwrap();
            assert_eq!(text.lines().count(), 1);
            let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
            assert!(value.is_object());
            assert_eq!(value["type"], kind);
            if kind == "finished" {
                assert_eq!(value["renamed"], 2);
            }
        }
        assert!(plain_event(&Event::Request { count: 3 }).contains('3'));
        assert!(plain_event(&Event::Paused {
            until: "later".into()
        })
        .contains("later"));
    }
}
