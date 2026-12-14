# Changelog

All notable user-visible changes to Freecamp are documented here.
Version format: `MAJOR.MINOR.REVISION.BUILD` (see `VERSION` and
`docs/concept/versioning.md`).

## [0.2.0.44]

### Added

- Added a command-line interface for fetching and downloading releases, with
  machine-readable JSON output for scripts and automation.
- Added purchased-collection browsing and downloads using the user's Bandcamp
  identity, with encrypted storage for the saved identity.
- Added name-your-price lossless downloads, including FLAC, per-track free
  offers and multiple disposable-mail providers.
- Added a persistent download ledger that remembers jobs and metadata
  overrides, avoids duplicate completed downloads and recovers interrupted
  jobs as paused.
- Added interactive CAPTCHA sessions using a temporary browser profile and a
  local proxy session, without changing the user's permanent browser profile.
- Added Lua-based interface localization with an English fallback and a
  Russian translation.
- Added measured audio properties for completed files, including sample rate
  and bit depth where the audio format provides it.
- Added safe atomic tag writing: metadata edits (including per-track
  overrides saved before download) are applied through a verified
  temporary-file rewrite that leaves the original file untouched on any
  failure, and files without overrides or cover changes are not rewritten.
- Added catalogue indicators for streaming, download availability, licences,
  descriptions and artwork, with per-track and per-album quality information.

### Changed

- Organized releases by Bandcamp source domain in an expandable album-and-track
  catalogue with filtering, sorting, multi-selection and tri-state checkboxes.
- Expanded the download manager with pause/resume, multi-connection transfers,
  selection-aware album downloads and live byte-level progress.
- Improved settings and configuration handling with portable-first locations,
  atomic saves, recovery from damaged configuration files and staged
  Apply/Cancel changes.
- Reworked the metadata editor, configurable fields, themes and color palettes,
  and added resizable panes plus restoration of the window layout.
- Expanded artwork handling to retain original image formats and support
  album, track and additional release-page artwork.
- Expanded track metadata and licensing information using Bandcamp track-page
  details, while keeping streaming, official downloads, free downloads and
  unreleased status distinct.

### Fixed

- Made resumable downloads validate server range responses and completed
  byte ranges before finalizing files; interrupted transfers retain recoverable
  partial data when a temporary network failure occurs.
- Made pause and cancellation responsive during sector downloads and ensured
  worker shutdown preserves resumable state before the application exits.
- Corrected per-track tagging in free-album downloads and improved handling of
  standalone tracks, hidden track-number gaps and unavailable tracks.
- Fixed duplicate releases from repeated or equivalent Bandcamp URLs and
  prevented automatic artwork selection from using a stale release.
- Improved free-download resolution, artwork format detection, filename
  sanitization, release-date handling and retry behavior for unsupported
  HTTP range or HEAD requests.
- Fixed Firefox trust setup for interactive CAPTCHA sessions so the temporary
  local certificate is recognized by the disposable browser profile.
