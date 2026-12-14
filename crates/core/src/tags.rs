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
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use lofty::{
    Accessor, BoundTaggedFile, ItemKey, ItemValue, MimeType, ParseOptions, Picture, PictureType,
    Tag, TagItem, TagType, TaggedFileExt,
};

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

fn apply(tag: &mut Tag, data: &TagData) {
    // Explicit removals first (clear list wins over sets for same field).
    for name in &data.clear {
        let key = item_key_for_field(name).unwrap_or_else(|| ItemKey::Unknown(name.clone()));
        tag.remove_key(&key);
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
        tag.set_year(v);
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
            tag.insert_unchecked(TagItem::new(
                ItemKey::Unknown("Collection".to_string()),
                ItemValue::Text(v.clone()),
            ));
        }
    }
    for (k, v) in &data.custom {
        if !v.is_empty() {
            tag.insert_unchecked(TagItem::new(
                ItemKey::Unknown(k.clone()),
                ItemValue::Text(v.clone()),
            ));
        }
    }
    apply_picture(tag, &data.picture);
}

fn make_picture(bytes: &[u8], mime: &MimeType) -> Picture {
    Picture::new_unchecked(
        PictureType::CoverFront,
        Some(mime.clone()),
        Some(String::from("Cover")),
        bytes.to_vec(),
    )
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
fn read_primary_tag(tagged: &lofty::TaggedFile) -> Option<&Tag> {
    let primary = tagged.file_type().primary_tag_type();
    if let Some(t) = tagged.tag(primary) {
        return Some(t);
    }
    if matches!(tagged.file_type(), lofty::FileType::Wav) {
        return tagged.tag(TagType::RiffInfo);
    }
    None
}

/// Apply changes atomically: temp sibling → edit primary tag → verify by
/// re-reading → fsync → atomic replace. The original stays
/// byte-identical on any failure before replacement.
pub fn write_tags_atomic(path: &Path, data: &TagData) -> Result<AtomicWriteOutcome> {
    validate_no_sentinel(data)?;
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
                let primary = ft.primary_tag_type();
                if bound.tag(primary).is_some() {
                    primary
                } else if matches!(ft, lofty::FileType::Wav) {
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
            apply(tag, data);
            bound
                .save()
                .map_err(|e| Error::other(format!("save tags: {e}")))?;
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
    if result.is_err() {
        cleanup(&tmp);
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

/// Windows replacement via `ReplaceFileW` (Stage 4B.1).
///
/// Unlike a two-rename backup swap, the target path is never absent:
/// the system replaces the file in one operation sequence and merges
/// the replaced file's attributes onto the replacement. On failure the
/// original file is left intact. We additionally:
/// * pass a **unique, not-yet-existing** backup path (never silently
///   overwrite an unrelated backup) and delete it after success;
/// * use `REPLACEFILE_WRITE_THROUGH` so the replacement is flushed;
/// * capture `GetLastError` immediately and surface it as an io error.
///
/// Guarantees (documented, not overstated): normal errors preserve the
/// original; process termination mid-call leaves either the old or the
/// new file at `path` (plus possibly the backup copy for manual
/// recovery) — never a missing path; power-loss durability depends on
/// NTFS journaling together with the prior fsync of the temp file.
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
    const REPLACEFILE_WRITE_THROUGH: u32 = 0x0000_0001;

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    // Unique backup name that does not yet exist.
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

    let replaced_w = wide(path);
    let replacement_w = wide(tmp);
    let backup_w = wide(&backup);
    let ok = unsafe {
        ReplaceFileW(
            replaced_w.as_ptr(),
            replacement_w.as_ptr(),
            backup_w.as_ptr(),
            REPLACEFILE_WRITE_THROUGH,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        let err = std::io::Error::from_raw_os_error(unsafe { GetLastError() } as i32);
        // Clean up any backup the failed call may have created; the
        // original file is intact by ReplaceFileW's contract.
        let _ = std::fs::remove_file(&backup);
        return Err(Error::io(path, err));
    }
    let _ = std::fs::remove_file(&backup);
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
        data.album_artist = tag.get_string(&ItemKey::AlbumArtist).map(|s| s.to_string());
        data.album = tag.album().map(|s| s.into_owned());
        data.title = tag.title().map(|s| s.into_owned());
        data.subtitle = tag
            .get_string(&ItemKey::TrackSubtitle)
            .map(|s| s.to_string());
        data.date = tag
            .get_string(&ItemKey::RecordingDate)
            .map(|s| s.to_string());
        data.subdate = tag
            .get_string(&ItemKey::OriginalReleaseDate)
            .map(|s| s.to_string());
        data.genre = tag.genre().map(|s| s.into_owned());
        data.composer = tag.get_string(&ItemKey::Composer).map(|s| s.to_string());
        data.performer = tag.get_string(&ItemKey::Performer).map(|s| s.to_string());
        data.label = tag.get_string(&ItemKey::Label).map(|s| s.to_string());
        data.catalog = tag
            .get_string(&ItemKey::CatalogNumber)
            .map(|s| s.to_string());
        data.comment = tag.comment().map(|s| s.into_owned());
        data.track = tag.track();
        data.track_total = tag.track_total();
        data.disc = tag.disk();
        data.disc_total = tag.disk_total();
        data.year = tag.year();
        // Custom/unknown text items (standard keys consumed above are
        // skipped; "Collection" moves into its dedicated slot).
        for item in tag.items() {
            if let ItemKey::Unknown(name) = item.key() {
                let Some(value) = item.value().text() else {
                    continue;
                };
                let value = value.to_string();
                if name.eq_ignore_ascii_case("Collection") {
                    data.collection = Some(value);
                } else {
                    data.custom.insert(name.clone(), value);
                }
            }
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
            .filter(|n| n.contains("freecamp-bak") || n.contains("freecamp-tmp"))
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
}
