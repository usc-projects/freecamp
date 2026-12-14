//! # Freecamp core
//!
//! Foundation library for the Freecamp Bandcamp downloader.
//!
//! The crate is organised in layers, from the bottom up:
//!
//! * [`version`] – the `MAJOR.MINOR.REVISION.BUILD` version scheme.
//! * [`error`] – the crate-wide error type.
//! * [`model`] – domain types (albums, tracks, artwork, quality, licences).
//! * [`config`] – portable-first settings persisted next to the executable.
//! * [`http`] – a hardened HTTP client tuned for Bandcamp's edge.
//! * [`bandcamp`] – the (unofficial, reverse-engineered) Bandcamp protocol.
//! * [`artwork`] – cover-artwork discovery, sizing and signature detection.
//! * [`download`] – a resumable, multi-connection download engine.
//! * [`tags`] – audio tagging built on `lofty`.
//! * [`pattern`] – a foobar2000-style title-formatting engine.
//! * [`mail`] – disposable-mailbox providers for free downloads.
//! * [`free`] – the free (name-your-price) download flow.
//! * [`info`] – `info.txt` generation.
//! * [`i18n`] – localisation architecture (Lua-backed, pluggable).
//!
//! The GUI and CLI crates depend on this library; all long-running work is
//! meant to run on worker tasks so the user interface never blocks.

pub mod archive;
pub mod artwork;
pub mod audioprops;
pub mod auth;
pub mod bandcamp;
pub mod browser;
pub mod browser_launch;
pub mod captcha;
pub mod collection;
pub mod config;
pub mod download;
pub mod error;
pub mod free;
pub mod http;
pub mod i18n;
pub mod info;
pub mod ledger;
pub mod mail;
pub mod model;
pub mod pattern;
pub mod pipeline;
pub mod sanitize;
pub mod session;
pub mod tags;
pub mod version;

pub use error::{Error, Result};

/// The crate version as a compile-time constant (full four components).
pub const VERSION: &str = env!("FREECAMP_FULL_VERSION");
