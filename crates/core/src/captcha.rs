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
    let browser = crate::browser::find()?;
    solve_with(browser, challenge, timeout).await
}

/// Solve using a **specific** browser (e.g. user-selected).
///
/// Detects the browser being closed without solving (aborts early), waits for
/// the token, then closes the browser and cleans up the temp profile.
pub async fn solve_with(
    browser: crate::browser::Browser,
    challenge: Challenge,
    timeout: std::time::Duration,
) -> Result<String> {
    let (tx, rx) = mpsc::channel::<String>();
    tracing::info!(state = "LAUNCH_REQUESTED", browser = %browser.name, "captcha session");
    let (proxy, material) = start_proxy(challenge.clone(), tx)?;
    let port = proxy.port;

    let url = format!("https://{}{}", challenge.host, CAPTCHA_PATH);
    let proxy_url = format!("http://127.0.0.1:{port}");
    let mut launched =
        crate::browser_launch::launch(&browser, &proxy_url, &url, Some(&material.spki_b64))?;
    tracing::info!(
        state = "PROCESS_CREATED",
        launcher = launched.launcher_pid(),
        "launcher spawned"
    );

    // Wait for the REAL browser process (launcher may exit early). This is a
    // PROCESS-STARTUP timeout, distinct from the page/token timeout.
    let startup = std::time::Duration::from_secs(30);
    match crate::browser_launch::wait_for_browser_process(&launched.profile_dir, startup) {
        Ok(pid) => {
            launched.browser_pid = Some(pid);
            tracing::info!(
                state = "BROWSER_PROCESS_DETECTED",
                pid,
                "browser process detected"
            );
        }
        Err(e) => {
            tracing::warn!(state = "BROWSER_START_TIMEOUT", error = %e, "browser process not detected; dumping diagnostics");
            crate::browser_launch::log_process_diagnostics();
            proxy.shutdown();
            launched.close();
            return Err(e);
        }
    }

    // Firefox: import the Root CA into the temp profile's NSS db (certutil).
    if browser.kind == crate::browser::BrowserKind::Firefox {
        if let Err(e) = crate::browser_launch::import_firefox_ca(
            &browser.path,
            &launched.profile_dir,
            &material.ca_der,
        ) {
            tracing::warn!(error = %e, "Firefox profile CA import failed; continuing without CA trust (manual exception may be needed)");
        }
    }

    // Poll for token; abort if the actual browser exits without solving.
    let deadline = tokio::time::Instant::now() + timeout;
    let token = loop {
        if let Ok(t) = rx.try_recv() {
            break t;
        }
        // Session is alive while ANY process references the temp profile
        // (the launcher may exit; the real browser keeps the profile).
        let alive = crate::browser_launch::profile_in_use(&launched.profile_dir);
        if !alive {
            tracing::info!(state = "BROWSER_EXITED", profile = %launched.profile_dir.display(), "no process references the profile");
            proxy.shutdown();
            let _ = std::fs::remove_dir_all(&launched.profile_dir);
            return Ok(String::new());
        }
        if tokio::time::Instant::now() > deadline {
            proxy.shutdown();
            launched.close();
            return Err(Error::other("captcha not solved (timeout)"));
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };

    proxy.shutdown();
    // Brief pause so the user can see the "solved" state before it closes.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    launched.close();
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
fn start_proxy(
    challenge: Challenge,
    tx: mpsc::Sender<String>,
) -> Result<(ProxyHandle, TlsMaterial)> {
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
    let material = tls_config(&host)?;
    let tls = material.cfg.clone();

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
            let tls = tls.clone();
            thread::spawn(move || {
                let _ = handle_conn(stream, &host, &sitekey, &tx, &stop, tls);
            });
        }
    });

    Ok((ProxyHandle { port, stop }, material))
}

/// Handle one client connection (one request, keep-alive not needed).
fn handle_conn(
    mut stream: TcpStream,
    target_host: &str,
    sitekey: &str,
    tx: &mpsc::Sender<String>,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    tls: Arc<rustls::ServerConfig>,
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
            tracing::info!(host, "intercepted target CONNECT (TLS MITM captcha route)");
            return serve_tls(stream, tls, sitekey, tx, stop);
        }
        tracing::debug!(host, "forward CONNECT (tunnel)");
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
    tracing::debug!(host, path, "forward HTTP upstream");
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

/// The captcha HTML page.
///
/// Bandcamp's login uses **invisible reCAPTCHA** (its JS calls
/// `Captcha.renderInvisible()` then `execute(callback)`), not a checkbox and
/// not v3 score. We reproduce that: render invisible, then execute to obtain a
/// token (a challenge may appear if Google deems it necessary).
fn captcha_page(sitekey: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8">
<title>Freecamp captcha</title>
<script src="https://www.google.com/recaptcha/api.js?onload=onReady&render=explicit" async defer></script>
<style>body{{font-family:sans-serif;padding:2rem}}</style></head>
<body><h1>Freecamp captcha</h1>
<p id="status">Preparing…</p>
<div id="rc"></div>
<script>
var widgetId=null;
function onReady(){{
  try {{
    if(!window.grecaptcha){{document.getElementById('status').textContent='grecaptcha missing';return;}}
    widgetId=grecaptcha.render('rc',{{sitekey:'{sitekey}',invisible:true,callback:onSubmit}});
    document.getElementById('status').textContent='Executing…';
    grecaptcha.execute(widgetId);
  }}catch(e){{document.getElementById('status').textContent='ERR:'+e;}}
}}
function onSubmit(t){{fetch('{TOKEN_PATH}',{{method:'POST',body:t}});}}
</script></body></html>"#
    )
}

/// Install the ring CryptoProvider once (reqwest + our rustls may enable both
/// ring and aws-lc-rs, so rustls cannot auto-select). Safe to call repeatedly.
fn ensure_crypto_provider() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    if rustls::crypto::ring::default_provider()
        .install_default()
        .is_err()
    {
        // Another provider was already installed; that is fine.
        tracing::debug!("a CryptoProvider was already installed");
    }
}

/// Build a proper TLS config for the target host (MITM only for it):
/// a temporary Root CA + a server cert signed by it (valid dates, SAN, EKU).
/// Returns (ServerConfig, leaf_cert_der).
fn tls_config(host: &str) -> Result<TlsMaterial> {
    ensure_crypto_provider();
    use rcgen::{
        BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
        KeyUsagePurpose,
    };
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

    let now = time::OffsetDateTime::now_utc();

    // Temporary Root CA (distinct subject, CA:TRUE, keyCertSign/cRLSign).
    let mut ca =
        CertificateParams::new(vec![]).map_err(|e| Error::other(format!("ca params: {e}")))?;
    ca.distinguished_name
        .push(DnType::CommonName, "Freecamp Local Root CA");
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    ca.not_before = now - time::Duration::days(1);
    ca.not_after = now + time::Duration::days(365);
    let ca_key = KeyPair::generate().map_err(|e| Error::other(format!("ca key: {e}")))?;
    let ca_cert = ca
        .self_signed(&ca_key)
        .map_err(|e| Error::other(format!("ca self-sign: {e}")))?;

    // Server cert (subject CN=host, issuer=CA, SAN, serverAuth, CA:FALSE).
    let mut srv = CertificateParams::new(vec![host.to_string()])
        .map_err(|e| Error::other(format!("srv params: {e}")))?;
    srv.distinguished_name
        .push(DnType::CommonName, host.to_string());
    srv.is_ca = IsCa::NoCa;
    srv.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    srv.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    srv.not_before = now - time::Duration::days(1);
    srv.not_after = now + time::Duration::days(365);
    let srv_key = KeyPair::generate().map_err(|e| Error::other(format!("srv key: {e}")))?;
    let srv_cert = srv
        .signed_by(&srv_key, &ca_cert, &ca_key)
        .map_err(|e| Error::other(format!("srv sign: {e}")))?;

    let cert_der = srv_cert.der().to_vec();
    let ca_der = ca_cert.der().to_vec();
    let leaf = CertificateDer::from(cert_der.clone());
    let ca = CertificateDer::from(ca_der.clone());
    let privkey = PrivateKeyDer::Pkcs8(srv_key.serialize_der().into());
    let cfg = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![leaf, ca], privkey)
        .map_err(|e| Error::other(format!("tls config: {e}")))?;

    // SHA-256 of the leaf SubjectPublicKeyInfo (for Chromium SPKI exception).
    let spki = build_spki(srv_key.public_key_raw());
    let spki_hash = ring::digest::digest(&ring::digest::SHA256, &spki);
    let spki_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        spki_hash.as_ref(),
    );

    Ok(TlsMaterial {
        cfg: std::sync::Arc::new(cfg),
        leaf_der: cert_der,
        ca_der,
        spki_b64,
    })
}

/// TLS material for one session.
pub struct TlsMaterial {
    pub cfg: std::sync::Arc<rustls::ServerConfig>,
    pub leaf_der: Vec<u8>,
    pub ca_der: Vec<u8>,
    pub spki_b64: String,
}

/// Build the DER-encoded SubjectPublicKeyInfo for an ECDSA P-256 raw public key
/// (0x04 || X || Y), with the standard P-256 SPKI prefix.
fn build_spki(raw: &[u8]) -> Vec<u8> {
    // SEQUENCE { SEQUENCE { OID ecPublicKey, OID prime256v1 }, BIT STRING { 0x04 X Y } }
    let mut spki = vec![
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    spki.extend_from_slice(raw);
    spki
}

/// Serve the captcha page over TLS (inside a CONNECT tunnel) for the target.
fn serve_tls(
    stream: TcpStream,
    cfg: Arc<rustls::ServerConfig>,
    sitekey: &str,
    tx: &mpsc::Sender<String>,
    stop: &Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<()> {
    // CRITICAL: reply 200 Connection Established BEFORE the TLS handshake,
    // otherwise the browser waits for it and never sends the ClientHello.
    let mut stream = stream;
    stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    stream.flush()?;
    tracing::info!("serve_tls: sent 200 Connection Established, starting TLS handshake");
    let conn = rustls::ServerConnection::new(cfg).map_err(std::io::Error::other)?;
    let mut tls = rustls::StreamOwned::new(conn, stream);
    tracing::info!("TLS handshake started");
    // Read the decrypted request headers (drives the handshake).
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    let header_end;
    loop {
        let n = match tls.read(&mut tmp) {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(error = %e, "TLS handshake failed");
                return Err(e);
            }
        };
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
    let sni = tls.conn.server_name().unwrap_or("");
    let ver = tls
        .conn
        .protocol_version()
        .map(|v| v.as_str().unwrap_or("?"))
        .unwrap_or("?");
    tracing::info!(sni, version = ver, "TLS handshake completed");
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    if method == "POST" && path.starts_with(TOKEN_PATH) {
        let clen = header_get(&head, "content-length")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = buf[header_end..].to_vec();
        while body.len() < clen {
            let n = tls.read(&mut tmp)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        let token = String::from_utf8_lossy(&body).trim().to_string();
        tracing::info!(state = "CAPTCHA_TOKEN_RECEIVED", "token captured");
        let _ = tx.send(token);
        let _ =
            tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        return Ok(());
    }
    let page = captcha_page(sitekey);
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        page.len(),
        page
    );
    tls.write_all(resp.as_bytes())?;
    Ok(())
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
        assert!(p.contains("invisible:true"));
    }
}
