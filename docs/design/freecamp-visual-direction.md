# Freecamp Visual Direction — Design System Specification

**Date:** 2026-12-22  
**Status:** Draft for review  
**Target:** Balanced density preset (Standard) as reference configuration

---

## 1. Color System

### 1.1 Light Theme Palette

| Token | Hex | RGB | Usage |
|-------|-----|-----|-------|
| `bg_primary` | `#fafafa` | 250,250,250 | Main window background |
| `bg_surface` | `#ffffff` | 255,255,255 | Panel backgrounds, cards |
| `bg_secondary` | `#f5f5f5` | 245,245,245 | Hover rows, alternate surfaces |
| `bg_tertiary` | `#eeeeee` | 238,238,238 | Disabled inputs, subtle backgrounds |
| `border_subtle` | `#e0e0e0` | 224,224,224 | Panel borders, dividers, table grid |
| `border_default` | `#d0d0d0` | 208,208,208 | Input borders, button outlines |
| `border_focus` | `#1976d2` | 25,118,210 | Focus rings, active selection |
| `text_primary` | `#1c1c1c` | 28,28,28 | Main text, headings |
| `text_secondary` | `#5f5f5f` | 95,95,95 | Labels, help text, metadata values |
| `text_muted` | `#9e9e9e` | 158,158,158 | Placeholders, disabled text |
| `text_on_accent` | `#ffffff` | 255,255,255 | Text on accent backgrounds |
| `accent_primary` | `#1976d2` | 25,118,210 | Primary actions, links, active states |
| `accent_hover` | `#1565c0` | 21,101,192 | Hover on accent elements |
| `accent_pressed` | `#0d47a1` | 13,71,161 | Pressed state |
| `success` | `#2e7d32` | 46,125,50 | Completed downloads, success states |
| `success_bg` | `#e8f5e9` | 232,245,233 | Success row backgrounds |
| `warning` | `#ed6c02` | 237,108,2 | Paused, pending states |
| `warning_bg` | `#fff3e0` | 255,243,224 | Warning row backgrounds |
| `error` | `#c62828` | 198,40,40 | Failed downloads, errors |
| `error_bg` | `#fce4ec` | 252,228,236 | Error row backgrounds |
| `speed_ring` | `#1976d2` | 25,118,210 | Speed ring indicator |

### 1.2 Dark Theme Palette

| Token | Hex | RGB | Usage |
|-------|-----|-----|-------|
| `bg_primary` | `#1e1e1e` | 30,30,30 | Main window background |
| `bg_surface` | `#252525` | 37,37,37 | Panel backgrounds, cards |
| `bg_secondary` | `#2d2d2d` | 45,45,45 | Hover rows, alternate surfaces |
| `bg_tertiary` | `#3a3a3a` | 58,58,58 | Disabled inputs, subtle backgrounds |
| `border_subtle` | `#3d3d3d` | 61,61,61 | Panel borders, dividers, table grid |
| `border_default` | `#4a4a4a` | 74,74,74 | Input borders, button outlines |
| `border_focus` | `#64b5f6` | 100,181,246 | Focus rings, active selection |
| `text_primary` | `#e0e0e0` | 224,224,224 | Main text, headings |
| `text_secondary` | `#b0b0b0` | 176,176,176 | Labels, help text, metadata values |
| `text_muted` | `#757575` | 117,117,117 | Placeholders, disabled text |
| `text_on_accent` | `#ffffff` | 255,255,255 | Text on accent backgrounds |
| `accent_primary` | `#64b5f6` | 100,181,246 | Primary actions, links, active states |
| `accent_hover` | `#90caf9` | 144,202,249 | Hover on accent elements |
| `accent_pressed` | `#42a5f5` | 66,165,245 | Pressed state |
| `success` | `#81c784` | 129,199,132 | Completed downloads |
| `success_bg` | `#1b5e20` | 27,94,32 | Success row backgrounds |
| `warning` | `#ffb74d` | 255,183,77 | Paused, pending states |
| `warning_bg` | `#e65100` | 230,81,0 | Warning row backgrounds |
| `error` | `#e57373` | 229,115,115 | Failed downloads |
| `error_bg` | `#b71c1c` | 183,28,28 | Error row backgrounds |
| `speed_ring` | `#64b5f6` | 100,181,246 | Speed ring indicator |

### 1.3 Semantic Color Mapping

| UI State | Light | Dark |
|----------|-------|------|
| Row: Idle | `bg_surface` | `bg_surface` |
| Row: Hover | `bg_secondary` | `bg_secondary` |
| Row: Selected | `accent_primary` 12% opacity | `accent_primary` 15% opacity |
| Row: Downloading | `warning_bg` | `warning_bg` (darker) |
| Row: Completed | `success_bg` | `success_bg` (darker) |
| Row: Failed | `error_bg` | `error_bg` (darker) |
| Row: Paused | `bg_tertiary` | `bg_tertiary` |
| Table header | `bg_primary` | `bg_primary` |
| Table grid lines | `border_subtle` | `border_subtle` |
| Splitter handle | `border_default` | `border_default` |
| Scrollbar thumb | `border_default` | `border_default` |
| Scrollbar track | transparent | transparent |

---

## 2. Typography System

### 2.1 Font Stack

```css
/* Primary: System UI font for native feel */
font-family: 
  "Segoe UI", 
  system-ui, 
  -apple-system, 
  "Helvetica Neue", 
  "Noto Sans", 
  "Liberation Sans", 
  sans-serif;

/* Monospace: For links, logs, code */
font-family-mono:
  "JetBrains Mono",
  "Fira Code",
  "Consolas",
  "Monospace",
  monospace;
```

### 2.2 Type Scale (Logical Points)

| Role | Size | Weight | Line Height | Letter Spacing | Usage |
|------|------|--------|-------------|----------------|-------|
| `heading_xl` | 22 | 600 | 1.3 | -0.02em | Window titles (Settings, About) |
| `heading_lg` | 18 | 600 | 1.35 | -0.01em | Section headings, panel titles |
| `heading_md` | 15 | 600 | 1.4 | 0 | Subsection headings, dialog titles |
| `heading_sm` | 13 | 600 | 1.4 | 0 | Table headers, metadata labels |
| `body_lg` | 14 | 400 | 1.5 | 0 | Primary body text, button labels |
| `body_md` | 13 | 400 | 1.5 | 0 | Secondary text, table cells |
| `body_sm` | 12 | 400 | 1.5 | 0 | Help text, timestamps, status |
| `caption` | 11 | 400 | 1.4 | 0.01em | Muted labels, keyboard hints |
| `mono_md` | 13.5 | 400 | 1.5 | 0 | Links editor, pattern field |
| `mono_sm` | 11.5 | 400 | 1.45 | 0 | Log output, metadata values |

### 2.3 Mapping to Existing Constants

| Current Constant | New Role | Value |
|------------------|----------|-------|
| `FONT_HEADING` (19) | `heading_lg` | 18 → **adjust to 18** |
| `FONT_BODY` (14) | `body_lg` | 14 ✓ |
| `FONT_SECONDARY` (12.5) | `body_sm` | 12 → **adjust to 12** |
| `FONT_TABLE_HEADER` (13) | `heading_sm` | 13 ✓ |
| `FONT_METADATA_LABEL` (13) | `heading_sm` | 13 ✓ |
| `FONT_LOG` (11) | `mono_sm` | 11.5 → **adjust to 11.5** |
| `FONT_MONO` (13.5) | `mono_md` | 13.5 ✓ |

**Action:** Update `theme.rs` constants to match this scale exactly.

---

## 3. Geometry System

### 3.1 Base Unit: 4px Grid

All spacing, padding, heights align to 4px. Compact presets use 2px half-steps.

### 3.2 Window & Layout

| Token | Standard | Compact | UltraCompact | Usage |
|-------|----------|---------|--------------|-------|
| `window_margin` | 24 | 16 | 12 | Outer window padding (all 4 sides) |
| `panel_pad` | 16 | 12 | 8 | Inner panel padding |
| `pane_inset` | 12 | 8 | 4 | Content inset from splitters |
| `splitter_width` | 12 | 10 | 8 | Splitter hit target width |
| `splitter_line` | 1 | 1 | 1 | Visible divider line (always 1px) |
| `sidebar_width` | 280 | 260 | 240 | Left panel default width |
| `right_panel_width` | 320 | 300 | 280 | Right panel default width |
| `bottom_panel_height` | 96 | 88 | 80 | Bottom panel height |

### 3.3 Controls

| Token | Standard | Compact | UltraCompact | Usage |
|-------|----------|---------|--------------|-------|
| `button_height` | 32 | 28 | 24 | Primary/secondary buttons |
| `button_padding_x` | 16 | 12 | 8 | Button horizontal padding |
| `input_height` | 32 | 28 | 24 | Text inputs, search fields |
| `input_padding_x` | 12 | 10 | 8 | Input horizontal padding |
| `checkbox_size` | 16 | 14 | 12 | Checkbox/radio hit target |
| `tab_height` | 36 | 32 | 28 | Tab height in tab bars |
| `tab_padding_x` | 16 | 12 | 8 | Tab horizontal padding |
| `toolbar_height` | 44 | 40 | 36 | Top toolbar height |

### 3.4 Table

| Token | Standard | Compact | UltraCompact | Usage |
|-------|----------|---------|--------------|-------|
| `header_height` | 32 | 28 | 24 | Column header row height |
| `album_row_height` | 32 | 28 | 24 | Album row (expanded) |
| `track_row_height` | 26 | 22 | 19 | Track row |
| `collection_row_height` | 32 | 28 | 24 | Collection album row |
| `group_row_height` | 28 | 24 | 22 | Group header row |
| `row_hover_bg_opacity` | 8% | 8% | 8% | Hover background opacity |
| `row_selected_bg_opacity` | 12% | 12% | 12% | Selected background opacity |

### 3.5 Borders & Radius

| Token | Value | Usage |
|-------|-------|-------|
| `radius_sm` | 4 | Inputs, buttons, small cards |
| `radius_md` | 6 | Panels, dialogs, popovers |
| `radius_lg` | 10 | Large cards, modals |
| `border_width` | 1 | All borders, dividers |
| `focus_ring_width` | 2 | Focus indicators |
| `focus_ring_offset` | 2 | Focus ring offset from element |

### 3.6 Shadows (Elevation)

| Level | Light | Dark | Usage |
|-------|-------|------|-------|
| `elevation_0` | none | none | Flat panels |
| `elevation_1` | `0 1px 3px rgba(0,0,0,0.08)` | `0 1px 3px rgba(0,0,0,0.3)` | Hover cards, tooltips |
| `elevation_2` | `0 4px 12px rgba(0,0,0,0.1)` | `0 4px 12px rgba(0,0,0,0.4)` | Dialogs, dropdowns |
| `elevation_3` | `0 8px 24px rgba(0,0,0,0.12)` | `0 8px 24px rgba(0,0,0,0.5)` | Modal overlays |

---

## 4. Component Specifications

### 4.1 Buttons

| Variant | Background | Border | Text | Icon | States |
|---------|------------|--------|------|------|--------|
| Primary | `accent_primary` | none | `text_on_accent` | Optional | Hover: `accent_hover`, Pressed: `accent_pressed`, Disabled: 40% opacity |
| Secondary | `bg_surface` | `border_default` | `text_primary` | Optional | Hover: `bg_secondary`, Pressed: `bg_tertiary` |
| Ghost | transparent | none | `text_secondary` | Optional | Hover: `bg_tertiary`, Pressed: `bg_tertiary` |
| Destructive | `error` | none | `text_on_accent` | Optional | Hover: darker error, Pressed: darker |
| Toolbar | transparent | none | `text_primary` | Required | Hover: `bg_tertiary` + radius_sm |

**Minimum hit target:** 32×32 (Standard), 28×28 (Compact), 24×24 (UltraCompact)

### 4.2 Inputs

| State | Background | Border | Text | Placeholder |
|-------|------------|--------|------|-------------|
| Default | `bg_surface` | `border_default` | `text_primary` | `text_muted` |
| Hover | `bg_surface` | `border_default` (darker) | `text_primary` | `text_muted` |
| Focus | `bg_surface` | `border_focus` + `focus_ring` | `text_primary` | `text_muted` |
| Filled | `bg_surface` | `border_default` | `text_primary` | — |
| Error | `bg_surface` | `error` | `text_primary` | — |
| Disabled | `bg_tertiary` | `border_subtle` | `text_muted` | `text_muted` |

### 4.3 Table

| Element | Specification |
|---------|---------------|
| Header | `heading_sm`, `text_secondary`, `bg_primary`, bottom border `border_subtle` 1px |
| Header (sortable) | Same + sort triangle `accent_primary` at reserved zone right |
| Header (active sort) | Same + triangle filled `accent_primary` |
| Row (even) | `bg_surface`, grid `border_subtle` 1px horizontal only |
| Row (odd) | `bg_secondary` 50% opacity, same grid |
| Row hover | `row_hover_bg_opacity` overlay |
| Row selected | `row_selected_bg_opacity` overlay + left accent bar 3px |
| Row downloading | `warning_bg` tint (light) / `warning_bg` darker (dark) |
| Row completed | `success_bg` tint / darker |
| Row failed | `error_bg` tint / darker |
| Cell padding | 12px horizontal (Standard), 8px (Compact), 6px (UltraCompact) |
| Vertical alignment | Center for all cells |
| Checkbox column | 36px fixed, centered checkbox |
| Resize handle | 10px hit zone (Standard), 8px (Compact), centered 1px line |

### 4.4 Tabs

| Variant | Specification |
|---------|---------------|
| Top tabs (Queue/Collection) | `tab_height`, `body_lg`, bottom border 2px `accent_primary` when active, `border_subtle` when inactive |
| Side tabs (Settings) | Full height, `body_lg`, left border 3px `accent_primary` when active |
| Detail tabs (Metadata/Tracks/Log) | `tab_height` 32px, `body_md`, bottom border 2px |

### 4.5 Splitters

| Element | Specification |
|---------|---------------|
| Hit zone | `splitter_width` (12/10/8) |
| Visible line | 1px `border_default`, centered in hit zone |
| Hover | Line becomes `accent_primary`, cursor `col-resize` / `row-resize` |
| Dragging | Line `accent_primary` 2px, live preview of pane sizes |
| Double-click | Reset to default proportion |

### 4.6 Speed Ring (Distinctive Element)

| Property | Value |
|----------|-------|
| Size | 48×48 (Standard), 44×44 (Compact), 40×40 (UltraCompact) |
| Stroke width | 4px (Standard), 3px (Compact), 3px (UltraCompact) |
| Track color | `border_subtle` |
| Progress color | `speed_ring` |
| Center text | `mono_md`, `text_primary`, formatted speed (KiB/s, MiB/s) |
| Idle state | 0% progress, "0 B/s" in `text_muted` |
| Animation | Smooth stroke-dashoffset transition (200ms ease-out) |

### 4.7 Panels

| Panel | Background | Border | Padding | Radius |
|-------|------------|--------|---------|--------|
| Left (Links/Log) | `bg_surface` | Right `border_subtle` | `panel_pad` | 0 |
| Centre (Table) | `bg_primary` | None | `window_margin` outer, `pane_inset` from splitters | 0 |
| Right (Metadata) | `bg_surface` | Left `border_subtle` | `panel_pad` | 0 |
| Bottom | `bg_surface` | Top `border_subtle` | `panel_pad` horizontal, 8px vertical | 0 |
| Dialogs | `bg_surface` | `border_default` | `panel_pad` | `radius_md` |

### 4.8 Empty States

| Context | Illustration | Title | Description | Action |
|---------|--------------|-------|-------------|--------|
| Queue empty | Inbox icon | "No downloads yet" | "Add Bandcamp album or track URLs to start downloading" | "Fetch Links" button |
| Collection empty | Music note icon | "Collection empty" | "Configure your Bandcamp credentials in Settings, then fetch your collection" | "Open Settings" button |
| No selection | — | "Select an item" | "Choose an album or track from the list to see details" | — |
| Search no results | Search icon | "No matches" | "Try different keywords or clear the filter" | — |

---

## 5. Density Presets — Balanced (Standard) Reference

The **Standard** preset is the design reference. Compact and UltraCompact derive by scaling.

### 5.1 Standard (Reference)

- Comfortable for 100% DPI, 1920×1080+
- All text at defined type scale
- Generous hit targets (32px minimum)
- Clear visual separation

### 5.2 Compact

- 25% spacing reduction
- Text sizes unchanged (readability preserved)
- Hit targets 28px minimum
- For laptop screens, dense workflows

### 5.3 UltraCompact

- 50% spacing reduction from Standard
- Text sizes unchanged
- Hit targets 24px minimum (accessibility floor)
- For small windows, high-density monitoring

---

## 6. Layout Specifications

### 6.1 Main Window (1280×800 minimum)

```
┌─────────────────────────────────────────────────────────────────┐
│ Window titlebar (native)                                        │
├─────────────────────────────────────────────────────────────────┤
│ Toolbar (44px)                                                  │
│ [Fetch Links] [Queue ▼] [Collection] [Search...]        [⚙] [?] │
├──────────┬───────────────────────────────────────┬──────────────┤
│          │                                       │              │
│  Left    │            Centre                     │   Right      │
│  Panel   │            Table                      │   Panel      │
│ (280px)  │  [☐] Year Artist Album Title Time     │  (320px)     │
│          │   Audio Format                        │              │
│  Links   │                                       │  Metadata /  │
│  Log     │                                       │  Tracks /    │
│          │                                       │  Log         │
│          │                                       │              │
├──────────┴───────────────────────────────────────┴──────────────┤
│ Bottom Panel (96px)                                             │
│ [Path: /home/user/Music    Pattern: %artist%/%album%/%title%]  │
│ [Speed Ring: 2.4 MiB/s]  [Active: 3  Completed: 12  Failed: 1] │
└─────────────────────────────────────────────────────────────────┘
```

### 6.2 Settings Dialog (720×560 minimum)

```
┌────────────────────────────────────────────────────────────┐
│ Settings                                    [×] _ □ [×]    │
├─────────────────┬──────────────────────────────────────────┤
│                 │                                          │
│  ▸ Appearance   │  Appearance Settings                     │
│  ▸ Downloads    │  ┌────────────────────────────────────┐  │
│  ▸ Artwork      │  │ Theme: [System ▼]                  │  │
│  ▸ Free Dl      │  │ Density: [Standard ▼]              │  │
│  ▸ Config       │  │ Language: [English ▼]              │  │
│                 │  └────────────────────────────────────┘  │
│  ─────────────  │                                          │
│  🔍 Search...   │  [Scrollable content area]               │
│                 │                                          │
└─────────────────┴──────────────────────────────────────────┘
```

### 6.3 About Dialog (480×400 fixed)

```
┌────────────────────────────────────────┐
│ About Freecamp                    [×]  │
├────────────────────────────────────────┤
│                                        │
│      [Logo SVG — 120×120, contained]   │
│                                        │
│      Freecamp v0.3.1                   │
│      Bandcamp Collection Downloader    │
│                                        │
│      ┌──────────────────────────────┐  │
│      │ Concept & Management         │  │
│      │   Peter Sølvert              │  │
│      │                              │  │
│      │ GUI Redesign                 │  │
│      │   Muse Ember 1.1 (Meta)      │  │
│      │                              │  │
│      │ Original CAPTCHA Idea        │  │
│      │   Gemini (Google)            │  │
│      └──────────────────────────────┘  │
│                                        │
│      MIT License — github.com/...      │
│                                        │
└────────────────────────────────────────┘
```

---

## 7. Motion & Interaction

| Interaction | Duration | Easing | Notes |
|-------------|----------|--------|-------|
| Hover (buttons, rows) | 120ms | ease-out | Subtle background change |
| Press (buttons) | 80ms | ease-out | Scale 0.98 or background darken |
| Focus ring | 100ms | ease-out | Fade in |
| Row expand/collapse | 200ms | ease-in-out | Height + opacity |
| Splitter drag | 0ms | — | Live resize |
| Tab switch | 150ms | ease-out | Cross-fade content |
| Speed ring update | 200ms | ease-out | Stroke animation |
| Dialog open/close | 150ms | ease-out | Scale + fade |
| Tooltip show/hide | 200ms / 100ms | ease-out | Delay show 500ms |

**Reduced motion:** Respect `prefers-reduced-motion` — disable all animations, use instant transitions.

---

## 8. Accessibility

| Requirement | Implementation |
|-------------|----------------|
| Contrast ratio | 4.5:1 minimum for text, 3:1 for UI elements |
| Focus indicators | 2px `border_focus` ring, offset 2px, never removed |
| Keyboard navigation | Tab order logical, arrows in tables, Enter/Space activate |
| Screen readers | Proper ARIA roles via egui (labels, buttons, tablist, tree) |
| High contrast mode | Detect OS setting, increase contrast tokens |
| Reduced motion | Detect OS setting, disable animations |
| Text scaling | Respect OS DPI/text scaling; tokens in logical points |

---

## 9. Implementation Mapping

| Design Token | Current Code Location | Action |
|--------------|----------------------|--------|
| Colors | `theme.rs` `theme_color()`, `theme_is_dark()` | Extend with full palette |
| Typography | `theme.rs` `FONT_*` constants | Update to match §2.2 |
| Geometry | `theme.rs` `UiTokens` | Update to match §3 |
| Components | `widgets.rs`, `panels.rs`, `table.rs`, `dialogs.rs` | Refactor to use tokens |
| Density | `config.rs` `Density` enum | Already implemented |

---

## 10. Open Decisions Requiring Approval

1. **Accent color** — Current `#1976d2` (Material Blue). Alternative: Bandcamp teal `#639aa6` or custom?
2. **Speed ring as brand element** — Keep distinctive? Simplify to progress bar?
3. **Left panel: Links + Log** — Keep combined? Separate tabs?
4. **Collection view** — Table only? Add artwork grid mode?
5. **Dark theme default** — System / Dark / Light? Current: System.
6. **Window margin 24px** — Feels large on small screens? Reduce to 16px default?

---

## 11. Next Step

Build isolated egui prototype implementing this design system. See `docs/design/freecamp-prototype-review.md` for prototype plan.