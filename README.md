<div align="center">

# Freecamp

<img src="assets/icons/freecamp_logo.svg" alt="Freecamp logo" width="120">

**A fast, compact, cross-platform Bandcamp downloader written in pure Rust.**

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
![Version](https://img.shields.io/badge/version-0.3.1.46-green.svg)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey.svg)](#)

Freecamp downloads albums, tracks and purchased collection items from Bandcamp —
128 kbps streams, original-quality artwork and free (name-your-price) FLAC —
with a clean, modern interface, a powerful download manager, full tagging, and
a scriptable CLI for agents and automation.

</div>

---

## Features

- **Albums, tracks and whole discographies** — paste release links or an
  artist's `/music` page; Freecamp discovers everything and lets you pick.
- **Collection downloads** — log in with your Bandcamp username/email and
  password right in Freecamp (invisible CAPTCHA in your browser and
  email-link confirmation are supported), or paste the identity cookie
  manually; then list purchased albums/tracks, select items and download
  them with stop/resume.
- **Smart release list** — per-track and per-album indicators for *own cover*,
  *extended artwork*, *own description*, *free download* and *Creative Commons*
  licence. Unavailable tracks get a disabled checkbox.
- **Original-quality artwork** — covers are saved in their true format,
  detected by file signature (not by a guessed `.jpg` extension). Album covers,
  per-track covers and all extra artwork from the release page.
- **`info.txt`** — the full release and per-track description, on demand.
- **Free FLAC downloads** — name-your-price releases in FLAC (and other
  formats) via disposable mailboxes, with **multiple providers**, availability
  checks, and **per-track, multi-threaded** downloads.
- **Resumable, multi-connection download manager** — several files and several
  sectors per file, with pause/resume that remembers where it stopped.
- **foobar2000 title formatting** — full pattern syntax for save paths.
- **Full tagging** — ID3, Vorbis Comments and more, built on `lofty`, with an
  editable, foobar2000-style tag panel and custom `%tag%` fields.
- **Themes & skins** — light/dark/system, custom palettes, configurable
  segmented progress bars.
- **Portable by default** — settings live in the `data/` folder next to the
  executable; opt into
  AppData/`~/.config`/registry from Settings.
- **Lua localisation** — translation catalogs in `i18n/<lang>.lua`
  (Russian `i18n/ru.lua` included), with English fallback.
- **Lucide icons** — clean SVG icons rendered directly in the GUI.
- **CLI for agents** — every operation is scriptable with `--json` output.
- **Interactive CAPTCHA sessions** — an original implementation using a
  local TLS-intercepting proxy, a disposable browser profile with temporary CA
  trust, and the installed browser. No extension, WebDriver/Selenium, browser
  account, or permanent profile change is required; the proxy, profile, CA and
  browser process are created and cleaned up automatically.

## Status

Freecamp is under active development. Pushing a matching version tag
(`v<VERSION>`) starts the GitHub Actions Release Builder, which validates the
release metadata, builds the supported native packages and publishes them to
[GitHub Releases](https://github.com/usc-projects/freecamp/releases). See
[`CHANGELOG.md`](CHANGELOG.md) for user-visible changes.

## Installation

Prebuilt packages are published to [GitHub Releases](https://github.com/usc-projects/freecamp/releases) for these native targets:

| Platform | Architecture | Package |
|---|---|---|
| Windows | x64 | `freecamp-v<version>-win-x64.zip` |
| Windows | ARM64 | `freecamp-v<version>-win-arm64.zip` |
| Linux | x64 (glibc 2.35) | `freecamp-v<version>-linux-x64.tar.gz` |
| macOS | x64 (Intel) | `freecamp-v<version>-mac-x64.tar.gz` |
| macOS | ARM64 (Apple Silicon) | `freecamp-v<version>-mac-arm64.tar.gz` |

Replace `<version>` with the four-component release version, without the
leading `v`. Linux and macOS packages are `.tar.gz` archives; Windows packages
are `.zip` archives.
### Linux compatibility

The prebuilt Linux x86_64 binaries are compiled inside Ubuntu 22.04, using glibc 2.35 as the compatibility baseline. The CI checks the maximum glibc symbol version required by both executables.

These are glibc-based binaries. Alpine Linux and other musl-based systems are not covered by this package; they need a musl-specific build or a build from source. The GUI also needs the normal desktop runtime libraries for X11/Wayland and OpenGL. The CLI does not require the GUI desktop stack.

From source (requires a recent Rust toolchain):

```sh
git clone https://github.com/usc-projects/freecamp.git
cd freecamp
cargo build --release --workspace
# binaries: target/release/freecamp (GUI), target/release/freecamp-cli (CLI)
```

## Usage

### GUI

```sh
freecamp
```

### CLI

```sh
freecamp-cli fetch <url>...          # discover releases
freecamp-cli download <url>...       # download them
freecamp-cli --json fetch <url>      # machine-readable output
```

## Documentation

- **[Concept & architecture (Русский)](docs/README.md)** — full conceptual
  documentation, kept in sync with the code.
- **[Bandcamp protocol (Русский)](docs/protocol/bandcamp-protocol.md)** — the
  unofficial protocol, documented in detail.
- **[Agent guide](AGENTS.md)** — how agents should work in this repository.
- **[Contributing](CONTRIBUTING.md)**.

## License

Freecamp is free software, licensed under the **GNU General Public License v3.0
or later**. See [`LICENSE`](LICENSE).

## Authors

- **Concept and management** — Peter Sølvert.
- **Initial architecture coding** — ERNIE-5.5-Flash (Baidu).
- **Comprehensive GUI overhaul** — Tinsel Alpha (Stealth), Particle-1 (Particle AI).
- **Total conceptual rework** — Muse Ember 1.1 (Meta).
- **CI and release pipeline restoration, lockfile and contribution-policy fixes** — GPT-6 (OpenAI).
- **Original idea of MITM-proxy CAPTCHA-session** — Gemini (Google).
- **GUI redesign implementation** — Muse Ember 1.1 Free (OpenCode).

## Icons

Interface icons are from [Lucide](https://lucide.dev), licensed under the ISC
License.

The Freecamp logo is licensed under the [Creative Commons Attribution 4.0
International License (CC BY 4.0)](https://creativecommons.org/licenses/by/4.0/).

Logo attribution: concept — Ideogram; sketch-to-SVG conversion — ChatGPT;
final design and execution — Peter Sølvert, Inkscape. See
[`assets/icons/README.md`](assets/icons/README.md).

## Legal and responsible use

Freecamp is intended **only** for content that the user is allowed to access:

- publicly available Bandcamp preview streams that Bandcamp serves openly and
  does not restrict;
- releases that the artist or label officially provides for free;
- releases that the user has legally purchased and that are present in the
  user's own collection.

Freecamp does **not** provide access to paid content, does **not** circumvent
DRM or other access-control mechanisms, and does **not** use anything beyond
Bandcamp's public user interface and the user's own account.

Any use of Freecamp for unlawful, infringing or otherwise unauthorised purposes
is condemned by the authors. The authors cannot take responsibility for such
use.

## Trademarks

Bandcamp is a trademark of its respective owner. Freecamp is an independent
project and is not affiliated with or endorsed by Bandcamp.
