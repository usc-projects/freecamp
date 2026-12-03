//! Isolated browser launching for CAPTCHA solving.
//!
//! Every launch uses a **fresh, unique temporary profile** (never the user's
//! real profile, never another instance's). Chromium browsers get a hardened
//! flag set; Firefox gets a temporary profile with a `user.js` that disables
//! extensions/telemetry/updates. The local MITM proxy is preserved unchanged.
//!
//! The profile is kept alive for the whole browser session and removed only
//! after the browser process has exited (via [`Launched::close`]). If the
//! initiating process dies, the temp dir is left for the OS to reap — we never
//! delete directories outside the one we created.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::browser::{Browser, BrowserKind};
use crate::error::{Error, Result};

/// A browser process launched with an isolated profile.
pub struct Launched {
    pub child: Child,
    pub profile_dir: PathBuf,
    pub args: Vec<String>,
}

impl Launched {
    /// The browser process id, if still running.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Terminate the browser (best-effort), wait for it to exit, then remove
    /// the temporary profile. Never touches anything outside `profile_dir`.
    pub fn close(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let result = std::fs::remove_dir_all(&self.profile_dir);
        tracing::info!(
            profile = %self.profile_dir.display(),
            cleanup = if result.is_ok() { "ok" } else { "failed" },
            "profile cleanup"
        );
    }
}

/// Build the argument list for a browser launch (pure; testable).
///
/// `profile_dir` is the isolated temp profile. `proxy` is the local proxy URL.
/// `url` is the captcha page URL. The proxy flag is preserved as before.
pub fn build_args(browser: &Browser, profile_dir: &Path, proxy: &str, url: &str) -> Vec<String> {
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
                "--ignore-certificate-errors".into(),
                format!("--proxy-server={proxy}"),
            ];
            // Combine disable-features into one flag (later flags override).
            let mut feats: Vec<&str> = vec!["HttpsUpgrades"];
            if browser.name.to_lowercase().contains("edge") {
                feats.push("msEdgeSidebarV2");
            }
            a.push(format!("--disable-features={}", feats.join(",")));
            a.push(url.to_string());
            a
        }
        BrowserKind::Firefox => {
            vec![
                "-no-remote".into(),
                "-profile".into(),
                profile_dir.display().to_string(),
                url.to_string(),
            ]
        }
    }
}

/// Firefox `user.js` preferences written into the temp profile.
pub const FIREFOX_PREFS: &str = r#"user_pref("extensions.enabledScopes", 0);
user_pref("extensions.autoDisableScopes", 15);
user_pref("app.update.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("toolkit.telemetry.enabled", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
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
pub fn prepare_profile(browser: &Browser, profile_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(profile_dir).map_err(|e| Error::io(profile_dir, e))?;
    if browser.kind == BrowserKind::Firefox {
        let prefs = profile_dir.join("user.js");
        std::fs::write(&prefs, FIREFOX_PREFS).map_err(|e| Error::io(&prefs, e))?;
    }
    Ok(())
}

/// Launch a browser with an isolated profile through the proxy.
///
/// Returns a [`Launched`] handle; call [`Launched::close`] when done to
/// terminate the browser and clean up the profile.
pub fn launch(browser: &Browser, proxy: &str, url: &str) -> Result<Launched> {
    let profile_dir = unique_profile_dir();
    prepare_profile(browser, &profile_dir)?;
    let args = build_args(browser, &profile_dir, proxy, url);

    tracing::info!(
        browser = %browser.name,
        path = %browser.path.display(),
        profile = %profile_dir.display(),
        args = ?args,
        "launching browser"
    );

    let mut cmd = Command::new(&browser.path);
    cmd.args(&args);
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Err(Error::other(format!(
                "launch {}: {e}",
                browser.path.display()
            )));
        }
    };
    tracing::info!(pid = child.id(), "browser started");

    Ok(Launched {
        child,
        profile_dir,
        args,
    })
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
        // No edge flag for chrome.
        assert!(!args.iter().any(|a| a.contains("msEdgeSidebarV2")));
    }

    #[test]
    fn edge_args_include_sidebar_flag() {
        let b = chromium("msedge");
        let args = build_args(&b, Path::new(r"C:\tmp\p"), "http://p", "http://x");
        assert!(args
            .iter()
            .any(|a| a == "--disable-features=HttpsUpgrades,msEdgeSidebarV2"));
    }

    #[test]
    fn firefox_args_and_prefs() {
        let b = make_browser_for_test(PathBuf::from("/usr/bin/firefox"), "test");
        let args = build_args(&b, Path::new("/tmp/p"), "http://p", "http://x");
        assert_eq!(args[0], "-no-remote");
        assert_eq!(args[1], "-profile");
        assert_eq!(args[2], "/tmp/p");
        assert!(FIREFOX_PREFS.contains("extensions.enabledScopes"));
        assert!(FIREFOX_PREFS.contains("toolkit.telemetry.enabled"));
    }

    #[test]
    fn unique_profile_dirs_differ() {
        let a = unique_profile_dir();
        let b = unique_profile_dir();
        assert_ne!(a, b);
    }

    #[test]
    fn prepare_profile_creates_dir_and_prefs() {
        let b = make_browser_for_test(PathBuf::from("/usr/bin/firefox"), "test");
        let dir = unique_profile_dir();
        prepare_profile(&b, &dir).unwrap();
        assert!(dir.is_dir());
        assert!(dir.join("user.js").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepare_profile_chromium_no_prefs() {
        let b = chromium("chrome");
        let dir = unique_profile_dir();
        prepare_profile(&b, &dir).unwrap();
        assert!(dir.is_dir());
        assert!(!dir.join("user.js").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
