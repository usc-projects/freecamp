# Changelog

All notable changes to Freecamp are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/), and Freecamp adheres to its
`MAJOR.MINOR.REVISION.BUILD` versioning (see `docs/concept`).

## [Unreleased]

### Added
- Project foundation: Cargo workspace (`core`, `cli`, `gui`), GPL-3.0 license,
  English README, agent and contributing guides.
- Four-component versioning (`MAJOR.MINOR.REVISION.BUILD`) with carry rules and
  build-script integration.
- Core domain model (releases, tracks, albums, artwork, quality, licences).
- Portable-first configuration (TOML) with portable/user/registry locations,
  themes, palettes and download/artwork/tag/free settings.
- Hardened HTTP client (browser UA, gzip/brotli, cookies, proxy, identity).
- Bandcamp protocol layer: URL classification/cleanup, album/track page parser
  (`data-tralbum` + `ld+json`), `/music` discography parser, `download_page`/
  `digital_items` parser, `retry_url` fallback. Verified against live Bandcamp.
- Artwork module: sized cover URLs and **signature-based** format detection.
- Resumable, multi-connection download engine (sectors, resume, cancel flag,
  persisted resume state).
- Tagging via `lofty` (ID3/Vorbis/MP4), foobar2000 title-formatting engine,
  disposable-mail providers (GuerillaMail/mail.tm/1secmail) with availability
  probing, free-download orchestration, `info.txt`, Lua-ready i18n.
- CLI (`fetch`/`download`/`version`, `--json`) and an egui GUI shell with
  decoupled layout (links+Fetch, log, release list, cover, tag panel, bottom
  bar with path/pattern/Download·Settings·About, dark/light).
- Russian concept + protocol documentation; GitHub + GitLab CI and release
  workflows.
- 43 unit tests; `cargo fmt`, `clippy -D warnings`, `build -D warnings` green.

### Changed
- (none yet)

### Fixed
- (none yet)