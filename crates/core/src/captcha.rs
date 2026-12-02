//! Local captcha solving via a tiny MITM HTTP proxy + the user's browser.
//!
//! reCAPTCHA locks its widget to the real site's hostname (localhost is refused
//! since 2017). This module sidesteps that **without any TLS certs or browser
//! extension**:
//!
//! 1. A tiny HTTP proxy listens on `127.0.0.1:<port>`.
//! 2. The user's browser is launched with `--proxy-server=127.0.0.1:<port>` and
//!    a throwaway profile, opening `http://<real-host>/__freecamp_captcha`.
//! 3. The proxy answers that request with a small HTML page embedding the
//!    reCAPTCHA widget for `sitekey`. Because the address bar shows the **real
//!    hostname**, reCAPTCHA's domain check passes.
//! 4. All other requests (google.com, gstatic.com, cloudflare, …) are proxied
//!    transparently to the real internet.
//! 5. When the user solves the captcha, the page POSTs the token back to
//!    `http://<real-host>/__freecamp_token`; the proxy captures it, signals the
//!    caller, and the browser window is closed.
//!
//! This is intended for **local** use (the app runs on the user's machine).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

use crate::error::{Error, Result};

/// A captcha challenge to solve.
#[derive(Debug, Clone)]
pub struct Challenge {
    /// The real hostname the widget must appear on (e.g. `bandcamp.com`).
    pub host: String,
    /// The reCAPTCHA site key.
    pub sitekey: String,
}

const CAPTCHA_PATH: &str = "/__freecamp_captcha";
const TOKEN_PATH: &str = "/__freecamp_token";

/// Solve a challenge by launching the user's browser through a local proxy.
///
/// Returns the `g-recaptcha-response` token. Blocks until solved or `timeout`.
pub async fn solve(challenge: Challenge, timeout: std::time::Duration) -> Result<String> {
    let (tx, rx) = mpsc::channel::<String>();
    let proxy = start_proxy(challenge.clone(), tx)?;
    let port = proxy.port;

    launch_browser(&challenge.host, port)?;

    let token = rx
        .recv_timeout(timeout)
        .map_err(|_| Error::other("captcha not solved (timeout)"))?;
    proxy.shutdown();
    Ok(token)
}

/// A running proxy handle.
struct ProxyHandle {
    port: u16,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl ProxyHandle {
    fn shutdown(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Start the proxy on a free port. Returns a handle with the chosen port.
fn start_proxy(challenge: Challenge, tx: mpsc::Sender<String>) -> Result<ProxyHandle> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| Error::other(format!("proxy bind: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| Error::other(format!("proxy addr: {e}")))?
        .port();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop2 = stop.clone();
    let host = challenge.host.clone();
    let sitekey = challenge.sitekey.clone();

    thread::spawn(move || {
        for stream in listener.incoming() {
            if stop2.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else { continue };
            let host = host.clone();
            let sitekey = sitekey.clone();
            let tx = tx.clone();
            let stop = stop2.clone();
            thread::spawn(move || {
                let _ = handle_conn(stream, &host, &sitekey, &tx, &stop);
            });
        }
    });

    Ok(ProxyHandle { port, stop })
}

/// Handle one client connection (one request, keep-alive not needed).
fn handle_conn(
    mut stream: TcpStream,
    target_host: &str,
    sitekey: &str,
    tx: &mpsc::Sender<String>,
    stop: &Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<()> {
    // Read request line + headers.
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    let header_end;
    loop {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return Ok(());
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    // CONNECT (https) → tunnel, unless it's our target (we use http for target).
    if method == "CONNECT" {
        let hostport = target;
        let host = hostport.split(':').next().unwrap_or("");
        if host.eq_ignore_ascii_case(target_host) {
            // We don't serve https; but be graceful.
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\n\r\n");
            return Ok(());
        }
        return tunnel(stream, hostport);
    }

    // Absolute-URI request (forward proxy style). Extract host + path.
    let (host, path) = split_target(target);

    if host.eq_ignore_ascii_case(target_host) {
        // Our captcha page / token endpoint.
        if method == "POST" && path.starts_with(TOKEN_PATH) {
            let clen = header_get(&head, "content-length")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            // Read body (may already be partially in buf).
            let mut body = buf[header_end..].to_vec();
            while body.len() < clen {
                let n = stream.read(&mut tmp)?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
            }
            let token = String::from_utf8_lossy(&body).trim().to_string();
            let _ = tx.send(token);
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(());
        }
        // Serve the captcha page.
        let page = captcha_page(sitekey);
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            page.len(),
            page
        );
        stream.write_all(resp.as_bytes())?;
        return Ok(());
    }

    // Forward to the real host (plain HTTP only).
    forward_http(&mut stream, &host, &path, &head, header_end, &buf, &mut tmp)
}

/// Forward a plain-HTTP request to the real host and relay the response.
fn forward_http(
    client: &mut TcpStream,
    host: &str,
    path: &str,
    _head: &str,
    _header_end: usize,
    _buf: &[u8],
    tmp: &mut [u8; 1024],
) -> std::io::Result<()> {
    let mut upstream = TcpStream::connect((host, 80))?;
    // Rebuild a minimal origin-form request.
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    upstream.write_all(req.as_bytes())?;
    // Relay response.
    loop {
        let n = upstream.read(tmp)?;
        if n == 0 {
            break;
        }
        client.write_all(&tmp[..n])?;
    }
    Ok(())
}

/// Tunnel a CONNECT (https) connection transparently.
fn tunnel(mut client: TcpStream, hostport: &str) -> std::io::Result<()> {
    let mut upstream = TcpStream::connect(hostport)?;
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    let mut c = client.try_clone()?;
    let _ = c.set_read_timeout(None);
    // Bidirectional relay: client->upstream in a thread, upstream->client here.
    let mut up2 = upstream.try_clone()?;
    let t = thread::spawn(move || {
        let mut tmp = [0u8; 8192];
        loop {
            match c.read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if up2.write_all(&tmp[..n]).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut tmp = [0u8; 8192];
    loop {
        match upstream.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if client.write_all(&tmp[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = t.join();
    Ok(())
}

/// The captcha HTML page (reCAPTCHA v2 checkbox).
fn captcha_page(sitekey: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8">
<title>Freecamp captcha</title>
<script src="https://www.google.com/recaptcha/api.js" async defer></script>
<style>body{{font-family:sans-serif;padding:2rem}}</style></head>
<body><h1>Freecamp captcha</h1>
<p>Solve the captcha; the window closes automatically.</p>
<div class="g-recaptcha" data-sitekey="{sitekey}" data-callback="onSubmit"></div>
<script>
function onSubmit(t){{fetch('{TOKEN_PATH}',{{method:'POST',body:t}});}}
</script></body></html>"#
    )
}

/// Launch the system browser through the proxy at the target host.
fn launch_browser(host: &str, port: u16) -> Result<()> {
    let url = format!("http://{host}{CAPTCHA_PATH}");
    let proxy = format!("http://127.0.0.1:{port}");
    let profile = std::env::temp_dir().join(format!("freecamp_captcha_{port}"));
    let _ = std::fs::create_dir_all(&profile);

    let browser = find_browser()?;

    match browser.kind {
        BrowserKind::Chromium => {
            std::process::Command::new(&browser.path)
                .arg(format!("--proxy-server={proxy}"))
                .arg(format!("--user-data-dir={}", profile.display()))
                .arg("--no-first-run")
                .arg("--no-default-browser-check")
                .arg(&url)
                .spawn()
                .map_err(|e| Error::other(format!("launch {}: {e}", browser.path.display())))?;
        }
        BrowserKind::Firefox => {
            // Firefox uses a prefs file, not --proxy-server.
            let prefs = profile.join("user.js");
            let _ = std::fs::write(
                &prefs,
                format!(
                    "user_pref(\"network.proxy.type\", 1);\nuser_pref(\"network.proxy.http\", \"127.0.0.1\");\nuser_pref(\"network.proxy.http_port\", {port});\nuser_pref(\"network.proxy.no_proxies_on\", \"localhost, 127.0.0.1\");\n"
                ),
            );
            std::process::Command::new(&browser.path)
                .arg("--profile")
                .arg(&profile)
                .arg("--no-remote")
                .arg(&url)
                .spawn()
                .map_err(|e| Error::other(format!("launch {}: {e}", browser.path.display())))?;
        }
    }
    Ok(())
}

/// A found browser.
struct Browser {
    path: std::path::PathBuf,
    kind: BrowserKind,
}

#[derive(PartialEq)]
enum BrowserKind {
    Chromium,
    Firefox,
}

/// Find an installed browser, checking PATH and standard install locations.
fn find_browser() -> Result<Browser> {
    let mut cands: Vec<(std::path::PathBuf, BrowserKind)> = Vec::new();
    let mut checked: Vec<String> = Vec::new();

    let env_paths: Vec<std::path::PathBuf> = if cfg!(windows) {
        let pf = std::env::var("ProgramFiles")
            .or_else(|_| std::env::var("ProgramW6432"))
            .unwrap_or_else(|_| "C:\\Program Files".into());
        let pf86 =
            std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into());
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        vec![
            std::path::PathBuf::from(&pf).join("Google/Chrome/Application/chrome.exe"),
            std::path::PathBuf::from(&pf86).join("Google/Chrome/Application/chrome.exe"),
            std::path::PathBuf::from(&local).join("Google/Chrome/Application/chrome.exe"),
            std::path::PathBuf::from(&pf).join("Microsoft/Edge/Application/msedge.exe"),
            std::path::PathBuf::from(&pf86).join("Microsoft/Edge/Application/msedge.exe"),
            std::path::PathBuf::from(&local).join("Microsoft/Edge/Application/msedge.exe"),
            std::path::PathBuf::from(&pf).join("BraveSoftware/Brave-Browser/Application/brave.exe"),
            std::path::PathBuf::from(&pf86)
                .join("BraveSoftware/Brave-Browser/Application/brave.exe"),
            std::path::PathBuf::from(&pf).join("Mozilla Firefox/firefox.exe"),
            std::path::PathBuf::from(&pf86).join("Mozilla Firefox/firefox.exe"),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            std::path::PathBuf::from(
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            ),
            std::path::PathBuf::from(
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            ),
            std::path::PathBuf::from(
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            ),
            std::path::PathBuf::from("/Applications/Firefox.app/Contents/MacOS/firefox"),
        ]
    } else {
        vec![
            std::path::PathBuf::from("/usr/bin/google-chrome"),
            std::path::PathBuf::from("/usr/bin/chromium"),
            std::path::PathBuf::from("/usr/bin/chromium-browser"),
            std::path::PathBuf::from("/usr/bin/brave-browser"),
            std::path::PathBuf::from("/usr/bin/microsoft-edge"),
            std::path::PathBuf::from("/usr/bin/firefox"),
            std::path::PathBuf::from("/snap/bin/brave"),
            std::path::PathBuf::from("/snap/bin/firefox"),
        ]
    };

    for p in &env_paths {
        checked.push(p.display().to_string());
        if p.exists() {
            let kind = if p.to_string_lossy().to_lowercase().contains("firefox") {
                BrowserKind::Firefox
            } else {
                BrowserKind::Chromium
            };
            cands.push((p.clone(), kind));
        }
    }

    // PATH names.
    let path_names = [
        ("google-chrome", BrowserKind::Chromium),
        ("google-chrome-stable", BrowserKind::Chromium),
        ("chromium", BrowserKind::Chromium),
        ("chromium-browser", BrowserKind::Chromium),
        ("brave-browser", BrowserKind::Chromium),
        ("brave", BrowserKind::Chromium),
        ("microsoft-edge", BrowserKind::Chromium),
        ("firefox", BrowserKind::Firefox),
    ];
    for (name, kind) in path_names {
        checked.push(format!("PATH:{name}"));
        if let Some(p) = in_path(name) {
            cands.push((p, kind));
        }
    }

    // Windows fallback: `where`.
    if cfg!(windows) {
        for name in ["chrome", "msedge", "brave", "firefox"] {
            if let Some(p) = where_cmd(name) {
                checked.push(format!("where:{name}={}", p.display()));
                let kind = if name == "firefox" {
                    BrowserKind::Firefox
                } else {
                    BrowserKind::Chromium
                };
                cands.push((p, kind));
            }
        }
    }

    if let Some((path, kind)) = cands.into_iter().next() {
        return Ok(Browser { path, kind });
    }

    let mut msg = String::from("no supported browser found. Checked:\n");
    for c in checked {
        msg.push_str("  - ");
        msg.push_str(&c);
        msg.push('\n');
    }
    msg.push_str("OS hint: if this is a headless/remote box, run Freecamp on the machine that has the browser.\n");
    Err(Error::other(msg))
}

/// Windows `where` fallback.
fn where_cmd(name: &str) -> Option<std::path::PathBuf> {
    let out = std::process::Command::new("where")
        .arg(name)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .map(|l| l.trim().to_string())
        .find(|l| !l.is_empty())
        .map(std::path::PathBuf::from)
}

/// Look up an executable in PATH (cross-platform, no external `which`).
fn in_path(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        if cfg!(windows) {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

fn split_target(target: &str) -> (String, String) {
    if let Some(rest) = target.strip_prefix("http://") {
        let (host, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        (host.to_string(), path.to_string())
    } else {
        (String::new(), target.to_string())
    }
}

fn header_get<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    for line in head.split("\r\n").skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case(name) {
                return Some(v.trim());
            }
        }
    }
    None
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_target_works() {
        assert_eq!(
            split_target("http://bandcamp.com/x/y"),
            ("bandcamp.com".to_string(), "/x/y".to_string())
        );
        assert_eq!(
            split_target("http://bandcamp.com"),
            ("bandcamp.com".to_string(), "/".to_string())
        );
    }

    #[test]
    fn captcha_page_has_sitekey() {
        let p = captcha_page("ABC123");
        assert!(p.contains("ABC123"));
        assert!(p.contains("recaptcha/api.js"));
    }
}
