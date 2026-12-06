//! A foobar2000-style title-formatting engine.
//!
//! Freecamp uses foobar2000's title-formatting syntax for save paths. This
//! module implements a practical subset sufficient for file naming:
//!
//! * `%field%` — field references (case-insensitive), resolved from a context.
//! * `$function(args)` — a library of functions (see below).
//! * `%%` — a literal `%`.
//! * Everything else is literal text.
//!
//! Unknown fields resolve to the empty string (foobar2000 behaviour). Unknown
//! functions are left as literal text so patterns degrade gracefully.
//!
//! # Supported functions
//!
//! String: `$upper`, `$lower`, `$caps`, `$num(n,width)`, `$pad`, `$cut`,
//! `$left`, `$right`, `$substr(s,start,len)`, `$len`, `$replace(s,a,b,...)`,
//! `$trim`, `$strchr`, `$strcmp`, `$add`, `$sub`, `$mul`, `$div`, `$mod`,
//! `$min`, `$max`, `$if(cond,then,else)`, `$ifgreater`, `$ifequal`,
//! `$and`, `$or`, `$not`, `$xor`, `$meta(field)`, `$directory(path,n)`,
//! `$ext(path)`, `$filename(path)`, `$crlf()`, `$tab()`.
//!
//! Field aliases: `%tracknumber%` and `%track%` both map to the track number.
//!
//! Date fields: `%date%` resolves the release date, and formatted date variants
//! `%date-YYYYMMDD%`, `%date-YYMMDD%`, `%date-YMD%` (or `%date-YYYY-MM-DD%`),
//! and `%date-YYYY.MM.DD%` format the release date accordingly.

use std::collections::BTreeMap;

/// A context of fields used to resolve a pattern.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub fields: BTreeMap<String, String>,
}

impl Context {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(mut self, key: &str, value: impl Into<String>) -> Self {
        self.fields.insert(key.to_lowercase(), value.into());
        self
    }

    fn get(&self, key: &str) -> Option<&str> {
        let k = key.to_lowercase();
        // Aliases.
        let k = if k == "track" {
            "tracknumber".to_string()
        } else {
            k
        };
        self.fields.get(&k).map(|s| s.as_str())
    }
}

/// Parse a date string into `(year, month, day)`.
///
/// Accepts ISO dates (`YYYY-MM-DD`, `YYYY/MM/DD`, `YYYY.MM.DD`, `YYYYMMDD`),
/// timestamps with trailing time/zone (`2023-07-24T00:00:00Z`,
/// `24 Jul 2023 00:00:00 GMT`), and human month names (`24 Jul 2023`).
pub fn parse_date_parts(raw: &str) -> Option<(i32, u32, u32)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // Strip trailing time or timezone if present (e.g. "T00:00:00Z" or " 00:00:00 GMT")
    let date_part = s.split_once('T').map(|(d, _)| d.trim()).unwrap_or_else(|| {
        if let Some(idx) = s.find(" 00:00:00") {
            s[..idx].trim()
        } else if let Some(idx) = s.find(" GMT") {
            s[..idx].trim()
        } else if let Some(idx) = s.find(" UTC") {
            s[..idx].trim()
        } else {
            s
        }
    });

    // Try numeric separators YYYY-MM-DD, YYYY/MM/DD, YYYY.MM.DD
    if date_part.len() >= 8 {
        let sep_chars: Vec<char> = date_part.chars().filter(|c| !c.is_ascii_digit()).collect();
        if sep_chars.len() == 2 && sep_chars[0] == sep_chars[1] {
            let parts: Vec<&str> = date_part.split(sep_chars[0]).collect();
            if parts.len() == 3 {
                let y: i32 = parts[0].trim().parse().ok()?;
                let m: u32 = parts[1].trim().parse().ok()?;
                let d: u32 = parts[2].trim().parse().ok()?;
                if y >= 1 && (1..=12).contains(&m) && (1..=31).contains(&d) {
                    return Some((y, m, d));
                }
            }
        }
    }

    // Try compact YYYYMMDD (8 digits)
    if date_part.len() == 8 && date_part.chars().all(|c| c.is_ascii_digit()) {
        let y: i32 = date_part[0..4].parse().ok()?;
        let m: u32 = date_part[4..6].parse().ok()?;
        let d: u32 = date_part[6..8].parse().ok()?;
        if y >= 1 && (1..=12).contains(&m) && (1..=31).contains(&d) {
            return Some((y, m, d));
        }
    }

    // Try "DD Mon YYYY" (e.g. "24 Jul 2023")
    let tokens: Vec<&str> = date_part.split_whitespace().collect();
    if tokens.len() >= 3 {
        if let (Ok(d), Ok(y)) = (tokens[0].parse::<u32>(), tokens[2].parse::<i32>()) {
            if let Some(m) = parse_month_name(tokens[1]) {
                if y >= 1 && (1..=31).contains(&d) {
                    return Some((y, m, d));
                }
            }
        }
    }

    None
}

fn parse_month_name(s: &str) -> Option<u32> {
    match s.to_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

/// Clean a raw release date string for general display and `%date%` resolution.
///
/// Strips trailing timestamps such as `00:00:00 GMT` or `T00:00:00Z`.
pub fn clean_date(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if let Some((y, m, d)) = parse_date_parts(s) {
        if s.contains('-') {
            return format!("{y:04}-{m:02}-{d:02}");
        }
        if s.contains('.') {
            return format!("{y:04}.{m:02}.{d:02}");
        }
        if s.contains('/') {
            return format!("{y:04}/{m:02}/{d:02}");
        }
        return format!("{y:04}-{m:02}-{d:02}");
    }
    if let Some((date_part, _)) = s.split_once('T') {
        return date_part.trim().to_string();
    }
    if let Some(idx) = s.find(" 00:00:00") {
        return s[..idx].trim().to_string();
    }
    if let Some(idx) = s.find(" GMT") {
        return s[..idx].trim().to_string();
    }
    if let Some(idx) = s.find(" UTC") {
        return s[..idx].trim().to_string();
    }
    s.to_string()
}

/// Format a date field `%date-<fmt>%` from `raw_date`.
///
/// Supported formats (case-insensitive):
/// - `YYYYMMDD` → `20231024`
/// - `YYMMDD` → `231024`
/// - `YMD` / `YYYY-MM-DD` → `2023-10-24`
/// - `YYYY.MM.DD` → `2023.10.24`
pub fn format_date_field(raw_date: &str, fmt: &str) -> std::result::Result<String, String> {
    let fmt_upper = fmt.trim().to_uppercase();
    if !matches!(
        fmt_upper.as_str(),
        "YYYYMMDD" | "YYMMDD" | "YMD" | "YYYY-MM-DD" | "YYYY.MM.DD"
    ) {
        return Err(format!(
            "invalid date format '%{fmt}%' (supported: %date-YYYYMMDD%, %date-YYMMDD%, %date-YMD%, %date-YYYY.MM.DD%)"
        ));
    }
    let trimmed = raw_date.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    match parse_date_parts(trimmed) {
        Some((y, m, d)) => match fmt_upper.as_str() {
            "YYYYMMDD" => Ok(format!("{y:04}{m:02}{d:02}")),
            "YYMMDD" => Ok(format!("{:02}{m:02}{d:02}", y.rem_euclid(100))),
            "YMD" | "YYYY-MM-DD" => Ok(format!("{y:04}-{m:02}-{d:02}")),
            "YYYY.MM.DD" => Ok(format!("{y:04}.{m:02}.{d:02}")),
            _ => unreachable!(),
        },
        None => Err(format!(
            "could not parse release date '{trimmed}' for %date-{fmt}%"
        )),
    }
}

/// Validate that any `%date-...%` tokens in `pattern` use a supported format.
pub fn validate(pattern: &str) -> std::result::Result<(), String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if i + 1 < chars.len() && chars[i + 1] == '%' {
                i += 2;
                continue;
            }
            if let Some(close) = chars[i + 1..].iter().position(|&c| c == '%') {
                let name: String = chars[i + 1..i + 1 + close].iter().collect();
                let lower = name.to_lowercase();
                if lower.starts_with("date-") {
                    let fmt = &name[5..];
                    format_date_field("2023-10-24", fmt)
                        .map_err(|_| format!("invalid date format in pattern: %date-{fmt}%"))?;
                }
                i = i + 1 + close + 1;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

/// Render a pattern against a context.
pub fn format(pattern: &str, ctx: &Context) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '%' => {
                if i + 1 < chars.len() && chars[i + 1] == '%' {
                    out.push('%');
                    i += 2;
                    continue;
                }
                // Find closing %.
                if let Some(close) = chars[i + 1..].iter().position(|&c| c == '%') {
                    let name: String = chars[i + 1..i + 1 + close].iter().collect();
                    if name.to_lowercase().starts_with("date-") {
                        let fmt = &name[5..];
                        let raw_date = ctx.get("date").unwrap_or("");
                        match format_date_field(raw_date, fmt) {
                            Ok(formatted) => out.push_str(&formatted),
                            Err(e) => {
                                tracing::warn!("pattern date error: {e}");
                            }
                        }
                    } else {
                        out.push_str(ctx.get(&name).unwrap_or(""));
                    }
                    i = i + 1 + close + 1;
                } else {
                    out.push('%');
                    i += 1;
                }
            }
            '$' => {
                if let Some((text, next)) = parse_function(&chars, i, ctx) {
                    out.push_str(&text);
                    i = next;
                } else {
                    out.push('$');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Parse a `$function(...)` starting at `start` (which points at `$`).
/// Returns the rendered text and the index just past the closing `)`.
fn parse_function(chars: &[char], start: usize, ctx: &Context) -> Option<(String, usize)> {
    // Read function name.
    let mut j = start + 1;
    let name_start = j;
    while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
        j += 1;
    }
    if j >= chars.len() || chars[j] != '(' {
        return None;
    }
    let name: String = chars[name_start..j]
        .iter()
        .collect::<String>()
        .to_lowercase();
    // Parse arguments up to matching ')'.
    let (args, next) = parse_args(chars, j)?;
    let rendered = call(&name, &args, ctx)?;
    Some((rendered, next))
}

/// Parse a parenthesised, comma-separated argument list starting at `(`.
/// Arguments may themselves contain nested `$func(...)` and `%field%`, which are
/// rendered lazily by `call` via [`render_arg`].
fn parse_args(chars: &[char], open: usize) -> Option<(Vec<String>, usize)> {
    let mut args = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    let mut i = open;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '(' => {
                depth += 1;
                if depth > 1 {
                    cur.push(c);
                }
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    if !cur.is_empty() || !args.is_empty() {
                        args.push(std::mem::take(&mut cur));
                    }
                    return Some((args, i + 1));
                }
                cur.push(c);
            }
            ',' if depth == 1 => {
                args.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
        i += 1;
    }
    None
}

/// Render an argument string (resolving nested functions and fields).
fn render_arg(arg: &str, ctx: &Context) -> String {
    format(arg, ctx)
}

fn arg(args: &[String], idx: usize) -> String {
    args.get(idx).cloned().unwrap_or_default()
}

/// Dispatch a function call. Returns `None` for unknown functions.
fn call(name: &str, args: &[String], ctx: &Context) -> Option<String> {
    let s = |i: usize| render_arg(&arg(args, i), ctx);
    let out = match name {
        "upper" => s(0).to_uppercase(),
        "lower" => s(0).to_lowercase(),
        "caps" => caps(&s(0)),
        "trim" => s(0).trim().to_string(),
        "len" => s(0).chars().count().to_string(),
        "num" => {
            let n: i64 = s(0).trim().parse().unwrap_or(0);
            let width: usize = s(1).trim().parse().unwrap_or(0);
            format!("{:0width$}", n, width = width)
        }
        "pad" => {
            let text = s(0);
            let width: usize = s(1).trim().parse().unwrap_or(0);
            let pad = s(2);
            let pad = if pad.is_empty() { " ".to_string() } else { pad };
            pad_to(&text, width, &pad)
        }
        "cut" => {
            let text = s(0);
            let n: usize = s(1).trim().parse().unwrap_or(0);
            text.chars().take(n).collect()
        }
        "left" => {
            let text = s(0);
            let n: usize = s(1).trim().parse().unwrap_or(0);
            text.chars().take(n).collect()
        }
        "right" => {
            let text = s(0);
            let n: usize = s(1).trim().parse().unwrap_or(0);
            let len = text.chars().count();
            text.chars().skip(len.saturating_sub(n)).collect()
        }
        "substr" => {
            let text: Vec<char> = s(0).chars().collect();
            let start: usize = s(1).trim().parse().unwrap_or(0);
            let len: usize = s(2).trim().parse().unwrap_or(usize::MAX);
            text.into_iter().skip(start).take(len).collect()
        }
        "replace" => {
            let mut text = s(0);
            let mut i = 1;
            while i + 1 < args.len() {
                let from = render_arg(&args[i], ctx);
                let to = render_arg(&args[i + 1], ctx);
                text = text.replace(&from, &to);
                i += 2;
            }
            text
        }
        "strchr" => {
            let text = s(0);
            let ch = s(1);
            match text.find(&ch) {
                Some(p) => (p + 1).to_string(),
                None => "0".to_string(),
            }
        }
        "strcmp" => bool_str(s(0) == s(1)),
        "add" => num2(&s(0), &s(1), |a, b| a + b),
        "sub" => num2(&s(0), &s(1), |a, b| a - b),
        "mul" => num2(&s(0), &s(1), |a, b| a * b),
        "div" => num2(&s(0), &s(1), |a, b| if b == 0 { 0 } else { a / b }),
        "mod" => num2(&s(0), &s(1), |a, b| if b == 0 { 0 } else { a % b }),
        "min" => num2(&s(0), &s(1), |a, b| a.min(b)),
        "max" => num2(&s(0), &s(1), |a, b| a.max(b)),
        "if" => {
            let cond = s(0);
            if cond.is_empty() || cond == "0" {
                s(2)
            } else {
                s(1)
            }
        }
        "ifgreater" => {
            let a: i64 = s(0).trim().parse().unwrap_or(0);
            let b: i64 = s(1).trim().parse().unwrap_or(0);
            if a > b {
                s(2)
            } else {
                s(3)
            }
        }
        "ifequal" => {
            let a = s(0);
            let b = s(1);
            if a == b {
                s(2)
            } else {
                s(3)
            }
        }
        "and" => bool_str(!s(0).is_empty() && !s(1).is_empty()),
        "or" => bool_str(!s(0).is_empty() || !s(1).is_empty()),
        "not" => bool_str(s(0).is_empty()),
        "xor" => bool_str(s(0).is_empty() != s(1).is_empty()),
        "meta" => s(0), // fields already cover meta; identity
        "crlf" => "\n".to_string(),
        "tab" => "\t".to_string(),
        "ext" => {
            let p = s(0);
            p.rsplit('.')
                .next()
                .filter(|e| *e != p)
                .unwrap_or("")
                .to_string()
        }
        "filename" => {
            let p = s(0);
            p.rsplit(['/', '\\']).next().unwrap_or(&p).to_string()
        }
        "directory" => {
            let p = s(0);
            let n: usize = s(1).trim().parse().unwrap_or(1);
            let parts: Vec<&str> = p.rsplit(['/', '\\']).collect();
            parts.get(n).copied().unwrap_or("").to_string()
        }
        _ => return None,
    };
    Some(out)
}

fn caps(s: &str) -> String {
    let mut out = String::new();
    let mut cap = true;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if cap {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            cap = false;
        } else {
            out.push(c);
            cap = true;
        }
    }
    out
}

fn pad_to(text: &str, width: usize, pad: &str) -> String {
    let len = text.chars().count();
    if len >= width || pad.is_empty() {
        return text.to_string();
    }
    let mut out = String::new();
    for _ in 0..(width - len) {
        out.push_str(pad);
    }
    out.push_str(text);
    out
}

fn bool_str(b: bool) -> String {
    if b {
        "1".to_string()
    } else {
        String::new()
    }
}

fn num2(a: &str, b: &str, f: impl Fn(i64, i64) -> i64) -> String {
    let x: i64 = a.trim().parse().unwrap_or(0);
    let y: i64 = b.trim().parse().unwrap_or(0);
    f(x, y).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Context {
        Context::new()
            .set("artist", "The Artist")
            .set("album", "Great Album")
            .set("title", "My Song")
            .set("tracknumber", "7")
    }

    #[test]
    fn fields_and_literals() {
        assert_eq!(format("%artist% - %title%", &ctx()), "The Artist - My Song");
    }

    #[test]
    fn track_alias() {
        assert_eq!(format("%track%", &ctx()), "7");
    }

    #[test]
    fn unknown_field_empty() {
        assert_eq!(format("x%nope%y", &ctx()), "xy");
    }

    #[test]
    fn percent_escape() {
        assert_eq!(format("100%%", &ctx()), "100%");
    }

    #[test]
    fn upper_and_num() {
        assert_eq!(format("$upper(%artist%)", &ctx()), "THE ARTIST");
        assert_eq!(format("$num(5,3)", &ctx()), "005");
    }

    #[test]
    fn nested_functions() {
        assert_eq!(format("$upper($left(%title%,2))", &ctx()), "MY");
    }

    #[test]
    fn if_function() {
        assert_eq!(format("$if(%artist%,yes,no)", &ctx()), "yes");
        assert_eq!(format("$if(%missing%,yes,no)", &ctx()), "no");
    }

    #[test]
    fn path_pattern() {
        let p = "%artist%/%album%/$num(%tracknumber%,2) - %title%";
        assert_eq!(format(p, &ctx()), "The Artist/Great Album/07 - My Song");
    }

    #[test]
    fn replace_and_substr() {
        assert_eq!(format("$replace(%title%,Song,Track)", &ctx()), "My Track");
        assert_eq!(format("$substr(%title%,0,2)", &ctx()), "My");
    }

    #[test]
    fn album_artist_and_date_fields() {
        let c = Context::new()
            .set("artist", "The Artist")
            .set("album artist", "The Band")
            .set("album", "Great Album")
            .set("title", "My Song")
            .set("tracknumber", "7")
            .set("date", "2023-07-24");
        assert_eq!(
            format(
                "%date% %album artist% %album%\\$num(%tracknumber%,2) - %artist% - %title%",
                &c
            ),
            "2023-07-24 The Band Great Album\\07 - The Artist - My Song"
        );
    }

    #[test]
    fn date_format_variants() {
        let c = Context::new().set("date", "24 Jul 2023 00:00:00 GMT");
        assert_eq!(format("%date%", &c), "24 Jul 2023 00:00:00 GMT");
        assert_eq!(format("%date-YYYYMMDD%", &c), "20230724");
        assert_eq!(format("%date-YYMMDD%", &c), "230724");
        assert_eq!(format("%date-YMD%", &c), "2023-07-24");
        assert_eq!(format("%date-YYYY.MM.DD%", &c), "2023.07.24");

        let c2 = Context::new().set("date", "2023-07-24T00:00:00Z");
        assert_eq!(format("%date-YYYYMMDD%", &c2), "20230724");
        assert_eq!(format("%date-YYMMDD%", &c2), "230724");
        assert_eq!(format("%date-YMD%", &c2), "2023-07-24");
        assert_eq!(format("%date-YYYY.MM.DD%", &c2), "2023.07.24");
    }

    #[test]
    fn invalid_date_format_fails_validation() {
        assert!(validate("%date-YYYYMMDD% %date-YMD%").is_ok());
        assert!(validate("%date-BADFORMAT%").is_err());
        assert!(format_date_field("2023-07-24", "BADFORMAT")
            .unwrap_err()
            .contains("invalid date format"));
        assert!(format_date_field("not-a-date", "YYYYMMDD")
            .unwrap_err()
            .contains("could not parse"));
    }

    #[test]
    fn clean_date_strips_timestamps() {
        assert_eq!(clean_date("24 Jul 2023 00:00:00 GMT"), "2023-07-24");
        assert_eq!(clean_date("2023-07-24T12:30:00Z"), "2023-07-24");
        assert_eq!(clean_date(""), "");
    }
}
