//! Shared Queue/Collection table: columns, sorting, cells and the
//! specialized virtualized renderer (GUI foundation modernization §5).

use std::collections::HashMap;

use egui::{Align, Color32, Layout, Rect, RichText, Sense};
use lucide_static_svg::Icon;

use crate::theme::{theme_color, UiTokens, SORT_TRI_W};
use crate::widgets::{
    icon_button, icon_button_colored, icon_image, icon_image_colored, tri_checkbox, TriState,
};
use crate::worker::{RowDlState, TrackRow};
use crate::{AlbumRow, CollectionRow, RowRef};

pub(crate) const CHECK_W: f32 = 24.0;

/// Divider width between columns: 10px hit target for the resize
/// handles (the painted line stays 1px in the middle). Header
/// handles and body gaps share this width so dividers line up.
pub(crate) const COL_GAP: f32 = 10.0;

pub(crate) const ICONS_W: f32 = 132.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortCol {
    Date,
    Artist,
    Title,
    Duration,
}

/// Unified table columns for Queue and Collection (GUI redesign §4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableCol {
    Date,
    Artist,
    Album,
    Title,
    Duration,
    Params,
    Format,
}

impl TableCol {
    pub(crate) fn from_sort_col(c: SortCol) -> Self {
        match c {
            SortCol::Date => TableCol::Date,
            SortCol::Artist => TableCol::Artist,
            SortCol::Title => TableCol::Album,
            SortCol::Duration => TableCol::Duration,
        }
    }
}

/// Persisted width bounds per catalogue column.
pub(crate) fn col_bounds(col: TableCol) -> (f32, f32) {
    match col {
        TableCol::Date => (70.0, 240.0),
        TableCol::Artist => (100.0, 420.0),
        TableCol::Album => (100.0, 640.0),
        TableCol::Title => (100.0, 700.0),
        TableCol::Duration => (40.0, 170.0),
        TableCol::Params => (50.0, 160.0),
        TableCol::Format => (70.0, 240.0),
    }
}

/// Local display ordering for the Collection view. `Bandcamp` keeps
/// the persisted ledger order (newest fetch epoch, then position).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum CollectionSort {
    #[default]
    Bandcamp,
    TitleAsc,
    TitleDesc,
    ArtistAsc,
    ArtistDesc,
    DurationAsc,
    DurationDesc,
}

/// Insert or update a collection row by stable identity
/// (account + item_id + item_type). Updates preserve the existing
/// row's position and selection; repeated fetch events never duplicate.
pub(crate) fn upsert_collection_row(rows: &mut Vec<CollectionRow>, row: CollectionRow) {
    if let Some(existing) = rows.iter_mut().find(|c| {
        c.account == row.account && c.item_id == row.item_id && c.item_type == row.item_type
    }) {
        let selected = existing.selected;
        *existing = row;
        existing.selected = selected;
    } else {
        rows.push(row);
    }
}

/// Indices of `rows` visible under a local filter + sort, computed
/// over the FULL collection (never just the rendered window).
/// Filter matches title/artist/item_type case-insensitively;
/// `Bandcamp` order is the rows' persisted order. Sorting is stable
/// and deterministic (ties keep persisted order), so the result is
/// always a permutation of the matching set — no loss, no duplicates.
/// Total known duration of a collection item (sum of its persisted
/// tracklist; 0.0 when no tracklist/durations are known).
pub(crate) fn collection_item_duration(row: &CollectionRow) -> f64 {
    row.tracks.iter().map(|t| t.duration_secs.max(0.0)).sum()
}

pub(crate) fn collection_view_indices(
    rows: &[CollectionRow],
    filter: &str,
    sort: CollectionSort,
) -> Vec<usize> {
    let q = filter.trim().to_lowercase();
    let mut idx: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            q.is_empty()
                || r.title.to_lowercase().contains(&q)
                || r.artist
                    .as_deref()
                    .map(|a| a.to_lowercase().contains(&q))
                    .unwrap_or(false)
                || r.item_type.to_lowercase().contains(&q)
        })
        .map(|(i, _)| i)
        .collect();
    match sort {
        CollectionSort::Bandcamp => {}
        CollectionSort::TitleAsc => {
            idx.sort_by(|&a, &b| {
                rows[a]
                    .title
                    .to_lowercase()
                    .cmp(&rows[b].title.to_lowercase())
                    .then(a.cmp(&b))
            });
        }
        CollectionSort::TitleDesc => {
            idx.sort_by(|&a, &b| {
                rows[b]
                    .title
                    .to_lowercase()
                    .cmp(&rows[a].title.to_lowercase())
                    .then(a.cmp(&b))
            });
        }
        CollectionSort::ArtistAsc => {
            idx.sort_by(|&a, &b| {
                let ka = (
                    rows[a].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[a].title.to_lowercase(),
                    a,
                );
                let kb = (
                    rows[b].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[b].title.to_lowercase(),
                    b,
                );
                ka.cmp(&kb)
            });
        }
        CollectionSort::ArtistDesc => {
            idx.sort_by(|&a, &b| {
                let ka = (
                    rows[a].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[a].title.to_lowercase(),
                    a,
                );
                let kb = (
                    rows[b].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[b].title.to_lowercase(),
                    b,
                );
                kb.cmp(&ka)
            });
        }
        CollectionSort::DurationAsc => {
            idx.sort_by(|&a, &b| {
                collection_item_duration(&rows[a])
                    .partial_cmp(&collection_item_duration(&rows[b]))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.cmp(&b))
            });
        }
        CollectionSort::DurationDesc => {
            idx.sort_by(|&a, &b| {
                collection_item_duration(&rows[b])
                    .partial_cmp(&collection_item_duration(&rows[a]))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.cmp(&b))
            });
        }
    }
    idx
}

#[derive(Default)]
pub(crate) struct AlbumRowAction {
    pub(crate) remove: bool,
    pub(crate) clicked_row: bool,
    pub(crate) toggle_album: Option<bool>,
    pub(crate) toggle_expanded: bool,
    pub(crate) open_url: Option<String>,
    pub(crate) request_art: Option<u64>,
}

#[derive(Default)]
pub(crate) struct TrackRowAction {
    pub(crate) clicked_row: bool,
    pub(crate) toggle_track: Option<bool>,
    pub(crate) request_art: Option<u64>,
    pub(crate) show_info: Option<(String, String)>,
    pub(crate) open_url: Option<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct Columns {
    pub(crate) date: f32,
    pub(crate) artist: f32,
    pub(crate) album: f32,
    pub(crate) title: f32,
    pub(crate) duration: f32,
    pub(crate) params: f32,
    pub(crate) format: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamingState {
    Available,
    Partial,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AcquisitionState {
    Paid,
    Free,
    Unavailable,
    PartialUnavailable,
    PartialFree,
}

pub(crate) fn licence_icon(kind: freecamp_core::model::LicenceKind) -> Option<Icon> {
    use freecamp_core::model::LicenceKind as LK;
    match kind {
        LK::Copyright => Some(Icon::CircleLetterC),
        LK::CreativeCommons => Some(Icon::CreativeCommons),
        LK::SeeIndividualTracks | LK::Various => Some(Icon::CircleEllipsis),
        LK::Unknown => None,
    }
}

pub(crate) fn track_streaming_state(t: &TrackRow) -> StreamingState {
    if !t.is_placeholder && t.can_stream {
        StreamingState::Available
    } else {
        StreamingState::Off
    }
}

pub(crate) fn album_streaming_state(a: &AlbumRow) -> StreamingState {
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    let streamable = real.iter().filter(|t| t.can_stream).count();
    if streamable == 0 || real.is_empty() {
        StreamingState::Off
    } else if streamable == real.len() {
        StreamingState::Available
    } else {
        StreamingState::Partial
    }
}

pub(crate) fn track_acquisition_state(t: &TrackRow) -> Option<AcquisitionState> {
    if t.is_placeholder {
        return None;
    }
    if t.has_free_download || t.is_free {
        Some(AcquisitionState::Free)
    } else if t.official_download == Some(true) || t.can_stream {
        // Officially purchasable, or preview of a paid release.
        Some(AcquisitionState::Paid)
    } else {
        Some(AcquisitionState::Unavailable)
    }
}

pub(crate) fn album_acquisition_state(a: &AlbumRow) -> Option<AcquisitionState> {
    use freecamp_core::model::AcquisitionKind as AK;
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    if real.is_empty() {
        return None;
    }
    match a.acquisition {
        AK::Free | AK::PayWhatYouWant { .. } => {
            if real
                .iter()
                .all(|t| t.has_free_download || t.is_free || t.can_stream)
            {
                Some(AcquisitionState::Free)
            } else {
                Some(AcquisitionState::PartialFree)
            }
        }
        AK::FixedPrice => {
            if real
                .iter()
                .all(|t| !t.can_stream && !t.has_free_download && t.official_download != Some(true))
            {
                Some(AcquisitionState::Unavailable)
            } else {
                Some(AcquisitionState::Paid)
            }
        }
        AK::None => {
            if real.iter().any(|t| t.has_free_download || t.is_free) {
                Some(AcquisitionState::PartialUnavailable)
            } else {
                Some(AcquisitionState::Unavailable)
            }
        }
        AK::Unknown => {
            if a.subscriber_only {
                Some(AcquisitionState::Unavailable)
            } else {
                None
            }
        }
    }
}

/// Check if a day is valid for the given month and year (including leap years).
fn is_valid_day(year: &str, month: u32, day: u32) -> bool {
    let year = year.parse::<u32>().unwrap_or(0);
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => day <= 31,
        4 | 6 | 9 | 11 => day <= 30,
        2 => {
            // February: check leap year
            let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
            if is_leap {
                day <= 29
            } else {
                day <= 28
            }
        }
        _ => false,
    }
}

/// Normalize a date string to YYYY.MM.DD format.
/// - YYYY-MM-DD → YYYY.MM.DD
/// - YYYY.MM.DD → YYYY.MM.DD
/// - YYYY (year only) → YYYY
/// - Empty → "—"
/// - Invalid/malformed → "—" (never fabricates a date)
pub(crate) fn normalize_date(d: &str) -> String {
    // No trim() - reject strings with leading/trailing whitespace
    if d.is_empty() {
        return "—".to_string();
    }

    // Check ASCII and length before byte indexing
    if !d.is_ascii() {
        return "—".to_string();
    }

    // Try to parse as YYYY-MM-DD (ISO) or YYYY.MM.DD (exactly 10 chars)
    if d.len() == 10 {
        let sep = d.chars().nth(4);
        let sep2 = d.chars().nth(7);
        // Separators must be the same (both '-' or both '.')
        if matches!(sep, Some('-' | '.')) && sep == sep2 {
            // Valid separator at positions 4 and 7
            let year = &d[0..4];
            let month = &d[5..7];
            let day = &d[8..10];
            if year.chars().all(|c| c.is_ascii_digit())
                && month.chars().all(|c| c.is_ascii_digit())
                && day.chars().all(|c| c.is_ascii_digit())
            {
                // Validate month and day ranges including calendar validity
                if let (Ok(m), Ok(d)) = (month.parse::<u32>(), day.parse::<u32>()) {
                    if (1..=12).contains(&m) && (1..=31).contains(&d) {
                        // Validate day is valid for the month/year
                        if is_valid_day(year, m, d) {
                            // Valid date components, normalize to YYYY.MM.DD
                            return format!("{year}.{month}.{day}");
                        }
                    }
                }
            }
        }
    }

    // Try year-only (YYYY) - exactly 4 digits, no suffix
    if d.len() == 4 && d.chars().all(|c| c.is_ascii_digit()) {
        return d.to_string();
    }

    // Invalid/malformed date - don't fabricate
    "—".to_string()
}

/// Format the release date as YYYY.MM.DD, or just year if only year is known.
pub(crate) fn album_date(a: &AlbumRow) -> String {
    normalize_date(&a.release_date)
}

pub(crate) fn fmt_sr(v: u32) -> String {
    if v.is_multiple_of(1000) {
        format!("{} kHz", v / 1000)
    } else {
        let s = format!("{:.1}", v as f64 / 1000.0);
        format!("{} kHz", s.trim_end_matches(".0"))
    }
}

pub(crate) fn fmt_bd(v: u8) -> String {
    format!("{v}-bit")
}

pub(crate) fn source_label(s: freecamp_core::model::QualitySource) -> &'static str {
    use freecamp_core::model::QualitySource as QS;
    match s {
        QS::DownloadedFile => "downloaded file",
        QS::PreviewStream => "preview stream",
        QS::Page => "page data",
        QS::Unknown => "unknown source",
    }
}

pub(crate) fn track_quality_cells(t: &TrackRow) -> ((String, String), (String, String)) {
    let sr = match t.sample_rate_hz {
        Some(v) => (
            fmt_sr(v),
            format!(
                "Sample rate {} — {}",
                fmt_sr(v),
                source_label(t.sample_rate_source)
            ),
        ),
        None => (String::new(), "Sample rate unknown".to_string()),
    };
    let bd = match t.bit_depth {
        Some(v) => (
            fmt_bd(v),
            format!(
                "Bit depth {} — {}",
                fmt_bd(v),
                source_label(t.bit_depth_source)
            ),
        ),
        None => (String::new(), "Bit depth unknown".to_string()),
    };
    (sr, bd)
}

/// Album aggregate cells with the Stage 3D.1 semantics applied to GUI
/// Compute the compact Params value for an album: `sr_kHz_int * 100 + bit_depth`
/// e.g. 44.1kHz/16bit -> 4416, 48kHz/24bit -> 4824.
/// Returns (display_text, tooltip).
pub(crate) fn album_params_cell(a: &AlbumRow) -> (String, String) {
    use freecamp_core::model::QualitySource as QS;
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    if real.is_empty() {
        return ("—".to_string(), "No tracks".to_string());
    }
    let mut sr_values: Vec<u32> = Vec::new();
    let mut bd_values: Vec<u8> = Vec::new();
    let mut sr_sources: Vec<QS> = Vec::new();
    let mut bd_sources: Vec<QS> = Vec::new();
    let mut any_sr_unknown = false;
    let mut any_bd_unknown = false;
    for t in &real {
        match t.sample_rate_hz {
            Some(v) => {
                if !sr_values.contains(&v) {
                    sr_values.push(v);
                }
                let s = t.sample_rate_source;
                if !sr_sources.contains(&s) {
                    sr_sources.push(s);
                }
            }
            None => any_sr_unknown = true,
        }
        match t.bit_depth {
            Some(v) => {
                if !bd_values.contains(&v) {
                    bd_values.push(v);
                }
                let s = t.bit_depth_source;
                if !bd_sources.contains(&s) {
                    bd_sources.push(s);
                }
            }
            None => any_bd_unknown = true,
        }
    }
    let sr_text = if sr_values.len() > 1 {
        "Mixed".to_string()
    } else if any_sr_unknown || sr_values.is_empty() {
        String::new()
    } else {
        let sr_khz_int = sr_values[0] / 1000;
        sr_khz_int.to_string()
    };
    let bd_text = if bd_values.len() > 1 {
        "Mixed".to_string()
    } else if any_bd_unknown || bd_values.is_empty() {
        String::new()
    } else {
        bd_values[0].to_string()
    };
    let display = if sr_text.is_empty() || bd_text.is_empty() {
        "—".to_string()
    } else if sr_text == "Mixed" || bd_text == "Mixed" {
        "Mixed".to_string()
    } else {
        let sr = sr_text.parse::<u32>().unwrap_or(0);
        let bd = bd_text.parse::<u8>().unwrap_or(0);
        format!("{}", sr * 100 + bd as u32)
    };
    // Build tooltip with full details
    let sr_tooltip = if sr_values.len() > 1 {
        format!(
            "Mixed sample rates: {}",
            sr_values
                .iter()
                .map(|v| fmt_sr(*v))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else if any_sr_unknown || sr_values.is_empty() {
        "Sample rate unknown".to_string()
    } else {
        let src_labels: Vec<&str> = sr_sources.iter().map(|s| source_label(*s)).collect();
        format!("{} — {}", fmt_sr(sr_values[0]), src_labels.join(", "))
    };
    let bd_tooltip = if bd_values.len() > 1 {
        format!(
            "Mixed bit depths: {}",
            bd_values
                .iter()
                .map(|v| fmt_bd(*v))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else if any_bd_unknown || bd_values.is_empty() {
        "Bit depth unknown".to_string()
    } else {
        let src_labels: Vec<&str> = bd_sources.iter().map(|s| source_label(*s)).collect();
        format!("{} — {}", fmt_bd(bd_values[0]), src_labels.join(", "))
    };
    let tooltip = format!("{}\n{}", sr_tooltip, bd_tooltip);
    (display, tooltip)
}

/// Compute the compact Params value for a single track.
pub(crate) fn track_params_cell(t: &TrackRow) -> (String, String) {
    let sr_text = match t.sample_rate_hz {
        Some(v) => (v / 1000).to_string(),
        None => String::new(),
    };
    let bd_text = match t.bit_depth {
        Some(v) => v.to_string(),
        None => String::new(),
    };
    let display = if sr_text.is_empty() || bd_text.is_empty() {
        "—".to_string()
    } else {
        let sr = sr_text.parse::<u32>().unwrap_or(0);
        let bd = bd_text.parse::<u8>().unwrap_or(0);
        format!("{}", sr * 100 + bd as u32)
    };
    let sr_tooltip = match t.sample_rate_hz {
        Some(v) => format!("{} — {}", fmt_sr(v), source_label(t.sample_rate_source)),
        None => "Sample rate unknown".to_string(),
    };
    let bd_tooltip = match t.bit_depth {
        Some(v) => format!("{} — {}", fmt_bd(v), source_label(t.bit_depth_source)),
        None => "Bit depth unknown".to_string(),
    };
    let tooltip = format!("{}\n{}", sr_tooltip, bd_tooltip);
    (display, tooltip)
}

pub(crate) fn album_quality_cells(a: &AlbumRow) -> ((String, String), (String, String)) {
    use freecamp_core::model::QualitySource as QS;
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    let agg = |get: fn(&TrackRow) -> Option<u32>,
               get_src: fn(&TrackRow) -> QS,
               what: &str,
               fmt: fn(u32) -> String|
     -> (String, String) {
        let mut distinct: Vec<u32> = Vec::new();
        let mut sources: Vec<QS> = Vec::new();
        let mut any_unknown = false;
        for t in &real {
            match get(t) {
                Some(v) => {
                    if !distinct.contains(&v) {
                        distinct.push(v);
                    }
                    let s = get_src(t);
                    if !sources.contains(&s) {
                        sources.push(s);
                    }
                }
                None => any_unknown = true,
            }
        }
        if distinct.len() > 1 {
            return ("Mixed".to_string(), format!("Mixed {what} across tracks"));
        }
        if any_unknown || distinct.is_empty() {
            return (String::new(), format!("{what} unknown"));
        }
        let v = distinct[0];
        let labels: Vec<&str> = sources.iter().map(|s| source_label(*s)).collect();
        let tooltip = if labels.len() > 1 {
            format!("{} — mixed sources ({})", fmt(v), labels.join(", "))
        } else {
            format!(
                "{} — {}",
                fmt(v),
                labels.first().copied().unwrap_or("unknown source")
            )
        };
        (fmt(v), tooltip)
    };
    let sr = agg(
        |t| t.sample_rate_hz,
        |t| t.sample_rate_source,
        "sample rates",
        fmt_sr,
    );
    let bd = agg(
        |t| t.bit_depth.map(u32::from),
        |t| t.bit_depth_source,
        "bit depths",
        |v| fmt_bd(v as u8),
    );
    (sr, bd)
}

pub(crate) fn configured_format_label(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        "FLAC".to_string()
    } else {
        s.to_uppercase()
    }
}

pub(crate) fn album_format_label(a: &AlbumRow, configured: &str) -> String {
    use freecamp_core::model::AcquisitionKind as AK;
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    if real.is_empty() {
        return String::new();
    }
    let any_actionable = real
        .iter()
        .any(|t| t.has_free_download || t.is_free || t.can_stream);
    let any_stream = real.iter().any(|t| t.can_stream);
    match a.acquisition {
        // Whole-album official path exists (free album download).
        AK::Free | AK::PayWhatYouWant { min: Some(0.0) } => {
            if any_actionable {
                configured.to_string()
            } else {
                String::new()
            }
        }
        // Paid/PWYW-min albums: the established path is preview streams.
        AK::PayWhatYouWant { .. } | AK::FixedPrice | AK::Unknown => {
            if any_stream {
                "MP3-128".to_string()
            } else {
                String::new()
            }
        }
        // No whole-album digital offer: the album cell must never imply a
        // whole-album download (per-track paths are shown on track rows).
        AK::None => String::new(),
    }
}

pub(crate) fn track_format_label(
    t: &TrackRow,
    configured: &str,
    album_acquisition: freecamp_core::model::AcquisitionKind,
) -> String {
    use freecamp_core::model::AcquisitionKind as AK;
    if t.is_placeholder {
        return String::new();
    }
    if t.has_free_download || t.is_free {
        return configured.to_string();
    }
    // Streamable tracks on a free/PWYW-0 album arrive via the whole-album
    // official download, so their actual format is the configured one.
    let album_freeish = matches!(
        album_acquisition,
        AK::Free | AK::PayWhatYouWant { min: Some(0.0) }
    );
    if album_freeish && t.can_stream {
        return configured.to_string();
    }
    if t.can_stream {
        return "MP3-128".to_string();
    }
    String::new()
}

pub(crate) fn absolutize_link(album_url: &str, link: &str) -> Option<String> {
    if link.starts_with("http://") || link.starts_with("https://") {
        return Some(link.to_string());
    }
    let host = host_of(album_url)?;
    let scheme = album_url.split("://").next().unwrap_or("https");
    Some(format!(
        "{scheme}://{host}{}",
        if link.starts_with('/') {
            link.to_string()
        } else {
            format!("/{link}")
        }
    ))
}

pub(crate) fn status_color(colors: &freecamp_core::config::StatusColors, role: &str) -> Color32 {
    let c = match role {
        "yellow" => colors.yellow,
        "red" => colors.red,
        "blue" => colors.blue,
        "green" => colors.green,
        "orange" => colors.orange,
        "purple" => colors.purple,
        "pink" => colors.pink,
        _ => colors.neutral,
    };
    theme_color(c)
}

/// Text badge for a row's download state (icons/colours are Stage 3).
pub(crate) fn dl_badge(
    state: RowDlState,
    received: u64,
    total: u64,
    paused: bool,
) -> Option<String> {
    match state {
        RowDlState::Idle => None,
        RowDlState::Completed => Some("✓".to_string()),
        RowDlState::Failed => Some("✕".to_string()),
        RowDlState::Paused => Some("❚❚".to_string()),
        RowDlState::Downloading => {
            if paused {
                Some("❚❚".to_string())
            } else if let Some(pct) = received.checked_mul(100).and_then(|n| n.checked_div(total)) {
                Some(format!("{pct}%"))
            } else {
                Some("↓".to_string())
            }
        }
    }
}

pub(crate) fn album_row_ui(
    ui: &mut egui::Ui,
    album: &AlbumRow,
    _row: RowRef,
    columns: Columns,
    highlighted: bool,
    downloading: bool,
    paused: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    selection_bg: Color32,
    divider: Color32,
    colors: &freecamp_core::config::StatusColors,
    configured_format: &str,
    tokens: UiTokens,
) -> AlbumRowAction {
    let mut action = AlbumRowAction::default();
    let row_rect = Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), tokens.album_row_h),
    );
    if highlighted {
        ui.painter().rect_filled(row_rect, 2.0, selection_bg);
    }
    let all = album_checked_state(album);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), tokens.album_row_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(CHECK_W, tokens.album_row_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(2.0);
                    let resp = tri_checkbox(ui, all, !downloading);
                    if resp.clicked() {
                        action.toggle_album = Some(all != TriState::Checked);
                    }
                },
            );
            // Fixed Select All column: visual divider from Year.
            data_gap(ui, tokens.album_row_h, divider);
            if clickable_table_cell(
                ui,
                columns.date,
                tokens.album_row_h,
                &album_date(album),
                false,
                true,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, tokens.album_row_h, divider);
            if clickable_table_cell(
                ui,
                columns.artist,
                tokens.album_row_h,
                &album.artist,
                false,
                true,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, tokens.album_row_h, divider);
            if clickable_table_cell(
                ui,
                columns.album,
                tokens.album_row_h,
                &album.title,
                true,
                true,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, tokens.album_row_h, divider);
            ui.allocate_ui_with_layout(
                egui::vec2(columns.title, tokens.album_row_h),
                Layout::left_to_right(Align::Center),
                |_ui| {},
            );
            data_gap(ui, tokens.album_row_h, divider);
            // Duration: sum over real tracks.
            let total_dur: f64 = album_duration_secs(album);
            let dur_text = if total_dur > 0.0 {
                format_duration(total_dur)
            } else {
                String::new()
            };
            ui.allocate_ui_with_layout(
                egui::vec2(columns.duration, tokens.album_row_h),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(dur_text)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            data_gap(ui, tokens.album_row_h, divider);
            let (params_text, params_tip) = album_params_cell(album);
            let params_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.params, tokens.album_row_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(params_text)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            params_resp.response.on_hover_text(params_tip);
            data_gap(ui, tokens.album_row_h, divider);
            let fmt_text = album_format_label(album, configured_format);
            let fmt_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.format, tokens.album_row_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(fmt_text.clone())
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            if !fmt_text.is_empty() {
                let tip = if fmt_text == "MP3-128" {
                    "Preview stream download (128 kbps MP3)"
                } else {
                    "Official download format (Settings)"
                };
                fmt_resp.response.on_hover_text(tip);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("✕")
                    .on_hover_text("Remove from Free List")
                    .clicked()
                {
                    action.remove = true;
                }
                let expand = if album.expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                if icon_button(ui, icons, expand, 16.0)
                    .on_hover_text(if album.expanded {
                        "Collapse album"
                    } else {
                        "Expand album"
                    })
                    .clicked()
                {
                    action.toggle_expanded = true;
                }
                // ---- status icons (Stage 3E) ----
                if icon_button_colored(ui, icons, Icon::Link, 15.0, status_color(colors, "yellow"))
                    .on_hover_text(album.url.clone())
                    .clicked()
                {
                    action.open_url = Some(album.url.clone());
                }
                if let Some(icon) = licence_icon(album.licence_kind) {
                    use freecamp_core::model::LicenceKind as LK;
                    let (role, tip) = match album.licence_kind {
                        LK::Copyright => ("red", album_licence_tooltip(album)),
                        LK::CreativeCommons => ("blue", album_licence_tooltip(album)),
                        LK::SeeIndividualTracks | LK::Various => {
                            ("purple", album_licence_tooltip(album))
                        }
                        LK::Unknown => ("neutral", album_licence_tooltip(album)),
                    };
                    let _ = icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                        .on_hover_text(tip);
                }
                let (s_icon, s_role, s_tip) = match album_streaming_state(album) {
                    StreamingState::Available => {
                        (Icon::AudioLines, "green", "Preview streaming available")
                    }
                    StreamingState::Partial => (
                        Icon::AudioLinesX,
                        "orange",
                        "Partial streaming — some tracks unavailable",
                    ),
                    StreamingState::Off => (Icon::AudioLinesOff, "red", "No preview streaming"),
                };
                let _ = icon_image_colored(ui, icons, s_icon, 15.0, status_color(colors, s_role))
                    .on_hover_text(s_tip);
                if let Some(state) = album_acquisition_state(album) {
                    let (icon, role) = acquisition_visual(state);
                    let _ = icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                        .on_hover_text(album_acquisition_tooltip(album, state));
                }
                if album.has_package_artwork {
                    let _ = icon_image_colored(
                        ui,
                        icons,
                        Icon::ImagePlus,
                        15.0,
                        status_color(colors, "purple"),
                    )
                    .on_hover_text("Additional artwork with physical packages");
                }
                if let Some(id) = album.art_id {
                    if icon_button(ui, icons, Icon::Image, 16.0)
                        .on_hover_text("Show cover")
                        .clicked()
                    {
                        action.request_art = Some(id);
                        action.clicked_row = true;
                    }
                }
                if album.tracks.iter().any(|t| t.is_placeholder) {
                    let _ = icon_image(ui, icons, Icon::EyeOff, 15.0)
                        .on_hover_text("Numbering gaps in track listing");
                }
                if album.needs_update {
                    ui.label(RichText::new("↻").small().color(ui.visuals().warn_fg_color));
                }
                if let Some(badge) =
                    dl_badge(album.dl_state, album.dl_received, album.dl_total, paused)
                {
                    let color = match album.dl_state {
                        RowDlState::Failed => ui.visuals().warn_fg_color,
                        RowDlState::Completed => ui.visuals().text_color(),
                        _ => ui.visuals().weak_text_color(),
                    };
                    ui.label(RichText::new(badge).small().color(color));
                }
            });
        },
    );
    action
}

pub(crate) fn acquisition_visual(state: AcquisitionState) -> (Icon, &'static str) {
    match state {
        AcquisitionState::Paid => (Icon::CircleDollarSign, "yellow"),
        AcquisitionState::Free => (Icon::CircleArrowDown, "green"),
        AcquisitionState::Unavailable => (Icon::CircleX, "red"),
        AcquisitionState::PartialUnavailable => (Icon::CircleX, "orange"),
        AcquisitionState::PartialFree => (Icon::CircleArrowDown, "orange"),
    }
}

pub(crate) fn album_licence_tooltip(album: &AlbumRow) -> String {
    use freecamp_core::model::LicenceKind as LK;
    match album.licence_kind {
        LK::Copyright => "Copyright — All Rights Reserved".to_string(),
        LK::CreativeCommons => album
            .license_name
            .clone()
            .map(|n| format!("Creative Commons — {n}"))
            .unwrap_or_else(|| "Creative Commons licence".to_string()),
        LK::SeeIndividualTracks => {
            "Licence differs per track — see individual track licences".to_string()
        }
        LK::Various => "Various licences — see individual track pages".to_string(),
        LK::Unknown => "Licence unknown".to_string(),
    }
}

pub(crate) fn album_acquisition_tooltip(album: &AlbumRow, state: AcquisitionState) -> String {
    let mut tip = match state {
        AcquisitionState::Paid => match (album.price, &album.currency) {
            (Some(p), Some(c)) => format!("Paid download — {p} {c}"),
            (Some(p), None) => format!("Paid download — {p}"),
            _ => "Paid download".to_string(),
        },
        AcquisitionState::Free => "Free / pay-what-you-want download".to_string(),
        AcquisitionState::PartialFree => "Partially available for free download".to_string(),
        AcquisitionState::PartialUnavailable => {
            "Album unavailable as a whole — individual tracks available".to_string()
        }
        AcquisitionState::Unavailable => {
            if album.subscriber_only {
                "Subscriber-only release".to_string()
            } else if album.has_packages {
                "No standalone digital release — physical packages only".to_string()
            } else {
                "Not available for download".to_string()
            }
        }
    };
    if album.is_preorder {
        tip.push_str(" (pre-order)");
    }
    tip
}

pub(crate) fn track_row_ui(
    ui: &mut egui::Ui,
    album: &AlbumRow,
    ti: usize,
    _row: RowRef,
    columns: Columns,
    highlighted: bool,
    downloading: bool,
    paused: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    selection_bg: Color32,
    divider: Color32,
    colors: &freecamp_core::config::StatusColors,
    configured_format: &str,
    tokens: UiTokens,
) -> TrackRowAction {
    let mut action = TrackRowAction::default();
    let track = &album.tracks[ti];
    let row_rect = Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), tokens.track_row_h),
    );
    if highlighted {
        ui.painter().rect_filled(row_rect, 2.0, selection_bg);
    }
    let number = format_track_number(track.number, album.tracks.len());
    let title = format!("{number}   {}", track.title);
    let duration = format_duration(track.duration_secs);
    let enabled = !downloading && track.is_available && !track.is_placeholder;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), tokens.track_row_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(CHECK_W, tokens.track_row_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(6.0);
                    let resp = tri_checkbox(
                        ui,
                        if track.selected {
                            TriState::Checked
                        } else {
                            TriState::Unchecked
                        },
                        enabled,
                    );
                    if resp.clicked() {
                        action.toggle_track = Some(!track.selected);
                    }
                },
            );
            // Fixed Select All column: visual divider from Date.
            data_gap(ui, tokens.track_row_h, divider);
            // Date is an album-level fact: blank on track rows.
            ui.allocate_ui_with_layout(
                egui::vec2(columns.date, tokens.track_row_h),
                Layout::left_to_right(Align::Center),
                |_ui| {},
            );
            data_gap(ui, tokens.track_row_h, divider);
            // Artist: per-track artist when the payload carries one.
            let artist_text = track
                .artist
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&album.artist);
            if clickable_table_cell(
                ui,
                columns.artist,
                tokens.track_row_h,
                artist_text,
                false,
                track.is_available,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, tokens.track_row_h, divider);
            if clickable_table_cell_colored(
                ui,
                columns.album,
                tokens.track_row_h,
                &album.title,
                false,
                track.is_available,
                ui.visuals().weak_text_color(),
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, tokens.track_row_h, divider);
            let color = if track.is_available {
                ui.visuals().text_color()
            } else {
                ui.visuals().weak_text_color()
            };
            if clickable_table_cell_colored(
                ui,
                columns.title,
                tokens.track_row_h,
                &title,
                false,
                track.is_available,
                color,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, tokens.track_row_h, divider);
            ui.allocate_ui_with_layout(
                egui::vec2(columns.duration, tokens.track_row_h),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(duration)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            data_gap(ui, tokens.track_row_h, divider);
            data_gap(ui, tokens.track_row_h, divider);
            let (params_text, params_tip) = track_params_cell(track);
            let params_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.params, tokens.track_row_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(params_text)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            params_resp.response.on_hover_text(params_tip);
            data_gap(ui, tokens.track_row_h, divider);
            let fmt_text = track_format_label(track, configured_format, album.acquisition);
            let fmt_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.format, tokens.track_row_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(fmt_text.clone())
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            if !fmt_text.is_empty() {
                let tip = if fmt_text == "MP3-128" {
                    "Preview stream download (128 kbps MP3)"
                } else {
                    "Official download format (Settings)"
                };
                fmt_resp.response.on_hover_text(tip);
            }
            // Trailing status icons (placeholders: none, non-interactive).
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !track.is_placeholder {
                    if let Some(badge) =
                        dl_badge(track.dl_state, track.dl_received, track.dl_total, paused)
                    {
                        let color = match track.dl_state {
                            RowDlState::Failed => ui.visuals().warn_fg_color,
                            RowDlState::Completed => ui.visuals().text_color(),
                            _ => ui.visuals().weak_text_color(),
                        };
                        ui.label(RichText::new(badge).small().color(color));
                    }
                    // Info: only when a separate description actually exists.
                    if track.description_state
                        == freecamp_core::model::DescriptionState::FetchedHasDescription
                    {
                        if let Some(desc) = &track.description {
                            if icon_button_colored(
                                ui,
                                icons,
                                Icon::Info,
                                15.0,
                                status_color(colors, "neutral"),
                            )
                            .on_hover_text("View track description")
                            .clicked()
                            {
                                action.show_info = Some((track.title.clone(), desc.clone()));
                            }
                        }
                    }
                    if track.has_own_cover {
                        let _ = icon_image_colored(
                            ui,
                            icons,
                            Icon::ImageSparkles,
                            15.0,
                            status_color(colors, "pink"),
                        )
                        .on_hover_text("Distinct track artwork");
                    }
                    let (s_icon, s_role, s_tip) = match track_streaming_state(track) {
                        StreamingState::Available => {
                            (Icon::AudioLines, "green", "Preview streaming available")
                        }
                        StreamingState::Partial => (
                            Icon::AudioLinesX,
                            "orange",
                            "Partial streaming availability",
                        ),
                        StreamingState::Off => (Icon::AudioLinesOff, "red", "No preview streaming"),
                    };
                    let _ =
                        icon_image_colored(ui, icons, s_icon, 15.0, status_color(colors, s_role))
                            .on_hover_text(s_tip);
                    if let Some(state) = track_acquisition_state(track) {
                        let (icon, role) = acquisition_visual(state);
                        let tip = match state {
                            AcquisitionState::Free => {
                                "Free / pay-what-you-want download".to_string()
                            }
                            AcquisitionState::Paid
                                if track.can_stream
                                    && !track.official_download.unwrap_or(false) =>
                            {
                                "Preview only — no official track download".to_string()
                            }
                            AcquisitionState::Paid => "Paid download".to_string(),
                            AcquisitionState::Unavailable => {
                                "Not available for download".to_string()
                            }
                            _ => String::new(),
                        };
                        let _ =
                            icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                                .on_hover_text(tip);
                    }
                    if let Some(icon) = licence_icon(track.licence_kind) {
                        use freecamp_core::model::LicenceKind as LK;
                        let role = match track.licence_kind {
                            LK::Copyright => "red",
                            LK::CreativeCommons => "blue",
                            LK::SeeIndividualTracks | LK::Various => "purple",
                            LK::Unknown => "neutral",
                        };
                        let tip = track_licence_tooltip(track);
                        let _ =
                            icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                                .on_hover_text(tip);
                    }
                    if let Some(link) = track
                        .title_link
                        .as_deref()
                        .and_then(|l| absolutize_link(&album.url, l))
                    {
                        if icon_button_colored(
                            ui,
                            icons,
                            Icon::Link,
                            15.0,
                            status_color(colors, "yellow"),
                        )
                        .on_hover_text(link.clone())
                        .clicked()
                        {
                            action.open_url = Some(link);
                        }
                    }
                }
            });
        },
    );
    action
}

pub(crate) fn track_licence_tooltip(t: &TrackRow) -> String {
    use freecamp_core::model::LicenceKind as LK;
    match t.licence_kind {
        LK::Copyright => t
            .copyright_notice
            .clone()
            .map(|n| format!("Copyright — {n}"))
            .unwrap_or_else(|| "Copyright — All Rights Reserved".to_string()),
        LK::CreativeCommons => t
            .license_name
            .clone()
            .map(|n| format!("Creative Commons — {n}"))
            .or_else(|| t.copyright_notice.clone())
            .unwrap_or_else(|| "Creative Commons licence".to_string()),
        LK::SeeIndividualTracks | LK::Various => {
            "Licence differs per track — see this track's page".to_string()
        }
        LK::Unknown => "Licence unknown".to_string(),
    }
}

pub(crate) fn group_header_ui(
    ui: &mut egui::Ui,
    source: &str,
    count: usize,
    expanded: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    faint: Color32,
) -> (bool, bool) {
    let mut toggled = false;
    let mut remove = false;
    let rect = Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 25.0));
    ui.painter().rect_filled(rect, 2.0, faint);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 25.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let icon = if expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            if icon_button(ui, icons, icon, 15.0)
                .on_hover_text(if expanded {
                    "Collapse source"
                } else {
                    "Expand source"
                })
                .clicked()
            {
                toggled = true;
            }
            let label = ui.add(
                egui::Label::new(RichText::new(source).strong().small())
                    .truncate()
                    .sense(Sense::click()),
            );
            if label.clicked() {
                toggled = true;
            }
            label.on_hover_text(source);
            ui.label(
                RichText::new(format!("{count} release(s)"))
                    .small()
                    .color(ui.visuals().weak_text_color()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("✕")
                    .on_hover_text("Remove group from Free List")
                    .clicked()
                {
                    remove = true;
                }
            });
        },
    );
    (toggled, remove)
}

pub(crate) fn table_label_cell(ui: &mut egui::Ui, width: f32, height: f32, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new(text)
                    .size(13.0)
                    .strong()
                    .color(ui.visuals().weak_text_color()),
            );
        },
    );
}

pub(crate) fn clickable_table_cell(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    text: &str,
    strong: bool,
    clickable: bool,
) -> bool {
    let color = ui.visuals().text_color();
    clickable_table_cell_colored(ui, width, height, text, strong, clickable, color)
}

pub(crate) fn clickable_table_cell_colored(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    text: &str,
    strong: bool,
    clickable: bool,
    color: Color32,
) -> bool {
    let mut rich = RichText::new(text).color(color);
    if strong {
        rich = rich.strong();
    }
    let response = ui
        .allocate_ui_with_layout(
            egui::vec2(width, height),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(4.0);
                let mut label = egui::Label::new(rich).truncate();
                if clickable {
                    label = label.sense(Sense::click());
                }
                ui.add(label)
            },
        )
        .inner;
    clickable && response.clicked()
}

pub(crate) fn data_gap(ui: &mut egui::Ui, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(COL_GAP, height), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0_f32, color),
    );
}

pub(crate) fn column_resize_handle(
    ui: &mut egui::Ui,
    id: &'static str,
    width: &mut f32,
    min_w: f32,
    max_w: f32,
    height: f32,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(COL_GAP, height), Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if response.dragged() {
        let dx = ui.input(|i| i.pointer.delta().x);
        *width = resized_column_width(*width, dx, min_w, max_w);
    }
    let double_clicked = response.double_clicked();
    let active = response.hovered() || response.dragged();
    let color = if active {
        ui.visuals().selection.bg_fill
    } else {
        ui.visuals().weak_text_color().gamma_multiply(0.45)
    };
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0_f32, color),
    );
    let _ = id;
    double_clicked
}

pub(crate) fn album_checked_state(album: &AlbumRow) -> TriState {
    let available: Vec<bool> = album
        .tracks
        .iter()
        .filter(|t| t.is_available)
        .map(|t| t.selected)
        .collect();
    if available.is_empty() {
        if album.selected {
            TriState::Checked
        } else if album.tracks.iter().any(|t| t.selected) {
            TriState::Partial
        } else {
            TriState::Unchecked
        }
    } else if available.iter().all(|s| *s) {
        TriState::Checked
    } else if available.iter().any(|s| *s) {
        TriState::Partial
    } else {
        TriState::Unchecked
    }
}

pub(crate) fn format_track_number(number: u32, total: usize) -> String {
    let width = total.max(1).to_string().len();
    format!("{number:0width$}")
}

pub(crate) fn format_duration(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return String::new();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub(crate) fn measured_text_width(ui: &mut egui::Ui, text: &str, size: f32) -> f32 {
    ui.fonts_mut(|f| {
        f.layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(size),
            Color32::BLACK,
        )
        .size()
        .x
    })
}

/// Width available for header text inside a sortable cell: the
/// arrow zone (triangle + gaps) is always reserved for sortable
/// columns so text truncation never depends on the sort state and
/// the arrow can never leave the cell.
pub(crate) fn header_text_width(cell_w: f32, sortable: bool) -> f32 {
    let arrow_zone = if sortable { SORT_TRI_W + 8.0 } else { 0.0 };
    (cell_w - 4.0 - arrow_zone - 2.0).max(0.0)
}

/// X centre of the sort triangle: fixed inside the cell's right
/// edge, independent of the header text length.
pub(crate) fn sort_arrow_center_x(cell: Rect) -> f32 {
    cell.right() - 4.0 - SORT_TRI_W / 2.0
}

/// New persisted width after a resize drag, clamped to bounds.
pub(crate) fn resized_column_width(current: f32, dx: f32, min_w: f32, max_w: f32) -> f32 {
    (current + dx).clamp(min_w, max_w)
}

pub(crate) fn compute_columns(total: f32, window: &freecamp_core::config::WindowState) -> Columns {
    // Budget: checkbox + Date + Artist + Album + Title + Time +
    // Params + Format + status icons.
    // All seven data columns keep persisted preferences (shrunk toward
    // minimums under pressure, in a fixed order); leftover slack goes
    // to Title (up to its maximum) so the table fills the pane.
    let fixed = CHECK_W + ICONS_W + COL_GAP * 6.0;
    let available = (total - fixed).max(120.0);
    let mut date = window.col_date_w.clamp(70.0, 240.0);
    let mut artist = window.col_artist_w.clamp(100.0, 420.0);
    let mut album = window.col_album_w.clamp(100.0, 640.0);
    let mut title = window.col_title_w.clamp(100.0, 700.0);
    let mut duration = window.col_duration_w.clamp(40.0, 170.0);
    let mut params = window.col_params_w.clamp(50.0, 160.0);
    let mut format = window.col_format_w.clamp(70.0, 240.0);
    let mut excess =
        (date + artist + album + title + duration + params + format - available).max(0.0);
    for (value, min) in [
        (&mut artist, 100.0f32),
        (&mut date, 70.0),
        (&mut album, 100.0),
        (&mut title, 100.0),
        (&mut params, 50.0),
        (&mut format, 70.0),
        (&mut duration, 40.0),
    ] {
        let take = (*value - min).min(excess);
        *value -= take;
        excess -= take;
    }
    if excess > 0.5 {
        // Even the minimums do not fit this pane (narrow window):
        // scale every column proportionally from its minimum
        // (floor: 55% of the minimum) so the table adapts to the
        // pane instead of forcing a horizontal scrollbar. Only a
        // pane narrower than the floors summed keeps overflowing.
        let pairs: [(&mut f32, f32); 7] = [
            (&mut date, 70.0),
            (&mut artist, 100.0),
            (&mut album, 100.0),
            (&mut title, 100.0),
            (&mut duration, 40.0),
            (&mut params, 50.0),
            (&mut format, 70.0),
        ];
        let sum_min: f32 = pairs.iter().map(|(_, m)| *m).sum();
        let scale = (available / sum_min).clamp(0.0, 1.0);
        for (value, min) in pairs {
            *value = (min * scale).max(min * 0.55);
        }
        let used_now = date + artist + album + title + duration + params + format;
        if used_now > available && used_now > 0.0 {
            let s2 = available / used_now;
            date *= s2;
            artist *= s2;
            album *= s2;
            title *= s2;
            duration *= s2;
            params *= s2;
            format *= s2;
        }
    }
    let used = date + artist + album + title + duration + params + format;
    let slack = (available - used).max(0.0);
    title += slack.min(700.0 - title);
    Columns {
        date,
        artist,
        album,
        title,
        duration,
        params,
        format,
    }
}

/// Total duration over real (non-placeholder) tracks.
pub(crate) fn album_duration_secs(a: &AlbumRow) -> f64 {
    a.tracks
        .iter()
        .filter(|t| !t.is_placeholder)
        .map(|t| t.duration_secs.max(0.0))
        .sum()
}

/// Exact Bandcamp source domain for grouping (host of the source page,
/// falling back to the release URL host).
pub(crate) fn source_domain(source: &str, fallback_url: &str) -> String {
    for cand in [source, fallback_url] {
        if let Some(h) = host_of(cand) {
            return h.to_lowercase();
        }
    }
    "unknown".to_string()
}

pub(crate) fn host_of(u: &str) -> Option<String> {
    let rest = u.split("://").nth(1).unwrap_or(u);
    let host = rest.split(['/', ':', '?', '#']).next()?;
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

/// Visible row window (start, end) for a scroll offset/viewport height,
/// widened by a 30-row buffer on each side (spec: ~20-50 neighbours).
/// Operates on prefix sums so cost is O(log n) regardless of catalogue size.
pub(crate) fn visible_range_in(prefix: &[f32], offset: f32, viewport_h: f32) -> (usize, usize) {
    let rows = prefix.len().saturating_sub(1);
    if rows == 0 {
        return (0, 0);
    }
    let start0 = prefix
        .partition_point(|p| *p <= offset)
        .saturating_sub(1)
        .min(rows - 1);
    let end0 = prefix
        .partition_point(|p| *p < offset + viewport_h)
        .min(rows);
    (start0.saturating_sub(30), (end0 + 30).min(rows))
}

/// Visible window for a uniform-row-height list (Collection view):
/// same 30-row buffer policy as the Free List prefix-sum version.
pub(crate) fn visible_range_uniform(
    rows: usize,
    row_h: f32,
    offset: f32,
    viewport_h: f32,
) -> (usize, usize) {
    if rows == 0 || row_h <= 0.0 {
        return (0, 0);
    }
    let start0 = ((offset / row_h).floor() as usize).min(rows - 1);
    let end0 = (((offset + viewport_h) / row_h).ceil() as usize).min(rows);
    (start0.saturating_sub(30), (end0 + 30).min(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_date_handles_iso_format() {
        assert_eq!(normalize_date("2024-01-15"), "2024.01.15");
        assert_eq!(normalize_date("2024-12-31"), "2024.12.31");
        assert_eq!(normalize_date("2024-01-01"), "2024.01.01");
    }

    #[test]
    fn normalize_date_handles_dot_format() {
        assert_eq!(normalize_date("2024.01.15"), "2024.01.15");
        assert_eq!(normalize_date("2024.12.31"), "2024.12.31");
    }

    #[test]
    fn normalize_date_handles_year_only() {
        assert_eq!(normalize_date("2024"), "2024");
        // Year-only must be exactly 4 digits, no suffix
        assert_eq!(normalize_date("2024-"), "—");
        assert_eq!(normalize_date("2024."), "—");
        assert_eq!(normalize_date("2024/"), "—");
    }

    #[test]
    fn normalize_date_handles_empty() {
        assert_eq!(normalize_date(""), "—");
        assert_eq!(normalize_date("   "), "—");
    }

    #[test]
    fn normalize_date_handles_invalid() {
        assert_eq!(normalize_date("not-a-date"), "—");
        assert_eq!(normalize_date("2024-13-45"), "—");
        assert_eq!(normalize_date("abcd-ef-gh"), "—");
        assert_eq!(normalize_date("2024/01/15"), "—");
    }

    #[test]
    fn normalize_date_validates_calendar_dates() {
        // Valid leap day
        assert_eq!(normalize_date("2024-02-29"), "2024.02.29");
        // Invalid leap day (2023 is not a leap year)
        assert_eq!(normalize_date("2023-02-29"), "—");
        // Invalid day for February (non-leap)
        assert_eq!(normalize_date("2023-02-30"), "—");
        // Invalid day for April (30 days)
        assert_eq!(normalize_date("2024-04-31"), "—");
        // Invalid day for June (30 days)
        assert_eq!(normalize_date("2024-06-31"), "—");
        // Invalid day for September (30 days)
        assert_eq!(normalize_date("2024-09-31"), "—");
        // Invalid day for November (30 days)
        assert_eq!(normalize_date("2024-11-31"), "—");
        // Valid: February 28 in non-leap year
        assert_eq!(normalize_date("2023-02-28"), "2023.02.28");
        // Valid: February 29 in leap year
        assert_eq!(normalize_date("2020-02-29"), "2020.02.29");
        // Valid: February 29 in leap year 2000
        assert_eq!(normalize_date("2000-02-29"), "2000.02.29");
        // Invalid: February 29 in 1900 (not a leap year)
        assert_eq!(normalize_date("1900-02-29"), "—");
        // Valid: all 31-day months
        assert_eq!(normalize_date("2024-01-31"), "2024.01.31");
        assert_eq!(normalize_date("2024-03-31"), "2024.03.31");
        assert_eq!(normalize_date("2024-05-31"), "2024.05.31");
        assert_eq!(normalize_date("2024-07-31"), "2024.07.31");
        assert_eq!(normalize_date("2024-08-31"), "2024.08.31");
        assert_eq!(normalize_date("2024-10-31"), "2024.10.31");
        assert_eq!(normalize_date("2024-12-31"), "2024.12.31");
        // Valid: all 30-day months
        assert_eq!(normalize_date("2024-04-30"), "2024.04.30");
        assert_eq!(normalize_date("2024-06-30"), "2024.06.30");
        assert_eq!(normalize_date("2024-09-30"), "2024.09.30");
        assert_eq!(normalize_date("2024-11-30"), "2024.11.30");
        // Invalid: 31st in 30-day months
        assert_eq!(normalize_date("2024-04-31"), "—");
        assert_eq!(normalize_date("2024-06-31"), "—");
        assert_eq!(normalize_date("2024-09-31"), "—");
        assert_eq!(normalize_date("2024-11-31"), "—");
        // Mixed separators should be invalid
        assert_eq!(normalize_date("2024-01.15"), "—");
        assert_eq!(normalize_date("2024.01-15"), "—");
        // Unicode should be rejected (no panic)
        assert_eq!(normalize_date("123é-01-01"), "—");
        assert_eq!(normalize_date("2024-01-é1"), "—");
        // Leading/trailing spaces should be rejected (no trim)
        assert_eq!(normalize_date(" 2024-01-15"), "—");
        assert_eq!(normalize_date("2024-01-15 "), "—");
        assert_eq!(normalize_date(" 2024-01-15 "), "—");
        // Extra characters should be rejected
        assert_eq!(normalize_date("2024-01-15Z"), "—");
        assert_eq!(normalize_date("X2024-01-15"), "—");
    }

    #[test]
    fn album_date_uses_normalize_date() {
        let a = AlbumRow {
            release_date: "2024-01-15".to_string(),
            ..Default::default()
        };
        assert_eq!(album_date(&a), "2024.01.15");

        let a = AlbumRow {
            release_date: "2024.01.15".to_string(),
            ..Default::default()
        };
        assert_eq!(album_date(&a), "2024.01.15");

        let a = AlbumRow {
            release_date: "2024".to_string(),
            ..Default::default()
        };
        assert_eq!(album_date(&a), "2024");

        let a = AlbumRow {
            release_date: "".to_string(),
            ..Default::default()
        };
        assert_eq!(album_date(&a), "—");
    }
}
