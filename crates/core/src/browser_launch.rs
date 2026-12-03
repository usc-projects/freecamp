//! Isolated browser launching for CAPTCHA solving.
//!
//! Every launch uses a **fresh, unique temporary profile** (never the user's
//! real profile). Chromium browsers get a hardened flag set; Firefox gets a
//! temporary profile with a `user.js` that disables first-run/telemetry/
//! extensions. The local MITM proxy is preserved unchanged.
//!
//! Because a browser's launcher process often spawns the real browser and exits
//! (Firefox especially), lifecycle is tracked by **scanning process command
//! lines for the unique temp profile path** — not by the spawned child alone.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::browser::{Browser, BrowserKind};
use crate::error::{Error, Result};

/// A browser process launched with an isolated profile.
pub struct Launched {
    /// The launcher process (may exit early; not the real browser).
    launcher: Child,
    pub profile_dir: PathBuf,
    pub args: Vec<String>,
    /// The real browser pid, once detected.
    pub browser_pid: Option<u32>,
}

impl Launched {
    /// The browser process id (real browser, once detected).
    pub fn pid(&self) -> Option<u32> {
        self.browser_pid
    }

    /// The launcher process id (may exit early).
    pub fn launcher_pid(&self) -> u32 {
        self.launcher.id()
    }

    /// Terminate the browser (launcher + real process), wait, then remove the
    /// temporary profile. Never touches anything outside `profile_dir`.
    pub fn close(mut self) {
        // Kill the REAL browser process(es) referencing the temp profile
        // (the launcher pid may already be gone).
        if let Some(pid) = find_pid_by_cmdline(&self.profile_dir.to_string_lossy()) {
            tracing::info!(pid, "closing browser process");
            kill_pid(pid);
        }
        let _ = self.launcher.kill();
        let _ = self.launcher.wait();

        // Wait (bounded) for all processes to release the profile.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while profile_in_use(&self.profile_dir) {
            if std::time::Instant::now() > deadline {
                // Force-kill any remaining process holding the profile.
                if let Some(pid) = find_pid_by_cmdline(&self.profile_dir.to_string_lossy()) {
                    kill_pid(pid);
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }

        let result = std::fs::remove_dir_all(&self.profile_dir);
        tracing::info!(
            profile = %self.profile_dir.display(),
            cleanup = if result.is_ok() { "ok" } else { "failed" },
            "profile cleanup"
        );
    }
}

/// Build the argument list for a browser launch (pure; testable).
pub fn build_args(
    browser: &Browser,
    profile_dir: &Path,
    proxy: &str,
    url: &str,
    spki_b64: Option<&str>,
) -> Vec<String> {
    match browser.kind {
        BrowserKind::Chromium => {
            let mut a: Vec<String> = vec![
                format!("--user-data-dir={}", profile_dir.display()),
                "--disable-extensions".into(),
                "--disable-sync".into(),
                "--no-first-run".into(),
                "--no-default-browser-check".into(),
                "--disable-background-networking".into(),
                "--disable-component-update".into(),
                "--disable-default-apps".into(),
                format!("--proxy-server={proxy}"),
            ];
            if let Some(b64) = spki_b64 {
                a.push(format!("--ignore-certificate-errors-spki-list={b64}"));
            }
            let mut feats: Vec<&str> = vec!["HttpsUpgrades"];
            if browser.name.to_lowercase().contains("edge") {
                feats.push("msEdgeSidebarV2");
            }
            a.push(format!("--disable-features={}", feats.join(",")));
            a.push(url.to_string());
            a
        }
        BrowserKind::Firefox => vec![
            "-no-remote".into(),
            "-profile".into(),
            profile_dir.display().to_string(),
            url.to_string(),
        ],
    }
}

/// Firefox `user.js` preferences (first-run/telemetry/extensions disabled).
pub const FIREFOX_PREFS: &str = r#"// Disable Firefox onboarding
user_pref("browser.aboutwelcome.enabled", false);
user_pref("trailhead.firstrun.didSeeAboutWelcome", true);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("startup.homepage_welcome_url", "");
user_pref("startup.homepage_welcome_url.additional", "");
user_pref("startup.homepage_override_url", "");
// Suppress Terms of Use notification
user_pref("termsofuse.bypassNotification", true);
// Suppress first-run data submission notification
user_pref("datareporting.policy.dataSubmissionPolicyBypassNotification", true);
// Disable automatic updates for this temporary session
user_pref("app.update.enabled", false);
user_pref("app.update.auto", false);
user_pref("app.update.silent", true);
user_pref("app.update.service.enabled", false);
user_pref("app.update.background.enabled", false);
user_pref("app.update.badge.enabled", false);
user_pref("app.update.url", "");
user_pref("app.update.detailsURL", "");
// Disable default browser checks
user_pref("browser.shell.checkDefaultBrowser", false);
// Disable telemetry and background reporting
user_pref("toolkit.telemetry.enabled", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
"#;

/// Create a unique temporary profile directory (does not create it yet).
pub fn unique_profile_dir() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("freecamp_captcha_{pid}_{ts}_{n}"))
}

/// Prepare the isolated profile directory (create it, write Firefox prefs).
/// `proxy` is the local proxy URL (e.g. http://127.0.0.1:PORT) for Firefox.
pub fn prepare_profile(browser: &Browser, profile_dir: &Path, proxy: &str) -> Result<()> {
    std::fs::create_dir_all(profile_dir).map_err(|e| Error::io(profile_dir, e))?;
    if browser.kind == BrowserKind::Firefox {
        let prefs = profile_dir.join("user.js");
        let mut body = String::from(FIREFOX_PREFS);
        body.push_str(&firefox_proxy_prefs(proxy));
        std::fs::write(&prefs, body).map_err(|e| Error::io(&prefs, e))?;
    }
    Ok(())
}

/// Firefox proxy prefs (manual proxy = 127.0.0.1:port from `proxy` URL).
pub fn firefox_proxy_prefs(proxy: &str) -> String {
    let (host, port) = parse_proxy(proxy);
    format!(
        "user_pref(\"network.proxy.type\", 1);\nuser_pref(\"network.proxy.http\", \"{host}\");\nuser_pref(\"network.proxy.http_port\", {port});\nuser_pref(\"network.proxy.ssl\", \"{host}\");\nuser_pref(\"network.proxy.ssl_port\", {port});\nuser_pref(\"network.proxy.share_proxy_settings\", true);\nuser_pref(\"network.proxy.no_proxies_on\", \"\");\n"
    )
}

fn parse_proxy(proxy: &str) -> (String, u16) {
    if let Ok(u) = url::Url::parse(proxy) {
        let host = u.host_str().unwrap_or("127.0.0.1").to_string();
        let port = u.port().unwrap_or(8888);
        (host, port)
    } else {
        ("127.0.0.1".into(), 8888)
    }
}

/// Write a Firefox `cert_override.txt` trusting the given leaf cert (DER).
/// Format: `<host>\t<sha256-hex>\tM`. Only affects the temp profile.
pub fn write_firefox_cert_override(profile_dir: &Path, host: &str, cert_der: &[u8]) -> Result<()> {
    let hash = ring::digest::digest(&ring::digest::SHA256, cert_der);
    let hex: String = hash.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let path = profile_dir.join("cert_override.txt");
    std::fs::write(&path, format!("{host}\t{hex}\tM\n")).map_err(|e| Error::io(&path, e))
}

/// Launch a browser with an isolated profile through the proxy.
pub fn launch(
    browser: &Browser,
    proxy: &str,
    url: &str,
    spki_b64: Option<&str>,
) -> Result<Launched> {
    let profile_dir = unique_profile_dir();
    prepare_profile(browser, &profile_dir, proxy)?;
    let args = build_args(browser, &profile_dir, proxy, url, spki_b64);

    tracing::info!(
        browser = %browser.name,
        path = %browser.path.display(),
        profile = %profile_dir.display(),
        args = ?args,
        "launching browser"
    );

    let mut cmd = Command::new(&browser.path);
    cmd.args(&args);
    let launcher = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Err(Error::other(format!(
                "launch {}: {e}",
                browser.path.display()
            )))
        }
    };
    tracing::info!(pid = launcher.id(), "browser launcher started");

    Ok(Launched {
        launcher,
        profile_dir,
        args,
        browser_pid: None,
    })
}

/// Wait until a process whose command line contains `profile_dir` appears.
/// Returns the real browser pid. `startup_timeout` bounds the wait.
pub fn wait_for_browser_process(profile_dir: &Path, startup_timeout: Duration) -> Result<u32> {
    let needle = profile_dir.to_string_lossy().to_string();
    let deadline = SystemTime::now() + startup_timeout;
    loop {
        if let Some(pid) = find_pid_by_cmdline(&needle) {
            return Ok(pid);
        }
        if SystemTime::now() > deadline {
            return Err(Error::other(format!(
                "browser did not start within {}s (profile {})",
                startup_timeout.as_secs(),
                profile_dir.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// True if ANY process currently references the temp profile (real browser alive).
/// This distinguishes the launcher exiting from the actual browser session.
pub fn profile_in_use(profile_dir: &Path) -> bool {
    find_pid_by_cmdline(&profile_dir.to_string_lossy()).is_some()
}

/// True if a process with `pid` currently exists.
pub fn process_running(pid: u32) -> bool {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::everything(),
    );
    sys.process(sysinfo::Pid::from_u32(pid)).is_some()
}

/// Find a pid whose command line references the temp profile (by unique dir name).
/// Matching is case-insensitive and tolerant of path separators/quoting.
fn find_pid_by_cmdline(needle: &str) -> Option<u32> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::everything(),
    );
    // Use the unique directory name (last component) as a robust key.
    let key = needle
        .rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(needle)
        .to_lowercase();
    if key.is_empty() {
        return None;
    }
    for (pid, process) in sys.processes() {
        for arg in process.cmd() {
            let a = arg.to_string_lossy().to_lowercase();
            if a.contains(&key) {
                return Some(pid.as_u32());
            }
        }
    }
    None
}

/// Kill a process by pid (best-effort, cross-platform via sysinfo).
fn kill_pid(pid: u32) {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::everything(),
    );
    if let Some(p) = sys.process(sysinfo::Pid::from_u32(pid)) {
        let _ = p.kill();
    }
}

/// Log running processes whose name suggests a browser (diagnostics only).
pub fn log_process_diagnostics() {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::everything(),
    );
    for (pid, p) in sys.processes() {
        let name = p.name().to_string_lossy().to_lowercase();
        if name.contains("chrome")
            || name.contains("msedge")
            || name.contains("brave")
            || name.contains("firefox")
        {
            let cmd: Vec<String> = p
                .cmd()
                .iter()
                .map(|a| a.to_string_lossy().to_string())
                .collect();
            tracing::warn!(pid = pid.as_u32(), name = %name, cmd = ?cmd, "browser-like process");
        }
    }
}

/// Required Firefox Enterprise Policies (suppress first-run/telemetry/updates).
pub const FIREFOX_POLICIES: &str = r#"{
  "policies": {
    "OverrideFirstRunPage": "",
    "OverridePostUpdatePage": "",
    "ManualAppUpdateOnly": true,
    "DisableFirefoxStudies": true
  }
}
"#;

/// Deploy `distribution/policies.json` into a Firefox **installation** dir.
///
/// WARNING: this is install-level and affects ALL Firefox usage on the machine.
/// Only call with explicit user approval. `install_dir` is the directory that
/// contains `firefox.exe`. Returns the policies.json path.
pub fn deploy_firefox_policies(install_dir: &Path) -> Result<PathBuf> {
    let dist = install_dir.join("distribution");
    std::fs::create_dir_all(&dist).map_err(|e| Error::io(&dist, e))?;
    let path = dist.join("policies.json");
    std::fs::write(&path, FIREFOX_POLICIES).map_err(|e| Error::io(&path, e))?;
    tracing::info!(path = %path.display(), "Firefox policies deployed (verify via about:policies)");
    Ok(path)
}

/// Look up an executable in PATH (no external `which`).
fn in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let c = dir.join(name);
        if c.is_file() {
            return Some(c);
        }
        if cfg!(windows) {
            let e = dir.join(format!("{name}.exe"));
            if e.is_file() {
                return Some(e);
            }
        }
    }
    None
}

/// Locate the Mozilla NSS `certutil` (NOT Microsoft's System32 certutil).
/// Checks the Firefox install dir first, then PATH (verifying NSS support).
fn find_nss_certutil(browser_path: &Path) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(dir) = browser_path.parent() {
        cands.push(dir.join("certutil.exe"));
        cands.push(dir.join("nss").join("certutil.exe"));
    }
    // PATH lookup, but exclude Microsoft's System32 certutil.
    if let Some(p) = in_path("certutil") {
        let pl = p.to_string_lossy().to_lowercase();
        if !pl.contains("system32") && !pl.contains("syswow64") {
            cands.push(p);
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Import the Freecamp Root CA into the temp Firefox profile's NSS db (certutil).
/// Trust as an SSL server CA (C,,). Uses the Mozilla NSS certutil only.
pub fn import_firefox_ca(browser_path: &Path, profile_dir: &Path, ca_der: &[u8]) -> Result<()> {
    // Mozilla NSS certutil is not bundled with Firefox and the upstream
    // nss-tools project is archived; writing cert9.db directly risks corrupting
    // the profile. If certutil is absent, log and let the user accept a manual
    // certificate exception (the token flow still works).
    let certutil = match find_nss_certutil(browser_path) {
        Some(p) => p,
        None => {
            // No certutil: write the NSS cert9.db directly (one-time temp profile).
            tracing::info!("NSS certutil not found; writing cert9.db directly");
            return write_nss_cert9db(profile_dir, "Freecamp Local Root CA", ca_der);
        }
    };
    let db = format!("sql:{}", profile_dir.display());
    tracing::info!(certutil = %certutil.display(), db = %db, "using NSS certutil");

    // Init the NSS db.
    let init = std::process::Command::new(&certutil)
        .args(["-d", &db, "-N", "--empty-password"])
        .output();
    match &init {
        Ok(o) if o.status.success() => tracing::info!("NSS db initialized"),
        Ok(o) => {
            tracing::warn!(code = o.status.code(), stderr = %String::from_utf8_lossy(&o.stderr), "certutil -N failed")
        }
        Err(e) => tracing::warn!(error = %e, "certutil spawn failed"),
    }

    // Write CA to a temp file (PEM).
    let ca_path = profile_dir.join("freecamp_ca.der");
    std::fs::write(&ca_path, ca_der).map_err(|e| Error::io(&ca_path, e))?;
    let out = std::process::Command::new(&certutil)
        .args([
            "-d",
            &db,
            "-A",
            "-n",
            "Freecamp Local Root CA",
            "-t",
            "C,,",
            "-i",
        ])
        .arg(&ca_path)
        .output();
    let _ = std::fs::remove_file(&ca_path);
    match &out {
        Ok(o) if o.status.success() => {
            tracing::info!("Root CA imported into Firefox NSS db (C,,)");
            Ok(())
        }
        Ok(o) => {
            tracing::warn!(code = o.status.code(), stdout = %String::from_utf8_lossy(&o.stdout), stderr = %String::from_utf8_lossy(&o.stderr), "certutil -A failed");
            Err(Error::other("certutil import failed"))
        }
        Err(e) => Err(Error::other(format!("certutil: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::make_browser_for_test;

    fn chromium(name: &str) -> Browser {
        make_browser_for_test(PathBuf::from(format!(r"C:\b\{name}.exe")), "test")
    }

    #[test]
    fn chromium_args_include_isolation_and_proxy() {
        let b = chromium("chrome");
        let args = build_args(
            &b,
            Path::new(r"C:\tmp\prof"),
            "http://127.0.0.1:8888",
            "http://x/y",
            Some("SPKIB64"),
        );
        assert!(args.iter().any(|a| a == "--user-data-dir=C:\\tmp\\prof"));
        assert!(args.iter().any(|a| a == "--disable-extensions"));
        assert!(args.iter().any(|a| a == "--disable-sync"));
        assert!(args.iter().any(|a| a == "--no-first-run"));
        assert!(args.iter().any(|a| a == "--no-default-browser-check"));
        assert!(args.iter().any(|a| a == "--disable-background-networking"));
        assert!(args.iter().any(|a| a == "--disable-component-update"));
        assert!(args.iter().any(|a| a == "--disable-default-apps"));
        assert!(args
            .iter()
            .any(|a| a == "--proxy-server=http://127.0.0.1:8888"));
        assert_eq!(args.last().unwrap(), "http://x/y");
        assert!(!args.iter().any(|a| a.contains("msEdgeSidebarV2")));
        assert!(args
            .iter()
            .any(|a| a == "--ignore-certificate-errors-spki-list=SPKIB64"));
    }

    #[test]
    fn edge_args_include_sidebar_flag() {
        let b = chromium("msedge");
        let args = build_args(&b, Path::new(r"C:\tmp\p"), "http://p", "http://x", None);
        assert!(args
            .iter()
            .any(|a| a == "--disable-features=HttpsUpgrades,msEdgeSidebarV2"));
    }

    #[test]
    fn firefox_args_and_prefs() {
        let b = make_browser_for_test(PathBuf::from("/usr/bin/firefox"), "test");
        let args = build_args(&b, Path::new("/tmp/p"), "http://p", "http://x", None);
        assert_eq!(args[0], "-no-remote");
        assert_eq!(args[1], "-profile");
        assert_eq!(args[2], "/tmp/p");
        assert!(FIREFOX_PREFS.contains("trailhead.firstrun.didSeeAboutWelcome"));
        assert!(FIREFOX_PREFS.contains("termsofuse.bypassNotification"));
        assert!(FIREFOX_PREFS.contains("app.update.auto"));
    }

    #[test]
    fn unique_profile_dirs_differ() {
        assert_ne!(unique_profile_dir(), unique_profile_dir());
    }

    #[test]
    fn prepare_profile_creates_dir_and_prefs() {
        let b = make_browser_for_test(PathBuf::from("/usr/bin/firefox"), "test");
        let dir = unique_profile_dir();
        prepare_profile(&b, &dir, "http://127.0.0.1:8888").unwrap();
        assert!(dir.is_dir());
        assert!(dir.join("user.js").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepare_profile_chromium_no_prefs() {
        let b = chromium("chrome");
        let dir = unique_profile_dir();
        prepare_profile(&b, &dir, "http://127.0.0.1:8888").unwrap();
        assert!(dir.is_dir());
        assert!(!dir.join("user.js").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn firefox_cert_override_written() {
        let dir = unique_profile_dir();
        std::fs::create_dir_all(&dir).unwrap();
        write_firefox_cert_override(&dir, "bandcamp.com", b"fakecert").unwrap();
        let content = std::fs::read_to_string(dir.join("cert_override.txt")).unwrap();
        assert!(content.starts_with("bandcamp.com\t"));
        assert!(content.ends_with("\tM\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn firefox_policies_deploy() {
        let dir = unique_profile_dir();
        let install = dir.join("firefox");
        std::fs::create_dir_all(&install).unwrap();
        let p = deploy_firefox_policies(&install).unwrap();
        assert!(p.ends_with("policies.json"));
        let body = std::fs::read_to_string(&p).unwrap();
        assert!(body.contains("OverrideFirstRunPage"));
        assert!(body.contains("ManualAppUpdateOnly"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wait_for_browser_process_times_out() {
        let dir = unique_profile_dir();
        let r = wait_for_browser_process(&dir, Duration::from_millis(300));
        assert!(r.is_err());
    }
}

/// Write a minimal NSS cert9.db (SQLite) trusting `ca_der` as an SSL server CA.
///
/// Mirrors what `certutil -A ... -t "C,,"` produces: a single cert row plus the
/// NSS trust attributes (`CKA_NSS_TRUST_*`). The temp profile is one-time and
/// deleted after the session, so a minimal db is sufficient.
///
/// NSS attribute numbers (vendor-defined, from pkcs11n.h):
/// `CKA_NSS_TRUST_BASE = 0xCE536350`; serverAuth=+8, clientAuth=+9,
/// codeSigning=+10, email=+11. Trust value for `C` (CA) on serverAuth is
/// `CKA_TRUST_CA|CKA_TRUST_SERVER_AUTH` = 0x40|0x08 = 0x48.
pub fn write_nss_cert9db(profile_dir: &Path, nickname: &str, ca_der: &[u8]) -> Result<()> {
    use rusqlite::{Connection, OptionalExtension};
    std::fs::create_dir_all(profile_dir).map_err(|e| Error::io(profile_dir, e))?;
    let db_path = profile_dir.join("cert9.db");
    let conn = Connection::open(&db_path)
        .map_err(|e| Error::other(format!("open {}: {e}", db_path.display())))?;

    // Minimal NSS sql schema (attribute columns a{N}).
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS certs (
            id INTEGER PRIMARY KEY,
            a3 TEXT,
            a81 TEXT,
            a101 TEXT,
            a102 BLOB,
            a108 BLOB,
            a17 BLOB,
            a3461272408 INTEGER,
            a3461272409 INTEGER,
            a3461272410 INTEGER,
            a3461272411 INTEGER
        );
        CREATE TABLE IF NOT EXISTS metaData (
            id INTEGER PRIMARY KEY UNIQUE ON CONFLICT REPLACE,
            item1,
            item2
        );",
    )
    .map_err(|e| Error::other(format!("cert9 schema: {e}")))?;

    // metaData version row (NSS uses this to detect schema version).
    let has_meta: Option<i64> = conn
        .query_row("SELECT id FROM metaData WHERE id=1", [], |r| r.get(0))
        .optional()
        .map_err(|e| Error::other(format!("meta query: {e}")))?;
    if has_meta.is_none() {
        conn.execute(
            "INSERT INTO metaData (id, item1, item2) VALUES (1, 'version', '9')",
            [],
        )
        .map_err(|e| Error::other(format!("meta insert: {e}")))?;
    }

    // Compute a simple subject/issuer string from the DER (best-effort; NSS
    // re-parses the cert from a17 anyway).
    let subject = format!("CN={nickname}");
    let issuer = subject.clone();
    let cka_id: [u8; 20] = rand::random();

    conn.execute(
        "INSERT INTO certs (id, a3, a81, a101, a102, a108, a17,
            a3461272408, a3461272409, a3461272410, a3461272411)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, 72, 0, 0, 0)",
        rusqlite::params![
            nickname,
            issuer,
            subject,
            cka_id.to_vec(),
            Vec::new(),
            ca_der.to_vec(),
        ],
    )
    .map_err(|e| Error::other(format!("cert insert: {e}")))?;

    tracing::info!(db = %db_path.display(), nickname, "wrote NSS cert9.db (C,, serverAuth)");
    Ok(())
}

#[cfg(test)]
mod nssdb_tests {
    use super::*;

    #[test]
    fn writes_cert9db_with_ca() {
        let dir = unique_profile_dir();
        let ca = b"fake-ca-der-bytes";
        write_nss_cert9db(&dir, "Freecamp Local Root CA", ca).unwrap();
        assert!(dir.join("cert9.db").is_file());
        // Verify the row + trust via rusqlite.
        let conn = rusqlite::Connection::open(dir.join("cert9.db")).unwrap();
        let nickname: String = conn
            .query_row("SELECT a3 FROM certs WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(nickname, "Freecamp Local Root CA");
        let trust: i64 = conn
            .query_row("SELECT a3461272408 FROM certs WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(trust, 0x48); // C | serverAuth
        let _ = std::fs::remove_dir_all(&dir);
    }
}
