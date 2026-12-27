# Changelog

## [0.2.7.49]

### Fixed

- CI workflow: replaced non-printable control characters in `sed`
  version-extraction expressions with portable `awk` commands
- Settings: removed duplicate visible "Search settings:" label (the
  `Search settings...` placeholder remains; screen-reader labeling
  preserved) and removed the duplicate active-category title from the
  right content panel (the category is already highlighted in the left
  navigation)
- Native accessory windows: added before/after top-level-window snapshot
  diff to identify the newly created Settings/About native handle without
  guessing by title or foreground window; handle mapping is cleaned up on
  viewport close and refreshed on reopen
- Screenshots: added `docs/design/review/` with About, Settings (all
  categories, both themes), custom cursor (hover/drag/away), and splitter
  cursor images captured from the running application

## [0.2.6.48]

### Changed

- Redesigned main window layout: consistent outer spacing and panel
  frames, **Fetch Links** and **Queue / Collection** tabs in the centre
  top bar, sortable table headers with a select-all checkbox, and a
  compact bottom panel with a circular download-speed indicator.
- The collection now refreshes automatically after you save Bandcamp
  sign-in data in Settings (no manual fetch step), with a Retry action
  when an enumeration is incomplete.
- About is now a fixed-size, centred dialog showing the logo without
  distortion, and Settings opens centred as an owned window.
- The default download pattern separator follows your operating system
  (`\` on Windows, `/` elsewhere); both separators are accepted when
  reading patterns.
- Queue and Collection now share one compact table with Time, a combined
  Audio column (e.g. `44.1/16`, exact values in the tooltip) and Format;
  sorting by Year, Artist, Album or Time works from the column headers,
  every column width persists, and double-clicking a column divider
  auto-fits that column to its content.
- Settings gained a search field at the bottom of the category list:
  it finds individual parameters by title, description and keywords
  (in any word order) and jumps straight to the field.
- Settings and About are now standard in-window modal dialogs
  (centered in the main window, Escape to close) instead of separate
  native windows.
- Portable installs now keep all data in a `data/` folder next to the
  executable (configuration, database, session, identity and lock).
  Files from the old location inside the executable folder are left
  untouched and are not migrated, so a portable profile starts fresh
  in `data/`. Database recovery copies left by migrations are now
  cleaned up automatically after a successful upgrade.
- Executables renamed on all platforms: the GUI is now `freecamp`
  and the CLI is `freecamp-cli` (update scripts and shortcuts
  accordingly); commands, `--json` output and exit codes are unchanged.

## [0.3.0.45]

### Added

- Full Bandcamp sign-in in the GUI (Settings → Configuration): log in with
  your username/email and password, solve the invisible CAPTCHA in your
  real browser when Bandcamp asks for one, and finish email confirmation
  by pasting the `login_confirmed` link from Bandcamp's email — Freecamp
  follows it in its own session and verifies the result before saving it.
  The saved session is reused automatically (including after restart) for
  collection listing and purchased downloads, can be cleared with
  **Log out**, and manual identity-cookie paste remains available as an
  alternative. The saved `auth.dat` now follows the selected Portable/User
  data location.

## [0.2.2.44]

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
- Completed the metadata sidebar field set (Artist, Title, Album, Subtitle,
  Collection, Date, Subdate, Genre, Composer, Performer, Album Artist, Track,
  Tracks, Disc, Discs, Label, Catalog and Comment), merged with existing
  custom field layouts without losing them.
- Metadata edits now also update the reliably identified downloaded file in
  place through verified atomic tag writing; edits for tracks that are not
  downloaded yet are saved as overrides applied at the next download.
- Added conflict detection for metadata overrides when Bandcamp values
  change, with a warning indicator and Keep my value / Revert to Bandcamp
  value actions.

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
- Collection fetching now persists the purchased collection to the download
  ledger: a first fetch enumerates the whole collection, later fetches stop
  at the first previously known item, and an interrupted fetch stays marked
  incomplete with already-fetched items kept. Collection downloads resolve
  a fresh Bandcamp download link for the exact item (matched by stable
  identifiers, never by title alone) at download time; expired links are
  re-resolved automatically. Signed download links are kept only in memory
  and are never stored or logged.
- The purchased Collection is now a persistent local catalogue: it is
  restored from the ledger at every startup (including artists and
  tracklists) with no network access, supports local text filtering and
  sorting over the whole collection, and marks interrupted enumerations
  as incomplete instead of presenting them as a finished library.
- Crash recovery now restores the full Free List interface state after
  an abnormal exit: hidden-track placeholders, selections and focus,
  expanded/collapsed groups and albums, the active view and settings
  tab, filters, sorting, and scroll positions. The snapshot is updated
  periodically during work, is removed when the Free List becomes
  empty and on confirmed normal exit (settings are saved only after
  the worker confirms shutdown), and a corrupted snapshot is preserved
  for diagnostics instead of being silently discarded. Download jobs
  and partial files remain independent of the snapshot in the ledger.
- Collection view state (active view, filter, sort, scroll position
  and selection) is now stored separately from the crash snapshot, so
  it survives an empty Free List and normal exits while never
  resurrecting an old Free List; the collection itself always comes
  from the local ledger.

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
- Fixed Collection fetching: repeated fetches no longer duplicate rows,
  titles with HTML entities (such as `&`) display correctly, and each
  collection item now carries its real tralbum identity and release link
  when the page exposes them. A valid empty collection is now reported as
  empty instead of a parse failure.
- Fixed multi-track metadata editing: equal values now show their common
  value, all-empty fields stay empty, differing values keep their individual
  values until edited, and the display placeholder can never be saved as a
  metadata value. Clearing is now an explicit action only: confirming an
  empty editor (Enter or focus loss) never clears a value and leaves
  differing per-track values unchanged.
- Bandcamp album and track descriptions are no longer written into
  downloaded files' Comment tags or shown as Comment values; Comment is an
  independent field written only from explicit user edits, and existing
  file comments are preserved. The metadata sidebar now also shows the
  actual tags of reliably identified downloaded files when no override
  exists.
