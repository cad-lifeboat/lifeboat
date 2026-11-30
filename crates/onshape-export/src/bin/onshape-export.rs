//! `--json` writes one JSON object per stdout line, tagged by `type` with snake_case
//! event names. `paused.until` is UTC in `YYYY-MM-DDTHH:MM:SSZ` format, for example
//! `{"type":"paused","until":"2026-11-29T12:00:00Z"}`.
use onshape_export::{Event, Options};
use std::{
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
fn run() -> Result<(), String> {
    let (mut out, mut prof, mut state, mut json, mut links) = (None, None, None, false, Vec::new());
    let mut save_step = true;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" | "--profile" | "--state" => {
                let v = PathBuf::from(args.next().ok_or("An option needs a path.")?);
                match a.as_str() {
                    "--out" => out = Some(v),
                    "--profile" => prof = Some(v),
                    _ => state = Some(v),
                }
            }
            "--no-step" => save_step = false,
            "--json" => json = true,
            _ if a.starts_with('-') => return Err(
                "Usage: onshape-export --out DIR [--profile DIR] [--state FILE] [--json] [--no-step] LINK..."
                    .into(),
            ),
            _ => links.push(a),
        }
    }
    let out = out.ok_or("Use --out DIR to choose where to save the files.")?;
    if links.is_empty() {
        return Err("Provide at least one Onshape document link.".into());
    }
    let mut opts = Options::new(
        match prof {
            Some(p) => p,
            None => profile()?,
        },
        out,
    );
    opts.state_file = state;
    opts.save_step = save_step;
    let cancel = Arc::new(AtomicBool::new(false));
    install();
    let flag = cancel.clone();
    std::thread::spawn(move || loop {
        if STOP.load(Ordering::Relaxed) {
            flag.store(true, Ordering::Relaxed);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    });
    let result = onshape_export::export(
        &links,
        &opts,
        &|e| {
            if json {
                println!("{}", serde_json::to_string(&e).unwrap());
            } else {
                match e {
                    Event::Step { text } => println!("{text}"),
                    Event::Progress { n, total } => println!("{n}/{total} Part Studios done"),
                    Event::Request { count } => println!("Request {count}"),
                    Event::SignInNeeded => println!("Sign in to Onshape in the browser window."),
                    Event::Paused { until } => println!("Paused until {until}"),
                    Event::Saved { path } => println!("Saved {}", path.display()),
                    Event::NoStep { .. } => {}
                    Event::Error { plain } => println!("{plain}"),
                    Event::Finished {
                        saved,
                        failed,
                        stopped,
                    } => println!("Finished: {saved} saved, {failed} failed, stopped: {stopped}"),
                }
            }
        },
        cancel,
    )?;
    if result.failed > 0 {
        return Err("Some Part Studios could not be saved.".into());
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
