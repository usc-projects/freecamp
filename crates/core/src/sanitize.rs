//! Text and filename sanitisation.
//!
//! The GUI accepts pasted text from arbitrary sources. Invisible formatting
//! characters, zero-width joiners and bidi controls must never reach tags,
//! paths or filenames. Standard spaces (including ideographic space) are kept.

/// Characters that are always removed from user-visible text.
const INVISIBLE: &[char] = &[
    '\u{00A0}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}',
    '\u{2007}', '\u{2008}', '\u{2009}', '\u{200A}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}',
    '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{202F}', '\u{2060}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{205F}', '\u{FEFF}', '\u{00AD}', '\u{034F}',
    '\u{061C}',
];

/// Remove invisible/bidi/formatting characters and normalise line endings.
pub fn sanitize_text(input: &str) -> String {
    input
        .chars()
        .filter(|c| !INVISIBLE.contains(c) && !c.is_control())
        .collect::<String>()
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

/// Sanitise a path or filename component. Control/invisible characters become
/// `_`, and Windows-forbidden characters (`< > : " / \ | ? *`, trailing dots/spaces,
/// reserved device names) are replaced or cleaned.
pub fn sanitize_filename(input: &str) -> String {
    let cleaned = sanitize_text(input);
    let mapped: String = cleaned
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = mapped.trim().trim_end_matches(['.', ' ']);
    let s = trimmed.trim();
    if s.is_empty() {
        return "_".to_string();
    }
    // Check Windows reserved DOS device names (CON, PRN, AUX, NUL, COM1..9, LPT1..9)
    let upper = s.to_uppercase();
    let stem = upper.split('.').next().unwrap_or(&upper);
    if matches!(
        stem,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return format!("_{s}");
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_invisible() {
        let s = "a\u{200B}b\u{00A0}c\u{FEFF}d";
        assert_eq!(sanitize_text(s), "abcd");
    }

    #[test]
    fn keeps_ideographic_space() {
        assert_eq!(sanitize_text("a\u{3000}b"), "a\u{3000}b");
    }

    #[test]
    fn filename_replaces_forbidden() {
        assert_eq!(sanitize_filename("a/b:c*?"), "a_b_c__");
        assert_eq!(sanitize_filename("AC/DC: Live"), "AC_DC_ Live");
        assert_eq!(sanitize_filename("trailing. "), "trailing");
        assert_eq!(sanitize_filename("   "), "_");
        assert_eq!(sanitize_filename("CON"), "_CON");
    }
}
