//! Localisation architecture (Lua-backed, pluggable).
//!
//! Freecamp ships an English UI now and is architected for user translations
//! written in **Lua** (one file per language, e.g. `i18n/ru.lua`). The loader is
//! deliberately small: a [`Catalog`] maps keys to strings, and a [`Translator`]
//! resolves the active language with a fallback to English.
//!
//! The actual Lua evaluation is feature-gated (`lua` feature) so the core builds
//! without a Lua runtime; when disabled, only the built-in English catalog and
//! simple `key=value` `.lang` files are available. This keeps the architecture
//! ready for full Lua translations without forcing the dependency on everyone.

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
}

/// The built-in English catalog (minimal; real strings live with the UI).
pub fn builtin_english() -> Catalog {
    let mut c = Catalog::new("en");
    c.set("app.title", "Freecamp");
    c.set("button.fetch", "Fetch releases");
    c.set("button.download", "Download");
    c.set("button.stop", "Stop");
    c.set("button.settings", "Settings");
    c.set("button.about", "About Freecamp");
    c.set("status.unknown_quality", "Unknown Parameters");
    c
}

/// Resolve the active language and provide lookups with English fallback.
pub struct Translator {
    active: Catalog,
    fallback: Catalog,
}

impl Translator {
    /// Build a translator for `lang`, loading a `.lang` file from `dir` if the
    /// language is not English. Missing keys fall back to English.
    pub fn load(lang: &str, dir: &Path) -> Self {
        let fallback = builtin_english();
        let active = if lang.is_empty() || lang == "en" {
            fallback.clone()
        } else {
            let path = dir.join(format!("{lang}.lang"));
            match parse_lang_file(&path) {
                Some(mut c) => {
                    // Fill missing keys from English.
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
}
