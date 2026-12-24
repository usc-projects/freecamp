# Freecamp Design Prototype — Review Package

**Date:** 2026-12-22  
**Prototype:** `crates/gui/examples/design_prototype.rs`  
**Status:** Compiles successfully (warnings only)  
**Note:** Screenshots not captured — headless environment, no display server available

---

## Prototype Overview

Isolated egui/eframe 0.38 prototype demonstrating the complete Freecamp design system across all required screens:

- **Main / Queue** — Toolbar, three-pane layout, download table, right detail panel, bottom status panel
- **Collection** — Same layout with collection table, artwork placeholders
- **Settings** — Sidebar navigation, search, 5 categories with real controls
- **About** — Logo, version, credits hierarchy, license footer
- **Selected-item details** — Metadata, tracks, download progress in right panel

---

## Design System Implemented

### Colors (Light Theme)
| Token | Value | Usage |
|-------|-------|-------|
| `bg_primary` | `#fafafa` | Window background |
| `bg_surface` | `#ffffff` | Panel backgrounds |
| `bg_secondary` | `#f5f5f5` | Hover rows |
| `border_subtle` | `#e0e0e0` | Dividers, table grid |
| `border_default` | `#d0d0d0` | Input borders |
| `border_focus` | `#1976d2` | Focus rings |
| `text_primary` | `#1c1c1c` | Main text |
| `text_secondary` | `#5f5f5f` | Labels, help |
| `text_muted` | `#9e9e9e` | Placeholders |
| `accent_primary` | `#1976d2` | Primary actions, selection |
| `success` | `#2e7d32` | Completed |
| `warning` | `#ed6c02` | Downloading |
| `error` | `#c62828` | Failed |

### Typography
| Role | Size | Weight | Usage |
|------|------|--------|-------|
| `heading_xl` | 22 | 600 | Dialog titles |
| `heading_lg` | 18 | 600 | Section headings |
| `heading_md` | 15 | 600 | Subsections |
| `heading_sm` | 13 | 600 | Table headers, metadata labels |
| `body_lg` | 14 | 400 | Primary body, buttons |
| `body_md` | 13 | 400 | Table cells |
| `body_sm` | 12 | 400 | Help text |
| `caption` | 11 | 400 | Muted labels |
| `mono_md` | 13.5 | 400 | Links, patterns |
| `mono_sm` | 11.5 | 400 | Log output |

### Geometry (Standard Density)
| Token | Value | Usage |
|-------|-------|-------|
| `window_margin` | 24 | Outer window padding |
| `panel_pad` | 16 | Inner panel padding |
| `pane_inset` | 12 | Content from splitters |
| `splitter_width` | 12 | Splitter hit target |
| `sidebar_width` | 280 | Left panel default |
| `right_panel_width` | 320 | Right panel default |
| `bottom_panel_height` | 96 | Bottom panel |
| `toolbar_height` | 44 | Top toolbar |
| `button_height` | 32 | Buttons |
| `input_height` | 32 | Text inputs |
| `header_height` | 32 | Table headers |
| `album_row_height` | 32 | Album rows |
| `track_row_height` | 26 | Track rows |
| `speed_ring_size` | 48 | Speed indicator |

### Density Presets
- **Standard** (reference): Full comfort, 32px hit targets
- **Compact**: 25% spacing reduction, 28px hit targets
- **UltraCompact**: 50% spacing reduction, 24px hit targets (accessibility floor)

Text sizes remain constant across densities for readability.

---

## Screens Implemented

### A. Main / Queue (`Screen::MainQueue`)
- **Toolbar**: Fetch Links (primary), Queue/Collection tabs, search, theme toggle, Settings/About buttons
- **Left Panel**: Links editor (multiline, monospace), Log (scrollable, monospace)
- **Centre Table**: 8 columns (Checkbox, Year, Artist, Album, Title, Time, Audio, Format) with expansion, row selection, download state colors
- **Right Panel**: Tabs (Metadata/Tracks/Log), artwork placeholder, metadata grid, download progress bar
- **Bottom Panel**: Path/Pattern inputs (compact), Speed Ring (48px, animated), Stats (Active/Completed/Failed)

### B. Collection (`Screen::Collection`)
- Same three-pane layout
- Collection table: 7 columns (Checkbox, Year, Artist, Album, Tracks, Format, Audio)
- Right panel shows artwork + metadata for selected album
- Empty state with "Open Settings" action

### C. Settings (`Screen::Settings`)
- **Sidebar**: 5 categories (Appearance, Downloads, Artwork, Free downloads, Configuration) + Search
- **Appearance**: Theme (Light/Dark/System), Density (Standard/Compact/UltraCompact), Language
- **Downloads**: Path + Browse, Naming Pattern, Concurrent downloads, Speed limit
- **Artwork**: Embed artwork, Size (300/600/1200/Original), Save files
- **Free downloads**: Allow free, Quality selector
- **Configuration**: Portable mode, Log level, Experimental features, Analytics

### D. About (`Screen::About`)
- Fixed 480×400 dialog
- Logo (120×120, contained in rounded rect)
- Version + tagline
- Credits hierarchy: Role (secondary) → Name (primary)
- MIT License + GitHub link footer
- Close button

### E. Selected-Item Details
- Right panel shows context-appropriate detail view
- Queue selection: Metadata grid, Tracks tab, Download progress
- Collection selection: Artwork, metadata grid
- No selection: Empty state with "Select an item" prompt

---

## Component Behaviors Demonstrated

| Component | Behavior |
|-----------|----------|
| **Buttons** | Primary/Secondary/Ghost variants, hover/pressed/disabled states, 32px min height |
| **Inputs** | Focus ring (2px accent), hover border, error state, monospace for pattern |
| **Table** | Resizable columns, stripe rows, hover/select/download state colors, expand/collapse |
| **Tabs** | Top tabs (Queue/Collection), Detail tabs (Metadata/Tracks/Log), active indicator |
| **Splitters** | 12px hit zone, 1px visible line, hover accent color |
| **Speed Ring** | Animated stroke, center speed text, idle=0 B/s muted |
| **Checkbox** | Tri-state (unchecked/partial/checked), 16px hit target |
| **Empty States** | Illustration + title + description + action button |

---

## Reference Decisions Applied

| Reference | Pattern Adopted |
|-----------|-----------------|
| Motrix | Three-pane layout, top toolbar, tabbed views, right detail panel |
| qBittorrent | Dense table, column persistence, bottom tabbed panel, semantic status colors |
| MusicBee | Artwork display, metadata grouping, typography hierarchy |
| FDM | Category sidebar (adapted to Queue/Collection), detail panel tabs |

---

## Known Limitations (Prototype)

1. **No real backend** — Sample data only, no network/database
2. **No persistence** — Settings changes not saved
3. **Static artwork** — Colored rectangles instead of real covers
4. **Speed ring progress** — Hardcoded 45% for downloading items
5. **No keyboard navigation** — Mouse-only in prototype
6. **Single theme in code** — Light theme implemented; dark theme tokens defined but not switchable at runtime in prototype
7. **Headless environment** — Screenshots not captured (no X11/Wayland)

---

## Open Decisions Requiring Approval

1. **Accent color** — Currently Material Blue `#1976d2`. Alternative: Bandcamp teal `#639aa6`?
2. **Speed ring** — Keep as distinctive brand element? Or simplify to progress bar?
3. **Left panel** — Keep Links + Log combined? Separate into tabs?
4. **Collection view** — Table only? Add artwork grid mode as alternative?
5. **Window margin** — 24px feels large on small screens. Reduce to 16px default?
6. **Dark theme default** — System / Dark / Light?

---

## Files

| File | Purpose |
|------|---------|
| `docs/design/freecamp-reference-research.md` | Reference app analysis |
| `docs/design/freecamp-visual-direction.md` | Full design system specification |
| `docs/design/freecamp-prototype-review.md` | This document |
| `crates/gui/examples/design_prototype.rs` | Working egui prototype (compile: `cargo run --example design_prototype`) |

---

## Next Steps (After Approval)

1. **Integrate design system** into production `theme.rs`, `widgets.rs`, `panels.rs`, `table.rs`
2. **Update production GUI** (`main.rs`, `dialogs.rs`) to use new tokens
3. **Implement artwork loading** for Collection view
4. **Add keyboard navigation** and accessibility
4. **Windows visual acceptance** per `gui-acceptance-corrections.md` Block 8
5. **Capture screenshots** at 1280×800, 1440×900, 1920×1080

---

## Build & Run

```bash
cd /home/ubuntu/projects/freecamp
cargo run --example design_prototype
```

**Requirements:** Rust 1.100+, egui 0.38, display server (X11/Wayland)

---

**Status:** Awaiting user visual review and approval. Do not proceed to production implementation until explicitly approved.