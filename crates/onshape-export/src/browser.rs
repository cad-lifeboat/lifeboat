use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command};
use std::time::Instant;
use tungstenite::{stream::MaybeTlsStream, Message, WebSocket};

/// Bound short operating-system helpers, including inherited output pipes.
/// A stuck helper must not hold up export or application shutdown.
pub(crate) fn helper_output(command: &mut Command) -> std::io::Result<std::process::Output> {
    helper_output_timeout(command, Duration::from_secs(10))
}

fn helper_output_timeout(
    command: &mut Command,
    timeout: Duration,
) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000); // no console window
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let read = |mut pipe: Box<dyn Read + Send>| {
        let (send, receive) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = pipe.read_to_end(&mut bytes).map(|_| bytes);
            let _ = send.send(result);
        });
        receive
    };
    let out = read(Box::new(stdout));
    let err = read(Box::new(stderr));
    let started = Instant::now();
    let timeout_error = || {
        std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "A system helper stopped responding. Close the browser window CAD Lifeboat opened, then restart CAD Lifeboat and try again.",
    )
    };
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            // Reap off the caller thread: even termination can stall in the OS.
            thread::spawn(move || {
                let _ = child.wait();
            });
            return Err(timeout_error());
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stdout = out
        .recv_timeout(timeout.saturating_sub(started.elapsed()))
        .map_err(|_| timeout_error())??;
    let stderr = err
        .recv_timeout(timeout.saturating_sub(started.elapsed()))
        .map_err(|_| timeout_error())??;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

// Status 0: the window is not on this Onshape site right now (a company's single sign-on
// page, or between pages while the person signs in). Fetching from there would fail.
const FETCH_JS: &str = r#"async ({method, path, body, binary, request_id}) => {
  if (location.origin !== new URL(path).origin) {
    return {status: 0, text: location.protocol === "chrome-error:" ? "page not loaded" : "", retry_after: null};
  }
  const headers = {Accept: binary ? "*/*" : "application/json;charset=UTF-8; qs=0.09"};
  if (body !== null) {
    headers["Content-Type"] = "application/json";
    const x = document.cookie.split("; ").find(c => c.startsWith("XSRF-TOKEN="));
    if (x) headers["X-XSRF-TOKEN"] = decodeURIComponent(x.slice(11));
  }
  const downloads = globalThis.__lifeboatDownloads ??= new Map();
  const controller = new AbortController();
  // Time each wait for bytes rather than the whole response.
  const stallMs = 120000;
  const stalled = "Onshape stopped sending data for 2 minutes. Check your connection and retry this item.";
  const wait = async (operation, milliseconds = stallMs) => {
    let timer;
    try {
      return await Promise.race([operation, new Promise((_, reject) => {
        timer = setTimeout(() => {
          reject(new Error(stalled));
          controller.abort();
        }, milliseconds);
      })]);
    } finally {
      clearTimeout(timer);
    }
  };
  downloads.set(request_id, {controller});
  let r;
  try {
    r = await wait(fetch(path, {method, headers, credentials: "same-origin", signal: controller.signal, body: body === null ? undefined : JSON.stringify(body)}));
  } catch (error) {
    downloads.delete(request_id);
    throw error;
  }
  // The announced size counts only when the body arrives as sent: not decompressed, and from Onshape itself.
  const announced = r.headers.get("Content-Length");
  const length = r.type === "basic" && !r.headers.get("Content-Encoding") && /^\d+$/.test(announced ?? "") ? Number(announced) : null;
  if (r.body) {
    const reader = r.body.getReader();
    let lastByte = performance.now();
    const read = async () => {
      for (;;) {
        const chunk = await wait(reader.read(), Math.max(0, stallMs - (performance.now() - lastByte)));
        if (chunk.done || chunk.value.length) {
          lastByte = performance.now();
          return chunk;
        }
      }
    };
    downloads.set(request_id, {controller, reader, read, pending: null, offset: 0});
    return {status: r.status, stream: request_id, length, remaining: r.headers.get("X-Rate-Limit-Remaining"), retry_after: r.headers.get("Retry-After")};
  }
  downloads.delete(request_id);
  return {status: r.status, text: "", remaining: r.headers.get("X-Rate-Limit-Remaining"), retry_after: r.headers.get("Retry-After")};
}"#;

// One evaluation returns at most 1 MiB of raw bytes.
const READ_DOWNLOAD_JS: &str = r#"async (id) => {
  const downloads = globalThis.__lifeboatDownloads;
  const state = downloads?.get(id);
  if (!state) throw new Error("Download reader is missing");
  try {
    if (!state.pending) {
      const {value, done} = await state.read();
      if (done) {
        state.reader.releaseLock();
        downloads.delete(id);
        return {done: true, base64: ""};
      }
      state.pending = value;
      state.offset = 0;
    }
    const end = Math.min(state.pending.length, state.offset + 1048576);
    let text = "";
    for (let i = state.offset; i < end; i += 32768) {
      text += String.fromCharCode(...state.pending.subarray(i, Math.min(i + 32768, end)));
    }
    const base64 = btoa(text);
    state.offset = end;
    if (end === state.pending.length) state.pending = null;
    return {done: false, base64};
  } catch (error) {
    downloads.delete(id);
    await state.reader.cancel().catch(() => {});
    state.reader.releaseLock();
    throw error;
  }
}"#;

fn decode_chunk(encoded: &str) -> Result<Vec<u8>, String> {
    const LIMIT: usize = 1048576;
    let invalid = || "Invalid base64 download chunk.".to_owned();
    fn digit(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    if encoded.len() > LIMIT.div_ceil(3) * 4 {
        return Err("Download chunk is too large.".into());
    }
    if !encoded.len().is_multiple_of(4) {
        return Err(invalid());
    }
    let mut out = Vec::with_capacity(encoded.len() / 4 * 3);
    for (index, block) in encoded.as_bytes().as_chunks::<4>().0.iter().enumerate() {
        let a = digit(block[0]).ok_or_else(invalid)?;
        let b = digit(block[1]).ok_or_else(invalid)?;
        let last = (index + 1) * 4 == encoded.len();
        out.push((a << 2) | (b >> 4));
        if block[2] == b'=' {
            if !last || block[3] != b'=' || b & 15 != 0 {
                return Err(invalid());
            }
        } else {
            let c = digit(block[2]).ok_or_else(invalid)?;
            out.push((b << 4) | (c >> 2));
            if block[3] == b'=' {
                if !last || c & 3 != 0 {
                    return Err(invalid());
                }
            } else {
                let d = digit(block[3]).ok_or_else(invalid)?;
                out.push((c << 6) | d);
            }
        }
    }
    if out.len() > LIMIT {
        return Err("Download chunk is too large.".into());
    }
    Ok(out)
}

/// Counts what is written, to compare it with the size Onshape announced.
struct Counted<'a> {
    inner: &'a mut dyn Write,
    written: u64,
}
impl Write for Counted<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(bytes)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn check_length(written: u64, announced: Option<u64>) -> Result<(), String> {
    match announced {
        Some(size) if size != written => Err(format!(
            "Onshape sent {written} of {size} bytes, so the file was not saved. Try again later."
        )),
        _ => Ok(()),
    }
}

pub(crate) fn read_download(
    id: &str,
    eval: &mut dyn FnMut(&str, bool) -> Result<Value, String>,
    output: &mut dyn Write,
) -> Result<(), String> {
    let id = serde_json::to_string(id).map_err(|e| e.to_string())?;
    let result = (|| loop {
        let chunk = eval(&format!("({READ_DOWNLOAD_JS})({id})"), false)?;
        let encoded = chunk["base64"].as_str().ok_or("Invalid download chunk.")?;
        let bytes = decode_chunk(encoded)?;
        output
            .write_all(&bytes)
            .map_err(|e| format!("Could not save the download. Check free disk space and output folder permissions, then try again. ({e})"))?;
        if chunk["done"] == true {
            return Ok(());
        }
    })();
    if result.is_err() {
        let _ = eval(
            &format!(
                r#"(() => {{
          const downloads = globalThis.__lifeboatDownloads;
          const state = downloads?.get({id});
          downloads?.delete({id});
          if (state) {{
            state.controller?.abort();
            if (state.reader) state.reader.cancel().catch(() => {{}}).finally(() => state.reader.releaseLock());
          }}
        }})()"#
            ),
            true,
        );
    }
    result
}

pub(crate) fn browser_candidates(
    os: &str,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let mut c = Vec::new();
    if os == "macos" {
        for app in ["Google Chrome", "Microsoft Edge"] {
            let relative = format!("Applications/{app}.app/Contents/MacOS/{app}");
            c.push(Path::new("/").join(&relative));
            if let Some(home) = env("HOME") {
                c.push(PathBuf::from(home).join(&relative));
            }
        }
    } else if os == "windows" {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(root) = env(var) {
                let root = PathBuf::from(root);
                c.push(root.join("Google/Chrome/Application/chrome.exe"));
                c.push(root.join("Microsoft/Edge/Application/msedge.exe"));
            }
        }
    } else {
        let mut dirs: Vec<PathBuf> = env("PATH")
            .map(|path| {
                std::env::split_paths(&path)
                    .filter(|p| p.is_absolute())
                    .collect()
            })
            .unwrap_or_default();
        dirs.extend(["/usr/bin", "/usr/local/bin", "/snap/bin"].map(PathBuf::from));
        for name in [
            "google-chrome",
            "google-chrome-stable",
            "microsoft-edge",
            "microsoft-edge-stable",
            "chromium",
            "chromium-browser",
        ] {
            c.extend(dirs.iter().map(|dir| dir.join(name)));
        }
        let mut exports = vec![PathBuf::from("/var/lib/flatpak/exports/bin")];
        if let Some(home) = env("HOME") {
            exports.push(PathBuf::from(home).join(".local/share/flatpak/exports/bin"));
        }
        for dir in exports {
            for app in [
                "com.google.Chrome",
                "com.microsoft.Edge",
                "org.chromium.Chromium",
            ] {
                c.push(dir.join(app));
            }
        }
    }
    c
}

pub(crate) fn runnable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

pub fn find_browser() -> Option<PathBuf> {
    select_browser(
        browser_candidates(std::env::consts::OS, &|key| std::env::var_os(key)),
        runnable,
    )
    .ok()
}

fn select_browser(
    candidates: Vec<PathBuf>,
    available: impl Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    candidates
        .into_iter()
        .find(|p| available(p))
        .ok_or_else(|| install_browser_message().to_owned())
}

fn install_browser_message() -> &'static str {
    if cfg!(target_os = "linux") {
        "Install Google Chrome, Microsoft Edge, or Chromium, then open this app again."
    } else if cfg!(windows) {
        "Install Google Chrome or repair Microsoft Edge, then open this app again."
    } else {
        "Install Google Chrome or Microsoft Edge in Applications, then open this app again."
    }
}

pub(crate) fn prepare_profile(profile: &Path) -> Result<(), String> {
    std::fs::create_dir_all(profile).map_err(|e| {
        format!("Could not prepare the browser sign-in folder. Check free disk space and folder permissions, then reopen CAD Lifeboat. ({e})")
    })?;
    let port_file = profile.join("DevToolsActivePort");
    match std::fs::remove_file(&port_file) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "Could not prepare the browser for sign-in. Close the browser window CAD Lifeboat opened, then try again. ({e})"
        )),
    }?;
    let probe = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&port_file)
        .map_err(|e| {
            format!("Could not write to the browser sign-in folder. Check free disk space and folder permissions, then reopen CAD Lifeboat. ({e})")
        })?;
    drop(probe);
    std::fs::remove_file(port_file).map_err(|e| {
        format!("Could not prepare the browser for sign-in. Close the browser window CAD Lifeboat opened, then try again. ({e})")
    })
}

/// Independent emergency cleanup for an app that must exit before its export worker returns.
#[derive(Default)]
pub struct BrowserCleanup {
    state: Mutex<CleanupState>,
}

#[derive(Default)]
struct CleanupState {
    closing: bool,
    process: Option<(PathBuf, Option<u32>)>,
}

impl BrowserCleanup {
    /// Close the browser this app started, if it is open. A later export may start it again.
    pub fn close(&self) {
        let process = self.state.lock().unwrap().process.take();
        if let Some((profile, pid)) = process {
            Self::end(&profile, pid);
        }
    }

    /// Permanently prevent further launches and stop only the browser this app started.
    pub fn stop(&self) {
        self.stop_with(Self::end);
    }

    /// Ask the browser to quit, so that it saves the sign-in; force it only when it does not.
    fn end(profile: &Path, pid: Option<u32>) {
        if quit_gently(profile, Duration::from_secs(4)) {
            return;
        }
        {
            let pid = pid.or_else(|| main_pid(profile));
            if let Some(pid) = pid {
                #[cfg(windows)]
                let _ = helper_output(
                    Command::new("taskkill")
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null()),
                );
                #[cfg(not(windows))]
                signal(pid, "-KILL");
            }
        }
    }

    fn stop_with(&self, stop: impl FnOnce(&Path, Option<u32>)) {
        let mut state = self.state.lock().unwrap();
        state.closing = true;
        if let Some((profile, pid)) = state.process.take() {
            stop(&profile, pid);
        }
    }
}

// ---------- the browser ----------
pub(crate) struct Browser {
    process: Process,
    port: u16,
    cleanup: Option<Arc<BrowserCleanup>>,
    /// Stay open when this export ends. The app closes it when it quits.
    keep: bool,
}

/// Bring the open browser window of this profile to the front. False when there is none.
pub fn show_browser(profile: &Path) -> bool {
    let Probe::Ours(port) = probe_port_timeout(profile, Duration::from_secs(2)) else {
        return false;
    };
    let list: Value = http(port, "GET", "/json/list")
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())
        .unwrap_or_default();
    let Some(id) = list
        .as_array()
        .into_iter()
        .flatten()
        .find(|page| page["type"] == "page")
        .and_then(|page| page["id"].as_str())
    else {
        return false;
    };
    // The browser puts the tab in front of its window; macOS also has to put the app in front.
    let shown = http(port, "GET", &format!("/json/activate/{id}")).is_ok();
    #[cfg(target_os = "macos")]
    if let Some(pid) = main_pid(profile) {
        // Needs no permission, unlike asking System Events.
        let script = format!(
            "ObjC.import('AppKit'); $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid}).activateWithOptions(2)"
        );
        let _ = helper_output(Command::new("/usr/bin/osascript").args([
            "-l",
            "JavaScript",
            "-e",
            &script,
        ]));
    }
    shown
}

/// Ask the browser of this profile to quit over its control port. True when it is gone.
fn quit_gently(profile: &Path, limit: Duration) -> bool {
    let Ok(text) = std::fs::read_to_string(profile.join("DevToolsActivePort")) else {
        return false;
    };
    let mut lines = text.lines().map(str::trim);
    let (Some(port), Some(endpoint)) = (lines.next().and_then(|p| p.parse().ok()), lines.next())
    else {
        return false;
    };
    if !matches!(
        probe_port_timeout(profile, Duration::from_secs(1)),
        Probe::Ours(_)
    ) {
        return false;
    }
    let started = Instant::now();
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(socket) = TcpStream::connect_timeout(&address, Duration::from_secs(1)) else {
        return false;
    };
    let _ = socket.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = socket.set_write_timeout(Some(Duration::from_secs(1)));
    let url = format!("ws://127.0.0.1:{port}{endpoint}");
    let Ok((mut ws, _)) = tungstenite::client(url.as_str(), MaybeTlsStream::Plain(socket)) else {
        return false;
    };
    let _ = ws.send(Message::text(
        json!({"id": 1, "method": "Browser.close"}).to_string(),
    ));
    while started.elapsed() < limit {
        // The port closes early in the shutdown; the process ends once the profile is saved.
        if TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_err()
            && (cfg!(windows) || main_pid(profile).is_none())
        {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

/// How the browser was started, and so how it is stopped.
enum Process {
    /// An earlier export owns this browser. Leave it running for reuse.
    Reused,
    /// Started as our child (Windows and Linux).
    Child(Child),
    /// macOS: started by Launch Services (`open`), so it is its own app to macOS, not part of
    /// Lifeboat. Started as our child, everything Chrome does is charged to Lifeboat: when
    /// Chrome touches an app bundle (its updater does, at launch), macOS shows "Lifeboat was
    /// prevented from modifying apps". Lifeboat itself never writes inside an app bundle.
    /// The id is found from the profile folder once the browser is up (None until then).
    Opened { profile: PathBuf, pid: Option<u32> },
}

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Desktop geometry captured on the app window's monitor.
#[derive(Clone, Copy, Debug)]
pub struct WindowGeometry {
    pub app: WindowRect,
    pub work_area: WindowRect,
    pub scale_factor: f64,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Placement {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// Convert all coordinates together, then fit the browser within the work area.
fn browser_placement(geometry: WindowGeometry) -> Placement {
    browser_placement_for_platform(geometry, cfg!(windows))
}

fn browser_placement_for_platform(geometry: WindowGeometry, windows: bool) -> Placement {
    let scale = geometry.scale_factor;
    let area = geometry.work_area;
    let app = geometry.app;
    let left = (area.x / scale).ceil() as i32;
    let top = (area.y / scale).ceil() as i32;
    // Windows has a 7 px invisible resize border. Reserve it at the right and bottom.
    // Use 520 px rather than 500 so Edge's minimum width cannot enlarge the window.
    let border = if windows { 7 } else { 0 };
    let minimum_width = if windows { 520 } else { 500 };
    let right = ((area.x + area.width) / scale).floor() as i32 - border;
    let bottom = ((area.y + area.height) / scale).floor() as i32 - border;
    let app_left = (app.x / scale).floor() as i32;
    let app_right = ((app.x + app.width) / scale).ceil() as i32;
    let left_room = (app_left - left).clamp(0, right - left);
    // Choose the side using the work area before the border allowance.
    let right_room = (right + border - app_right).clamp(0, right + border - left);
    // The side with more room; on a tie the right, which keeps the app's left part (its
    // status text and Stop) uncovered if the browser has to overlap.
    let on_left = left_room > right_room;
    let room = left_room.max(right_room);
    // Beside the app at up to 800 wide when that side fits the minimum width.
    // Otherwise overlap at the screen edge, covering as little of the app as possible.
    let width = if room >= minimum_width {
        room.min(800)
    } else {
        minimum_width.min(right - left)
    };
    let height = 650.min(bottom - top);
    let x = match (room >= minimum_width, on_left) {
        (true, true) => app_left - width,
        (true, false) => app_right,
        (false, true) => left,
        (false, false) => right - width,
    }
    // An app window partly off the screen must not push the browser off it too.
    .min(right - width)
    .max(left);
    let y = ((app.y / scale).round() as i32).clamp(top, bottom - height);
    Placement {
        x,
        y,
        width,
        height,
    }
}

pub(crate) fn browser_args(
    profile: &Path,
    headless: bool,
    geometry: Option<WindowGeometry>,
) -> Vec<String> {
    let mut args = Vec::new();
    if headless {
        args.push("--headless=new".to_string());
    }
    args.push(format!("--user-data-dir={}", profile.display()));
    for a in [
        "--remote-debugging-port=0",
        "--remote-allow-origins=http://127.0.0.1",
        "--no-first-run",
        "--no-default-browser-check",
        // Stop ends the browser at once, which it counts as a crash; without this the next
        // export opens with a "Restore pages" bubble over the sign-in page.
        "--hide-crash-restore-bubble",
        // Onshape's sign-in cookies have no end date. The browser drops such cookies when it
        // quits, unless it is told to go on where it was.
        "--restore-last-session",
        "--new-window",
        "about:blank",
    ] {
        args.push(a.to_string());
    }
    let placement = geometry.map(browser_placement).unwrap_or(Placement {
        x: 780,
        y: 40,
        width: 800,
        height: 650,
    });
    args.insert(
        args.len() - 1,
        format!("--window-size={},{}", placement.width, placement.height),
    );
    args.insert(
        args.len() - 1,
        format!("--window-position={},{}", placement.x, placement.y),
    );
    args
}

/// The .app folder holding a macOS executable (`X.app/Contents/MacOS/X`).
pub(crate) fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// The id of the browser's main process for this profile, from `ps`: the one process whose
/// command line has our --user-data-dir and no --type= (those are its helpers).
fn main_pid(profile: &Path) -> Option<u32> {
    let out = helper_output(Command::new("/bin/ps").args(["-axww", "-o", "pid=,command="])).ok()?;
    main_pid_in(&String::from_utf8_lossy(&out.stdout), profile)
}

pub(crate) fn main_pid_in(ps: &str, profile: &Path) -> Option<u32> {
    let dir = format!("--user-data-dir={}", profile.display());
    ps.lines().find_map(|line| {
        let line = line.trim_start();
        let (pid, command) = line.split_once(' ')?;
        let ours = command.match_indices(&dir).any(|(i, _)| {
            (i == 0 || command.as_bytes()[i - 1].is_ascii_whitespace())
                && command[i + dir.len()..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
        }) && !command.contains(" --type=");
        ours.then(|| pid.parse().ok()).flatten()
    })
}

fn signal(pid: u32, sig: &str) -> bool {
    helper_output(
        Command::new("/bin/kill")
            .args([sig, &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .map(|s| s.status.success())
    .unwrap_or(false)
}

impl Process {
    fn stop(&mut self) {
        match self {
            Process::Reused => {}
            Process::Child(child) => {
                let _ = child.kill();
                let deadline = Instant::now() + Duration::from_secs(5);
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            Process::Opened { profile, pid } => {
                let Some(pid) = pid.or_else(|| main_pid(profile)) else {
                    return;
                };
                // Asked to quit, Chrome closes its helpers and saves the profile; killed only
                // if it is still there after 5 s.
                signal(pid, "-TERM");
                let start = Instant::now();
                while signal(pid, "-0") {
                    if start.elapsed() > Duration::from_secs(5) {
                        signal(pid, "-KILL");
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
}

// Match the browser endpoint token as well as the port. A stale port file can point
// at an unrelated program that has since taken that port.
fn existing_port(profile: &Path) -> Option<u16> {
    let start = Instant::now();
    loop {
        match probe_port(profile) {
            Probe::Ours(port) => return Some(port),
            Probe::Gone => return None,
            // Taking a slow browser for a closed one would start a second one on the same
            // profile, and that one exits at once.
            Probe::Unclear if start.elapsed() >= Duration::from_secs(3) => return None,
            Probe::Unclear => thread::sleep(Duration::from_millis(100)),
        }
    }
}

pub(crate) enum Probe {
    Ours(u16),
    Gone,
    /// The port file is not complete yet, or the port is open but gave no usable answer.
    Unclear,
}

pub(crate) fn probe_port(profile: &Path) -> Probe {
    probe_port_timeout(profile, Duration::from_secs(10))
}

pub(crate) fn probe_port_timeout(profile: &Path, timeout: Duration) -> Probe {
    let text = match std::fs::read_to_string(profile.join("DevToolsActivePort")) {
        Ok(text) => text,
        // Windows refuses to read the file while the browser is writing it.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Probe::Gone,
        Err(_) => return Probe::Unclear,
    };
    let mut lines = text.lines();
    let (Some(port), Some(endpoint)) = (lines.next(), lines.next()) else {
        return Probe::Unclear;
    };
    let endpoint = endpoint.trim();
    let Ok(port) = port.trim().parse::<u16>() else {
        return Probe::Gone;
    };
    if !endpoint.starts_with("/devtools/browser/") {
        return Probe::Gone;
    }
    let version = match http_timeout(port, "GET", "/json/version", timeout) {
        Ok(body) => serde_json::from_str::<Value>(&body).ok(),
        Err(e) if e.starts_with(NO_CONNECTION) => return Probe::Gone,
        Err(_) => None,
    };
    let Some(version) = version else {
        return Probe::Unclear;
    };
    let expected = format!("ws://127.0.0.1:{port}{endpoint}");
    match version["webSocketDebuggerUrl"].as_str() {
        Some(url) if url == expected => Probe::Ours(port),
        _ => Probe::Gone,
    }
}

#[cfg(test)]
pub(crate) fn launch(profile: &Path, headless: bool) -> Result<Browser, String> {
    launch_tracked(profile, headless, None, None, false)
}

pub(crate) fn launch_tracked(
    profile: &Path,
    headless: bool,
    cleanup: Option<Arc<BrowserCleanup>>,
    geometry: Option<WindowGeometry>,
    stays: bool,
) -> Result<Browser, String> {
    if cleanup
        .as_ref()
        .is_some_and(|c| c.state.lock().unwrap().closing)
    {
        return Err("Export stopped.".into());
    }
    if let Some(port) = existing_port(profile) {
        return Ok(Browser {
            process: Process::Reused,
            port,
            cleanup: None,
            keep: true,
        });
    }
    let exe = find_browser().ok_or_else(install_browser_message)?;
    launch_executable_tracked(
        profile,
        &exe,
        headless,
        // The first start of a browser, or one right after the computer started, can take a while.
        Duration::from_secs(120),
        cleanup,
        geometry,
        stays,
    )
}

/// Whether macOS accepted the request to open the browser. The first start of a browser, or one on
/// a busy Mac, can take longer than a helper may: the browser still opens then, so go on and wait
/// for it like after any other start.
fn app_opened(result: std::io::Result<std::process::Output>, app: &Path) -> Result<(), String> {
    let detail = match result {
        Ok(output) if output.status.success() => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Ok(()),
        Ok(_) => String::new(),
        Err(e) => format!(": {e}"),
    };
    Err(format!("Could not start the browser. Try opening Chrome or Edge yourself to check that it works, then try again. ({}{detail})", app.display()))
}

#[cfg(test)]
pub(crate) fn launch_executable(
    profile: &Path,
    exe: &Path,
    headless: bool,
    timeout: Duration,
) -> Result<Browser, String> {
    launch_executable_tracked(profile, exe, headless, timeout, None, None, false)
}

fn launch_executable_tracked(
    profile: &Path,
    exe: &Path,
    headless: bool,
    timeout: Duration,
    cleanup: Option<Arc<BrowserCleanup>>,
    geometry: Option<WindowGeometry>,
    stays: bool,
) -> Result<Browser, String> {
    prepare_profile(profile)?;
    // Serialize launch and emergency stop so a quit during startup cannot miss the process.
    let mut record = cleanup.as_ref().map(|c| c.state.lock().unwrap());
    if record.as_ref().is_some_and(|r| r.closing) {
        return Err("Export stopped.".into());
    }
    let port_file = profile.join("DevToolsActivePort");
    let args = browser_args(profile, headless, geometry);
    let mut process = match app_bundle(exe).filter(|_| cfg!(target_os = "macos")) {
        Some(app) => {
            // -n: a new instance even when the person's own Chrome is open (ours has its own
            // profile); -a: this app.
            let result = helper_output(
                Command::new("/usr/bin/open")
                    .arg("-n")
                    .arg("-a")
                    .arg(&app)
                    .arg("--args")
                    .args(&args)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null()),
            );
            app_opened(result, &app)?;
            Process::Opened {
                profile: profile.to_path_buf(),
                pid: None,
            }
        }
        None => {
            let mut cmd = Command::new(exe);
            cmd.stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .args(&args);
            // Ctrl-C in a terminal goes to the whole group, and would end a browser that is to stay.
            #[cfg(unix)]
            if stays {
                std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
            }
            #[cfg(not(unix))]
            let _ = stays;
            Process::Child(
                cmd.spawn()
                    .map_err(|e| format!("Could not start the browser. Try opening Chrome or Edge yourself to check that it works, then try again. ({}: {e})", exe.display()))?,
            )
        }
    };
    if let Some(record) = record.as_mut() {
        record.process = Some((
            profile.to_path_buf(),
            match &process {
                Process::Child(child) => Some(child.id()),
                _ => None,
            },
        ));
    }
    drop(record);
    let start = Instant::now();
    loop {
        if cleanup
            .as_ref()
            .is_some_and(|c| c.state.lock().unwrap().closing)
        {
            process.stop();
            return Err("Export stopped.".into());
        }
        if let Ok(text) = std::fs::read_to_string(&port_file) {
            if let Some(port) = text.lines().next().and_then(|l| l.trim().parse().ok()) {
                if let Process::Opened { profile, pid } = &mut process {
                    *pid = main_pid(profile);
                }
                return Ok(Browser {
                    process,
                    port,
                    cleanup,
                    keep: false,
                });
            }
        }
        if let Process::Child(child) = &mut process {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if let Some(cleanup) = &cleanup {
                        cleanup.state.lock().unwrap().process = None;
                    }
                    return Err(format!(
                        "The browser closed before it was ready. Close the browser window CAD Lifeboat opened, then try again. ({status})"
                    ));
                }
                Ok(None) => {}
                Err(e) => {
                    process.stop();
                    return Err(format!("Could not check whether the browser is running. Close the browser window CAD Lifeboat opened, then try again. ({e})"));
                }
            }
        }
        if start.elapsed() >= timeout {
            process.stop();
            if let Some(cleanup) = &cleanup {
                cleanup.state.lock().unwrap().process = None;
            }
            return Err(if cfg!(target_os = "macos") {
                "The browser was not ready within 2 minutes. If your Mac asks whether to open it, click Open. Otherwise close the browser window CAD Lifeboat opened, then try again."
            } else {
                "The browser was not ready within 2 minutes. Close the browser window CAD Lifeboat opened, then try again."
            }
            .into());
        }
        thread::sleep(Duration::from_millis(200));
    }
}

const NO_CONNECTION: &str = "browser control port: ";

fn http(port: u16, method: &str, path: &str) -> Result<String, String> {
    http_timeout(port, method, path, Duration::from_secs(10))
}

fn http_timeout(port: u16, method: &str, path: &str, timeout: Duration) -> Result<String, String> {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let started = Instant::now();
    let mut s = TcpStream::connect_timeout(&address, timeout).map_err(|e| {
        if e.kind() == std::io::ErrorKind::ConnectionRefused {
            format!("{NO_CONNECTION}{e}")
        } else {
            format!("browser connection unclear: {e}")
        }
    })?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| e.to_string())?;
    // Read the head, then exactly Content-Length body bytes: the DevTools server may keep the
    // connection open after the response.
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            let want = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok());
            let body_start = end + 4;
            match want {
                Some(n) if buf.len() >= body_start + n => {
                    return Ok(
                        String::from_utf8_lossy(&buf[body_start..body_start + n]).into_owned()
                    );
                }
                _ => {}
            }
        }
        let remaining = timeout
            .checked_sub(started.elapsed())
            .filter(|d| !d.is_zero())
            .ok_or(
                "The browser stopped responding. Close its window, then click Resume to try again.",
            )?;
        s.set_read_timeout(Some(remaining))
            .map_err(|e| e.to_string())?;
        let n = s.read(&mut chunk).map_err(|e| format!("The browser stopped responding. Close its window, then click Resume to try again. ({e})"))?;
        if n == 0 {
            let text = String::from_utf8_lossy(&buf).into_owned();
            return Ok(text
                .split_once("\r\n\r\n")
                .map(|(_, b)| b.to_owned())
                .unwrap_or_default());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// Prefix of a DevTools protocol error, such as "Execution context was destroyed" while a
/// sign-in page redirects. A closed window or a failing page script reads differently.
pub(crate) const BROWSER_ERROR: &str = "browser: ";
const TAB_DISCONNECTED: &str = "The Onshape tab was closed. Click Resume to open it again.";
const WINDOW_CLOSED: &str = "The browser window was closed. Click Resume to open it again.";

pub(crate) struct Tab {
    port: u16,
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    next: u64,
    cancel: Option<Arc<AtomicBool>>,
    activate_after_navigation: Option<String>,
}

impl Tab {
    pub(crate) fn onshape(port: u16) -> Result<Tab, String> {
        let list: Value = serde_json::from_str(
            &http(port, "GET", "/json/list").map_err(|_| WINDOW_CLOSED.to_owned())?,
        )
        .map_err(|e| e.to_string())?;
        if !list
            .as_array()
            .is_some_and(|tabs| tabs.iter().any(|t| t["type"] == "page"))
        {
            return Err(WINDOW_CLOSED.into());
        }
        let mut target = list
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["type"] == "page" && t["url"].as_str().is_some_and(usable_page))
            .cloned();
        if target.is_none() {
            let made = http(port, "PUT", "/json/new?about:blank")?;
            target = serde_json::from_str(&made).ok();
        }
        let ws_url = target
            .as_ref()
            .and_then(|t| t["webSocketDebuggerUrl"].as_str())
            .ok_or("no Onshape tab")?
            .to_owned();
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let socket =
            TcpStream::connect_timeout(&address, Duration::from_secs(10)).map_err(|e| {
                format!("The browser did not respond. Restart CAD Lifeboat and try again. ({e})")
            })?;
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        socket
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        let shutdown = socket.try_clone().map_err(|e| e.to_string())?;
        let (send, receive) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let result = tungstenite::client(ws_url.as_str(), MaybeTlsStream::Plain(socket));
            let _ = send.send(result);
        });
        let (ws, _) = match receive.recv_timeout(Duration::from_secs(10)) {
            Ok(result) => result.map_err(|e| {
                format!("The browser connection failed. Restart CAD Lifeboat and try again. ({e})")
            })?,
            Err(_) => {
                let _ = shutdown.shutdown(std::net::Shutdown::Both);
                return Err(
                    "The browser connection timed out. Restart CAD Lifeboat and try again.".into(),
                );
            }
        };
        if let MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_millis(100))).ok();
        }
        let target_id = target
            .as_ref()
            .and_then(|t| t["id"].as_str())
            .map(str::to_owned);
        if let Some(id) = &target_id {
            let _ = http(port, "GET", &format!("/json/activate/{id}"));
        }
        Ok(Tab {
            port,
            ws,
            next: 1,
            cancel: None,
            activate_after_navigation: target_id,
        })
    }

    fn check_cancel(&self) -> Result<(), String> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
        {
            Err("Export stopped.".into())
        } else {
            Ok(())
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.check_cancel()?;
        let id = self.next;
        self.next += 1;
        self.ws
            .send(Message::text(
                json!({"id": id, "method": method, "params": params}).to_string(),
            ))
            .map_err(|_| TAB_DISCONNECTED.to_owned())?;
        let started = Instant::now();
        loop {
            self.check_cancel()?;
            if started.elapsed() >= Duration::from_secs(1800) {
                return Err("The browser request timed out after 30 minutes. Try exporting a smaller selection.".into());
            }
            let msg = match self.ws.read() {
                Ok(msg) => msg,
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(tungstenite::Error::Capacity(_)) => return Err("The download is too large for the browser connection. Try exporting a smaller selection.".into()),
                Err(_) => return Err(TAB_DISCONNECTED.to_owned()),
            };
            let Message::Text(text) = msg else { continue };
            let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if v["method"] == "Inspector.targetCrashed" {
                return Err("The browser tab crashed. Click Resume to try again.".into());
            }
            if v["method"] == "Inspector.detached" {
                return Err(TAB_DISCONNECTED.into());
            }
            if v["id"].as_u64() == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(format!("{BROWSER_ERROR}{err}"));
                }
                return Ok(v["result"].clone());
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn test_eval(&mut self, expression: &str) -> Result<Value, String> {
        self.eval(expression)
    }
    #[cfg(test)]
    pub(crate) fn test_crash(&mut self) -> Result<(), String> {
        let id = self.next;
        self.next += 1;
        self.ws
            .send(Message::text(
                json!({"id":id,"method":"Page.crash"}).to_string(),
            ))
            .map_err(|_| WINDOW_CLOSED.to_owned())
    }
    #[cfg(test)]
    pub(crate) fn test_command(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call(method, params)
    }
    fn eval(&mut self, expression: &str) -> Result<Value, String> {
        let r = self.call(
            "Runtime.evaluate",
            json!({"expression": expression, "awaitPromise": true, "returnByValue": true}),
        )?;
        if let Some(ex) = r.get("exceptionDetails") {
            return Err(format!(
                "page script failed: {}",
                ex["exception"]["description"].as_str().unwrap_or("unknown")
            ));
        }
        Ok(r["result"]["value"].clone())
    }

    pub(crate) fn goto(&mut self, url: &str) -> Result<(), String> {
        self.call("Page.navigate", json!({"url": url}))?;
        if let Some(id) = self.activate_after_navigation.take() {
            let _ = http(self.port, "GET", &format!("/json/activate/{id}"));
        }
        // Session probes already tolerate redirects and a page that is still loading.
        // Waiting for readyState=complete also waits for unrelated page resources.
        Ok(())
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        self.process.stop();
        if let Some(cleanup) = &self.cleanup {
            cleanup.state.lock().unwrap().process = None;
        }
    }
}
impl Browser {
    pub(crate) fn tab(&self) -> Result<Tab, String> {
        Tab::onshape(self.port)
    }
}
impl saved_sign_in::Page for Tab {
    fn command(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call(method, params)
    }
    fn eval(&mut self, expression: &str) -> Result<Value, String> {
        Tab::eval(self, expression)
    }
    fn pause(&mut self, time: Duration) -> Result<(), String> {
        self.check_cancel()?;
        thread::sleep(time);
        Ok(())
    }
}
impl Transport for Tab {
    fn sign_in_again(
        &mut self,
        origin: &str,
        press: &mut dyn FnMut() -> bool,
    ) -> Result<saved_sign_in::SignInTry, String> {
        saved_sign_in::sign_in(self, origin, press)
    }
    fn download_origin(
        &mut self,
        origin: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        self.request_to(origin, "GET", path, "", None, true, Some(output))
    }

    fn set_cancel(&mut self, cancel: Arc<AtomicBool>) {
        self.cancel = Some(cancel);
    }
    fn navigate(&mut self, origin: &str) -> Result<(), String> {
        self.goto(origin)
    }
    fn call_origin(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.request(origin, method, path, query, body, binary)
    }

    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.request("https://cad.onshape.com", method, path, query, body, binary)
    }
}
/// Whether the browser has a page open. An answer that cannot be read counts as none.
fn has_page(port: u16) -> bool {
    let list = http(port, "GET", "/json/list").unwrap_or_default();
    serde_json::from_str::<Value>(&list)
        .ok()
        .and_then(|list| Some(list.as_array()?.iter().any(|t| t["type"] == "page")))
        .unwrap_or(false)
}
/// The browser and its Onshape tab, which can both be opened again with the same profile.
pub(crate) struct Session<'a> {
    // Dropped in this order: the connection first, then the browser.
    tab: Tab,
    browser: Option<Browser>,
    opts: &'a Options,
    /// This run started the browser, so its other pages are old ones it opened again.
    started: bool,
}
impl<'a> Session<'a> {
    pub(crate) fn open(opts: &'a Options) -> Result<Self, String> {
        let mut browser = launch_tracked(
            &opts.profile_dir,
            opts.headless,
            opts.browser_cleanup.clone(),
            opts.window_geometry,
            opts.keep_browser_open,
        )?;
        let started = !matches!(browser.process, Process::Reused);
        if opts.keep_browser_open {
            browser.keep = true;
            // Open since before the app started, or since an earlier export: ours to close too.
            if let Some(cleanup) = &opts.browser_cleanup {
                let mut state = cleanup.state.lock().unwrap();
                if state.process.is_none() {
                    state.process = Some((opts.profile_dir.clone(), None));
                }
            }
        }
        if started {
            // It can be asked before its window is there, above all when it opens old pages again.
            let since = Instant::now();
            while !has_page(browser.port) && since.elapsed() < Duration::from_secs(30) {
                thread::sleep(Duration::from_millis(100));
            }
        }
        // On a Mac, a browser goes on running after its last window was closed.
        if !has_page(browser.port) {
            let _ = http(browser.port, "PUT", "/json/new?about:blank");
        }
        let tab = browser.tab()?;
        if started {
            tab.close_other_pages();
        }
        Ok(Self {
            tab,
            browser: Some(browser),
            opts,
            started,
        })
    }
}
impl Transport for Session<'_> {
    fn sign_in_again(
        &mut self,
        origin: &str,
        press: &mut dyn FnMut() -> bool,
    ) -> Result<saved_sign_in::SignInTry, String> {
        self.tab.sign_in_again(origin, press)
    }
    fn alive(&mut self) -> bool {
        self.tab.window_open()
    }
    fn restart(&mut self) -> Result<(), String> {
        let cancel = self.tab.cancel.clone();
        let mut old = self.browser.take();
        // A browser that stays open, or that this run did not start, may only have no window left.
        let reusable = old.as_ref().is_some_and(|b| b.keep);
        let port = reusable
            .then(|| existing_port(&self.opts.profile_dir))
            .flatten();
        if port.is_none() {
            // It must be gone first: two cannot share a profile.
            if let Some(browser) = old.as_mut() {
                browser.keep = matches!(browser.process, Process::Reused);
            }
            if let Some(cleanup) = &self.opts.browser_cleanup {
                if self.opts.keep_browser_open {
                    cleanup.close();
                }
            }
        }
        drop(old);
        if let Some(port) = port.or_else(|| existing_port(&self.opts.profile_dir)) {
            let _ = http(port, "PUT", "/json/new?about:blank");
        }
        *self = Self::open(self.opts)?;
        self.tab.cancel = cancel;
        Ok(())
    }
    fn set_cancel(&mut self, cancel: Arc<AtomicBool>) {
        self.tab.set_cancel(cancel);
    }
    fn navigate(&mut self, origin: &str) -> Result<(), String> {
        // On a slow computer the old pages come a moment later. Only before the first page is
        // loaded: later, another page can be the person's sign-in.
        if self.started {
            self.tab.close_other_pages();
        }
        self.tab.navigate(origin)
    }
    fn download_origin(
        &mut self,
        origin: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        self.tab.download_origin(origin, path, output)
    }
    fn call_origin(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.tab
            .call_origin(origin, method, path, query, body, binary)
    }
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        Transport::call(&mut self.tab, method, path, query, body, binary)
    }
}
/// Whether an export can use a page that is open: an empty one, a document, or where an earlier
/// export left its own page, which is Onshape's list of documents or its sign-in. Without the last
/// two, every export in a browser that stays open would leave one more page behind.
fn usable_page(url: &str) -> bool {
    if url == "about:blank" || super::parse_link(url).is_some() {
        return true;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let address = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = address.split_once('/').unwrap_or((address, ""));
    super::valid_host(host).is_some() && matches!(path, "" | "documents" | "signin")
}

impl Tab {
    /// A browser that goes on where it was also opens its old pages, and each would load Onshape
    /// again. Only this export's own page is needed.
    fn close_other_pages(&self) {
        let own = self.activate_after_navigation.as_deref();
        let Ok(body) = http(self.port, "GET", "/json/list") else {
            return;
        };
        let list: Value = serde_json::from_str(&body).unwrap_or_default();
        for page in list.as_array().into_iter().flatten() {
            if let Some(id) = page["id"]
                .as_str()
                .filter(|id| page["type"] == "page" && own.is_some_and(|own| own != *id))
            {
                let _ = http(self.port, "GET", &format!("/json/close/{id}"));
            }
        }
    }

    /// Asks only the browser on this computer. A slow or odd answer counts as open.
    pub(crate) fn window_open(&self) -> bool {
        match http_timeout(self.port, "GET", "/json/list", Duration::from_secs(5)) {
            Ok(body) => serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|list| Some(list.as_array()?.iter().any(|t| t["type"] == "page")))
                .unwrap_or(true),
            Err(e) => !e.starts_with(NO_CONNECTION),
        }
    }

    fn send_cleanup(&mut self, expression: &str) -> Result<(), String> {
        let id = self.next;
        self.next += 1;
        self.ws
            .send(Message::text(
                json!({"id":id,"method":"Runtime.evaluate",
            "params":{"expression":expression}})
                .to_string(),
            ))
            .map_err(|_| WINDOW_CLOSED.to_owned())
    }

    fn request(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.request_to(origin, method, path, query, body, binary, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn request_to(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
        mut output: Option<&mut dyn Sink>,
    ) -> Result<Response, String> {
        let started = Instant::now();
        loop {
            self.check_cancel()?;
            if started.elapsed() >= Duration::from_secs(1800) {
                return Err("The browser kept disconnecting for 30 minutes. Restart CAD Lifeboat, then click Resume.".into());
            }
            let result = self.request_once(
                origin,
                method,
                path,
                query,
                body.clone(),
                binary,
                output.as_mut().map(|sink| &mut **sink as &mut dyn Sink),
            );
            match result {
                Err(e) if e == TAB_DISCONNECTED => {
                    self.check_cancel()?;
                    let cancel = self.cancel.clone();
                    *self = Tab::onshape(self.port).map_err(|_| WINDOW_CLOSED.to_owned())?;
                    self.cancel = cancel;
                    self.goto(origin)?;
                    self.check_cancel()?;
                    if let Some(sink) = output.as_deref_mut() {
                        sink.restart()
                            .map_err(|e| format!("Could not restart download: {e}"))?;
                    }
                }
                Err(e) => return Err(e),
                Ok(response) => {
                    self.check_cancel()?;
                    return Ok(response);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn request_once(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
        output: Option<&mut dyn Sink>,
    ) -> Result<Response, String> {
        let full = if query.is_empty() {
            format!("{origin}/api/v10{path}")
        } else {
            format!("{origin}/api/v10{path}?{query}")
        };
        // The page keeps downloads by this name: two programs must never use the same one.
        let request_id = format!("{}-{}", std::process::id(), self.next);
        let args = json!({"method":method,"path":full,"body":body,"binary":binary,"request_id":request_id});
        let result = self.eval(&format!("({FETCH_JS})({args})"));
        if result.is_err() {
            let _ = read_download(
                &request_id,
                &mut |expression, cleanup| {
                    if cleanup {
                        self.send_cleanup(expression)?;
                    }
                    Err("Download interrupted.".into())
                },
                &mut std::io::sink(),
            );
        }
        let r = match result {
            Ok(r) => r,
            // The page navigated away mid-call (sign-in redirects): not on the site yet.
            Err(e) if e.contains("Target crashed") => {
                return Err("The browser tab crashed. Click Resume to try again.".into());
            }
            Err(e)
                if e.contains("Object reference chain is too long")
                    || e.contains("Cannot serialize") =>
            {
                return Err("The download is too large for the browser connection. Try exporting a smaller selection.".into());
            }
            Err(e)
                if e.starts_with(BROWSER_ERROR)
                    && (e.contains("Execution context was destroyed")
                        || e.contains("Cannot find context")
                        || e.contains("Inspected target navigated or closed")) =>
            {
                return Ok(Response {
                    status: 0,
                    text: String::new(),
                    retry_after: None,
                    remaining: None,
                })
            }
            Err(e) => return Err(e),
        };
        // Error bodies must be read for diagnostics rather than written to the file.
        let output = output.filter(|_| (200..300).contains(&r["status"].as_u64().unwrap_or(0)));
        let text = if let Some(id) = r["stream"].as_str() {
            let mut bytes = Vec::new();
            let streaming = output.is_some();
            let output = output.unwrap_or(&mut bytes);
            let mut counted = Counted {
                inner: output,
                written: 0,
            };
            read_download(
                id,
                &mut |expression, cleanup| {
                    if cleanup {
                        // Cleanup must still run after Stop. Do not wait for the pending read.
                        self.send_cleanup(expression)?;
                        return Ok(Value::Null);
                    }
                    self.eval(expression)
                },
                &mut counted,
            )?;
            let written = counted.written;
            if streaming {
                check_length(written, r["length"].as_u64())?;
                return Ok(Response {
                    status: r["status"].as_u64().unwrap_or(0) as u16,
                    text: String::new(),
                    retry_after: r["retry_after"].as_str().map(str::to_owned),
                    remaining: r["remaining"].as_str().and_then(|s| s.parse().ok()),
                });
            }
            String::from_utf8(bytes)
                .map_err(|_| "Onshape sent a download that could not be read.")?
        } else {
            r["text"].as_str().unwrap_or("").to_owned()
        };
        Ok(Response {
            status: r["status"].as_u64().unwrap_or(0) as u16,
            text,
            retry_after: r["retry_after"].as_str().map(str::to_owned),
            remaining: r["remaining"].as_str().and_then(|s| s.parse().ok()),
        })
    }
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn missing_browser_has_one_line_install_guidance() {
        let error = select_browser(vec![PathBuf::from("fake-chrome")], |_| false).unwrap_err();
        assert_eq!(error.lines().count(), 1);
        assert!(error.starts_with("Install "));
        assert!(error.contains("Chrome"));
    }

    #[test]
    fn older_profile_keeps_sign_in_and_discards_stale_port() {
        let profile = crate::test_support::tmp_dir("older-profile");
        let preferences = profile.join("Local State");
        let old = br#"{"browser":{"last_version":"100.0"}}"#;
        std::fs::write(&preferences, old).unwrap();
        std::fs::write(
            profile.join("DevToolsActivePort"),
            "1\n/devtools/browser/old\n",
        )
        .unwrap();
        prepare_profile(&profile).unwrap();
        assert_eq!(std::fs::read(preferences).unwrap(), old);
        assert!(!profile.join("DevToolsActivePort").exists());
    }

    #[cfg(unix)]
    #[test]
    fn early_exit_clears_emergency_pid() {
        let profile = crate::test_support::tmp_dir("early-exit");
        let cleanup = Arc::new(BrowserCleanup::default());
        assert!(launch_executable_tracked(
            &profile,
            Path::new("/usr/bin/false"),
            true,
            Duration::from_secs(2),
            Some(cleanup.clone()),
            None,
            false
        )
        .is_err());
        assert!(cleanup.state.lock().unwrap().process.is_none());
    }

    #[test]
    fn the_page_script_names_a_page_that_did_not_load() {
        assert!(FETCH_JS.contains(&format!("\"{}\"", fetch::NOT_LOADED)));
    }

    /// The first session starts the browser, the second finds it running.
    #[test]
    #[ignore = "starts the installed browser"]
    fn real_browser_restart() {
        let root = crate::test_support::tmp_dir("restart");
        let mut opts = Options::new(root.join("profile"), root.join("out"));
        opts.headless = true;
        let close_window = |session: &mut Session<'_>| {
            let port = session.tab.port;
            assert!(session.alive());
            let list: Value =
                serde_json::from_str(&http(port, "GET", "/json/list").unwrap()).unwrap();
            for page in list.as_array().unwrap() {
                // The browser may be gone before it answers for the last one.
                let id = page["id"].as_str().unwrap();
                let _ = http(port, "GET", &format!("/json/close/{id}"));
            }
            let started = Instant::now();
            while session.alive() {
                assert!(started.elapsed() < Duration::from_secs(30));
                thread::sleep(Duration::from_millis(100));
            }
        };
        let works = |session: &mut Session<'_>| {
            assert!(session.alive());
            session.navigate("data:text/html,open").unwrap();
        };
        let mut first = Session::open(&opts).unwrap();
        works(&mut first);
        close_window(&mut first);
        first.restart().unwrap();
        works(&mut first);
        let mut second = Session::open(&opts).unwrap();
        close_window(&mut second);
        second.restart().unwrap();
        works(&mut second);
    }

    /// The browser stays open after an export, and a sign-in cookie without an end date is still
    /// there after the app has closed the browser and a later export has started it again.
    #[test]
    #[ignore = "starts the installed browser"]
    fn real_browser_stays_open_and_keeps_the_sign_in() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let page = format!("http://{}/", server.local_addr().unwrap());
        thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            }
        });
        let root = crate::test_support::tmp_dir("keep-open");
        let cleanup = Arc::new(BrowserCleanup::default());
        let mut opts = Options::new(root.join("profile"), root.join("out"));
        opts.headless = true;
        opts.keep_browser_open = true;
        opts.browser_cleanup = Some(cleanup.clone());
        let visit = |session: &mut Session<'_>, script: &str| {
            session.navigate(&page).unwrap();
            let started = Instant::now();
            loop {
                let ready = session.tab.test_eval(
                    "location.protocol === 'http:' && document.readyState === 'complete'",
                );
                if ready == Ok(Value::Bool(true)) {
                    return session.tab.test_eval(script).unwrap();
                }
                assert!(started.elapsed() < Duration::from_secs(30));
                thread::sleep(Duration::from_millis(100));
            }
        };
        let mut first = Session::open(&opts).unwrap();
        visit(&mut first, "document.cookie = 'on=1; path=/'");
        let port = first.tab.port;
        drop(first);
        // Still the same browser.
        let mut second = Session::open(&opts).unwrap();
        assert_eq!(second.tab.port, port);
        assert_eq!(visit(&mut second, "document.cookie"), "on=1");
        drop(second);
        cleanup.close();
        assert!(existing_port(&opts.profile_dir).is_none());
        let mut third = Session::open(&opts).unwrap();
        // The old page can come late on a slow computer.
        thread::sleep(Duration::from_secs(3));
        assert_eq!(visit(&mut third, "document.cookie"), "on=1");
        let pages: Value =
            serde_json::from_str(&http(third.tab.port, "GET", "/json/list").unwrap()).unwrap();
        let open = pages
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["type"] == "page");
        assert_eq!(open.count(), 1);
        drop(third);
        cleanup.stop();
        assert!(existing_port(&opts.profile_dir).is_none());
    }

    #[test]
    fn a_page_that_an_earlier_export_left_is_used_again() {
        for url in [
            "about:blank",
            "https://cad.onshape.com",
            "https://cad.onshape.com/",
            "https://cad.onshape.com/signin",
            "https://cad.onshape.com/signin?redirect=x",
            "https://cad.onshape.com/documents",
            "https://acme.onshape.com/documents?resourceType=resourceuserowner&nodeId=0",
            "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567",
        ] {
            assert!(usable_page(url), "{url}");
        }
        for url in [
            "chrome://newtab/",
            "https://example.com/documents",
            "https://cad.onshape.com.example.com/documents",
            "http://cad.onshape.com/documents",
            "https://cad.onshape.com/help/documents",
            "https://cad.onshape.com/user/settings",
        ] {
            assert!(!usable_page(url), "{url}");
        }
    }

    #[test]
    fn closed_browser_control_port_offers_resume() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert_eq!(Tab::onshape(port).err().unwrap(), WINDOW_CLOSED);
    }

    #[cfg(unix)]
    #[test]
    fn browser_closing_during_request_offers_resume_and_reaps_process() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            drop(listener);
            let mut ws = tungstenite::accept(stream).unwrap();
            ws.read().unwrap();
            ws.close(None).unwrap();
        });
        let (ws, _) = tungstenite::connect(format!("ws://{address}").as_str()).unwrap();
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let browser = Browser {
            process: Process::Child(child),
            port: address.port(),
            cleanup: None,
            keep: false,
        };
        let mut tab = Tab {
            port: address.port(),
            ws,
            next: 1,
            cancel: None,
            activate_after_navigation: None,
        };
        let error = tab
            .request(
                "https://cad.onshape.com",
                "GET",
                "/api/documents",
                "",
                None,
                false,
            )
            .unwrap_err();
        assert!(error.contains("Resume"));
        drop(browser);
        assert!(!signal(pid, "-0"));
        server.join().unwrap();
    }

    #[test]
    fn recorded_browser_is_stopped_once() {
        let cleanup = BrowserCleanup::default();
        cleanup.state.lock().unwrap().process = Some((PathBuf::from("profile"), Some(42)));
        let mut stopped = false;
        cleanup.stop_with(|profile, pid| {
            assert_eq!(profile, Path::new("profile"));
            assert_eq!(pid, Some(42));
            stopped = true;
        });
        assert!(stopped);
        assert!(cleanup.state.lock().unwrap().closing);
        cleanup.stop_with(|_, _| panic!("already stopped"));
    }

    #[test]
    fn quit_prevents_a_late_browser_launch() {
        let cleanup = Arc::new(BrowserCleanup::default());
        cleanup.stop();
        assert!(launch_tracked(
            Path::new("unused-profile"),
            false,
            Some(cleanup),
            None,
            false
        )
        .is_err());
    }

    #[test]
    fn navigation_does_not_wait_for_page_resources() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let message = ws.read().unwrap();
            let request: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            assert_eq!(request["method"], "Page.navigate");
            ws.send(Message::text(
                json!({"id": request["id"], "result": {}}).to_string(),
            ))
            .unwrap();
            // No readyState reply: navigation must return after the command.
        });
        let (ws, _) = tungstenite::connect(format!("ws://{address}").as_str()).unwrap();
        let mut tab = Tab {
            port: address.port(),
            ws,
            next: 1,
            cancel: None,
            activate_after_navigation: None,
        };
        tab.goto("https://cad.onshape.com").unwrap();
        server.join().unwrap();
    }

    #[test]
    fn chosen_onshape_target_is_activated_and_reactivated_after_navigation() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = thread::spawn(move || {
            let accept = || {
                let start = Instant::now();
                loop {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            // macOS and Windows hand back accepted sockets in the listener's
                            // non-blocking mode.
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(Duration::from_secs(30)))
                                .unwrap();
                            return stream;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                start.elapsed() < Duration::from_secs(30),
                                "missing DevTools request"
                            );
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(e) => panic!("{e}"),
                    }
                }
            };
            let request = |stream: &mut TcpStream| {
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    bytes.push(byte[0]);
                }
                String::from_utf8(bytes).unwrap()
            };
            let reply = |stream: &mut TcpStream, body: &str| {
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            };
            let mut stream = accept();
            assert!(request(&mut stream).starts_with("GET /json/list "));
            reply(
                &mut stream,
                &json!([
                    {"id": "promo", "type": "page", "url": "https://example.org"},
                    {"id": "chosen", "type": "page", "url": "about:blank",
                     "webSocketDebuggerUrl": format!("ws://{address}/chosen")}
                ])
                .to_string(),
            );
            let mut ws = tungstenite::accept(accept()).unwrap();
            let mut stream = accept();
            assert!(request(&mut stream).starts_with("GET /json/activate/chosen "));
            // An activation failure must not prevent navigation.
            drop(stream);
            let message = ws.read().unwrap();
            let navigation: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            assert_eq!(navigation["method"], "Page.navigate");
            ws.send(Message::text(
                json!({"id": navigation["id"], "result": {}}).to_string(),
            ))
            .unwrap();
            let mut stream = accept();
            assert!(request(&mut stream).starts_with("GET /json/activate/chosen "));
            reply(&mut stream, "Target activated");
        });
        let mut tab = Tab::onshape(address.port()).unwrap();
        tab.goto("https://cad.onshape.com").unwrap();
        server.join().unwrap();
    }

    fn geometry(
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        app_x: f64,
        app_y: f64,
        scale: f64,
    ) -> WindowGeometry {
        WindowGeometry {
            app: WindowRect {
                x: app_x * scale,
                y: app_y * scale,
                width: 760.0 * scale,
                height: 720.0 * scale,
            },
            work_area: WindowRect {
                x,
                y,
                width,
                height,
            },
            scale_factor: scale,
        }
    }

    #[test]
    fn narrow_screen_keeps_browser_on_screen_and_app_left_visible() {
        let g = geometry(0.0, 0.0, 1280.0, 800.0, 252.0, 40.0, 1.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: 780,
                y: 40,
                width: 500,
                height: 650
            }
        );
        let args = browser_args(Path::new("profile"), false, Some(g));
        let expected = if cfg!(windows) {
            Placement {
                x: 753,
                y: 40,
                width: 520,
                height: 650,
            }
        } else {
            Placement {
                x: 780,
                y: 40,
                width: 500,
                height: 650,
            }
        };
        assert!(args
            .iter()
            .any(|a| a == &format!("--window-position={},{}", expected.x, expected.y)));
        assert!(args
            .iter()
            .any(|a| a == &format!("--window-size={},{}", expected.width, expected.height)));
    }

    #[test]
    fn windows_narrow_screen_reserves_border_and_minimum_width() {
        let mut g = geometry(0.0, 0.0, 1280.0, 800.0, 259.0, 0.0, 1.0);
        g.app.width = 762.0;
        let p = browser_placement_for_platform(g, true);
        assert_eq!(p.width, 520);
        assert_eq!(p.x, 753);
        assert!(p.x + p.width.max(502) + 7 <= 1280);
        assert!(p.y + p.height + 7 <= 800);
    }

    #[test]
    fn narrow_screen_app_at_right_edge_puts_browser_beside_it_on_the_left() {
        let g = geometry(0.0, 0.0, 1280.0, 800.0, 511.0, 0.0, 1.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: 0,
                y: 0,
                width: 511,
                height: 650
            }
        );
    }

    #[test]
    fn narrow_screen_app_near_right_edge_overlaps_from_the_left() {
        let g = geometry(0.0, 0.0, 1280.0, 800.0, 450.0, 0.0, 1.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: 0,
                y: 0,
                width: 500,
                height: 650
            }
        );
    }

    #[test]
    fn left_side_browser_sits_against_the_app() {
        let g = geometry(0.0, 0.0, 2560.0, 1440.0, 1800.0, 330.0, 1.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: 1000,
                y: 330,
                width: 800,
                height: 650
            }
        );
    }

    #[test]
    fn app_partly_off_screen_keeps_browser_on_screen() {
        let g = geometry(0.0, 0.0, 1280.0, 800.0, 1100.0, 0.0, 1.0);
        let p = browser_placement_for_platform(g, false);
        assert_eq!((p.x, p.width), (300, 800));
        let g = geometry(0.0, 0.0, 1280.0, 800.0, -600.0, 0.0, 1.0);
        let p = browser_placement_for_platform(g, false);
        assert_eq!((p.x, p.width), (160, 800));
    }

    #[test]
    fn scaled_screen_prefers_the_larger_side() {
        let g = geometry(0.0, 0.0, 5120.0, 2880.0, 900.0, 330.0, 2.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: 1660,
                y: 330,
                width: 800,
                height: 650
            }
        );
    }

    #[test]
    fn small_work_area_shrinks_below_minimum_only_to_fit() {
        let g = geometry(0.0, 24.0, 600.0, 500.0, 0.0, 0.0, 1.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: 100,
                y: 24,
                width: 500,
                height: 500
            }
        );
    }

    #[test]
    fn negative_monitor_origin_and_left_side_fit() {
        let g = geometry(-1920.0, 30.0, 1920.0, 1050.0, -900.0, 80.0, 1.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: -1700,
                y: 80,
                width: 800,
                height: 650
            }
        );
    }

    #[test]
    fn side_space_shrinks_browser_before_overlapping() {
        let g = geometry(0.0, 0.0, 1500.0, 900.0, 0.0, 0.0, 1.0);
        assert_eq!(
            browser_placement_for_platform(g, false),
            Placement {
                x: 760,
                y: 0,
                width: 740,
                height: 650
            }
        );
    }

    #[test]
    fn browser_window_has_bounded_size_and_separate_position() {
        let args = browser_args(Path::new("profile"), false, None);
        assert!(args.iter().any(|a| a == "--hide-crash-restore-bubble"));
        assert!(args.iter().any(|a| a == "--window-size=800,650"));
        assert!(args.iter().any(|a| a == "--window-position=780,40"));
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use crate::test_support::tmp_dir;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    fn encode(data: &[u8]) -> String {
        let mut out = String::new();
        for c in data.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i <= c.len() {
                    out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[test]
    fn a_download_must_have_the_announced_length() {
        let mut out = Vec::new();
        let mut counted = Counted {
            inner: &mut out,
            written: 0,
        };
        counted.write_all(b"12345").unwrap();
        assert_eq!(counted.written, 5);
        assert!(check_length(5, Some(5)).is_ok());
        assert!(check_length(0, Some(0)).is_ok());
        assert!(check_length(5, None).is_ok());
        let error = check_length(5, Some(9)).unwrap_err();
        assert!(error.contains("5 of 9 bytes"), "{error}");
        assert!(check_length(5, Some(4)).is_err());
    }

    #[test]
    fn decode_chunk_round_trips_every_padding_length() {
        assert_eq!(decode_chunk("").unwrap(), b"");
        assert_eq!(decode_chunk("TWFu").unwrap(), b"Man");
        assert_eq!(decode_chunk("TWE=").unwrap(), b"Ma");
        assert_eq!(decode_chunk("TQ==").unwrap(), b"M");
        let all: Vec<u8> = (0..=255).collect();
        for len in 0..=all.len() {
            let data = &all[..len];
            assert_eq!(decode_chunk(&encode(data)).unwrap(), data, "len {len}");
        }
        assert_eq!(decode_chunk("+/+/").unwrap(), [0xfb, 0xff, 0xbf]);
    }

    #[test]
    fn decode_chunk_rejects_malformed_text() {
        let invalid = "Invalid base64 download chunk.";
        for bad in [
            "T", "TQ=", "TWFuT", "T!==", "TW!u", "TWF!", "TWF=\n", "TR==",     // spare bits set
            "TWF=",     // spare bits set
            "TQ==TWFu", // padding before the end
            "TWE=TWFu", "TW=u", "T===", "====", "TQ=A", "TWFu ", "TW Fu", "TWFé", "-_-_",
        ] {
            assert_eq!(decode_chunk(bad).unwrap_err(), invalid, "{bad:?}");
        }
    }

    #[test]
    fn decode_chunk_enforces_the_one_megabyte_limit() {
        let limit = 1048576;
        let at = vec![0x5a; limit];
        assert_eq!(decode_chunk(&encode(&at)).unwrap().len(), limit);
        let over = vec![0x5a; limit + 1];
        assert_eq!(
            decode_chunk(&encode(&over)).unwrap_err(),
            "Download chunk is too large."
        );
        let way_over = "A".repeat(1398104 + 4);
        assert_eq!(
            decode_chunk(&way_over).unwrap_err(),
            "Download chunk is too large."
        );
    }

    #[test]
    fn install_message_names_the_browsers_and_the_next_step() {
        let m = install_browser_message();
        assert!(m.starts_with("Install "));
        assert!(m.ends_with("then open this app again."));
        assert!(m.contains("Chrome"));
    }

    #[test]
    fn candidates_for_each_platform() {
        let env = |home: bool| {
            move |k: &str| match k {
                "HOME" if home => Some("/home/u".into()),
                "PATH" => Some("/opt/bin:rel/bin::/usr/bin".into()),
                "ProgramFiles" => Some(r"C:\PF".into()),
                _ => None,
            }
        };
        let mac = browser_candidates("macos", &env(true));
        assert_eq!(mac.len(), 4);
        assert_eq!(
            mac[0],
            Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
        );
        assert!(mac[1].starts_with("/home/u/Applications"));
        assert_eq!(browser_candidates("macos", &env(false)).len(), 2);
        let win = browser_candidates("windows", &env(false));
        assert_eq!(win.len(), 2);
        assert!(win[0].ends_with("Google/Chrome/Application/chrome.exe"));
        assert!(win[1].ends_with("Microsoft/Edge/Application/msedge.exe"));
    }

    // PATH splitting and absolute paths are Unix rules, so this part runs on Unix only.
    #[cfg(unix)]
    #[test]
    fn linux_candidates_follow_path_then_fixed_dirs() {
        let env = |home: bool| {
            move |k: &str| match k {
                "HOME" if home => Some("/home/u".into()),
                "PATH" => Some("/opt/bin:rel/bin::/usr/bin".into()),
                _ => None,
            }
        };
        let linux = browser_candidates("linux", &env(true));
        // Relative and empty PATH entries are ignored; fixed dirs come after PATH.
        assert_eq!(linux[0], Path::new("/opt/bin/google-chrome"));
        assert!(linux.iter().all(|p| p.is_absolute()));
        assert!(!linux.iter().any(|p| p.starts_with("rel")));
        assert!(linux.contains(&PathBuf::from("/snap/bin/chromium")));
        assert!(linux.contains(&PathBuf::from(
            "/home/u/.local/share/flatpak/exports/bin/org.chromium.Chromium"
        )));
        assert!(linux.contains(&PathBuf::from(
            "/var/lib/flatpak/exports/bin/com.microsoft.Edge"
        )));
        let no_env = browser_candidates("linux", &|_| None);
        assert!(no_env.contains(&PathBuf::from("/usr/bin/microsoft-edge")));
    }

    #[cfg(unix)]
    #[test]
    fn runnable_needs_an_executable_regular_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_dir("runnable");
        let file = dir.join("browser");
        std::fs::write(&file, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!runnable(&file));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(runnable(&file));
        assert!(!runnable(&dir));
        assert!(!runnable(&dir.join("missing")));
    }

    #[test]
    fn find_browser_only_returns_something_that_runs() {
        if let Some(path) = find_browser() {
            assert!(runnable(&path));
        }
    }

    #[test]
    fn app_bundle_is_found_three_levels_up() {
        assert_eq!(
            app_bundle(Path::new("/Applications/X.app/Contents/MacOS/X")),
            Some(PathBuf::from("/Applications/X.app"))
        );
        assert_eq!(app_bundle(Path::new("/usr/bin/chromium")), None);
        assert_eq!(app_bundle(Path::new("chromium")), None);
        assert_eq!(app_bundle(Path::new("/X.app")), None);
    }

    #[test]
    fn main_pid_skips_helpers_and_other_profiles() {
        let profile = Path::new("/tmp/prof");
        let ps = "  10 /bin/sh -c x\n\
                  11 /b/chrome --type=renderer --user-data-dir=/tmp/prof\n\
                  12 /b/chrome --user-data-dir=/tmp/prof2 --x\n\
                  13 /b/chrome --user-data-dir=/tmp/prof --remote-debugging-port=0\n\
                  14 /b/chrome --user-data-dir=/tmp/prof\n";
        assert_eq!(main_pid_in(ps, profile), Some(13));
        assert_eq!(
            main_pid_in("14 /b/chrome --user-data-dir=/tmp/prof", profile),
            Some(14)
        );
        assert_eq!(
            main_pid_in("x /b/chrome --user-data-dir=/tmp/prof", profile),
            None
        );
        assert_eq!(
            main_pid_in("15 /b/chrome xx--user-data-dir=/tmp/prof", profile),
            None
        );
        assert_eq!(main_pid_in("", profile), None);
    }

    /// Read the whole request head, so closing the socket afterwards cannot reset the client.
    fn read_request(s: &mut std::net::TcpStream) {
        let mut seen = Vec::new();
        let mut buf = [0u8; 256];
        while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => seen.extend_from_slice(&buf[..n]),
            }
        }
    }

    /// Answer every connection with the same JSON body. Returns the port.
    fn serve(body: &'static str) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                read_request(&mut s);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
    }
    fn port_file(dir: &Path, text: &str) {
        std::fs::write(dir.join("DevToolsActivePort"), text).unwrap();
    }

    #[test]
    fn http_reads_exactly_the_content_length_body() {
        let port = serve(r#"{"a":1}"#);
        assert_eq!(http(port, "GET", "/json/version").unwrap(), r#"{"a":1}"#);
    }

    #[test]
    fn http_reports_a_closed_port() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        assert!(http(port, "GET", "/")
            .unwrap_err()
            .starts_with("browser control port:"));
    }

    #[test]
    fn existing_port_needs_the_matching_endpoint_token() {
        let dir = tmp_dir("port");
        assert_eq!(existing_port(&dir), None);
        let listener_body = |port_hint: u16, token: &str| -> &'static str {
            Box::leak(
                format!(r#"{{"webSocketDebuggerUrl":"ws://127.0.0.1:{port_hint}/devtools/browser/{token}"}}"#)
                    .into_boxed_str(),
            )
        };
        // Reserve a port, then serve on it with the right body.
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = probe.local_addr().unwrap().port();
        let body = listener_body(p, "tok-1");
        std::thread::spawn(move || {
            for stream in probe.incoming() {
                let Ok(mut s) = stream else { break };
                read_request(&mut s);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port_file(&dir, &format!("{p}\n/devtools/browser/tok-1\n"));
        assert_eq!(existing_port(&dir), Some(p));
        // A stale token, a foreign path, a bad port and a short file are all refused.
        port_file(&dir, &format!("{p}\n/devtools/browser/other\n"));
        assert_eq!(existing_port(&dir), None);
        port_file(&dir, &format!("{p}\n/somewhere/else\n"));
        assert_eq!(existing_port(&dir), None);
        port_file(&dir, "abc\n/devtools/browser/tok-1\n");
        assert_eq!(existing_port(&dir), None);
        port_file(&dir, &format!("{p}\n"));
        assert_eq!(existing_port(&dir), None);
        port_file(&dir, "");
        assert_eq!(existing_port(&dir), None);
    }

    #[test]
    fn a_browser_that_answers_late_is_reused() {
        let dir = tmp_dir("late-port");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // The browser has written only the first line so far.
        port_file(&dir, &port.to_string());
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let Ok(mut s) = stream else { break };
                read_request(&mut s);
                if n == 0 {
                    continue; // the first request gets no answer
                }
                let body = format!(
                    r#"{{"webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/browser/x"}}"#
                );
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let late = dir.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            port_file(&late, &format!("{port}\n/devtools/browser/x\n"));
        });
        assert_eq!(existing_port(&dir), Some(port));
        writer.join().unwrap();
    }

    #[test]
    fn existing_port_ignores_a_program_that_is_not_a_browser() {
        let dir = tmp_dir("port-foreign");
        let port = serve("<html>hello</html>");
        port_file(&dir, &format!("{port}\n/devtools/browser/tok\n"));
        assert_eq!(existing_port(&dir), None);
        let port = serve(r#"{"other":true}"#);
        port_file(&dir, &format!("{port}\n/devtools/browser/tok\n"));
        assert_eq!(existing_port(&dir), None);
    }
}

#[cfg(test)]
mod hang_limits {
    use super::*;

    #[test]
    fn system_helper_that_never_exits_is_bounded() {
        let started = Instant::now();
        #[cfg(unix)]
        let mut command = {
            let mut command = Command::new("sh");
            command.args(["-c", "while :; do :; done"]);
            command
        };
        #[cfg(windows)]
        let mut command = {
            let mut command = Command::new("cmd");
            command.args(["/C", "for /L %i in (0,0,1) do @rem waiting"]);
            command
        };
        let error = helper_output_timeout(&mut command, Duration::from_millis(50)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(error.to_string().contains("restart CAD Lifeboat"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_browser_that_opens_slowly_is_waited_for() {
        let app = Path::new("Browser.app");
        let error = |kind| Err(std::io::Error::new(kind, "reason"));
        assert_eq!(app_opened(error(std::io::ErrorKind::TimedOut), app), Ok(()));
        let missing = app_opened(error(std::io::ErrorKind::NotFound), app).unwrap_err();
        assert!(missing.ends_with("(Browser.app: reason)"), "{missing}");
        let exit = |code: &str| {
            #[cfg(unix)]
            let mut command = Command::new("sh");
            #[cfg(unix)]
            command.args(["-c", &format!("exit {code}")]);
            #[cfg(windows)]
            let mut command = Command::new("cmd");
            #[cfg(windows)]
            command.args(["/C", &format!("exit {code}")]);
            helper_output(&mut command)
        };
        assert_eq!(app_opened(exit("0"), app), Ok(()));
        let refused = app_opened(exit("1"), app).unwrap_err();
        assert!(refused.ends_with("(Browser.app)"), "{refused}");
    }

    #[test]
    fn http_trickle_cannot_extend_deadline() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            for _ in 0..100 {
                if socket.write_all(b"x").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let started = Instant::now();
        assert!(http_timeout(port, "GET", "/", Duration::from_millis(80)).is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
        server.join().unwrap();
    }
}
