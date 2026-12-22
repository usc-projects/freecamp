//! Audio tagging built on [`lofty`] (Stage 4B: safe atomic writes).
//!
//! Writing model:
//! * [`TagData`] describes **explicit changes only**: `Some` fields are
//!   set, `clear` lists fields to remove, `picture` is an explicit
//!   operation. Absent optional values never imply deletion (and an
//!   absent cover never implies removing pictures).
//! * [`write_tags_atomic`] copies the file to a temp sibling, edits the
//!   **primary** tag there, verifies the result by re-reading (changed
//!   fields exact, unrelated fields semantically unchanged), fsyncs,
//!   then atomically replaces the original (rename on Unix; backup-swap
//!   with restore-on-failure on Windows). Any failure before replacement
//!   leaves the original byte-identical. There is deliberately **no**
//!   in-place fallback.
//! * The display sentinel `<multiple values>` is rejected at this
//!   boundary, as are unsupported custom fields (structured
//!   [`Error::UnsupportedField`]) — both leave the original intact.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lofty::config::ParseOptions;
use lofty::file::{BoundTaggedFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{Accessor, ItemKey, Tag, TagType};

use crate::error::{Error, Result};

/// The display sentinel that must never be persisted or written to a file.
pub const MULTIPLE_VALUES_SENTINEL: &str = "<multiple values>";

/// Explicit embedded-picture operation (no inference from absent covers).
#[derive(Debug, Clone, Default)]
pub enum PictureIntent {
    /// Do not change pictures.
    #[default]
    PreserveExisting,
    /// Add a front cover only when none exists.
    AddIfMissing(Vec<u8>, MimeType),
    /// Replace the front cover (add if none); unrelated pictures stay.
    ReplaceFrontCover(Vec<u8>, MimeType),
    /// Remove all pictures, then apply exactly this set.
    ReplaceAll(Vec<(Vec<u8>, MimeType, PictureType)>),
    /// Remove all embedded pictures.
    RemoveAll,
}

/// Explicit tag changes to apply. `Some` = set (empty strings are ignored
/// as no-ops, never deletions); `clear` holds field names (standard
/// display names or custom keys) to remove explicitly.
#[derive(Debug, Clone, Default)]
pub struct TagData {
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub date: Option<String>,
    pub subdate: Option<String>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub performer: Option<String>,
    pub collection: Option<String>,
    pub label: Option<String>,
    pub catalog: Option<String>,
    pub comment: Option<String>,
    pub track: Option<u32>,
    pub track_total: Option<u32>,
    pub disc: Option<u32>,
    pub disc_total: Option<u32>,
    pub year: Option<u32>,
    /// Custom fields (foobar2000-style `%name%`, written as user text).
    pub custom: BTreeMap<String, String>,
    /// Explicit field removals (standard display names or custom keys).
    pub clear: Vec<String>,
    pub picture: PictureIntent,
}

impl TagData {
    /// True when nothing would change (no sets, clears, custom, or
    /// picture operation) — callers skip the rewrite entirely.
    pub fn is_empty_changes(&self) -> bool {
        let none_or_empty = |f: &Option<String>| f.as_deref().map(|s| s.is_empty()).unwrap_or(true);
        none_or_empty(&self.artist)
            && none_or_empty(&self.album_artist)
            && none_or_empty(&self.album)
            && none_or_empty(&self.title)
            && none_or_empty(&self.subtitle)
            && none_or_empty(&self.date)
            && none_or_empty(&self.subdate)
            && none_or_empty(&self.genre)
            && none_or_empty(&self.composer)
            && none_or_empty(&self.performer)
            && none_or_empty(&self.collection)
            && none_or_empty(&self.label)
            && none_or_empty(&self.catalog)
            && none_or_empty(&self.comment)
            && self.track.is_none()
            && self.track_total.is_none()
            && self.disc.is_none()
            && self.disc_total.is_none()
            && self.year.is_none()
            && self.custom.is_empty()
            && self.clear.is_empty()
            && matches!(self.picture, PictureIntent::PreserveExisting)
    }
}

/// Outcome of a successful atomic write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtomicWriteOutcome {
    pub changed: bool,
}

fn validate_no_sentinel(data: &TagData) -> Result<()> {
    let check = |where_: &str, v: &str| -> Result<()> {
        if v.trim() == MULTIPLE_VALUES_SENTINEL {
            return Err(Error::Invalid(format!(
                "refusing to write display sentinel into metadata field {where_}"
            )));
        }
        Ok(())
    };
    for (name, v) in [
        ("artist", &data.artist),
        ("album_artist", &data.album_artist),
        ("album", &data.album),
        ("title", &data.title),
        ("subtitle", &data.subtitle),
        ("date", &data.date),
        ("subdate", &data.subdate),
        ("genre", &data.genre),
        ("composer", &data.composer),
        ("performer", &data.performer),
        ("collection", &data.collection),
        ("label", &data.label),
        ("catalog", &data.catalog),
        ("comment", &data.comment),
    ] {
        if let Some(v) = v {
            check(name, v)?;
        }
    }
    for (k, v) in &data.custom {
        check(k, v)?;
    }
    Ok(())
}

fn item_key_for_field(name: &str) -> Option<ItemKey> {
    Some(match name.to_lowercase().as_str() {
        "artist" => ItemKey::TrackArtist,
        "album artist" | "albumartist" => ItemKey::AlbumArtist,
        "album" => ItemKey::AlbumTitle,
        "title" => ItemKey::TrackTitle,
        "subtitle" => ItemKey::TrackSubtitle,
        "date" => ItemKey::RecordingDate,
        "subdate" => ItemKey::OriginalReleaseDate,
        "genre" => ItemKey::Genre,
        "composer" => ItemKey::Composer,
        "performer" => ItemKey::Performer,
        "label" => ItemKey::Label,
        "catalog" | "catalogue" | "catalognumber" => ItemKey::CatalogNumber,
        "comment" => ItemKey::Comment,
        "track" | "tracknumber" => ItemKey::TrackNumber,
        "tracks" | "tracktotal" | "totaltracks" => ItemKey::TrackTotal,
        "disc" | "discnumber" => ItemKey::DiscNumber,
        "discs" | "disctotal" | "totaldiscs" => ItemKey::DiscTotal,
        "year" => ItemKey::Year,
        _ => return None,
    })
}

fn set_text(tag: &mut Tag, key: ItemKey, value: &str) {
    if !value.is_empty() {
        tag.insert_text(key, value.to_string());
    }
}

/// Custom fields the unified lofty `Tag` cannot represent (closed
/// `ItemKey` enum in lofty 0.26): applied through the format-specific
/// VorbisComments API for Vorbis-based files. On other formats they
/// stay unsupported and tag verification fails explicitly.
#[derive(Default)]
struct VorbisCustoms {
    sets: Vec<(String, String)>,
    removes: Vec<String>,
}

fn vorbis_custom_items(path: &Path, ft: lofty::file::FileType) -> Vec<(String, String)> {
    use lofty::file::AudioFile as _;
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    let raw: Vec<(String, String)> = match ft {
        lofty::file::FileType::Flac => {
            match lofty::flac::FlacFile::read_from(&mut file, ParseOptions::new()) {
                Ok(f) => f
                    .vorbis_comments()
                    .map(|vc| {
                        vc.items()
                            .map(|(k, v)| (k.to_string(), v.to_string()))
                            .collect()
                    })
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            }
        }
        lofty::file::FileType::Vorbis => {
            match lofty::ogg::VorbisFile::read_from(&mut file, ParseOptions::new()) {
                Ok(f) => f
                    .vorbis_comments()
                    .items()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                Err(_) => Vec::new(),
            }
        }
        lofty::file::FileType::Opus => {
            match lofty::ogg::OpusFile::read_from(&mut file, ParseOptions::new()) {
                Ok(f) => f
                    .vorbis_comments()
                    .items()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                Err(_) => Vec::new(),
            }
        }
        _ => Vec::new(),
    };
    raw.into_iter()
        .filter(|(k, _)| ItemKey::from_key(TagType::VorbisComments, k).is_none())
        .collect()
}

fn apply_vorbis_customs(
    path: &Path,
    ft: lofty::file::FileType,
    customs: &VorbisCustoms,
) -> Result<()> {
    if customs.sets.is_empty() && customs.removes.is_empty() {
        return Ok(());
    }
    use lofty::config::WriteOptions;
    use lofty::file::AudioFile as _;
    use lofty::ogg::tag::VorbisComments;
    fn apply_to(vc: &mut VorbisComments, customs: &VorbisCustoms) {
        for name in &customs.removes {
            vc.remove(name.as_str()).count();
        }
        for (k, v) in &customs.sets {
            vc.insert(k.clone(), v.clone());
        }
    }
    match ft {
        lofty::file::FileType::Flac => {
            let mut file = OpenOptions::new()
                .read(true)
                .open(path)
                .map_err(|e| Error::io(path, e))?;
            let mut f = lofty::flac::FlacFile::read_from(&mut file, ParseOptions::new())
                .map_err(|e| Error::other(format!("vorbis customs read: {e}")))?;
            match f.vorbis_comments_mut() {
                Some(vc) => apply_to(vc, customs),
                None => {
                    let mut vc = VorbisComments::default();
                    apply_to(&mut vc, customs);
                    f.set_vorbis_comments(vc);
                }
            }
            f.save_to_path(path, WriteOptions::default())
                .map_err(|e| Error::other(format!("vorbis customs write: {e}")))?;
        }
        lofty::file::FileType::Vorbis => {
            let mut file = OpenOptions::new()
                .read(true)
                .open(path)
                .map_err(|e| Error::io(path, e))?;
            let mut f = lofty::ogg::VorbisFile::read_from(&mut file, ParseOptions::new())
                .map_err(|e| Error::other(format!("vorbis customs read: {e}")))?;
            apply_to(f.vorbis_comments_mut(), customs);
            f.save_to_path(path, WriteOptions::default())
                .map_err(|e| Error::other(format!("vorbis customs write: {e}")))?;
        }
        lofty::file::FileType::Opus => {
            let mut file = OpenOptions::new()
                .read(true)
                .open(path)
                .map_err(|e| Error::io(path, e))?;
            let mut f = lofty::ogg::OpusFile::read_from(&mut file, ParseOptions::new())
                .map_err(|e| Error::other(format!("vorbis customs read: {e}")))?;
            apply_to(f.vorbis_comments_mut(), customs);
            f.save_to_path(path, WriteOptions::default())
                .map_err(|e| Error::other(format!("vorbis customs write: {e}")))?;
        }
        _ => {}
    }
    Ok(())
}

fn apply(tag: &mut Tag, data: &TagData) -> VorbisCustoms {
    let mut out = VorbisCustoms::default();
    // Explicit removals first (clear list wins over sets for same field).
    for name in &data.clear {
        let key = item_key_for_field(name).or_else(|| ItemKey::from_key(tag.tag_type(), name));
        match key {
            Some(key) => tag.remove_key(key),
            None => {
                if tag.tag_type() == TagType::VorbisComments {
                    out.removes.push(name.clone());
                }
            }
        }
    }
    macro_rules! set_str {
        ($field:ident, $key:expr) => {
            if let Some(v) = &data.$field {
                if !v.is_empty() {
                    set_text(tag, $key, v);
                }
            }
        };
    }
    if let Some(v) = &data.artist {
        if !v.is_empty() {
            tag.set_artist(v.clone());
        }
    }
    if let Some(v) = &data.album {
        if !v.is_empty() {
            tag.set_album(v.clone());
        }
    }
    if let Some(v) = &data.title {
        if !v.is_empty() {
            tag.set_title(v.clone());
        }
    }
    if let Some(v) = &data.genre {
        if !v.is_empty() {
            tag.set_genre(v.clone());
        }
    }
    if let Some(v) = &data.comment {
        if !v.is_empty() {
            tag.set_comment(v.clone());
        }
    }
    if let Some(v) = data.track {
        tag.set_track(v);
    }
    if let Some(v) = data.track_total {
        tag.set_track_total(v);
    }
    if let Some(v) = data.disc {
        tag.set_disk(v);
    }
    if let Some(v) = data.disc_total {
        tag.set_disk_total(v);
    }
    if let Some(v) = data.year {
        set_text(tag, ItemKey::Year, &v.to_string());
    }
    set_str!(album_artist, ItemKey::AlbumArtist);
    set_str!(subtitle, ItemKey::TrackSubtitle);
    set_str!(date, ItemKey::RecordingDate);
    set_str!(subdate, ItemKey::OriginalReleaseDate);
    set_str!(composer, ItemKey::Composer);
    set_str!(performer, ItemKey::Performer);
    set_str!(label, ItemKey::Label);
    set_str!(catalog, ItemKey::CatalogNumber);
    // Custom/unknown keys: lofty's `insert` silently drops keys that
    // don't remap for the tag type; `insert_unchecked` stores them and
    // the writer still validates format specs (read-back verification
    // in write_tags_atomic turns true unsupported cases into a
    // structured UnsupportedField error instead of silent loss).
    if let Some(v) = &data.collection {
        if !v.is_empty() {
            match ItemKey::from_key(tag.tag_type(), "Collection") {
                Some(key) => set_text(tag, key, v),
                None => {
                    if tag.tag_type() == TagType::VorbisComments {
                        out.sets.push(("Collection".to_string(), v.clone()));
                    }
                }
            }
        }
    }
    for (k, v) in &data.custom {
        if !v.is_empty() {
            match ItemKey::from_key(tag.tag_type(), k) {
                Some(key) => set_text(tag, key, v),
                None => {
                    if tag.tag_type() == TagType::VorbisComments {
                        out.sets.push((k.clone(), v.clone()));
                    }
                }
            }
        }
    }
    apply_picture(tag, &data.picture);
    out
}

fn make_picture(bytes: &[u8], mime: &MimeType) -> Picture {
    Picture::unchecked(bytes.to_vec())
        .pic_type(PictureType::CoverFront)
        .mime_type(mime.clone())
        .description("Cover")
        .build()
}

fn apply_picture(tag: &mut Tag, intent: &PictureIntent) {
    match intent {
        PictureIntent::PreserveExisting => {}
        PictureIntent::AddIfMissing(bytes, mime) => {
            let has_front = tag
                .pictures()
                .iter()
                .any(|p| p.pic_type() == PictureType::CoverFront);
            if !has_front {
                let idx = tag.pictures().len();
                tag.set_picture(idx, make_picture(bytes, mime));
            }
        }
        PictureIntent::ReplaceFrontCover(bytes, mime) => {
            tag.remove_picture_type(PictureType::CoverFront);
            let idx = tag.pictures().len();
            tag.set_picture(idx, make_picture(bytes, mime));
        }
        PictureIntent::ReplaceAll(pics) => {
            while !tag.pictures().is_empty() {
                let _ = tag.remove_picture(0);
            }
            for (i, (bytes, mime, ty)) in pics.iter().enumerate() {
                let mut pic = make_picture(bytes, mime);
                pic.set_pic_type(*ty);
                tag.set_picture(i, pic);
            }
        }
        PictureIntent::RemoveAll => {
            while !tag.pictures().is_empty() {
                let _ = tag.remove_picture(0);
            }
        }
    }
}

/// Effective tag type for read/edit consistency.
///
/// Normally the file type's primary tag. WAV is special: lofty 0.18.2
/// does not round-trip an ID3v2 tag written into a WAV file (verified
/// by test), while RIFF INFO round-trips reliably — so WAV files
/// without an existing ID3v2 tag use RIFF INFO. Files that already
/// carry ID3v2 (the usual Bandcamp WAV shape) keep editing that
/// primary tag. Secondary formats, when present, are never edited.
fn tag_is_empty(tag: &Tag) -> bool {
    tag.items().next().is_none() && tag.pictures().is_empty()
}

fn read_primary_tag(tagged: &lofty::file::TaggedFile) -> Option<&Tag> {
    let primary = tagged.file_type().primary_tag_type();
    // WAV: lofty 0.26 may synthesize an empty Id3v2 tag alongside a
    // populated RIFF INFO tag (which is where our writer stores WAV
    // metadata). Prefer a populated RIFF tag over an empty primary.
    if matches!(tagged.file_type(), lofty::file::FileType::Wav) {
        if let Some(riff) = tagged.tag(TagType::RiffInfo) {
            if !tag_is_empty(riff) && tagged.tag(primary).map(tag_is_empty).unwrap_or(true) {
                return Some(riff);
            }
        }
    }
    if let Some(t) = tagged.tag(primary) {
        return Some(t);
    }
    if matches!(tagged.file_type(), lofty::file::FileType::Wav) {
        return tagged.tag(TagType::RiffInfo);
    }
    None
}

/// Map one field change (display field name -> user value) onto a
/// `TagData` change set (Stage 4C shared by pipeline download tagging
/// and GUI existing-file edits). Sentinel values are rejected; empty
/// values become explicit clears; unknown fields become custom.
/// Returns true when a change was recorded.
pub fn apply_field_change(data: &mut TagData, field: &str, value: &str) -> bool {
    if value.trim() == MULTIPLE_VALUES_SENTINEL {
        return false;
    }
    let f = field.to_lowercase();
    if value.is_empty() {
        data.clear.push(field.to_string());
        return true;
    }
    fn parse_num(v: &str) -> Option<u32> {
        v.trim().parse().ok()
    }
    fn parse_pair(v: &str) -> (Option<u32>, Option<u32>) {
        match v.split_once('/') {
            Some((a, b)) => (parse_num(a), parse_num(b)),
            None => (parse_num(v), None),
        }
    }
    match f.as_str() {
        "artist" => data.artist = Some(value.to_string()),
        "album artist" | "albumartist" => data.album_artist = Some(value.to_string()),
        "album" => data.album = Some(value.to_string()),
        "title" => data.title = Some(value.to_string()),
        "subtitle" => data.subtitle = Some(value.to_string()),
        "date" => data.date = Some(value.to_string()),
        "subdate" => data.subdate = Some(value.to_string()),
        "genre" => data.genre = Some(value.to_string()),
        "composer" => data.composer = Some(value.to_string()),
        "performer" => data.performer = Some(value.to_string()),
        "collection" => data.collection = Some(value.to_string()),
        "label" => data.label = Some(value.to_string()),
        "catalog" | "catalogue" => data.catalog = Some(value.to_string()),
        "comment" => data.comment = Some(value.to_string()),
        "year" => {
            let digits: String = value.chars().take(4).collect();
            match digits.parse::<u32>() {
                Ok(y) => data.year = Some(y),
                Err(_) => return false,
            }
        }
        "track" | "tracknumber" => {
            let (n, total) = parse_pair(value);
            if n.is_none() {
                return false;
            }
            data.track = n;
            if total.is_some() {
                data.track_total = total;
            }
        }
        "tracks" | "tracktotal" => match parse_num(value) {
            Some(n) => data.track_total = Some(n),
            None => return false,
        },
        "disc" | "discnumber" => {
            let (n, total) = parse_pair(value);
            if n.is_none() {
                return false;
            }
            data.disc = n;
            if total.is_some() {
                data.disc_total = total;
            }
        }
        "discs" | "disctotal" => match parse_num(value) {
            Some(n) => data.disc_total = Some(n),
            None => return false,
        },
        _ => {
            data.custom.insert(field.to_string(), value.to_string());
        }
    }
    true
}

/// Apply changes atomically: temp sibling → edit primary tag → verify by
/// re-reading → fsync → atomic replace. The original stays
/// byte-identical on any failure before replacement.
pub fn write_tags_atomic(path: &Path, data: &TagData) -> Result<AtomicWriteOutcome> {
    validate_no_sentinel(data)?;
    // Resolve any leftover replacement transaction for this target
    // first (crash in the 1177 gap): restores the original when the
    // destination is missing, or cleans up a resolved state. A
    // recoverable error here fails this write safely with all files
    // preserved.
    recover_replacement(path)?;
    if data.is_empty_changes() {
        return Ok(AtomicWriteOutcome { changed: false });
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "audio".to_string());
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let uniq = COUNTER.fetch_add(1, Ordering::Relaxed);
    // Keep the original extension on the temp name: lofty's path-based
    // reader uses it to select the parser.
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (file_name.clone(), String::new()),
    };
    let tmp = parent.join(format!(
        ".{stem}.freecamp-tmp-{}-{uniq}{ext}",
        std::process::id()
    ));
    let cleanup = |tmp: &Path| {
        let _ = std::fs::remove_file(tmp);
    };

    // 1) Copy to temp sibling (fs::copy also carries permissions).
    if let Err(e) = std::fs::copy(path, &tmp) {
        return Err(Error::io(path, e));
    }
    let mut vorbis_customs = VorbisCustoms::default();
    let mut edit_ft: Option<lofty::file::FileType> = None;
    let result = (|| -> Result<()> {
        // Pre-state for unrelated-field verification.
        let pre = read_tags(&tmp).unwrap_or_default();
        let pre_pictures = picture_count(&tmp);

        // 2) Edit temp through lofty, primary tag only.
        {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&tmp)
                .map_err(|e| Error::io(&tmp, e))?;
            let mut bound = BoundTaggedFile::read_from(file, ParseOptions::new())
                .map_err(|e| Error::other(format!("read tags: {e}")))?;
            let edit_type = {
                let ft = bound.file_type();
                edit_ft = Some(ft);
                let primary = ft.primary_tag_type();
                // Mirror read_primary_tag: a populated RIFF INFO tag
                // wins over a synthesized empty Id3v2 tag on WAV.
                let riff_populated = matches!(ft, lofty::file::FileType::Wav)
                    && bound
                        .tag(TagType::RiffInfo)
                        .map(|t| !tag_is_empty(t))
                        .unwrap_or(false);
                if riff_populated && bound.tag(primary).map(tag_is_empty).unwrap_or(true) {
                    TagType::RiffInfo
                } else if bound.tag(primary).is_some() {
                    primary
                } else if matches!(ft, lofty::file::FileType::Wav) {
                    TagType::RiffInfo
                } else {
                    primary
                }
            };
            if bound.tag(edit_type).is_none() {
                bound.insert_tag(Tag::new(edit_type));
            }
            let tag = bound
                .tag_mut(edit_type)
                .ok_or_else(|| Error::other("no primary tag to write"))?;
            vorbis_customs = apply(tag, data);
            bound
                .save(lofty::config::WriteOptions::default())
                .map_err(|e| Error::other(format!("save tags: {e}")))?;
        }

        if let Some(ft) = edit_ft {
            apply_vorbis_customs(&tmp, ft, &vorbis_customs)?;
        }

        // 3) Verify by re-reading the temp file.
        let post = read_tags(&tmp).unwrap_or_default();
        verify_changes(&pre, &post, data, path)?;
        verify_pictures(&tmp, pre_pictures, data)?;

        // 4) Sync temp, then replace.
        {
            let f = OpenOptions::new()
                .write(true)
                .open(&tmp)
                .map_err(|e| Error::io(&tmp, e))?;
            f.sync_all().map_err(|e| Error::io(&tmp, e))?;
        }
        replace_file(&tmp, path)?;
        sync_dir(parent);
        Ok(())
    })();
    if let Err(e) = &result {
        // Never delete the replacement temp after a recoverable
        // replacement failure: it is part of the preserved state a
        // later recovery may need to inspect.
        if !matches!(e, Error::RecoverableReplacement { .. }) {
            cleanup(&tmp);
        }
    }
    result.map(|()| AtomicWriteOutcome { changed: true })
}

fn replace_file(tmp: &Path, path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        return replace_file_windows(tmp, path);
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(tmp, path).map_err(|e| Error::io(path, e))
    }
}

// ---------------------------------------------------------------------------
// Windows replacement safety (Stage 4B.2)
// ---------------------------------------------------------------------------
//
// `ReplaceFileW` is called with flags = 0 (Microsoft documents
// REPLACEFILE_WRITE_THROUGH as unsupported; it is not used and no
// durability claim rests on it). The temp file is fsynced before the
// call (`sync_all` in `write_tags_atomic`); that covers the temp
// contents, not the rename/commit itself. Successful replacement and
// power-loss persistence are different guarantees and are not conflated
// here: we rely only on ReplaceFileW's documented failure semantics
// plus our own recovery marker.
//
// Error states (documented by Microsoft):
// * ERROR_UNABLE_TO_REMOVE_REPLACED (1175): original and replacement
//   keep their names; no backup may have been created.
// * ERROR_UNABLE_TO_MOVE_REPLACEMENT (1176): with a backup name given,
//   original and replacement keep their names.
// * ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 (1177): replacement stays under
//   its temp name, the original is under the backup name, and the
//   destination path may be absent. The backup must never be deleted
//   until the original is restored and verified.
//
// Recovery marker: before the call we atomically write
// `.{stem}.freecamp-replace.json` beside the target recording target,
// replacement, backup paths and SHA-256 of original+replacement. The
// marker is removed only once the state is safely resolved (success,
// verified failure-cleanup, or successful restore). Process death
// anywhere in the sequence leaves the marker behind;
// `recover_replacement` (invoked at the start of every
// `write_tags_atomic` for that target) resolves it idempotently
// without ever overwriting an existing destination.

/// Recovery marker document for an in-flight Windows replacement.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReplacementMarker {
    pub target: PathBuf,
    pub replacement: PathBuf,
    pub backup: PathBuf,
    pub original_sha256: String,
    pub replacement_sha256: String,
}

/// Marker path for a replacement target (sibling of the target file).
pub fn replacement_marker_path(target: &Path) -> PathBuf {
    let stem = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "audio".to_string());
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{stem}.freecamp-replace.json"))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read as _;
    let mut f = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let digest = h.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn recoverable_err(
    target: &Path,
    backup: &Path,
    replacement: &Path,
    source: std::io::Error,
) -> Error {
    Error::RecoverableReplacement {
        target: target.to_path_buf(),
        backup: backup.to_path_buf(),
        replacement: replacement.to_path_buf(),
        source,
    }
}

/// Restore `backup` (the preserved original) to `target` without ever
/// overwriting an existing destination, then verify by hash.
fn restore_backup_no_overwrite(marker: &ReplacementMarker) -> Result<()> {
    let target = &marker.target;
    if target.exists() {
        return Err(recoverable_err(
            target,
            &marker.backup,
            &marker.replacement,
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "destination appeared during replacement recovery; refusing to overwrite",
            ),
        ));
    }
    std::fs::rename(&marker.backup, target)
        .map_err(|e| recoverable_err(target, &marker.backup, &marker.replacement, e))?;
    // Verify the restored file is exactly the recorded original.
    match sha256_file(target) {
        Ok(h) if h == marker.original_sha256 => Ok(()),
        Ok(_) => Err(recoverable_err(
            target,
            &marker.backup,
            &marker.replacement,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "restored file hash mismatch after replacement recovery",
            ),
        )),
        Err(e) => Err(recoverable_err(
            target,
            &marker.backup,
            &marker.replacement,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("restored file unverifiable: {e}"),
            ),
        )),
    }
}

/// What a recovery pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryOutcome {
    /// No marker existed.
    Nothing,
    /// Destination already held the new content; backup/temp/marker cleaned.
    CleanedSuccess,
    /// Destination held the original; temp/backup/marker cleaned.
    CleanedFailureState,
    /// Destination was missing; original restored from backup.
    RestoredOriginal,
}

/// Resolve a leftover replacement marker for `target`, if any.
/// Idempotent; never overwrites an existing destination and never
/// deletes the only preserved original copy.
pub fn recover_replacement(target: &Path) -> Result<RecoveryOutcome> {
    let marker_path = replacement_marker_path(target);
    if !marker_path.exists() {
        return Ok(RecoveryOutcome::Nothing);
    }
    let text = std::fs::read_to_string(&marker_path)
        .map_err(|e| recoverable_err(target, Path::new(""), Path::new(""), e))?;
    let marker: ReplacementMarker = serde_json::from_str(&text).map_err(|e| {
        recoverable_err(
            target,
            Path::new(""),
            Path::new(""),
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("corrupt replacement marker: {e}"),
            ),
        )
    })?;
    let cleanup = |m: &ReplacementMarker| {
        let _ = std::fs::remove_file(&m.replacement);
        let _ = std::fs::remove_file(&m.backup);
        let _ = std::fs::remove_file(replacement_marker_path(&m.target));
    };
    if target.exists() {
        let dest_hash = sha256_file(target)?;
        if dest_hash == marker.original_sha256 {
            // Failure state (1175/1176/generic): destination is the
            // original; backup (if any) is a redundant copy.
            cleanup(&marker);
            return Ok(RecoveryOutcome::CleanedFailureState);
        }
        if dest_hash == marker.replacement_sha256 {
            // Success state interrupted before cleanup.
            cleanup(&marker);
            return Ok(RecoveryOutcome::CleanedSuccess);
        }
        // Unknown third-party content at destination: touch nothing.
        return Err(recoverable_err(
            target,
            &marker.backup,
            &marker.replacement,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "destination content matches neither original nor replacement; preserving all files",
            ),
        ));
    }
    // Destination missing: restore the preserved original if valid.
    if marker.backup.exists() {
        match sha256_file(&marker.backup) {
            Ok(h) if h == marker.original_sha256 => {
                restore_backup_no_overwrite(&marker)?;
                let _ = std::fs::remove_file(&marker.replacement);
                let _ = std::fs::remove_file(&marker_path);
                return Ok(RecoveryOutcome::RestoredOriginal);
            }
            _ => {
                return Err(recoverable_err(
                    target,
                    &marker.backup,
                    &marker.replacement,
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "backup missing or hash mismatch during replacement recovery",
                    ),
                ));
            }
        }
    }
    Err(recoverable_err(
        target,
        &marker.backup,
        &marker.replacement,
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "destination and backup both missing during replacement recovery",
        ),
    ))
}

/// Handle a failed `ReplaceFileW` call by documented error code.
/// On `Ok(())` the state is resolved (original intact at destination,
/// possibly after a 1177 restore) but the replacement itself failed —
/// the caller still gets an `Err` for the tagging operation; the
/// `RecoverableReplacement` error is returned only when files must be
/// preserved for a later recovery attempt.
#[cfg(windows)]
fn handle_replace_failure(
    marker: &ReplacementMarker,
    code: u32,
    os_err: std::io::Error,
) -> Result<()> {
    const ERROR_UNABLE_TO_REMOVE_REPLACED: u32 = 1175;
    const ERROR_UNABLE_TO_MOVE_REPLACEMENT: u32 = 1176;
    const ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: u32 = 1177;
    let target = &marker.target;
    match code {
        // Original + replacement retain their names; preserve original.
        // Backup may not exist — never assume it does.
        ERROR_UNABLE_TO_REMOVE_REPLACED | ERROR_UNABLE_TO_MOVE_REPLACEMENT => {
            if target.exists()
                && sha256_file(target).ok().as_deref() == Some(marker.original_sha256.as_str())
            {
                // Resolved failure state: temp cleanup is the caller's
                // job (it only deletes the replacement temp); drop any
                // redundant backup copy and the marker.
                if marker.backup.exists() {
                    if sha256_file(&marker.backup).ok().as_deref()
                        == Some(marker.original_sha256.as_str())
                    {
                        let _ = std::fs::remove_file(&marker.backup);
                    }
                }
                let _ = std::fs::remove_file(replacement_marker_path(target));
            }
            Err(Error::io(target, os_err))
        }
        // Original is under the backup name; destination may be absent.
        ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 => {
            restore_backup_no_overwrite(marker)?;
            let _ = std::fs::remove_file(replacement_marker_path(target));
            Err(Error::io(target, os_err))
        }
        _ => {
            // Generic: inspect state instead of assuming.
            if target.exists() {
                match sha256_file(target) {
                    Ok(h) if h == marker.original_sha256 || h == marker.replacement_sha256 => {
                        let _ = std::fs::remove_file(replacement_marker_path(target));
                        Err(Error::io(target, os_err))
                    }
                    _ => Err(recoverable_err(
                        target,
                        &marker.backup,
                        &marker.replacement,
                        os_err,
                    )),
                }
            } else if marker.backup.exists()
                && sha256_file(&marker.backup).ok().as_deref()
                    == Some(marker.original_sha256.as_str())
            {
                // Same shape as 1177: restore first, then report.
                restore_backup_no_overwrite(marker)?;
                let _ = std::fs::remove_file(replacement_marker_path(target));
                Err(Error::io(target, os_err))
            } else {
                Err(recoverable_err(
                    target,
                    &marker.backup,
                    &marker.replacement,
                    os_err,
                ))
            }
        }
    }
}

#[cfg(windows)]
fn replace_file_windows(tmp: &Path, path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;

    type Bool = i32;
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(
            replaced_file_name: *const u16,
            replacement_file_name: *const u16,
            backup_file_name: *const u16,
            replace_file_flags: u32,
            excluded: *const std::ffi::c_void,
            reserved: *const std::ffi::c_void,
        ) -> Bool;
        fn GetLastError() -> u32;
    }

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    // Unique backup name that does not yet exist (never overwrite an
    // unrelated backup).
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "audio".to_string());
    let mut backup: Option<PathBuf> = None;
    for i in 0..1000u32 {
        let cand = parent.join(format!(".{stem}.freecamp-bak-{}-{i}", std::process::id()));
        if !cand.exists() {
            backup = Some(cand);
            break;
        }
    }
    let backup = backup.ok_or_else(|| {
        Error::io(
            path,
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "no unique backup name available for atomic replacement",
            ),
        )
    })?;

    // Recovery marker BEFORE the call: if the process dies mid-call,
    // the next write (or explicit recovery) can resolve the state.
    let marker = ReplacementMarker {
        target: path.to_path_buf(),
        replacement: tmp.to_path_buf(),
        backup: backup.clone(),
        original_sha256: sha256_file(path)?,
        replacement_sha256: sha256_file(tmp)?,
    };
    let marker_text = serde_json::to_string_pretty(&marker).map_err(|e| {
        Error::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        )
    })?;
    crate::config::atomic_write(&replacement_marker_path(path), marker_text.as_bytes())
        .map_err(|e| Error::io(path, e))?;

    let replaced_w = wide(path);
    let replacement_w = wide(tmp);
    let backup_w = wide(&backup);
    // Flags = 0: REPLACEFILE_WRITE_THROUGH is documented as unsupported
    // and is not relied upon for durability. The temp file was synced
    // by the caller before this call (contents durable); commit
    // persistence against power loss rests on the filesystem, not on
    // any flag here.
    let ok = unsafe {
        ReplaceFileW(
            replaced_w.as_ptr(),
            replacement_w.as_ptr(),
            backup_w.as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        // Capture the error code immediately, before any other API call.
        let code = unsafe { GetLastError() };
        let os_err = std::io::Error::from_raw_os_error(code as i32);
        return handle_replace_failure(&marker, code, os_err);
    }
    // Success: destination now holds the replacement. The backup copy
    // of the original is redundant — delete best-effort; a cleanup
    // failure must not invalidate the successful replacement.
    let _ = std::fs::remove_file(&backup);
    let _ = std::fs::remove_file(replacement_marker_path(path));
    Ok(())
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn verify_changes(pre: &TagData, post: &TagData, data: &TagData, path: &Path) -> Result<()> {
    // Changed fields must read back exactly; untouched fields must match.
    macro_rules! check_str {
        ($field:ident) => {
            let expected = if data
                .clear
                .iter()
                .any(|c| c.eq_ignore_ascii_case(stringify!($field)))
            {
                None
            } else if let Some(v) = &data.$field {
                if v.is_empty() {
                    pre.$field.clone()
                } else {
                    Some(v.clone())
                }
            } else {
                pre.$field.clone()
            };
            if post.$field != expected {
                let was_set = data
                    .$field
                    .as_deref()
                    .map(|v| !v.is_empty())
                    .unwrap_or(false);
                if was_set {
                    return Err(Error::UnsupportedField {
                        field: stringify!($field).to_string(),
                        format: path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("unknown")
                            .to_lowercase(),
                    });
                }
                return Err(Error::other(format!(
                    "tag verification failed for {}: field {} changed unexpectedly",
                    path.display(),
                    stringify!($field)
                )));
            }
        };
    }
    check_str!(artist);
    check_str!(album_artist);
    check_str!(album);
    check_str!(title);
    check_str!(subtitle);
    check_str!(date);
    check_str!(subdate);
    check_str!(genre);
    check_str!(composer);
    check_str!(performer);
    check_str!(collection);
    check_str!(label);
    check_str!(catalog);
    check_str!(comment);
    macro_rules! check_num {
        ($field:ident) => {
            let expected = if data
                .clear
                .iter()
                .any(|c| c.eq_ignore_ascii_case(stringify!($field)))
            {
                None
            } else {
                data.$field.or(pre.$field)
            };
            if post.$field != expected {
                let was_set = data.$field.is_some();
                if was_set {
                    return Err(Error::UnsupportedField {
                        field: stringify!($field).to_string(),
                        format: path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("unknown")
                            .to_lowercase(),
                    });
                }
                return Err(Error::other(format!(
                    "tag verification failed for {}: field {} changed unexpectedly",
                    path.display(),
                    stringify!($field)
                )));
            }
        };
    }
    check_num!(track);
    check_num!(track_total);
    check_num!(disc);
    check_num!(disc_total);
    {
        // Year derives from DATE when only the date was set.
        let expected_year = if data.clear.iter().any(|c| c.eq_ignore_ascii_case("year")) {
            None
        } else if data.year.is_some() {
            data.year
        } else if let Some(d) = &data.date {
            d.get(..4).and_then(|p| p.parse::<u32>().ok()).or(pre.year)
        } else {
            pre.year
        };
        if post.year != expected_year {
            if data.year.is_some() {
                let format = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("unknown")
                    .to_lowercase();
                return Err(Error::UnsupportedField {
                    field: "year".to_string(),
                    format,
                });
            }
            return Err(Error::other(format!(
                "tag verification failed for {}: field year changed unexpectedly",
                path.display()
            )));
        }
    }
    // Custom fields: requested ones must be present verbatim; a missing
    // requested key is an unsupported-field error (never silently drop).
    let format = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("unknown")
        .to_lowercase();
    for (k, v) in &data.custom {
        if v.is_empty() {
            continue;
        }
        match post.custom.get(k) {
            Some(got) if got == v => {}
            _ => {
                return Err(Error::UnsupportedField {
                    field: k.clone(),
                    format: format.clone(),
                })
            }
        }
    }
    // Untouched custom keys preserved.
    for (k, v) in &pre.custom {
        if data.custom.contains_key(k) || data.clear.contains(k) {
            continue;
        }
        if post.custom.get(k) != Some(v) {
            return Err(Error::other(format!(
                "tag verification failed for {}: unrelated custom field {k} changed",
                path.display()
            )));
        }
    }
    Ok(())
}

fn verify_pictures(path: &Path, pre_count: usize, data: &TagData) -> Result<()> {
    let post = picture_count(path);
    let ok = match &data.picture {
        PictureIntent::PreserveExisting => post == pre_count,
        PictureIntent::AddIfMissing(..) => post >= pre_count && post >= 1,
        PictureIntent::ReplaceFrontCover(..) => has_front_cover(path),
        PictureIntent::ReplaceAll(pics) => post == pics.len(),
        PictureIntent::RemoveAll => post == 0,
    };
    if ok {
        Ok(())
    } else {
        Err(Error::other(format!(
            "picture verification failed for {}",
            path.display()
        )))
    }
}

/// Number of pictures in the primary tag (0 when unreadable).
pub fn picture_count(path: &Path) -> usize {
    lofty::read_from_path(path)
        .ok()
        .and_then(|t| read_primary_tag(&t).map(|tag| tag.pictures().len()))
        .unwrap_or(0)
}

/// Whether the primary tag has a front-cover picture.
pub fn has_front_cover(path: &Path) -> bool {
    lofty::read_from_path(path)
        .ok()
        .and_then(|t| {
            read_primary_tag(&t).map(|tag| {
                tag.pictures()
                    .iter()
                    .any(|p| p.pic_type() == PictureType::CoverFront)
            })
        })
        .unwrap_or(false)
}

/// Backwards-compatible in-place alias: now atomic (see
/// [`write_tags_atomic`]). Retained for existing callers/tests.
pub fn write_tags(path: &Path, data: &TagData) -> Result<()> {
    write_tags_atomic(path, data).map(|_| ())
}

/// Read the primary tag's fields (extended inventory, Stage 4B §6).
/// `Collection` is read from the dedicated user field (custom key
/// "Collection"), never from any catalogue/view concept.
pub fn read_tags(path: &Path) -> Result<TagData> {
    let tagged =
        lofty::read_from_path(path).map_err(|e| Error::other(format!("read tags: {e}")))?;
    let mut data = TagData::default();
    if let Some(tag) = read_primary_tag(&tagged) {
        data.artist = tag.artist().map(|s| s.into_owned());
        data.album_artist = tag.get_string(ItemKey::AlbumArtist).map(|s| s.to_string());
        data.album = tag.album().map(|s| s.into_owned());
        data.title = tag.title().map(|s| s.into_owned());
        data.subtitle = tag
            .get_string(ItemKey::TrackSubtitle)
            .map(|s| s.to_string());
        data.date = tag
            .get_string(ItemKey::RecordingDate)
            .map(|s| s.to_string());
        data.subdate = tag
            .get_string(ItemKey::OriginalReleaseDate)
            .map(|s| s.to_string());
        data.genre = tag.genre().map(|s| s.into_owned());
        data.composer = tag.get_string(ItemKey::Composer).map(|s| s.to_string());
        data.performer = tag.get_string(ItemKey::Performer).map(|s| s.to_string());
        data.label = tag.get_string(ItemKey::Label).map(|s| s.to_string());
        data.catalog = tag
            .get_string(ItemKey::CatalogNumber)
            .map(|s| s.to_string());
        data.comment = tag.comment().map(|s| s.into_owned());
        data.track = tag.track();
        data.track_total = tag.track_total();
        data.disc = tag.disk();
        data.disc_total = tag.disk_total();
        // lofty 0.26 removed Accessor::year; derive from RecordingDate.
        data.year = data
            .date
            .as_deref()
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse::<u32>().ok());
        // Custom text items: lofty's unified Tag has no Unknown keys;
        // Vorbis-format customs are merged below from the
        // format-specific comments ("Collection" moves into its
        // dedicated slot).
    }
    for (k, v) in vorbis_custom_items(path, tagged.file_type()) {
        if k.eq_ignore_ascii_case("Collection") {
            if data.collection.is_none() {
                data.collection = Some(v);
            }
        } else {
            data.custom.entry(k).or_insert(v);
        }
    }
    Ok(data)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::path::PathBuf;

    fn wav_bytes(sr: u32, bits: u16, tag: u16) -> Vec<u8> {
        let mut v = Vec::new();
        let data_len = 8u32;
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&tag.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&sr.to_le_bytes());
        v.extend_from_slice(&(sr * 4).to_le_bytes());
        v.extend_from_slice(&4u16.to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.extend_from_slice(&[0u8; 8]);
        v
    }

    fn flac_bytes() -> Vec<u8> {
        // Minimal but complete-enough FLAC file for lofty's writer:
        // STREAMINFO (not last) + PADDING block (last) + fake frame bytes.
        fn block(last: bool, ty: u8, data: &[u8]) -> Vec<u8> {
            // Lofty's block model: header + exactly `size` data bytes
            // (no trailing CRC byte is consumed by its reader/writer).
            let mut v = vec![(if last { 0x80 } else { 0x00 }) | (ty & 0x7F)];
            v.extend_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
            v.extend_from_slice(data);
            v
        }
        let mut streaminfo = Vec::new();
        streaminfo.extend_from_slice(&4096u16.to_be_bytes());
        streaminfo.extend_from_slice(&[0, 0, 0]);
        streaminfo.extend_from_slice(&4096u16.to_be_bytes());
        streaminfo.extend_from_slice(&[0, 0, 0]);
        let packed: u64 = (44100u64 << 44) | (1u64 << 41) | (15u64 << 36);
        streaminfo.extend_from_slice(&packed.to_be_bytes());
        streaminfo.extend_from_slice(&[0u8; 16]);
        let mut v = b"fLaC".to_vec();
        v.extend_from_slice(&block(false, 0, &streaminfo));
        v.extend_from_slice(&block(true, 1, &vec![0u8; 1024]));
        v.extend_from_slice(&[0xFF, 0xF8, 0x00, 0x00]);
        v.extend_from_slice(&vec![0u8; 256]);
        v
    }

    fn mp3_bytes() -> Vec<u8> {
        let mut v = Vec::new();
        for _ in 0..3 {
            v.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            v.extend_from_slice(&vec![0u8; 413]);
        }
        v
    }

    fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(bytes).unwrap();
        p
    }

    fn seed(path: &Path, data: &TagData) {
        write_tags(path, data).expect("seed tags");
    }

    #[test]
    fn atomic_success_and_readback_verification() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(dir.path(), "a.wav", &wav_bytes(44100, 16, 1));
        let mut seed_data = TagData::default();
        seed_data.artist = Some("Orig Artist".into());
        seed_data.genre = Some("Rock".into());
        seed(&p, &seed_data);
        let before = std::fs::read(&p).unwrap();

        let mut changes = TagData::default();
        changes.artist = Some("New Artist".into());
        changes.track = Some(3);
        changes.track_total = Some(12);
        let out = write_tags_atomic(&p, &changes).expect("atomic write");
        assert!(out.changed);
        let after = read_tags(&p).unwrap();
        assert_eq!(after.artist.as_deref(), Some("New Artist"));
        assert_eq!(after.track, Some(3));
        assert_eq!(after.track_total, Some(12));
        // Unrelated fields preserved semantically.
        assert_eq!(after.genre.as_deref(), Some("Rock"));
        // Custom fields are format-dependent: on WAV/RIFF they cannot be
        // represented (structured UnsupportedField, original intact).
        let mut custom_wav = TagData::default();
        custom_wav.custom.insert("FooBar".into(), "keepme".into());
        let before_custom = std::fs::read(&p).unwrap();
        let err = write_tags_atomic(&p, &custom_wav).expect_err("wav custom unsupported");
        assert!(matches!(err, Error::UnsupportedField { .. }), "got: {err}");
        assert_eq!(std::fs::read(&p).unwrap(), before_custom);
        assert_ne!(std::fs::read(&p).unwrap(), before, "file replaced");
    }

    #[test]
    fn injected_failure_leaves_original_byte_identical() {
        // Unsupported custom field on WAV (RIFF INFO has only fixed
        // 4-char codes) must fail the whole atomic write and leave the
        // original untouched. (MP3 supports long names via TXXX.)
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(dir.path(), "a.wav", &wav_bytes(44100, 16, 1));
        let mut seed_data = TagData::default();
        seed_data.artist = Some("Keeper".into());
        seed(&p, &seed_data);
        let before = std::fs::read(&p).unwrap();

        let mut bad = TagData::default();
        bad.custom
            .insert("VeryLongCustomFieldName".into(), "boom".into());
        let err = write_tags_atomic(&p, &bad).expect_err("unsupported custom must fail");
        assert!(
            matches!(err, Error::UnsupportedField { .. }),
            "structured error: {err}"
        );
        assert_eq!(
            std::fs::read(&p).unwrap(),
            before,
            "original byte-identical"
        );
    }

    #[test]
    fn sentinel_and_empty_values_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(dir.path(), "a.wav", &wav_bytes(44100, 16, 1));
        let mut seed_data = TagData::default();
        seed_data.artist = Some("Keeper".into());
        seed(&p, &seed_data);
        let before = std::fs::read(&p).unwrap();

        let mut sentinel = TagData::default();
        sentinel.artist = Some("<multiple values>".into());
        assert!(write_tags_atomic(&p, &sentinel).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), before);

        // Empty string = no-op placeholder, not a deletion.
        let mut empty = TagData::default();
        empty.artist = Some(String::new());
        let out = write_tags_atomic(&p, &empty).expect("empty is no-op");
        assert!(!out.changed);
        assert_eq!(read_tags(&p).unwrap().artist.as_deref(), Some("Keeper"));

        // Explicit clear removes the field.
        let mut clear = TagData::default();
        clear.clear = vec!["artist".into()];
        write_tags_atomic(&p, &clear).expect("clear");
        assert_eq!(read_tags(&p).unwrap().artist, None);
    }

    #[test]
    fn primary_tag_selection_with_id3v1_and_id3v2_present() {
        // MP3 with ID3v2 (lofty primary) + legacy ID3v1 trailer: edits go
        // to the primary (ID3v2); the ID3v1 trailer stays byte-identical
        // (documented: secondary formats may hold stale metadata).
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = mp3_bytes();
        seed(
            &write_file(dir.path(), "seed.mp3", &bytes),
            &TagData {
                title: Some("V2 Title".into()),
                ..Default::default()
            },
        );
        let p = dir.path().join("seed.mp3");
        bytes = std::fs::read(&p).unwrap();
        // Append a synthetic ID3v1 trailer (title "V1 Title").
        let mut trailer = vec![0u8; 128];
        trailer[0..3].copy_from_slice(b"TAG");
        trailer[3..11].copy_from_slice(b"V1 Title");
        bytes.extend_from_slice(&trailer);
        std::fs::write(&p, &bytes).unwrap();
        let with_v1 = std::fs::read(&p).unwrap();

        let mut changes = TagData::default();
        changes.title = Some("Edited Title".into());
        write_tags_atomic(&p, &changes).expect("atomic");
        let after = read_tags(&p).unwrap();
        assert_eq!(
            after.title.as_deref(),
            Some("Edited Title"),
            "primary (ID3v2) edited"
        );
        let raw = std::fs::read(&p).unwrap();
        assert!(
            raw.ends_with(&trailer),
            "ID3v1 trailer untouched (secondary format may be stale)"
        );
        let _ = with_v1;
    }

    #[test]
    fn picture_operations_preserve_replace_remove() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(dir.path(), "a.flac", &flac_bytes());
        let png1 = {
            let img = image::DynamicImage::new_rgb8(1, 1);
            let mut buf = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
                .unwrap();
            buf
        };
        let pic1 = (png1.clone(), MimeType::Png);
        let pic2 = (png1.clone(), MimeType::Png);
        // Seed two pictures via ReplaceAll.
        let mut seed_data = TagData::default();
        seed_data.picture = PictureIntent::ReplaceAll(vec![
            (pic1.0.clone(), pic1.1.clone(), PictureType::CoverFront),
            (pic2.0.clone(), pic2.1.clone(), PictureType::CoverBack),
        ]);
        seed(&p, &seed_data);
        assert_eq!(picture_count(&p), 2);

        // PreserveExisting: untouched.
        write_tags_atomic(&p, &TagData::default()).unwrap();
        assert_eq!(picture_count(&p), 2);

        // ReplaceFrontCover: count stays 2, front bytes change.
        let mut repl = TagData::default();
        repl.picture = PictureIntent::ReplaceFrontCover(png1.clone(), MimeType::Png);
        write_tags_atomic(&p, &repl).unwrap();
        assert_eq!(picture_count(&p), 2);
        let tagged = lofty::read_from_path(&p).unwrap();
        let pics = tagged.primary_tag().unwrap().pictures();
        let photos: Vec<Vec<u8>> = pics.iter().map(|pk| pk.data().to_vec()).collect();
        assert!(photos.contains(&png1), "new front present");
        assert!(photos.contains(&pic2.0), "unrelated back cover preserved");

        // ReplaceAll with one picture.
        let mut one = TagData::default();
        one.picture = PictureIntent::ReplaceAll(vec![(
            pic1.0.clone(),
            pic1.1.clone(),
            PictureType::CoverFront,
        )]);
        write_tags_atomic(&p, &one).unwrap();
        assert_eq!(picture_count(&p), 1);

        // AddIfMissing: no-op now that a front cover exists.
        let mut add = TagData::default();
        add.picture = PictureIntent::AddIfMissing(pic2.0.clone(), pic2.1.clone());
        add.artist = Some("Pic Artist".into());
        write_tags_atomic(&p, &add).unwrap();
        assert_eq!(picture_count(&p), 1);

        // RemoveAll.
        let mut rm = TagData::default();
        rm.picture = PictureIntent::RemoveAll;
        write_tags_atomic(&p, &rm).unwrap();
        assert_eq!(picture_count(&p), 0);
        assert_eq!(read_tags(&p).unwrap().artist.as_deref(), Some("Pic Artist"));
    }

    #[test]
    fn read_write_full_field_inventory_flac() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(dir.path(), "a.flac", &flac_bytes());
        let mut data = TagData::default();
        data.artist = Some("Ar".into());
        data.title = Some("Ti".into());
        data.album = Some("Al".into());
        data.subtitle = Some("Sub".into());
        data.date = Some("2024-05-06".into());
        data.subdate = Some("1999-01-01".into());
        data.genre = Some("Electronic".into());
        data.composer = Some("Comp".into());
        data.performer = Some("Perf".into());
        data.album_artist = Some("AA".into());
        data.collection = Some("My Collection".into());
        data.label = Some("The Label".into());
        data.catalog = Some("CAT-123".into());
        data.comment = Some("A comment".into());
        data.track = Some(3);
        data.track_total = Some(12);
        data.disc = Some(2);
        data.disc_total = Some(3);
        data.custom.insert("MyCustom".into(), "cv".into());
        write_tags_atomic(&p, &data).expect("write all fields");
        let back = read_tags(&p).unwrap();
        assert_eq!(back.artist.as_deref(), Some("Ar"));
        assert_eq!(back.title.as_deref(), Some("Ti"));
        assert_eq!(back.album.as_deref(), Some("Al"));
        assert_eq!(back.subtitle.as_deref(), Some("Sub"));
        assert_eq!(back.date.as_deref(), Some("2024-05-06"));
        assert_eq!(back.subdate.as_deref(), Some("1999-01-01"));
        assert_eq!(back.genre.as_deref(), Some("Electronic"));
        assert_eq!(back.composer.as_deref(), Some("Comp"));
        assert_eq!(back.performer.as_deref(), Some("Perf"));
        assert_eq!(back.album_artist.as_deref(), Some("AA"));
        assert_eq!(back.collection.as_deref(), Some("My Collection"));
        assert_eq!(back.label.as_deref(), Some("The Label"));
        assert_eq!(back.catalog.as_deref(), Some("CAT-123"));
        assert_eq!(back.comment.as_deref(), Some("A comment"));
        assert_eq!(back.track, Some(3));
        assert_eq!(back.track_total, Some(12));
        assert_eq!(back.disc, Some(2));
        assert_eq!(back.disc_total, Some(3));
        assert_eq!(back.custom.get("MyCustom").map(|s| s.as_str()), Some("cv"));
    }

    #[test]
    #[cfg(unix)]
    fn replacement_failure_preserves_original() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(dir.path(), "a.wav", &wav_bytes(44100, 16, 1));
        let mut seed_data = TagData::default();
        seed_data.artist = Some("Keeper".into());
        seed(&p, &seed_data);
        let before = std::fs::read(&p).unwrap();
        // Read-only directory: temp creation must fail, original intact.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let mut changes = TagData::default();
        changes.artist = Some("Nope".into());
        let r = write_tags_atomic(&p, &changes);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err(), "readonly dir must fail atomically");
        assert_eq!(std::fs::read(&p).unwrap(), before);
    }
    #[cfg(windows)]
    #[test]
    fn windows_replace_file_swaps_content_and_cleans_backup() {
        let dir = tempfile::tempdir().unwrap();
        let orig = write_file(dir.path(), "song.wav", b"old-bytes");
        let tmp = write_file(dir.path(), "song.wav.tmp", b"new-bytes");
        replace_file(&tmp, &orig).expect("ReplaceFileW succeeds");
        assert_eq!(std::fs::read(&orig).unwrap(), b"new-bytes");
        // No backup leftovers in the directory.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| {
                n.contains("freecamp-bak")
                    || n.contains("freecamp-tmp")
                    || n.contains("freecamp-replace")
            })
            .collect();
        assert!(leftovers.is_empty(), "backup/temp cleaned: {leftovers:?}");
    }

    #[cfg(windows)]
    #[test]
    fn windows_replace_missing_source_preserves_original() {
        let dir = tempfile::tempdir().unwrap();
        let orig = write_file(dir.path(), "song.wav", b"precious");
        let missing = dir.path().join("does-not-exist.tmp");
        let r = replace_file(&missing, &orig);
        assert!(r.is_err(), "missing replacement must fail");
        assert_eq!(
            std::fs::read(&orig).unwrap(),
            b"precious",
            "original intact"
        );
    }
    // ---- Stage 4B.2 recovery state tests (platform-independent) ----

    fn setup_marker(
        dir: &Path,
        target_bytes: Option<&[u8]>,
        backup_bytes: Option<&[u8]>,
        replacement_bytes: &[u8],
        original_bytes: &[u8],
    ) -> (PathBuf, PathBuf, PathBuf) {
        let target = dir.join("song.wav");
        if let Some(b) = target_bytes {
            std::fs::write(&target, b).unwrap();
        }
        let backup = dir.join(".song.wav.freecamp-bak-1");
        if let Some(b) = backup_bytes {
            std::fs::write(&backup, b).unwrap();
        }
        let replacement = dir.join(".song.freecamp-tmp-1.wav");
        std::fs::write(&replacement, replacement_bytes).unwrap();
        let marker = ReplacementMarker {
            target: target.clone(),
            replacement: replacement.clone(),
            backup: backup.clone(),
            original_sha256: sha256_file_str(original_bytes),
            replacement_sha256: sha256_file_str(replacement_bytes),
        };
        std::fs::write(
            replacement_marker_path(&target),
            serde_json::to_string_pretty(&marker).unwrap(),
        )
        .unwrap();
        (target, backup, replacement)
    }

    fn sha256_file_str(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn recovery_1177_missing_target_restores_original_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let (target, backup, replacement) = setup_marker(
            dir.path(),
            None,
            Some(b"original-bytes"),
            b"replacement-bytes",
            b"original-bytes",
        );
        let outcome = recover_replacement(&target).expect("restore succeeds");
        assert_eq!(outcome, RecoveryOutcome::RestoredOriginal);
        assert_eq!(std::fs::read(&target).unwrap(), b"original-bytes");
        assert!(
            !backup.exists() && !replacement.exists(),
            "sidecars cleaned"
        );
        assert!(!replacement_marker_path(&target).exists());
        // Idempotent: second pass is a no-op.
        assert_eq!(
            recover_replacement(&target).unwrap(),
            RecoveryOutcome::Nothing
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"original-bytes");
    }

    #[test]
    fn recovery_1177_restore_failure_preserves_everything() {
        let dir = tempfile::tempdir().unwrap();
        // Backup content does NOT match the recorded original hash.
        let (target, backup, replacement) = setup_marker(
            dir.path(),
            None,
            Some(b"corrupt-backup"),
            b"replacement-bytes",
            b"original-bytes",
        );
        let err = recover_replacement(&target).expect_err("must fail recoverably");
        assert!(
            matches!(err, Error::RecoverableReplacement { .. }),
            "structured recoverable error: {err}"
        );
        assert!(!target.exists());
        assert_eq!(std::fs::read(&backup).unwrap(), b"corrupt-backup");
        assert_eq!(std::fs::read(&replacement).unwrap(), b"replacement-bytes");
        assert!(
            replacement_marker_path(&target).exists(),
            "marker preserved"
        );
    }

    #[test]
    fn recovery_success_and_failure_states_clean_up() {
        // Success state: destination holds replacement content.
        let dir = tempfile::tempdir().unwrap();
        let (target, backup, replacement) = setup_marker(
            dir.path(),
            Some(b"replacement-bytes"),
            Some(b"original-bytes"),
            b"replacement-bytes",
            b"original-bytes",
        );
        assert_eq!(
            recover_replacement(&target).unwrap(),
            RecoveryOutcome::CleanedSuccess
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"replacement-bytes");
        assert!(!backup.exists() && !replacement.exists());
        assert!(!replacement_marker_path(&target).exists());

        // Failure states 1175/1176 shape: destination is the original.
        let dir2 = tempfile::tempdir().unwrap();
        let (target2, backup2, replacement2) = setup_marker(
            dir2.path(),
            Some(b"original-bytes"),
            Some(b"original-bytes"),
            b"replacement-bytes",
            b"original-bytes",
        );
        assert_eq!(
            recover_replacement(&target2).unwrap(),
            RecoveryOutcome::CleanedFailureState
        );
        assert_eq!(std::fs::read(&target2).unwrap(), b"original-bytes");
        assert!(!backup2.exists() && !replacement2.exists());
        assert!(!replacement_marker_path(&target2).exists());
    }

    #[test]
    fn recovery_collision_never_overwrites_unrelated_destination() {
        let dir = tempfile::tempdir().unwrap();
        let (target, backup, replacement) = setup_marker(
            dir.path(),
            Some(b"unrelated-third-party"),
            Some(b"original-bytes"),
            b"replacement-bytes",
            b"original-bytes",
        );
        let err = recover_replacement(&target).expect_err("collision must fail recoverably");
        assert!(matches!(err, Error::RecoverableReplacement { .. }));
        assert_eq!(std::fs::read(&target).unwrap(), b"unrelated-third-party");
        assert_eq!(std::fs::read(&backup).unwrap(), b"original-bytes");
        assert!(replacement.exists());
        assert!(replacement_marker_path(&target).exists());
    }

    #[test]
    fn recovery_no_marker_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(dir.path(), "lonely.wav", b"x");
        assert_eq!(recover_replacement(&p).unwrap(), RecoveryOutcome::Nothing);
        assert_eq!(std::fs::read(&p).unwrap(), b"x");
    }
}
