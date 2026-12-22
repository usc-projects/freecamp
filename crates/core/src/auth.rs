//! Authentication: the Bandcamp `identity` cookie.
//!
//! Empirically, **`identity` is the only cookie required** to access a fan
//! collection (and to download purchased items). Freecamp therefore does **not**
//! copy or store a `cookies.txt` file: it extracts just the `identity` value and
//! keeps it in a small **encrypted** store (`auth.dat`) in the storage
//! directory selected by the user (the same directory as `config.json`:
//! portable = `data/` next to the executable, user = per-user config
//! dir). Callers
//! resolve that directory via `config::config_dir`; legacy files in the
//! user-selected storage directory are carried over by
//! [`migrate_legacy_identity`] on an explicit location change; the
//! pre-`data/` executable-directory location is never migrated.
//!
//! The encryption uses AES-256-GCM with a key derived from the executable path
//! and a fixed app salt. This is "encrypted at rest" (the value is not stored in
//! plaintext); it is obfuscation-grade, not a hardware-backed keystore.
//!
//! Credential login is the unified [`LoginSession`] flow: one HTTP client
//! and Cookie Jar for the whole procedure (login page, POST, CAPTCHA
//! retries, email-confirmation link), classified outcomes instead of a
//! single opaque error, and session verification against `/account`
//! before anything is saved. The manual `identity` paste remains as an
//! alternative. Passwords, tokens and confirmation links are never
//! logged by this module.

use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

const SALT: &[u8] = b"freecamp-auth-salt-v1";

/// Where the encrypted identity is stored. `dir` is the resolved
/// storage directory (see module docs), not necessarily the
/// executable directory.
pub fn auth_path(dir: &Path) -> PathBuf {
    dir.join("auth.dat")
}

/// Derive a 32-byte key from the storage directory path (machine/app binding).
fn derive_key(dir: &Path) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(dir.to_string_lossy().as_bytes());
    h.update(SALT);
    let out = h.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&out);
    key
}

/// Encrypt `plaintext` with the derived key. Output = nonce(12) || ciphertext.
fn encrypt(key: &[u8; 32], plaintext: &[u8]) -> Vec<u8> {
    let cipher = Aes256Gcm::new(key.into());
    let mut nonce_bytes = [0u8; 12];
    {
        use rand::Rng as _;
        rand::rng().fill_bytes(&mut nonce_bytes);
    }
    let nonce = Nonce::try_from(&nonce_bytes[..]).expect("12-byte nonce");
    let ct = cipher
        .encrypt(&nonce, plaintext)
        .unwrap_or_else(|_| Vec::new());
    let mut out = nonce_bytes.to_vec();
    out.extend_from_slice(&ct);
    out
}

/// Decrypt `data` (nonce || ciphertext). Returns `None` on any failure.
fn decrypt(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 12 {
        return None;
    }
    let cipher = Aes256Gcm::new(key.into());
    let nonce = Nonce::try_from(&data[..12]).ok()?;
    cipher.decrypt(&nonce, &data[12..]).ok()
}

/// Load the stored identity from `dir`, if any.
pub fn load_identity(dir: &Path) -> Option<String> {
    let data = std::fs::read(auth_path(dir)).ok()?;
    let key = derive_key(dir);
    let pt = decrypt(&key, &data)?;
    String::from_utf8(pt).ok()
}

/// Store the identity (encrypted) in `dir`. Creates the directory if needed.
pub fn save_identity(dir: &Path, identity: &str) -> Result<()> {
    let key = derive_key(dir);
    let data = encrypt(&key, identity.as_bytes());
    let path = auth_path(dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    std::fs::write(&path, data).map_err(|e| Error::io(&path, e))
}

/// Clear the stored identity in `dir`.
pub fn clear_identity(dir: &Path) {
    let _ = std::fs::remove_file(auth_path(dir));
}

/// Load the identity from the resolved storage directory, falling back
/// to a legacy file in the executable directory (read-only; the legacy
/// file stays in place). The fallback matters when the user switched
/// the storage location after an older build saved `auth.dat` next to
/// the executable.
pub fn load_identity_with_legacy(storage_dir: &Path, exe_dir: &Path) -> Option<String> {
    load_identity(storage_dir).or_else(|| {
        if storage_dir == exe_dir {
            None
        } else {
            load_identity(exe_dir)
        }
    })
}

/// Load the identity, migrating a legacy executable-directory file
/// into the resolved storage directory when needed. Migration
/// decrypts with the legacy key and re-encrypts with the storage-dir
/// key; the legacy file is removed only after the migrated copy
/// verifies. Returns the identity if one exists either way.
pub fn migrate_legacy_identity(storage_dir: &Path, exe_dir: &Path) -> Option<String> {
    if let Some(id) = load_identity(storage_dir) {
        return Some(id);
    }
    let id = load_identity(exe_dir)?;
    if storage_dir != exe_dir
        && save_identity(storage_dir, &id).is_ok()
        && load_identity(storage_dir).as_deref() == Some(id.as_str())
    {
        clear_identity(exe_dir);
    }
    Some(id)
}

/// Default Bandcamp origin for the login flow.
pub const DEFAULT_LOGIN_BASE: &str = "https://bandcamp.com";

/// A CAPTCHA challenge extracted from the login page/response.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptchaChallenge {
    /// Real hostname the widget must be shown on (e.g. `bandcamp.com`).
    pub host: String,
    /// reCAPTCHA site key from the current page (never hardcoded).
    pub sitekey: String,
}

/// Outcome of one login attempt. `identity` is a credential: it is
/// redacted in `Debug` output and must never be logged at a callsite.
#[derive(Clone, PartialEq)]
pub enum LoginAttempt {
    /// Identity cookie received. The caller must still verify the
    /// session via [`LoginSession::verify_session`] before saving.
    Success { identity: String },
    /// Server demands a CAPTCHA; solve and resubmit on the same session.
    CaptchaRequired { challenge: CaptchaChallenge },
    /// Server sent the user to email confirmation (`confirm_login`).
    TwoFactorRequired,
    /// Credentials rejected.
    InvalidCredentials,
    /// A submitted CAPTCHA token was rejected.
    CaptchaRejected,
    /// The user dismissed the CAPTCHA (browser closed) or solving timed out.
    CaptchaCancelled,
    /// Login page carried no usable CSRF token; nothing was submitted.
    CsrfMissing,
    /// The pasted confirmation link failed validation (host/path/scheme).
    InvalidConfirmLink,
    /// The confirmation link is expired or no longer valid.
    ConfirmLinkExpired,
    /// Response matched no known state.
    UnknownResponse { status: u16 },
}

impl std::fmt::Debug for LoginAttempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoginAttempt::Success { .. } => write!(f, "Success {{ identity: <redacted> }}"),
            LoginAttempt::CaptchaRequired { challenge } => f
                .debug_tuple("CaptchaRequired")
                .field(&format_args!("host={} sitekey=<redacted>", challenge.host))
                .finish(),
            LoginAttempt::UnknownResponse { status } => {
                write!(f, "UnknownResponse {{ status: {status} }}")
            }
            other => write!(f, "{other:?}"),
        }
    }
}

/// Result of checking a session against `/account`.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionCheck {
    /// `/account` served the signed-in page.
    Valid { username: Option<String> },
    /// `/account` bounced to the login page (or non-success): the
    /// saved/presented identity is not a working session.
    Invalid,
}

/// Extract the CSRF token from login-page HTML. Supports the meta tag
/// (`csrf-token" content="..."`) and a hidden form field
/// (`name="token" value="..."`). Returns `None` when absent/empty.
pub fn extract_csrf(html: &str) -> Option<String> {
    for marker in ["csrf-token\" content=\"", "csrf-token' content='"] {
        if let Some(pos) = html.find(marker) {
            let rest = &html[pos + marker.len()..];
            let end = rest.find(['"', '\'']).unwrap_or(rest.len());
            let v = &rest[..end];
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    for marker in ["name=\"token\"", "name='token'"] {
        if let Some(pos) = html.find(marker) {
            let rest = &html[pos + marker.len()..];
            if let Some(vp) = rest.find("value=\"").or_else(|| rest.find("value='")) {
                let after = &rest[vp + 7..];
                let end = after.find(['"', '\'']).unwrap_or(after.len());
                let v = &after[..end];
                // Only accept a value from the same tag.
                if !v.is_empty() && !after[..end].contains('<') {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Extract a reCAPTCHA site key from login-page HTML, if present.
/// Handles `data-sitekey`, JSON `"sitekey":"..."` and JS
/// `sitekey: '...'` forms. The key is read from the live page at
/// runtime, never hardcoded.
pub fn extract_sitekey(html: &str) -> Option<String> {
    const MARKERS: &[&str] = &[
        "data-sitekey=\"",
        "data-sitekey='",
        "\"sitekey\":\"",
        "\"sitekey\": \"",
        "'sitekey':'",
        "'sitekey': '",
        "sitekey: '",
        "sitekey:\"",
        "sitekey:'",
    ];
    for marker in MARKERS {
        if let Some(pos) = html.find(marker) {
            let rest = &html[pos + marker.len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(rest.len());
            let v = &rest[..end];
            if v.len() >= 20 {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn identity_from_set_cookie(headers: &reqwest::header::HeaderMap) -> Option<String> {
    for v in headers.get_all("set-cookie").iter() {
        let Ok(sc) = v.to_str() else { continue };
        if let Some(rest) = sc.strip_prefix("identity=") {
            let val = rest
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn login_page_is_2fa(final_path: &str, body_lower: &str) -> bool {
    final_path.contains("confirm_login")
        || body_lower.contains("loginconfirm")
        || body_lower.contains("twofactor-field")
        || body_lower.contains("two-factor")
        || body_lower.contains("email confirmation required")
}

fn has_invalid_credential_marker(body_lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "invalid username or password",
        "invalid email or password",
        "invalid username/password",
        "incorrect username or password",
        "incorrect email or password",
        "username or password is incorrect",
        "email or password is incorrect",
        "password is incorrect",
        "login-error",
    ];
    MARKERS.iter().any(|m| body_lower.contains(m))
}

/// Pure classification of a login POST response. Success requires an
/// actual `identity` cookie (never a lone HTML substring). Precedence:
/// 2FA page → identity cookie → invalid-credential markers → token
/// rejection → CAPTCHA demand → unknown.
pub fn classify_login_response(
    status: u16,
    final_path: &str,
    body: &str,
    identity: Option<String>,
    submitted_captcha_token: bool,
    host: &str,
) -> LoginAttempt {
    let lower = body.to_lowercase();
    if login_page_is_2fa(final_path, &lower) {
        return LoginAttempt::TwoFactorRequired;
    }
    if let Some(identity) = identity {
        if !identity.is_empty() {
            return LoginAttempt::Success { identity };
        }
    }
    if has_invalid_credential_marker(&lower) {
        return LoginAttempt::InvalidCredentials;
    }
    if submitted_captcha_token {
        return LoginAttempt::CaptchaRejected;
    }
    if let Some(sitekey) = extract_sitekey(body) {
        return LoginAttempt::CaptchaRequired {
            challenge: CaptchaChallenge {
                host: host.to_string(),
                sitekey,
            },
        };
    }
    if lower.contains("recaptcha") || lower.contains("captcha") {
        // Demand without an extractable key: report unknown so the
        // caller surfaces the server state instead of guessing.
        return LoginAttempt::UnknownResponse { status };
    }
    LoginAttempt::UnknownResponse { status }
}

/// Strict validation of a pasted email-confirmation link: HTTPS,
/// exactly `bandcamp.com`, path `/login_confirmed`.
pub fn validate_bandcamp_confirm_link(link: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(link.trim()) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str() == Some("bandcamp.com")
        && url.path() == "/login_confirmed"
}

/// One unified login process: a single HTTP client + Cookie Jar kept
/// for the login page, credential POST, CAPTCHA retries and the 2FA
/// confirmation request. Construct once per user login attempt.
pub struct LoginSession {
    client: reqwest::Client,
    jar: std::sync::Arc<reqwest::cookie::Jar>,
    base: String,
}

impl LoginSession {
    /// Session against the real Bandcamp origin.
    pub fn new() -> Result<Self> {
        Self::with_base(DEFAULT_LOGIN_BASE)
    }

    /// Session against an explicit origin (tests use a local server).
    pub fn with_base(base: &str) -> Result<Self> {
        crate::http::ensure_rustls_provider();
        let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
        let client = reqwest::Client::builder()
            .cookie_provider(jar.clone())
            .user_agent(crate::http::DEFAULT_USER_AGENT)
            .timeout(std::time::Duration::from_secs(60))
            .connect_timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|e| Error::other(format!("client: {e}")))?;
        Ok(Self {
            client,
            jar,
            base: base.trim_end_matches('/').to_string(),
        })
    }

    /// The session client (same Cookie Jar across all steps).
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    fn host(&self) -> String {
        reqwest::Url::parse(&self.base)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| "bandcamp.com".to_string())
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn identity_cookie(&self) -> Option<String> {
        use reqwest::cookie::CookieStore;
        let url = reqwest::Url::parse(&self.base).ok()?;
        let header = self.jar.cookies(&url)?;
        let text = header.to_str().ok()?;
        for pair in text.split(';') {
            let pair = pair.trim();
            if let Some(v) = pair.strip_prefix("identity=") {
                let v = v.trim().trim_matches('"');
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
        None
    }

    /// One credential submission on this session (fresh login page +
    /// CSRF each time, same jar). `captcha_token` is `Some` only on a
    /// retry after solving.
    pub async fn attempt(
        &self,
        username: &str,
        password: &str,
        captcha_token: Option<&str>,
    ) -> Result<LoginAttempt> {
        let page = self.client.get(self.url("/login")).send().await?;
        let page_url = page.url().clone();
        let page_status = page.status();
        let html = page.text().await.unwrap_or_default();
        // A login page that bounced elsewhere (already signed in) or
        // served an error screen has no form to submit.
        let csrf = extract_csrf(&html);
        let page_sitekey = extract_sitekey(&html);
        let Some(csrf) = csrf.filter(|c| !c.is_empty()) else {
            let _ = page_url;
            let _ = page_status;
            return Ok(LoginAttempt::CsrfMissing);
        };

        let mut form: Vec<(&str, &str)> = vec![
            ("username-field", username),
            ("password-field", password),
            ("token", csrf.as_str()),
        ];
        if let Some(tok) = captcha_token {
            form.push(("g-recaptcha-response", tok));
        }
        let resp = self
            .client
            .post(self.url("/login"))
            .header("Referer", self.url("/login"))
            .form(&form)
            .send()
            .await?;
        let status = resp.status().as_u16();
        let final_path = resp.url().path().to_string();
        let header_identity = identity_from_set_cookie(resp.headers());
        let body = resp.text().await.unwrap_or_default();
        let identity = self.identity_cookie().or(header_identity);

        let mut outcome = classify_login_response(
            status,
            &final_path,
            &body,
            identity,
            captcha_token.is_some(),
            &self.host(),
        );
        // CAPTCHA demand with the key known from the login page but
        // not echoed in the response: still a solvable challenge.
        if matches!(outcome, LoginAttempt::UnknownResponse { .. }) {
            if let Some(sitekey) = page_sitekey {
                let lower = body.to_lowercase();
                if lower.contains("captcha") || lower.contains("recaptcha") {
                    outcome = LoginAttempt::CaptchaRequired {
                        challenge: CaptchaChallenge {
                            host: self.host(),
                            sitekey,
                        },
                    };
                }
            }
        }
        Ok(outcome)
    }

    /// Verify the current session against `/account`. A bounce to the
    /// login page means the identity is not a working session
    /// (distinct from a network failure, which is an `Err`).
    pub async fn verify_session(&self) -> Result<SessionCheck> {
        let resp = self.client.get(self.url("/account")).send().await?;
        let final_path = resp.url().path().to_string();
        if final_path.contains("/login") || !resp.status().is_success() {
            return Ok(SessionCheck::Invalid);
        }
        let html = resp.text().await.unwrap_or_default();
        Ok(SessionCheck::Valid {
            username: extract_account_username(&html),
        })
    }

    fn link_allowed(&self, url: &reqwest::Url) -> bool {
        if validate_bandcamp_confirm_link(url.as_str()) {
            return true;
        }
        // Non-production origins (local test servers): the link must
        // match this session's own origin and expected path.
        let Ok(base) = reqwest::Url::parse(&self.base) else {
            return false;
        };
        if base.host_str() == Some("bandcamp.com") {
            return false;
        }
        url.scheme() == base.scheme()
            && url.host_str() == base.host_str()
            && url.path() == "/login_confirmed"
    }

    /// Follow a pasted `login_confirmed` email link **with this same
    /// session** (never in an external browser). The link itself is
    /// a credential and is never logged or stored by this module.
    pub async fn confirm_email_link(&self, link: &str) -> Result<LoginAttempt> {
        let Ok(url) = reqwest::Url::parse(link.trim()) else {
            return Ok(LoginAttempt::InvalidConfirmLink);
        };
        if !self.link_allowed(&url) {
            return Ok(LoginAttempt::InvalidConfirmLink);
        }
        let resp = self.client.get(url).send().await?;
        let status = resp.status().as_u16();
        let final_path = resp.url().path().to_string();
        let header_identity = identity_from_set_cookie(resp.headers());
        let body = resp.text().await.unwrap_or_default();
        let lower = body.to_lowercase();
        if let Some(identity) = self.identity_cookie().or(header_identity) {
            if !identity.is_empty() && !final_path.contains("confirm_login") {
                return Ok(LoginAttempt::Success { identity });
            }
        }
        if final_path.contains("confirm_login") || lower.contains("expired") {
            return Ok(LoginAttempt::ConfirmLinkExpired);
        }
        Ok(LoginAttempt::UnknownResponse { status })
    }
}

/// Username from a signed-in `/account` page (`"username":"..."` in
/// the embedded fan data, after HTML-entity decoding).
pub fn extract_account_username(html: &str) -> Option<String> {
    let decoded = html.replace("&quot;", "\"");
    for marker in ["\"username\":\"", "\"fanUsername\":\""] {
        if let Some(pos) = decoded.find(marker) {
            let rest = &decoded[pos + marker.len()..];
            if let Some(end) = rest.find('"') {
                let v = &rest[..end];
                if !v.is_empty()
                    && v.len() <= 100
                    && v.chars().all(|c| !c.is_whitespace() && !c.is_control())
                {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Drive the full credential flow on one session: submit, and while
/// the server demands a CAPTCHA, solve via `solve` and resubmit on
/// the **same** session (same Cookie Jar). `max_captcha_rounds`
/// bounds the solving loop; an empty solver result (browser closed)
/// yields [`LoginAttempt::CaptchaCancelled`].
pub async fn run_login<F, Fut>(
    session: &LoginSession,
    username: &str,
    password: &str,
    mut solve: F,
    max_captcha_rounds: usize,
) -> Result<LoginAttempt>
where
    F: FnMut(CaptchaChallenge) -> Fut,
    Fut: std::future::Future<Output = Result<String>>,
{
    let mut token: Option<String> = None;
    let mut rounds = 0usize;
    loop {
        let outcome = session
            .attempt(username, password, token.as_deref())
            .await?;
        match outcome {
            LoginAttempt::CaptchaRequired { challenge } => {
                if rounds >= max_captcha_rounds {
                    return Ok(LoginAttempt::CaptchaRejected);
                }
                rounds += 1;
                let solved = solve(challenge).await?;
                if solved.trim().is_empty() {
                    return Ok(LoginAttempt::CaptchaCancelled);
                }
                token = Some(solved);
            }
            LoginAttempt::CaptchaRejected => {
                if rounds >= max_captcha_rounds {
                    return Ok(LoginAttempt::CaptchaRejected);
                }
                // Fresh page/key on the next iteration.
                token = None;
            }
            other => return Ok(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_roundtrip() {
        let key = derive_key(Path::new("/tmp/fake-exe"));
        let data = encrypt(&key, b"secret-identity");
        assert_ne!(&data[12..], b"secret-identity");
        let back = decrypt(&key, &data).unwrap();
        assert_eq!(back, b"secret-identity");
    }

    #[test]
    fn wrong_key_fails() {
        let k1 = derive_key(Path::new("/a"));
        let k2 = derive_key(Path::new("/b"));
        let data = encrypt(&k1, b"x");
        assert!(decrypt(&k2, &data).is_none());
    }

    // ---- extraction / classification (pure) ----

    #[test]
    fn csrf_extraction_variants() {
        assert_eq!(
            extract_csrf(r#"<meta name="csrf-token" content="abc123">"#).as_deref(),
            Some("abc123")
        );
        assert_eq!(
            extract_csrf(r#"<input type="hidden" name="token" value="tok42">"#).as_deref(),
            Some("tok42")
        );
        assert_eq!(extract_csrf("<html>no form</html>"), None);
        assert_eq!(extract_csrf(r#"<meta name="csrf-token" content="">"#), None);
    }

    #[test]
    fn sitekey_extraction_variants() {
        let key = "6LfhSPgSAAAAAPwto_qzHuwSmjgfrkg35xXXu_8K";
        assert_eq!(
            extract_sitekey(&format!(r#"<div data-sitekey="{key}"></div>"#)).as_deref(),
            Some(key)
        );
        assert_eq!(
            extract_sitekey(&format!(r#"{{"sitekey":"{key}"}}"#)).as_deref(),
            Some(key)
        );
        assert_eq!(
            extract_sitekey(&format!("grecaptcha.render(el, {{sitekey: '{key}'}})")).as_deref(),
            Some(key)
        );
        assert_eq!(extract_sitekey("<p>hi</p>"), None);
    }

    #[test]
    fn classification_requires_identity_cookie_for_success() {
        // fanUsername substring alone is NOT success.
        let out = classify_login_response(
            200,
            "/",
            r#"{"fanUsername":"someone"}"#,
            None,
            false,
            "bandcamp.com",
        );
        assert!(!matches!(out, LoginAttempt::Success { .. }), "{out:?}");
        // Identity cookie wins.
        let out =
            classify_login_response(200, "/", "ok", Some("IDVAL".into()), false, "bandcamp.com");
        assert_eq!(
            out,
            LoginAttempt::Success {
                identity: "IDVAL".into()
            }
        );
        // 2FA beats a stray cookie.
        let out = classify_login_response(
            200,
            "/confirm_login",
            "LoginConfirm",
            Some("IDVAL".into()),
            false,
            "bandcamp.com",
        );
        assert_eq!(out, LoginAttempt::TwoFactorRequired);
        // Invalid credentials markers.
        let out = classify_login_response(
            200,
            "/login",
            "Invalid username or password.",
            None,
            false,
            "bandcamp.com",
        );
        assert_eq!(out, LoginAttempt::InvalidCredentials);
        // No token yet + sitekey present -> solvable challenge.
        let out = classify_login_response(
            200,
            "/login",
            r#"<div data-sitekey="6LfhSPgSAAAAAPwto_qzHuwSmjgfrkg35xXXu_8K"></div>"#,
            None,
            false,
            "bandcamp.com",
        );
        assert!(
            matches!(out, LoginAttempt::CaptchaRequired { .. }),
            "{out:?}"
        );
        // Token submitted but rejected.
        let out =
            classify_login_response(200, "/login", "captcha error", None, true, "bandcamp.com");
        assert_eq!(out, LoginAttempt::CaptchaRejected);
        // Nothing recognizable -> unknown with status.
        let out = classify_login_response(503, "/login", "oops", None, false, "bandcamp.com");
        assert_eq!(out, LoginAttempt::UnknownResponse { status: 503 });
    }

    #[test]
    fn success_debug_redacts_identity() {
        let out = LoginAttempt::Success {
            identity: "SUPERSECRETVALUE".into(),
        };
        assert!(!format!("{out:?}").contains("SUPERSECRETVALUE"));
    }

    #[test]
    fn confirm_link_validation_strict() {
        assert!(validate_bandcamp_confirm_link(
            "https://bandcamp.com/login_confirmed?id=1&sig=abc"
        ));
        assert!(!validate_bandcamp_confirm_link(
            "http://bandcamp.com/login_confirmed?id=1"
        ));
        assert!(!validate_bandcamp_confirm_link(
            "https://evil.example/login_confirmed?id=1&sig=x"
        ));
        assert!(!validate_bandcamp_confirm_link(
            "https://bandcamp.com.evil.example/login_confirmed?id=1"
        ));
        assert!(!validate_bandcamp_confirm_link(
            "https://bandcamp.com/login?id=1"
        ));
        assert!(!validate_bandcamp_confirm_link("not a url"));
        assert!(!validate_bandcamp_confirm_link(
            "https://sub.bandcamp.com/login_confirmed?id=1"
        ));
    }

    #[test]
    fn account_username_extraction() {
        assert_eq!(
            extract_account_username(r#"{"username":"fan_99"}"#).as_deref(),
            Some("fan_99")
        );
        assert_eq!(
            extract_account_username("{&quot;username&quot;:&quot;fan2&quot;}").as_deref(),
            Some("fan2")
        );
        assert_eq!(extract_account_username("<html>anon</html>"), None);
    }

    // ---- storage location / legacy migration ----

    #[test]
    fn identity_storage_roundtrip_and_legacy_migration() {
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join("user");
        let exe = dir.path().join("portable");
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::create_dir_all(&exe).unwrap();

        // Save in legacy exe dir, migrate to storage dir.
        save_identity(&exe, "LEGACYID").unwrap();
        assert_eq!(load_identity(&storage), None);
        assert_eq!(
            load_identity_with_legacy(&storage, &exe).as_deref(),
            Some("LEGACYID")
        );
        assert_eq!(
            migrate_legacy_identity(&storage, &exe).as_deref(),
            Some("LEGACYID")
        );
        assert_eq!(load_identity(&storage).as_deref(), Some("LEGACYID"));
        assert_eq!(
            load_identity(&exe),
            None,
            "legacy file removed after verified migration"
        );

        // Plain roundtrip + clear.
        save_identity(&storage, "NEWID").unwrap();
        assert_eq!(load_identity(&storage).as_deref(), Some("NEWID"));
        clear_identity(&storage);
        assert_eq!(load_identity(&storage), None);
    }

    #[test]
    fn portable_auth_path_is_exe_dir() {
        // Portable storage is `data/` next to the executable (phase 2);
        // the pre-`data/` executable-directory file is never consulted.
        let exe = Path::new("/some/exe");
        let dir = crate::config::config_dir(crate::config::ConfigLocation::Portable, exe);
        assert_eq!(auth_path(&dir), Path::new("/some/exe/data/auth.dat"));
    }

    // ---- local-server integration ----

    struct Script {
        csrf_present: bool,
        posts: std::sync::atomic::AtomicUsize,
    }

    async fn start_script(script: std::sync::Arc<Script>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let script = script.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break p + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let clen: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + clen {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = String::from_utf8_lossy(&buf[header_end..]).to_string();
                    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                    let path_only = path.split('?').next().unwrap_or("").to_string();
                    let (status, cookie, resp_body): (&str, Option<&str>, String) = match path_only
                        .as_str()
                    {
                        "/login" if head.starts_with("GET") => {
                            let csrf = if script.csrf_present {
                                r#"<meta name="csrf-token" content="TESTCSRF">"#
                            } else {
                                ""
                            };
                            (
                                "200 OK",
                                None,
                                format!(
                                    "<html>{csrf}<div class=\"g-recaptcha\" data-sitekey=\"6LfhSPgSAAAAAPwto_qzHuwSmjgfrkg35xXXu_8K\"></div></html>"
                                ),
                            )
                        }
                        "/login" => {
                            script
                                .posts
                                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            if body.contains("password-field=wrongpass") {
                                (
                                    "200 OK",
                                    None,
                                    "<p>Invalid username or password.</p>".into(),
                                )
                            } else if body.contains("username-field=twofa") {
                                (
                                    "200 OK",
                                    None,
                                    "<div>LoginConfirm email confirmation required</div>".into(),
                                )
                            } else if body.contains("g-recaptcha-response=good-token") {
                                (
                                    "200 OK",
                                    Some("identity=TESTIDENTITY; Path=/"),
                                    r#"{"fanUsername":"testfan"}"#.into(),
                                )
                            } else if body.contains("g-recaptcha-response=") {
                                (
                                    "200 OK",
                                    None,
                                    "<p>recaptcha error</p><div data-sitekey=\"6LfhSPgSAAAAAPwto_qzHuwSmjgfrkg35xXXu_8K\"></div>".into(),
                                )
                            } else {
                                (
                                    "200 OK",
                                    None,
                                    "<div data-sitekey=\"6LfhSPgSAAAAAPwto_qzHuwSmjgfrkg35xXXu_8K\"></div>".into(),
                                )
                            }
                        }
                        "/account" => (
                            "200 OK",
                            None,
                            r#"{"fan_data":{"username":"testfan","fan_id":42}}"#.into(),
                        ),
                        "/login_confirmed" => (
                            "200 OK",
                            Some("identity=TESTIDENTITY2; Path=/"),
                            "confirmed".into(),
                        ),
                        _ => ("404 Not Found", None, "nope".into()),
                    };
                    let mut resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n",
                        resp_body.len()
                    );
                    if let Some(c) = cookie {
                        resp.push_str(&format!("Set-Cookie: {c}\r\n"));
                    }
                    resp.push_str("\r\n");
                    resp.push_str(&resp_body);
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        base
    }

    fn script(csrf_present: bool) -> std::sync::Arc<Script> {
        std::sync::Arc::new(Script {
            csrf_present,
            posts: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    #[tokio::test]
    async fn login_with_captcha_solver_succeeds_and_verifies() {
        let base = start_script(script(true)).await;
        let session = LoginSession::with_base(&base).unwrap();
        let out = run_login(
            &session,
            "fan",
            "pw",
            |_ch| async { Ok("good-token".to_string()) },
            3,
        )
        .await
        .unwrap();
        match out {
            LoginAttempt::Success { identity } => assert_eq!(identity, "TESTIDENTITY"),
            other => panic!("expected Success, got {other:?}"),
        }
        assert_eq!(
            session.verify_session().await.unwrap(),
            SessionCheck::Valid {
                username: Some("testfan".into())
            }
        );
    }

    #[tokio::test]
    async fn rejected_captcha_then_retry_succeeds_on_same_session() {
        let base = start_script(script(true)).await;
        let session = LoginSession::with_base(&base).unwrap();
        let mut calls = 0usize;
        let out = run_login(
            &session,
            "fan",
            "pw",
            |_ch| {
                calls += 1;
                let tok = if calls == 1 {
                    "bad-token"
                } else {
                    "good-token"
                };
                async move { Ok(tok.to_string()) }
            },
            3,
        )
        .await
        .unwrap();
        assert!(
            matches!(out, LoginAttempt::Success { .. }),
            "expected Success after retry, got {out:?}"
        );
        assert_eq!(calls, 2);
    }

    #[tokio::test]
    async fn invalid_credentials_never_calls_solver() {
        let base = start_script(script(true)).await;
        let session = LoginSession::with_base(&base).unwrap();
        let mut calls = 0usize;
        let out = run_login(
            &session,
            "fan",
            "wrongpass",
            |_ch| {
                calls += 1;
                async { Ok("good-token".to_string()) }
            },
            3,
        )
        .await
        .unwrap();
        assert_eq!(out, LoginAttempt::InvalidCredentials);
        assert_eq!(calls, 0);
    }

    #[tokio::test]
    async fn captcha_browser_closed_is_cancelled() {
        let base = start_script(script(true)).await;
        let session = LoginSession::with_base(&base).unwrap();
        let out = run_login(&session, "fan", "pw", |_ch| async { Ok(String::new()) }, 3)
            .await
            .unwrap();
        assert_eq!(out, LoginAttempt::CaptchaCancelled);
    }

    #[tokio::test]
    async fn captcha_timeout_surfaces_as_error() {
        let base = start_script(script(true)).await;
        let session = LoginSession::with_base(&base).unwrap();
        let err = run_login(
            &session,
            "fan",
            "pw",
            |_ch| async { Err(Error::other("captcha not solved (timeout)")) },
            3,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("timeout"), "{err}");
    }

    #[tokio::test]
    async fn missing_csrf_submits_nothing() {
        let sc = script(false);
        let posts = sc.clone();
        let base = start_script(sc).await;
        let session = LoginSession::with_base(&base).unwrap();
        let out = session.attempt("fan", "pw", None).await.unwrap();
        assert_eq!(out, LoginAttempt::CsrfMissing);
        assert_eq!(posts.posts.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn two_factor_flow_and_hostile_link() {
        let base = start_script(script(true)).await;
        let session = LoginSession::with_base(&base).unwrap();
        let out = session.attempt("twofa", "pw", None).await.unwrap();
        assert_eq!(out, LoginAttempt::TwoFactorRequired);
        // Hostile/invalid links are rejected without any request.
        let bad = session
            .confirm_email_link("https://evil.example/login_confirmed?id=1&sig=x")
            .await
            .unwrap();
        assert_eq!(bad, LoginAttempt::InvalidConfirmLink);
        let bad2 = session
            .confirm_email_link(&format!("{base}/login?id=1"))
            .await
            .unwrap();
        assert_eq!(bad2, LoginAttempt::InvalidConfirmLink);
        // The real link (test origin) completes the login in-session.
        let link = format!("{base}/login_confirmed?id=9&sig=z");
        let out = session.confirm_email_link(&link).await.unwrap();
        match out {
            LoginAttempt::Success { identity } => assert_eq!(identity, "TESTIDENTITY2"),
            other => panic!("expected Success, got {other:?}"),
        }
        assert!(matches!(
            session.verify_session().await.unwrap(),
            SessionCheck::Valid { .. }
        ));
    }
}
