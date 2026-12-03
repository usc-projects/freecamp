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
    ca_der: Option<&[u8]>,
) -> Result<Launched> {
    let profile_dir = unique_profile_dir();
    prepare_profile(browser, &profile_dir, proxy)?;
    // Import the CA before the browser starts so Firefox reads the trust db
    // during profile initialization (writing it after startup is racy).
    if browser.kind == BrowserKind::Firefox {
        if let Some(ca) = ca_der {
            import_firefox_ca(&browser.path, &profile_dir, ca)?;
        }
    }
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
    // nss-tools project is archived. If it is absent, write the one-time
    // profile's NSS databases directly (see write_nss_cert9db).
    let certutil = match find_nss_certutil(browser_path) {
        Some(p) => p,
        None => {
            // No certutil: write the NSS databases directly (one-time temp
            // profile). key4.db is normally created by Firefox, but create a
            // minimal one if it is not there yet so NSS does not see a cert db
            // without its key db.
            tracing::info!("NSS certutil not found; writing cert9.db directly");
            write_nss_key4db(profile_dir)?;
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

/// Write a minimal NSS key4.db if it does not already exist.
///
/// Firefox normally creates this file while starting. NSS only needs the
/// `nssPrivate` and `metaData` tables to exist; missing attribute columns are
/// added by NSS when it opens the database read-write.
pub fn write_nss_key4db(profile_dir: &Path) -> Result<()> {
    use rusqlite::Connection;

    std::fs::create_dir_all(profile_dir).map_err(|e| Error::io(profile_dir, e))?;
    let db_path = profile_dir.join("key4.db");
    if db_path.exists() {
        return Ok(());
    }
    let conn = Connection::open(&db_path)
        .map_err(|e| Error::other(format!("open {}: {e}", db_path.display())))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS nssPrivate (
            id INTEGER PRIMARY KEY UNIQUE ON CONFLICT ABORT
        );
        CREATE TABLE IF NOT EXISTS metaData (
            id INTEGER PRIMARY KEY UNIQUE ON CONFLICT REPLACE,
            item1,
            item2
        );",
    )
    .map_err(|e| Error::other(format!("key4 schema: {e}")))?;
    tracing::info!(db = %db_path.display(), "wrote minimal NSS key4.db");
    Ok(())
}

/// Read one DER TLV element, returning its tag and content slice.
fn der_element<'a>(data: &'a [u8], pos: &mut usize) -> Result<(u8, &'a [u8])> {
    if *pos >= data.len() {
        return Err(Error::other("DER: unexpected end of data"));
    }
    let tag = data[*pos];
    *pos += 1;
    if *pos >= data.len() {
        return Err(Error::other("DER: missing length"));
    }
    let first = data[*pos];
    *pos += 1;
    let len = if first & 0x80 == 0 {
        first as usize
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 || *pos + n > data.len() {
            return Err(Error::other("DER: unsupported length"));
        }
        let mut l = 0usize;
        for _ in 0..n {
            l = (l << 8) | data[*pos] as usize;
            *pos += 1;
        }
        l
    };
    let end = *pos + len;
    if end > data.len() {
        return Err(Error::other("DER: truncated value"));
    }
    let value = &data[*pos..end];
    *pos = end;
    Ok((tag, value))
}

/// Extract the serial, issuer and subject DER fields from a certificate.
fn cert_fields(ca_der: &[u8]) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let mut p = 0;
    let (tag, cert_content) = der_element(ca_der, &mut p)?;
    if tag != 0x30 {
        return Err(Error::other("certificate is not a DER sequence"));
    }
    let mut q = 0;
    let (tag, tbs) = der_element(cert_content, &mut q)?;
    if tag != 0x30 {
        return Err(Error::other("TBSCertificate is not a DER sequence"));
    }

    let mut r = 0;
    let first_start = r;
    let (first_tag, _) = der_element(tbs, &mut r)?;
    let serial_start = if first_tag == 0xa0 {
        // version [0] EXPLICIT; serial follows it.
        r
    } else {
        // No version field; the first element is the serial number.
        r = first_start;
        first_start
    };
    let (tag, _) = der_element(tbs, &mut r)?;
    if tag != 0x02 {
        return Err(Error::other("serial number is not an INTEGER"));
    }
    let serial = tbs[serial_start..r].to_vec();

    let _signature = der_element(tbs, &mut r)?;

    let issuer_start = r;
    let (tag, _) = der_element(tbs, &mut r)?;
    if tag != 0x30 {
        return Err(Error::other("issuer is not a sequence"));
    }
    let issuer = tbs[issuer_start..r].to_vec();

    let _validity = der_element(tbs, &mut r)?;

    let subject_start = r;
    let (tag, _) = der_element(tbs, &mut r)?;
    if tag != 0x30 {
        return Err(Error::other("subject is not a sequence"));
    }
    let subject = tbs[subject_start..r].to_vec();

    Ok((serial, issuer, subject))
}

fn be_u32(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

/// Write a minimal NSS cert9.db (SQLite) trusting `ca_der` as an SSL server CA.
///
/// Mirrors `certutil -A -n <name> -t "C,,"`: a certificate object plus a
/// separate NSS trust object. The temp profile is one-time and deleted after
/// the session, so a minimal db is sufficient.
///
/// NSS stores attributes in columns named `a` + the attribute number in hex
/// (for example CKA_VALUE 0x11 -> `a11`). Trust uses the standard PKCS#11
/// trust attributes (CKA_PKCS_TRUST_*), not the NSS vendor trust attributes.
pub fn write_nss_cert9db(profile_dir: &Path, nickname: &str, ca_der: &[u8]) -> Result<()> {
    use rusqlite::Connection;

    std::fs::create_dir_all(profile_dir).map_err(|e| Error::io(profile_dir, e))?;
    let db_path = profile_dir.join("cert9.db");
    let conn = Connection::open(&db_path)
        .map_err(|e| Error::other(format!("open {}: {e}", db_path.display())))?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS nssPublic (
            id INTEGER PRIMARY KEY UNIQUE ON CONFLICT ABORT,
            a0 BLOB, a1 BLOB, a2 BLOB, a3 BLOB, a11 BLOB, a80 BLOB,
            a81 BLOB, a82 BLOB, a101 BLOB, a102 BLOB, a170 BLOB, a8c BLOB,
            a62c BLOB, a62d BLOB, a62e BLOB, a62f BLOB, a635 BLOB
        );",
    )
    .map_err(|e| Error::other(format!("cert9 schema: {e}")))?;

    let (serial, issuer, subject) = cert_fields(ca_der)?;
    let cka_id: [u8; 20] = rand::random();
    let sha256 = ring::digest::digest(&ring::digest::SHA256, ca_der);
    let label = nickname.as_bytes().to_vec();

    // Certificate object (CKO_CERTIFICATE = 1, CKC_X_509 = 0).
    conn.execute(
        "INSERT INTO nssPublic
            (id, a0, a1, a2, a3, a11, a80, a81, a82, a101, a102, a170)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params![
            be_u32(1),
            vec![1u8],
            vec![0u8],
            label,
            ca_der.to_vec(),
            be_u32(0),
            issuer,
            serial,
            subject,
            cka_id.to_vec(),
            be_u32(1),
        ],
    )
    .map_err(|e| Error::other(format!("cert insert: {e}")))?;

    // Trust object (CKO_NSS_TRUST = 11). `C,,` means serverAuth is a trusted
    // anchor (CKT_TRUST_ANCHOR = 2); clientAuth/codeSigning/email are
    // CKT_TRUST_MUST_VERIFY_TRUST (4). a8c is CKA_NAME_HASH_ALGORITHM =
    // CKM_SHA256 (0x250), and a635 is the SHA-256 hash of the certificate.
    conn.execute(
        "INSERT INTO nssPublic
            (id, a0, a1, a2, a3, a81, a82, a170, a8c,
             a62c, a62d, a62e, a62f, a635)
         VALUES (2, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        rusqlite::params![
            be_u32(11),
            vec![1u8],
            vec![0u8],
            b"\xa5\x00\x5a".to_vec(),
            issuer,
            serial,
            be_u32(1),
            be_u32(0x250),
            be_u32(2),
            be_u32(4),
            be_u32(4),
            be_u32(4),
            sha256.as_ref().to_vec(),
        ],
    )
    .map_err(|e| Error::other(format!("trust insert: {e}")))?;

    tracing::info!(db = %db_path.display(), nickname, "wrote NSS cert9.db (C,, serverAuth)");
    Ok(())
}

#[cfg(test)]
mod nssdb_tests {
    use super::*;

    #[test]
    fn writes_cert9db_with_ca() {
        let dir = unique_profile_dir();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let ca = cert.cert.der();
        write_nss_cert9db(&dir, "Freecamp Local Root CA", ca.as_ref()).unwrap();
        assert!(dir.join("cert9.db").is_file());

        let conn = rusqlite::Connection::open(dir.join("cert9.db")).unwrap();
        let nickname: Vec<u8> = conn
            .query_row("SELECT a3 FROM nssPublic WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(nickname, b"Freecamp Local Root CA");
        let cert_der: Vec<u8> = conn
            .query_row("SELECT a11 FROM nssPublic WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cert_der, ca.as_ref());

        // Trust object: serverAuth = CKT_TRUST_ANCHOR (2), hash = SHA-256.
        let server_auth: Vec<u8> = conn
            .query_row("SELECT a62c FROM nssPublic WHERE id=2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(server_auth, 2u32.to_be_bytes());
        let hash_alg: Vec<u8> = conn
            .query_row("SELECT a8c FROM nssPublic WHERE id=2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(hash_alg, 0x250u32.to_be_bytes());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
