use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command};
use std::time::Instant;
use tungstenite::{stream::MaybeTlsStream, Message, WebSocket};
const FETCH_JS: &str = r#"async ({method, path, body, binary}) => {
  const headers = {Accept: binary ? "*/*" : "application/json;charset=UTF-8; qs=0.09"};
  if (body !== null) {
    headers["Content-Type"] = "application/json";
    const x = document.cookie.split("; ").find(c => c.startsWith("XSRF-TOKEN="));
    if (x) headers["X-XSRF-TOKEN"] = decodeURIComponent(x.slice(11));
  }
  const r = await fetch(path, {method, headers, credentials: "same-origin", body: body === null ? undefined : JSON.stringify(body)});
  return {status: r.status, text: await r.text(), retry_after: r.headers.get("Retry-After")};
}"#;

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn find_browser() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        for app in ["Google Chrome", "Microsoft Edge"] {
            c.push(PathBuf::from(format!(
                "/Applications/{app}.app/Contents/MacOS/{app}"
            )));
            c.push(home().join(format!("Applications/{app}.app/Contents/MacOS/{app}")));
        }
    } else if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(root) = std::env::var_os(var) {
                let root = PathBuf::from(root);
                c.push(root.join(r"Google\Chrome\Application\chrome.exe"));
                c.push(root.join(r"Microsoft\Edge\Application\msedge.exe"));
            }
        }
    } else {
        for name in ["google-chrome", "google-chrome-stable", "microsoft-edge"] {
            for dir in ["/usr/bin", "/usr/local/bin", "/snap/bin"] {
                c.push(Path::new(dir).join(name));
            }
        }
    }
    c.into_iter().find(|p| p.is_file())
}

// ---------- the browser ----------
pub(crate) struct Browser {
    child: Child,
    port: u16,
}

pub(crate) fn launch(profile: &Path, headless: bool) -> Result<Browser, String> {
    let exe = find_browser()
        .ok_or("Install Google Chrome, or use Microsoft Edge, then open this app again.")?;
    std::fs::create_dir_all(profile)
        .map_err(|e| format!("Cannot create the browser profile folder: {e}"))?;
    let port_file = profile.join("DevToolsActivePort");
    let _ = std::fs::remove_file(&port_file);
    let mut cmd = Command::new(&exe);
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if headless {
        cmd.arg("--headless=new");
    }
    cmd.arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--remote-debugging-port=0",
            "--remote-allow-origins=http://127.0.0.1",
            "--no-first-run",
            "--no-default-browser-check",
            "--new-window",
        ]);
    let mut child = cmd
        .arg("about:blank")
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", exe.display()))?;
    let start = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(&port_file) {
            if let Some(port) = text.lines().next().and_then(|l| l.trim().parse().ok()) {
                return Ok(Browser { child, port });
            }
        }
        if start.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            return Err("The browser started but did not open its control port. Close all its windows and try again.".into());
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn http(port: u16, method: &str, path: &str) -> Result<String, String> {
    let mut s = TcpStream::connect(("127.0.0.1", port))
        .map_err(|e| format!("browser control port: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok();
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
        let n = s.read(&mut chunk).map_err(|e| e.to_string())?;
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

pub(crate) struct Tab {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    next: u64,
}

impl Tab {
    pub(crate) fn onshape(port: u16) -> Result<Tab, String> {
        let list: Value =
            serde_json::from_str(&http(port, "GET", "/json/list")?).map_err(|e| e.to_string())?;
        let mut target = list
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| {
                t["type"] == "page"
                    && t["url"]
                        .as_str()
                        .is_some_and(|u| u == "about:blank" || super::parse_link(u).is_some())
            })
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
        let (ws, _) =
            tungstenite::connect(ws_url.as_str()).map_err(|e| format!("browser tab: {e}"))?;
        if let MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_secs(300))).ok();
        }
        Ok(Tab { ws, next: 1 })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        self.ws
            .send(Message::text(
                json!({"id": id, "method": method, "params": params}).to_string(),
            ))
            .map_err(|e| format!("browser: {e}"))?;
        loop {
            let msg = self.ws.read().map_err(|_| {
                "The browser window was closed. Click Export to open it again.".to_owned()
            })?;
            let Message::Text(text) = msg else { continue };
            let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if v["id"].as_u64() == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(format!("browser: {err}"));
                }
                return Ok(v["result"].clone());
            }
        }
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
        let start = Instant::now();
        thread::sleep(Duration::from_millis(500));
        while start.elapsed() < Duration::from_secs(60) {
            if self.eval("document.readyState")?.as_str() == Some("complete") {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(300));
        }
        Err("Onshape did not finish loading. Check your connection and click Export again.".into())
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Browser {
    pub(crate) fn tab(&self) -> Result<Tab, String> {
        Tab::onshape(self.port)
    }
}
impl Transport for Tab {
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
impl Tab {
    fn request(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let full = if query.is_empty() {
            format!("{origin}/api/v10{path}")
        } else {
            format!("{origin}/api/v10{path}?{query}")
        };
        let args = json!({"method":method,"path":full,"body":body,"binary":binary});
        let r = self.eval(&format!("({FETCH_JS})({args})"))?;
        Ok(Response {
            status: r["status"].as_u64().unwrap_or(0) as u16,
            text: r["text"].as_str().unwrap_or("").into(),
            retry_after: r["retry_after"].as_str().map(str::to_owned),
        })
    }
}
