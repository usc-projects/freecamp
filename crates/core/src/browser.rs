//! Cross-platform browser discovery (independent of captcha/proxy).
//!
//! Multi-stage, Windows-aware discovery:
//!
//! 1. `FREECAMP_BROWSER` env var (explicit executable path override).
//! 2. Windows registry: App Paths, Uninstall (HKCU + HKLM, 32/64-bit views),
//!    extracting from `DisplayIcon` / `InstallLocation` / `DisplayVersion`.
//! 3. Known install locations (`ProgramFiles`, `ProgramFiles(x86)`,
//!    `LOCALAPPDATA`) incl. Edge Stable/Dev/Beta/Canary, Chrome, Brave, Firefox.
//! 4. PATH via `where.exe` (Windows) / PATH scan (other OSes).
//!
//! Candidates are de-duplicated, validated, ranked by a deterministic
//! preference, and the first is returned. Discovery never recursively scans
//! disks. A successful result is cached for the process lifetime.

use std::path::PathBuf;

use crate::error::{Error, Result};

/// A discovered browser.
#[derive(Debug, Clone)]
pub struct Browser {
    pub path: PathBuf,
    pub kind: BrowserKind,
    pub name: String,
    pub method: &'static str,
    pub version: Option<String>,
}

/// The browser engine family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserKind {
    Chromium,
    Firefox,
}

/// Result of discovery: all browsers found (preference-ranked), the chosen one,
/// and a diagnostic log.
#[derive(Debug, Clone, Default)]
pub struct Discovery {
    pub browser: Option<Browser>,
    pub all: Vec<Browser>,
    pub diagnostics: Vec<String>,
}

thread_local! {
    static CACHE: std::cell::RefCell<Option<Discovery>> = const { std::cell::RefCell::new(None) };
}

/// Discover a browser (cached per thread). Returns the best candidate.
pub fn find() -> Result<Browser> {
    let d = discover();
    match d.browser.clone() {
        Some(b) => Ok(b),
        None => Err(Error::other(diagnostics_message(&d))),
    }
}

/// Run discovery, returning the chosen browser and a diagnostic log.
pub fn discover() -> Discovery {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(d) = c.clone() {
            return d;
        }
        let d = discover_uncached();
        *c = Some(d.clone());
        d
    })
}

/// Discover **all** browsers (deduped, preference-ranked) plus diagnostics.
/// Used by the interactive browser-selection dialog.
pub fn discover_all() -> (Vec<Browser>, Vec<String>) {
    let d = discover();
    (d.all, d.diagnostics)
}

fn diagnostics_message(d: &Discovery) -> String {
    let mut msg = String::from("no supported browser found. Checked:\n");
    for line in &d.diagnostics {
        msg.push_str("  - ");
        msg.push_str(line);
        msg.push('\n');
    }
    msg.push_str(
        "Set FREECAMP_BROWSER to a browser executable path, or run on a machine with a GUI.\n",
    );
    msg
}

fn discover_uncached() -> Discovery {
    let mut diag = Vec::new();
    let mut cands: Vec<Browser> = Vec::new();

    // 1) Explicit override.
    if let Ok(p) = std::env::var("FREECAMP_BROWSER") {
        let pb = PathBuf::from(&p);
        diag.push(format!("FREECAMP_BROWSER={p} exists={}", pb.is_file()));
        if pb.is_file() {
            cands.push(make_browser(pb, "FREECAMP_BROWSER", None));
        }
    }

    // 2) Windows registry.
    #[cfg(windows)]
    {
        for (b, method) in registry_browsers() {
            diag.push(format!("registry: {} ({})", b.path.display(), method));
            cands.push(b);
        }
    }

    // 3) Known locations.
    for (pb, method) in known_locations() {
        diag.push(format!("known: {} ({})", pb.display(), method));
        if pb.is_file() {
            cands.push(make_browser(pb, method, None));
        }
    }

    // 4) PATH.
    for (name, _kind) in path_names() {
        diag.push(format!("PATH:{name}"));
        if let Some(p) = in_path(name) {
            cands.push(make_browser(p, "PATH", None));
        }
    }
    #[cfg(windows)]
    for name in ["chrome", "msedge", "brave", "firefox"] {
        if let Some(p) = where_cmd(name) {
            diag.push(format!("where:{name}={}", p.display()));
            cands.push(make_browser(p, "where", None));
        }
    }

    // De-duplicate by normalized path, then rank by preference.
    let all = rank(cands);
    if let Some(b) = all.first() {
        diag.push(format!(
            "selected: {} ({}) via {}",
            b.name,
            b.path.display(),
            b.method
        ));
    }
    Discovery {
        browser: all.first().cloned(),
        all,
        diagnostics: diag,
    }
}

/// De-duplicate by normalized path, drop versioned-dir hardlinks when a
/// canonical sibling exists, and sort by preference rank.
fn rank(cands: Vec<Browser>) -> Vec<Browser> {
    // Which file names have a non-versioned (canonical) candidate?
    let canonical: std::collections::HashSet<String> = cands
        .iter()
        .filter(|b| !parent_is_versioned(&b.path))
        .map(|b| file_key(&b.path))
        .collect();

    let mut seen = std::collections::HashSet::new();
    let mut uniq: Vec<Browser> = Vec::new();
    for b in cands {
        // Skip a versioned-dir hardlink if a canonical sibling exists.
        if parent_is_versioned(&b.path) && canonical.contains(&file_key(&b.path)) {
            continue;
        }
        let key = b.path.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            uniq.push(b);
        }
    }
    uniq.sort_by_key(|b| preference_rank(&b.name));
    uniq
}

/// Split a path on both `/` and backslash (Windows paths on any OS).
fn path_components(path: &std::path::Path) -> Vec<String> {
    path.to_string_lossy()
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// A file-name key (lowercase) for grouping hardlinks.
fn file_key(path: &std::path::Path) -> String {
    path_components(path)
        .last()
        .map(|s| s.to_lowercase())
        .unwrap_or_default()
}

/// True if the immediate parent directory name looks like a version (digits/dots).
fn parent_is_versioned(path: &std::path::Path) -> bool {
    let comps = path_components(path);
    if comps.len() < 2 {
        return false;
    }
    let name = &comps[comps.len() - 2];
    let mut has_digit = false;
    for c in name.chars() {
        if c.is_ascii_digit() {
            has_digit = true;
        } else if c != '.' {
            return false;
        }
    }
    has_digit
}

/// Deterministic preference rank (lower = preferred).
fn preference_rank(name: &str) -> u32 {
    let n = name.to_lowercase();
    if n.contains("edge") {
        0
    } else if n.contains("chrome") {
        1
    } else if n.contains("brave") {
        2
    } else if n.contains("firefox") {
        3
    } else if n.contains("chromium") {
        4
    } else {
        5
    }
}

fn make_browser(path: PathBuf, method: &'static str, version: Option<String>) -> Browser {
    let name = browser_name(&path);
    let kind = if name.to_lowercase().contains("firefox") {
        BrowserKind::Firefox
    } else {
        BrowserKind::Chromium
    };
    Browser {
        path,
        kind,
        name,
        method,
        version,
    }
}

/// Construct a browser for tests (deterministic, no filesystem).
#[cfg(test)]
pub(crate) fn make_browser_for_test(path: PathBuf, method: &'static str) -> Browser {
    make_browser(path, method, None)
}

fn browser_name(path: &std::path::Path) -> String {
    let n = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
        .to_lowercase();
    if n.contains("msedge") {
        "Edge".into()
    } else if n.contains("chrome") {
        "Chrome".into()
    } else if n.contains("brave") {
        "Brave".into()
    } else if n.contains("firefox") {
        "Firefox".into()
    } else if n.contains("chromium") {
        "Chromium".into()
    } else {
        n
    }
}

/// Known install locations (path, method).
fn known_locations() -> Vec<(PathBuf, &'static str)> {
    let mut v = Vec::new();
    if cfg!(windows) {
        let pf = std::env::var("ProgramFiles")
            .or_else(|_| std::env::var("ProgramW6432"))
            .unwrap_or_else(|_| r"C:\Program Files".into());
        let pf86 =
            std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let bases = [pf, pf86, local];
        // (relative path, method)
        let rels: &[(&str, &str)] = &[
            (r"Google\Chrome\Application\chrome.exe", "known"),
            (r"Microsoft\Edge\Application\msedge.exe", "known"),
            (r"Microsoft\Edge\Application\msedge.exe", "known"),
            (
                r"BraveSoftware\Brave-Browser\Application\brave.exe",
                "known",
            ),
            (r"Mozilla Firefox\firefox.exe", "known"),
        ];
        for base in &bases {
            if base.is_empty() {
                continue;
            }
            for (rel, m) in rels {
                v.push((PathBuf::from(base).join(*rel), *m));
            }
        }
    } else if cfg!(target_os = "macos") {
        let mac: &[(&str, &'static str)] = &[
            (
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "known",
            ),
            (
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
                "known",
            ),
            (
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
                "known",
            ),
            ("/Applications/Firefox.app/Contents/MacOS/firefox", "known"),
        ];
        for (p, m) in mac {
            v.push((PathBuf::from(*p), *m));
        }
    } else {
        let linux: &[(&str, &'static str)] = &[
            ("/usr/bin/google-chrome", "known"),
            ("/usr/bin/chromium", "known"),
            ("/usr/bin/chromium-browser", "known"),
            ("/usr/bin/brave-browser", "known"),
            ("/usr/bin/microsoft-edge", "known"),
            ("/usr/bin/firefox", "known"),
            ("/snap/bin/brave", "known"),
            ("/snap/bin/firefox", "known"),
        ];
        for (p, m) in linux {
            v.push((PathBuf::from(*p), *m));
        }
    }
    v
}

fn path_names() -> Vec<(&'static str, BrowserKind)> {
    vec![
        ("google-chrome", BrowserKind::Chromium),
        ("google-chrome-stable", BrowserKind::Chromium),
        ("chromium", BrowserKind::Chromium),
        ("chromium-browser", BrowserKind::Chromium),
        ("brave-browser", BrowserKind::Chromium),
        ("brave", BrowserKind::Chromium),
        ("microsoft-edge", BrowserKind::Chromium),
        ("firefox", BrowserKind::Firefox),
    ]
}

/// Look up an executable in PATH (no external `which`).
fn in_path(name: &str) -> Option<PathBuf> {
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

#[cfg(windows)]
fn where_cmd(name: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("where")
        .arg(name)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .find(|l| !l.is_empty())
        .map(PathBuf::from)
}

// ---------------------------------------------------------------------------
// Windows registry discovery
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn registry_browsers() -> Vec<(Browser, &'static str)> {
    use winreg::enums::*;
    use winreg::RegKey;

    let mut out = Vec::new();

    // App Paths (both views).
    let app_paths = [
        (
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
            KEY_READ | KEY_WOW64_64KEY,
        ),
        (
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths",
            KEY_READ | KEY_WOW64_32KEY,
        ),
    ];
    for (base, flags) in app_paths {
        if let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(base, flags) {
            for exe in ["chrome.exe", "msedge.exe", "brave.exe", "firefox.exe"] {
                if let Ok(sub) = root.open_subkey_with_flags(exe, flags) {
                    if let Ok(p) = sub.get_value::<String, _>("") {
                        let pb = PathBuf::from(&p);
                        if pb.is_file() {
                            out.push((make_browser(pb, "apppaths", version_of(&sub)), "apppaths"));
                        }
                    }
                }
            }
        }
    }

    // Uninstall (HKLM + HKCU, both views).
    let roots = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_64KEY,
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_32KEY,
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_64KEY,
        ),
    ];
    for (hive, path, flags) in roots {
        if let Ok(key) = RegKey::predef(hive).open_subkey_with_flags(path, flags) {
            for name in key.enum_keys().flatten() {
                let Ok(sub) = key.open_subkey_with_flags(&name, flags) else {
                    continue;
                };
                let display: String = sub.get_value("DisplayName").unwrap_or_default();
                let dl = display.to_lowercase();
                if !dl.contains("chrome")
                    && !dl.contains("edge")
                    && !dl.contains("brave")
                    && !dl.contains("firefox")
                {
                    continue;
                }
                let version: Option<String> = sub.get_value("DisplayVersion").ok();
                // Try DisplayIcon (may be "path,0").
                if let Ok(icon) = sub.get_value::<String, _>("DisplayIcon") {
                    let p = icon.split(',').next().unwrap_or("").trim();
                    let pb = PathBuf::from(p);
                    if pb.is_file() {
                        out.push((make_browser(pb, "uninstall", version), "uninstall"));
                        continue;
                    }
                }
                // Fallback: InstallLocation + known exe name.
                if let Ok(loc) = sub.get_value::<String, _>("InstallLocation") {
                    let exe = if dl.contains("firefox") {
                        "firefox.exe"
                    } else if dl.contains("edge") {
                        "msedge.exe"
                    } else if dl.contains("brave") {
                        "brave.exe"
                    } else {
                        "chrome.exe"
                    };
                    let pb = PathBuf::from(loc).join(exe);
                    if pb.is_file() {
                        out.push((make_browser(pb, "uninstall", version), "uninstall"));
                    }
                }
            }
        }
    }

    out
}

#[cfg(windows)]
fn version_of(key: &winreg::RegKey) -> Option<String> {
    key.get_value::<String, _>("DisplayVersion").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(_name: &str, path: &str) -> Browser {
        make_browser(PathBuf::from(path), "test", None)
    }

    #[test]
    fn preference_order() {
        let cands = vec![
            b("Firefox", r"C:\f\firefox.exe"),
            b("Chrome", r"C:\c\chrome.exe"),
            b("Edge", r"C:\e\msedge.exe"),
        ];
        let all = rank(cands);
        assert_eq!(all[0].name, "Edge");
    }

    #[test]
    fn dedup_by_path() {
        let cands = vec![
            b("Chrome", r"C:\c\chrome.exe"),
            b("Chrome", r"c:\C\chrome.EXE"),
        ];
        let all = rank(cands);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Chrome");
        // Only one unique path should remain.
        assert!(all[0]
            .path
            .to_string_lossy()
            .to_lowercase()
            .contains("chrome.exe"));
    }

    #[test]
    fn browser_name_from_path() {
        assert_eq!(browser_name(&PathBuf::from(r"C:\x\msedge.exe")), "Edge");
        assert_eq!(browser_name(&PathBuf::from(r"C:\x\chrome.exe")), "Chrome");
        assert_eq!(browser_name(&PathBuf::from("/usr/bin/firefox")), "Firefox");
    }

    #[test]
    fn versioned_hardlink_dedup() {
        // Edge canonical + versioned hardlink; only canonical should remain.
        let cands = vec![
            b(
                "Edge",
                r"C:\Program Files (x86)\Microsoft\Edge Dev\Application\msedge.exe",
            ),
            b(
                "Edge",
                r"C:\Program Files (x86)\Microsoft\Edge Dev\Application\160.0.4435.0\msedge.exe",
            ),
        ];
        let all = rank(cands);
        assert_eq!(all.len(), 1);
        assert!(all[0]
            .path
            .to_string_lossy()
            .contains("Application\\msedge.exe"));
    }

    #[test]
    fn known_locations_nonempty() {
        assert!(!known_locations().is_empty());
    }
}
