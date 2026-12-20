//! Localisation architecture (Lua-backed, pluggable).
//!
//! Freecamp ships an English UI and loads user translations written in **Lua**
//! (one file per language, e.g. `i18n/ru.lua`). A translation file returns a
//! table (or sets a global `strings` table):
//!
//! ```lua
//! local M = {}
//! M["app.title"] = "Freecamp"
//! M["button.download"] = "Скачать"
//! return M
//! ```
//!
//! A simple `key=value` `.lang` file is also accepted. Missing keys fall back
//! to the built-in English catalog, then to the key itself.

use std::collections::BTreeMap;
use std::path::Path;

/// A simple key→string catalog for one language.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub lang: String,
    pub strings: BTreeMap<String, String>,
}

impl Catalog {
    pub fn new(lang: &str) -> Self {
        Self {
            lang: lang.to_string(),
            strings: BTreeMap::new(),
        }
    }
    pub fn set(&mut self, key: &str, value: &str) {
        self.strings.insert(key.to_string(), value.to_string());
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.strings.get(key).map(|s| s.as_str())
    }

    /// Load a Lua catalog from `path`. The chunk must return a table or set
    /// `strings` to a table.
    pub fn from_lua(lang: &str, path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let lua = mlua::Lua::new();
        let value: mlua::Value = lua
            .load(&text)
            .set_name(path.to_string_lossy().as_ref())
            .eval()
            .ok()?;
        let table = match value {
            mlua::Value::Table(t) => Some(t),
            _ => lua.globals().get::<mlua::Table>("strings").ok(),
        }?;
        let mut c = Catalog::new(lang);
        for pair in table.pairs::<String, String>() {
            let (k, v) = pair.ok()?;
            c.set(&k, &v);
        }
        Some(c)
    }
}

/// The built-in English catalog.
pub fn builtin_english() -> Catalog {
    let mut c = Catalog::new("en");
    c.set("app.title", "Freecamp");
    c.set("button.fetch", "Fetch releases");
    c.set("button.fetch_links", "Fetch Links");
    c.set("button.pause", "Pause");
    c.set("button.resume", "Resume");
    c.set("tab.queue", "Queue ({})");
    c.set("tab.collection", "Collection");
    c.set("button.collection", "Collection");
    c.set("button.download", "Download");
    c.set("button.stop", "Stop");
    c.set("button.settings", "Settings");
    c.set("button.about", "About");
    c.set("button.select_all", "Select all");
    c.set("button.select_none", "Select none");
    c.set("button.clear", "Clear");
    c.set("button.save", "Save");
    c.set("button.apply", "Apply");
    c.set("button.reload", "Reload");
    c.set("button.close", "Close");
    c.set("button.download_selected", "Download selected");
    c.set("label.links", "Links");
    c.set("label.releases", "Releases");
    c.set("label.collection", "Collection");
    c.set("label.log", "Log");
    c.set("label.path", "Path:");
    c.set("label.pattern", "Pattern:");
    c.set("label.filter", "filter by album / artist / track");
    c.set("label.theme", "Theme:");
    c.set("label.cover_size", "Cover size:");
    c.set("label.palette", "Palette:");
    c.set("label.background", "Background");
    c.set("label.surface", "Surface");
    c.set("label.text", "Text");
    c.set("label.accent", "Accent");
    c.set("label.progress", "Progress");
    c.set("label.progress_alt", "Progress alt");
    c.set("label.gradient", "Progress gradient:");
    c.set("label.preset", "Progress preset:");
    c.set("label.identity", "Identity:");
    c.set("label.username", "Username or email");
    c.set("label.password", "Password");
    c.set("label.status", "Status:");
    c.set("heading.bandcamp_account", "Bandcamp account");
    c.set("auth.state_not_logged_in", "Not logged in");
    c.set("auth.state_logging_in", "Logging in…");
    c.set("auth.state_captcha_required", "CAPTCHA required");
    c.set("auth.state_waiting_email", "Waiting for email confirmation");
    c.set("auth.state_verifying", "Verifying session…");
    c.set("auth.state_logged_in", "Logged in");
    c.set("auth.state_login_failed", "Login failed");
    c.set(
        "auth.confirm_instructions",
        "Bandcamp sent a confirmation email. Paste the login_confirmed link from that email here:",
    );
    c.set("auth.confirm_button", "Confirm");
    c.set(
        "auth.manual_identity",
        "Or paste the identity cookie manually:",
    );
    c.set("label.location", "Location:");
    c.set("heading.appearance", "Appearance");
    c.set("heading.downloads", "Downloads");
    c.set("heading.artwork", "Artwork");
    c.set("heading.free", "Free downloads");
    c.set("heading.configuration", "Configuration");
    c.set("status.ready", "Freecamp ready.");
    c.set("status.no_urls", "no urls to download");
    c.set("status.fetching", "fetching {} url(s)");
    c.set("status.settings_saved", "settings saved: {}");
    c.set(
        "status.identity_saved",
        "identity saved (encrypted auth.dat)",
    );
    c.set(
        "status.no_collection_selected",
        "no collection items selected",
    );
    c.set("status.unknown_quality", "Unknown Parameters");
    c
}

/// Resolve the active language and provide lookups with English fallback.
pub struct Translator {
    active: Catalog,
    fallback: Catalog,
}

impl Translator {
    /// Build a translator for `lang`, loading a Lua or `.lang` file from `dir`
    /// if the language is not English. Missing keys fall back to English.
    pub fn load(lang: &str, dir: &Path) -> Self {
        let fallback = builtin_english();
        let active = if lang.is_empty() || lang == "en" {
            fallback.clone()
        } else {
            let lua_candidates = [
                dir.join("i18n").join(format!("{lang}.lua")),
                dir.join(format!("{lang}.lua")),
            ];
            let lang_candidates = [
                dir.join("i18n").join(format!("{lang}.lang")),
                dir.join(format!("{lang}.lang")),
            ];
            let mut loaded = None;
            for p in lua_candidates {
                if let Some(c) = Catalog::from_lua(lang, &p) {
                    loaded = Some(c);
                    break;
                }
            }
            if loaded.is_none() {
                for p in lang_candidates {
                    if let Some(c) = parse_lang_file(&p) {
                        loaded = Some(c);
                        break;
                    }
                }
            }
            match loaded {
                Some(mut c) => {
                    for (k, v) in &fallback.strings {
                        c.strings.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    c
                }
                None => fallback.clone(),
            }
        };
        Self { active, fallback }
    }

    /// Look up a key, falling back to English, then to the key itself.
    pub fn t(&self, key: &str) -> String {
        self.active
            .get(key)
            .or_else(|| self.fallback.get(key))
            .map(|s| s.to_string())
            .unwrap_or_else(|| key.to_string())
    }

    pub fn language(&self) -> &str {
        &self.active.lang
    }
}

/// Parse a trivial `key=value` `.lang` file (one pair per line, `#` comments).
fn parse_lang_file(path: &Path) -> Option<Catalog> {
    let text = std::fs::read_to_string(path).ok()?;
    let lang = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("en")
        .to_string();
    let mut c = Catalog::new(&lang);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            c.set(k.trim(), v.trim());
        }
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_fallback() {
        let t = Translator::load("zz", Path::new("/nonexistent"));
        assert_eq!(t.t("app.title"), "Freecamp");
        assert_eq!(t.t("missing.key"), "missing.key");
    }

    #[test]
    fn parses_lang_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ru.lang");
        std::fs::write(&p, "# comment\napp.title=Фрикамп\n").unwrap();
        let t = Translator::load("ru", dir.path());
        assert_eq!(t.t("app.title"), "Фрикамп");
        assert_eq!(t.t("button.stop"), "Stop"); // fallback
    }

    #[test]
    fn loads_lua_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ru.lua");
        std::fs::write(&p, "local M = {}\nM['app.title'] = 'Фрикамп'\nreturn M\n").unwrap();
        let t = Translator::load("ru", dir.path());
        assert_eq!(t.t("app.title"), "Фрикамп");
        assert_eq!(t.t("button.stop"), "Stop"); // fallback
    }
}
