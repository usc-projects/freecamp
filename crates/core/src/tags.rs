//! Audio tagging built on [`lofty`].
//!
//! Freecamp writes standard fields (artist, album, title, track, year, genre,
//! comment) plus custom `%tag%` fields and embedded cover art. `lofty` handles
//! the format-specific details for ID3 (MP3), Vorbis Comments (FLAC/OGG), MP4
//! (ALAC/AAC) and more, so the same code path works across formats.
//!
//! The public surface is intentionally small: build a [`TagData`] from the
//! domain model + user overrides, then [`write_tags`] applies it to a file.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::Path;

use lofty::{
    Accessor, BoundTaggedFile, ItemKey, MimeType, ParseOptions, Picture, PictureType, Tag, TagType,
    TaggedFileExt,
};

use crate::error::{Error, Result};

/// The tag values Freecamp wants to write to a file.
#[derive(Debug, Clone, Default)]
pub struct TagData {
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub title: Option<String>,
    pub track: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub comment: Option<String>,
    /// Custom fields (foobar2000-style `%name%`).
    pub custom: BTreeMap<String, String>,
    /// Cover art bytes + detected MIME, if embedding.
    pub cover: Option<(Vec<u8>, MimeType)>,
}

/// Apply `data` to the file at `path`, creating a tag if none exists.
pub fn write_tags(path: &Path, data: &TagData) -> Result<()> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| Error::io(path, e))?;
    let mut bound = BoundTaggedFile::read_from(file, ParseOptions::new())
        .map_err(|e| Error::other(format!("read tags: {e}")))?;

    // Ensure there is a primary tag to edit.
    if bound.primary_tag().is_none() {
        let tag_type = default_tag_type(path);
        bound.insert_tag(Tag::new(tag_type));
    }

    let tag = bound
        .first_tag_mut()
        .ok_or_else(|| Error::other("no tag to write"))?;

    apply(tag, data);
    bound
        .save()
        .map_err(|e| Error::other(format!("save tags: {e}")))?;
    Ok(())
}

fn apply(tag: &mut Tag, data: &TagData) {
    if let Some(v) = &data.artist {
        tag.set_artist(v.clone());
    }
    if let Some(v) = &data.album_artist {
        tag.insert_text(ItemKey::AlbumArtist, v.clone());
    }
    if let Some(v) = &data.album {
        tag.set_album(v.clone());
    }
    if let Some(v) = &data.title {
        tag.set_title(v.clone());
    }
    if let Some(v) = data.track {
        tag.set_track(v);
    }
    if let Some(v) = data.year {
        tag.set_year(v);
    }
    if let Some(v) = &data.genre {
        tag.set_genre(v.clone());
    }
    if let Some(v) = &data.comment {
        tag.set_comment(v.clone());
    }

    // Custom fields: store as freeform text items.
    for (k, v) in &data.custom {
        tag.insert_text(ItemKey::Unknown(k.clone()), v.clone());
    }

    // Cover art.
    if let Some((bytes, mime)) = &data.cover {
        let pic = Picture::new_unchecked(
            PictureType::CoverFront,
            Some(mime.clone()),
            Some(String::from("Cover")),
            bytes.clone(),
        );
        tag.set_picture(0, pic);
    }
}

/// Choose a sensible default tag type from the file extension.
fn default_tag_type(path: &Path) -> TagType {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .as_deref()
    {
        Some("mp3") => TagType::Id3v2,
        Some("flac") | Some("ogg") | Some("opus") => TagType::VorbisComments,
        Some("m4a") | Some("mp4") | Some("aac") | Some("alac") => TagType::Mp4Ilst,
        Some("wav") | Some("aiff") | Some("aif") => TagType::RiffInfo,
        _ => TagType::VorbisComments,
    }
}

/// Read the common tags back from a file (used by tests and the tag panel).
pub fn read_tags(path: &Path) -> Result<TagData> {
    let tagged =
        lofty::read_from_path(path).map_err(|e| Error::other(format!("read tags: {e}")))?;
    let mut data = TagData::default();
    if let Some(tag) = tagged.primary_tag() {
        data.artist = tag.artist().map(|s| s.into_owned());
        data.album_artist = tag.get_string(&ItemKey::AlbumArtist).map(|s| s.to_string());
        data.album = tag.album().map(|s| s.into_owned());
        data.title = tag.title().map(|s| s.into_owned());
        data.track = tag.track();
        data.year = tag.year();
        data.genre = tag.genre().map(|s| s.into_owned());
        data.comment = tag.comment().map(|s| s.into_owned());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_tag_type_by_ext() {
        assert_eq!(default_tag_type(Path::new("a.mp3")), TagType::Id3v2);
        assert_eq!(
            default_tag_type(Path::new("a.flac")),
            TagType::VorbisComments
        );
    }
}
