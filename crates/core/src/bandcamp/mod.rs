//! The unofficial Bandcamp protocol.
//!
//! This module is the Rust implementation of the protocol documented in
//! `docs/protocol/bandcamp-protocol.md`. It is split into:
//!
//! * [`url`] – URL classification and cleanup.
//! * [`page`] – parsing of album/track pages (`data-tralbum`, `ld+json`).
//! * [`discography`] – parsing of an artist `/music` page.
//! * [`enrich`] – bounded individual track-page enrichment (Stage 3C).
//! * [`download`] – the `download_page` / `digital_items` format.
//!
//! Nothing here contacts the network directly; callers pass in HTML they have
//! already fetched (see the `free` and `download` modules for orchestration).

pub mod discography;
pub mod download;
pub mod enrich;
pub mod page;
pub mod url;

pub use discography::{parse_discography, LabelRelease};
pub use download::{parse_download_page, DigitalItem, DownloadFormat};
pub use page::{parse_album_page, AlbumPage, PageKind, RawTrack};
pub use url::{classify_url, NormalizedUrl, UrlKind};
