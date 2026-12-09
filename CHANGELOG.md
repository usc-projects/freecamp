# Changelog

All notable changes to Freecamp are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/), and Freecamp adheres to its
`MAJOR.MINOR.REVISION.BUILD` versioning (see `docs/concept`).

## [Unreleased]

### Changed
- Comprehensive main-window overhaul: thin theme-aware pane/column splitters
  with 1:1 pointer tracking and double-click reset, reserved solid scrollbars,
  fixed-height non-wrapping link editor with independent scrolling, selectable
  log with break-anywhere URLs and `Clear`, release groups based on the source
  Bandcamp page with release de-duplication, shared column widths, full-row
  selection highlighting, synchronized album/track checkboxes, track duration
  and width-aware track numbers.
- Release list sorting controls (Date/Artist/Album with active state and
  direction), Ctrl/Shift multi-selection with configurable Add/Invert range
  mode (default Invert), and cover/metadata panels driven by the current
  selection.
- Metadata panel rebuilt as a bordered foobar2000-style table with an
  `Add field` / `Remove field` / `Default` context menu, and the bottom bar
  reflowed so all Path/Pattern/Download/Settings/About controls remain visible.
- Pattern help is now a full structured reference (tags, functions, date
  formatting, missing values, foobar2000 note) shown after 500 ms; Path and
  Pattern gain a `Default` context action.
- Main-window maximized state and safe on-screen position are restored on the
  next launch; link/log ratio and column widths persist.

### Fixed
- Main GUI layout accounts for egui's horizontal item spacing; expanded-track rows use no extra vertical gap so their content fits the calculated row height.
- Right-hand splitter direction and the link/log splitter's accelerated motion.
- Duplicate releases from repeated or equivalent Bandcamp URLs, and stale
  automatic cover selection unrelated to the current selection.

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
- Collection: fetch the owner download links from the public fan page
  (`bandcamp.com/<username>`), not `/account`; decode `&amp;` in download
  hrefs. Verified live: 5 items, FLAC URL resolves (HTTP 200).
- GUI collection fetch: identity-only purchased items, checkboxes and
  download-selected with stop/resume; identity can be saved encrypted from
  Settings.
- Windows executables embed `freecamp_logo.ico` via `winresource` (Explorer,
  taskbar and file properties); the SVG is used for the in-app window icon.
- GUI: draggable links/log splitter with double-click reset; expanded tracks restored.
- Native Settings/About viewports (separate OS windows with grab), custom
  30/40/30 main splitters with drag, double-click reset and persisted ratios,
  full-width expanded track rows via heterogeneous_rows, persisted column widths.
- GUI: resizable data-sheet columns (egui_extras), clipboard Paste action.
- GUI data-sheet releases (sort/group/focus/tri-state), modal grab,
  fixed settings/about, text context menus, free HTML fallback.
- GUI: restore maximized, 1px borders, scrollable links, framed log with
  context menu, full-width bottom bar, auto cover request.
- Hidden tracks: numbering gaps insert non-selectable Hidden Track / Hidden Artist
  placeholders and an eye-off album icon; Windows exe FileVersion metadata set.
- Revert track numbering to `track_num` (hidden bonus tracks are real);
  do not overwrite normal window geometry while maximized; mail providers
  are fixed checkboxes (Guerrilla Mail, Mail.tm, 1SecMail).
- Core: fix free lossless downloads, standalone track covers/info/tags,
  `%date%` patterns and fallbacks, Windows filename sanitisation, track
  numbering/availability, release-date display, HTTP retries.
- GUI quick fixes: v-prefixed version, multiline links, Browse, no section
  headings, pattern tooltip, visible field borders, metadata custom-field
  persistence.
- Metadata sheet: two columns, Edit fields... menu, add/remove/reorder,
  Enter/blur save, Esc revert, Shift+Enter newline, multiline Comment with
  scroll, <multiple values> for multi-selection.
- GUI polish batch 2: top-level Settings with left tabs, Apply/Defaults,
  fixed size; About top-level with centred logo; theme presets; 25/50/25
  panels; direct signed download URLs without identity; default Downloads path.
- GUI polish batch: no console on Windows, title bar version, .ico window
  icon, config.json (sorted, tab-indented), window geometry persistence,
  links field with Bandcamp filtering, 10px padding, centred cover with
  context menu, larger controls, text sanitisation.
- App logo: window icon and About-dialog logo from `assets/icons/freecamp_logo.svg`
  (CC-BY 4.0; attribution in `assets/icons/README.md`).
- GUI icons: Lucide static SVG icons rendered with `usvg`/`resvg`
  (folder, add/remove, cover, expand, free/cover markers).
- Lua localisation: `i18n/<lang>.lua` catalogs loaded with `mlua`
  (vendored Lua 5.4), English fallback, language selector in Settings;
  `i18n/ru.lua` included.
- GUI theme/skin editor: palette colour pickers (background, surface, text,
  accent, progress, progress alt), progress gradient/preset, reset; palette is
  applied to egui visuals and progress bars.
- GUI settings dialog: theme, cover size, download path/pattern and engine
  tuning, artwork (including PNG alpha stripping), free-download providers, and
  portable/user/registry config location with Save/Reload.
- **Interactive CAPTCHA sessions** — original implementation using a local
  TLS-intercepting proxy, a disposable browser profile with temporary CA trust,
  and the installed browser (no extension, WebDriver/Selenium, browser account
  or permanent profile change). The local MITM interception concept was
  suggested by Gemini.
- Russian concept + protocol documentation; GitHub + GitLab CI and release
  workflows.
- 43 unit tests; `cargo fmt`, `clippy -D warnings`, `build -D warnings` green.
- Download pipeline (orchestrator): fetch/parse → resolve (free flow or 128k
  stream) → multi-connection resumable download → ZIP unpack → tag → `info.txt`
  → signature-typed artwork, with per-track/per-album concurrency, cooperative
  cancellation and persisted resume state.
- Mail providers now read full message bodies; free flow fixed to POST the
  host-root `/email_download`; album free detection reads the offer from
  `albumRelease[]` (price 0.0).
- Artwork URL format corrected to `img/a{art_id}_{size}.jpg` (unpadded id).
- CLI `download` now performs real end-to-end downloads (verified: a free album
  → 10 tagged MP3s + 3000×3000 cover + info.txt).
- Per-track free downloads: tracks with `has_free_download` are fetched from
  their own page (`title_link`) and downloaded at original quality (FLAC) via the
  direct `freeDownloadPage`; 128k fallback on failure. Verified: a paid album
  whose tracks are individually free → 16 FLAC tracks + cover + info.txt.
- Download engine tolerates endpoints that reject HEAD/Range (405) by falling back
  to a single streaming GET; non-ZIP free downloads are renamed by audio
  signature (FLAC/WAV/AIFF/MP3).
- `SharedMailbox` reuses one disposable mailbox across a run (providers with
  lifetime-extending APIs preferred over GuerillaMail-only).
- Artwork: full Bandcamp size-suffix table documented/implemented (profile `_21`,
  top bar `_100`, og:image `_5`, etc.); official upload formats are jpg/gif/png.
- Authors: concept Peter Sørlvert; code Baidu ERNIE-5.5-Flash.
- Auth: **identity-only** (empirically the only required cookie for collection
  access). No cookies.txt is copied; the identity value is kept in an encrypted
  store (`auth.dat`, AES-256-GCM). Best-effort credential `login()` (Bandcamp
  often captcha-challenges automated logins).
- Collection download: `resolve_collection_download_url()` parses the download
  page's `pagedata` (`digital_items[].downloads`, all formats incl. FLAC) — the
  `from=collection` page needs no "preparing" step. Verified end-to-end with
  identity-only (FLAC ZIP, 206).
- GUI (egui) foundation with strict GUI/worker thread separation: links list +
  Fetch, smart release list (checkboxes, FREE/own-cover icons, filter,
  select all/none, progress bars), async cover preview (200/250/300 px),
  tag panel, bottom bar (Path/Pattern/Download·Stop/Settings/About),
  dark/light theme. Worker owns a tokio runtime; all I/O off the UI thread.
- Artwork option: strip PNG alpha channel (`png_strip_alpha`, default off) with a
  configurable background colour; cover URL may omit the extension entirely
  (`xxx_0` == `xxx_0.ext`).

### Changed
- (none yet)

### Fixed
- Firefox captcha: write the NSS `cert9.db` trust database directly (full
  `nssPublic` schema, certificate + trust objects, SHA-256 hash) before the
  browser starts; Firefox creates its own valid `key4.db`. Fixes
  `SEC_ERROR_UNKNOWN_CA` / "potential security issue" on the local MITM
  certificate and the Firefox profile exit caused by a minimal key4.db.