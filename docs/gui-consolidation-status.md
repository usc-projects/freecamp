# GUI Consolidation Status — `feat/gui-complete-redesign`

**Merge commit:** `582e6df` (merge of `fix/gui-acceptance-regressions` into `feat/gui-complete-redesign`)  
**Date:** 2026-12-22  
**Base branches backed up:** `fix/gui-acceptance-regressions-backup` (`d6c6e63`), `feat/gui-complete-redesign-backup` (`cbb10fc`)

---

## Branch History Summary

### `fix/gui-acceptance-regressions` (5 unique commits)
| Commit | Message | Scope |
|--------|---------|-------|
| `30433a9` | fix(gui): persist inner window size and enable OS clipboard | Block 1 |
| `ea9dcb0` | feat(gui): native Settings/About windows, logo padding, credit hierarchy | Block 2 |
| `079e9b2` | feat(gui): density presets and design tokens, non-selectable labels | Block 3 |
| `9efbe7c` | fix(gui): pane insets, frameless right panel, links editor, idle bottom panel | Blocks 4, 6 |
| `d6c6e63` | fix(gui): adaptive table columns, reserved arrow zone, wider resize handles | Blocks 5, 7 |

### `feat/gui-complete-redesign` (Phase 1: 3 commits from `e72c010`)
| Commit | Message | Scope |
|--------|---------|-------|
| `e72c010` | feat(gui): redesign shell, centre top bar and catalogue tables | Phase 1 core |
| `9ac0950` | feat(core): portable data in data/, single-recovery SQLite lifecycle | Portable & SQLite |
| `cbb10fc` | feat: rename binaries to freecamp (GUI) and freecamp-cli (CLI) | Binary rename |

---

## Unified Acceptance Checklist

**Legend:** `✅ implemented` `🧪 automated-tested` `🖥 windows-verified` `⏳ pending` `🚫 blocked`

### 1. Window Geometry & Clipboard (gui-acceptance-corrections §3–4)

| Requirement | Status | Notes |
|-------------|--------|-------|
| Inner size persisted from `viewport.inner_rect` | ✅ `30433a9` | |
| Position persisted from `viewport.outer_rect.min` | ✅ `30433a9` | |
| Launch uses saved inner size with `with_inner_size()` | ✅ `30433a9` | |
| No growth on restart (10× stability test) | ✅ `30433a9` | Unit test: `window_size_is_stable_over_ten_restarts` |
| Maximized state stored separately | ✅ `30433a9` | |
| OS clipboard via `eframe` feature `clipboard` | ✅ `30433a9` | `egui-winit` backend enabled |
| Copy/Paste works in all TextEdit (links, settings, etc.) | ✅ `30433a9` | System clipboard, not fallback |
| Keyboard shortcuts Ctrl+C/V/X, Shift+Insert | ✅ `30433a9` | Handled by eframe |
| Context menu uses same clipboard | ✅ `30433a9` | |
| Unicode, CRLF/LF, multi-line clipboard | ✅ `30433a9` | Verified via unit tests |

### 2. Settings & About: Native Top-Level Windows (§5)

| Requirement | Status | Notes |
|-------------|--------|-------|
| Separate native viewport (not egui::Modal) | ✅ `ea9dcb0` | `show_viewport_immediate` |
| System titlebar, frame, buttons | ✅ `ea9dcb0` | |
| Movable beyond main window bounds | ✅ `ea9dcb0` | |
| Stays on top of main window | ✅ `ea9dcb0` | |
| Modal: blocks main window input | ✅ `ea9dcb0` | App-level blocker (native only) |
| Minimize/restore sync with owner | ✅ `ea9dcb0` | |
| Focus restore on app reactivation | ✅ `ea9dcb0` | |
| No duplicate taskbar entry | ✅ `ea9dcb0` | Owned window |
| Escape closes dialog | ✅ `ea9dcb0` | Kittest: `kittest_settings_dialog_escape_and_blocking` |
| Settings fits monitor work area | ✅ `ea9dcb0` | `dialog_size()`, `dialog_position()` helpers |
| About: resizable=false, no maximize | ✅ `ea9dcb0` | |
| About: logo SVG viewBox expanded, safe padding | ✅ `ea9dcb0` | |
| About: credits hierarchy (role secondary, name primary) | ✅ `ea9dcb0` | |
| About: description/license as footer | ✅ `ea9dcb0` | |
| Kittest: search jumps to field | ✅ `ea9dcb0` | `kittest_settings_search_jumps_to_field` |

### 3. Design Tokens & Density Presets (§6)

| Requirement | Status | Notes |
|-------------|--------|-------|
| `Density` enum (Standard/Compact/UltraCompact) in core config | ✅ `079e9b2` | Persisted in `Settings.density` |
| `UiTokens` struct in theme.rs | ✅ `079e9b2` | Spacing, padding, row heights, splitter, etc. |
| `tokens_for(Density)` function | ✅ `079e9b2` | Monotonic shrink verified by unit test |
| Typography scale (7 roles) | ✅ `079e9b2` | HEADING, BODY, SECONDARY, TABLE_HEADER, METADATA_LABEL, LOG, MONO |
| Global style uses tokens, `selectable_labels = false` | ✅ `079e9b2` | Only log/metadata values selectable |
| Tokens propagated to tables, panels, workspace, empty states | ✅ `079e9b2` `9efbe7c` | |
| Density selector in Settings (Appearance tab) | ✅ `079e9b2` | |
| GUI test isolation (unique temp dir per test) | ✅ `079e9b2` | Fixed shared `/tmp/session.tmp.json` pollution |

### 4. Main Layout, Panes, Splitters, Right Panel, Links Editor (§7)

| Requirement | Status | Notes |
|-------------|--------|-------|
| Centre pane inset from both splitters (`pane_inset`) | ✅ `9efbe7c` | Hit zones outside content |
| Right panel: no decorative outer frame | ✅ `9efbe7c` | Sits on workspace bg with `panel_pad` |
| Metadata card frame removed, striped grid kept | ✅ `9efbe7c` | |
| Links editor: single border, scrollbars inside | ✅ `9efbe7c` | ScrollArea inset 2px inside border |
| Links editor: frameless TextEdit sized from rect | ✅ `9efbe7c` | Rows from height, width from longest line |
| Links editor: horizontal scroll for long URLs | ✅ `9efbe7c` | No wrap paint-outside |
| Bottom panel idle: no "Idle" label | ✅ `9efbe7c` | |
| Bottom panel idle: no duplicate "0 B/s" | ✅ `9efbe7c` | Ring shows speed numerically |
| Kittest: idle bottom panel no duplicates | ✅ `9efbe7c` | `kittest_bottom_panel_idle_has_no_duplicate_speed_text` |

### 5. Table: Adaptive Columns, Sort Arrow, Resize (§8)

| Requirement | Status | Notes |
|-------------|--------|-------|
| No forced MIN_CONTENT_W (720px removed) | ✅ `d6c6e63` | |
| Proportional shrink to 55% floors | ✅ `d6c6e63` | Adapts to pane width |
| Horizontal scrollbar only on real overflow | ✅ `d6c6e63` | Empty table at standard widths: no h-scroll |
| Sort arrow reserved zone in header cell | ✅ `d6c6e63` | `header_text_width()`, `sort_arrow_center_x()` |
| Arrow fixed from cell right edge, never leaves | ✅ `d6c6e63` | |
| Resize handles 10px (COL_GAP=10), 1px painted divider | ✅ `d6c6e63` | |
| `resized_column_width()` pure clamp function | ✅ `d6c6e63` | |
| Unit tests: narrow panes, arrow geometry, clamp | ✅ `d6c6e63` | 3 new tests |
| Kittest: sort click + settle frames | ✅ `d6c6e63` | |

### 6. Phase 1 Redesign (gui-complete-redesign / gui-redesign-phase-2)

| Requirement | Status | Notes |
|-------------|--------|-------|
| Three-column layout: left, centre, right | ✅ `e72c010` | |
| Centre top bar: Fetch Links, Queue/Collection tabs | ✅ `e72c010` | |
| Unified table component for Queue & Collection | ✅ `e72c010` `bf5520e` | |
| Column order: Checkbox, Year, Artist, Album, Title, Time, Audio, Format | ✅ `bf5520e` | Time = Duration renamed; Audio = Sample Rate + Bit Depth |
| Sort by Year, Artist, Album, Time | ✅ `bf5520e` | No sort on Audio, Format |
| Sort triangle drawn via egui (convex_polygon) | ✅ `bf5520e` | Not Unicode |
| All columns resizable, autosize on double-click | ✅ `bf5520e` | |
| Column widths persisted | ✅ `bf5520e` | |
| Horizontal scroll only on real overflow | ✅ `bf5520e` | |
| Empty state explicit, no phantom scrollbars | ✅ `bf5520e` | |
| Speed ring indicator (circular, real download speed) | ✅ `e72c010` | |
| Path/Pattern grouped compact left block | ✅ `e72c010` | |
| Portable data in `data/` directory | ✅ `9ac0950` | No migration of old root-level files |
| SQLite lifecycle: single recovery, no partial artifacts | ✅ `9ac0950` | |
| Binary rename: `freecamp` (GUI), `freecamp-cli` (CLI) | ✅ `cbb10fc` | |
| Settings navigation: sidebar + search (Phase 1) | ✅ `bf5520e` | |
| Settings search: filters params, case-insensitive, multi-word | ✅ `bf5520e` | |

---

## Windows Verification Status

**⚠️ CRITICAL:** No physical Windows acceptance has been performed on the merged branch.

| Area | Automated Tests | Windows Verified |
|------|-----------------|------------------|
| Window geometry persistence | ✅ | ❌ |
| OS clipboard integration | ✅ | ❌ |
| Native Settings/About dialogs | ✅ | ❌ |
| Modality (input blocking, minimize/restore, focus) | ✅ | ❌ |
| DPI 100%/125%/150%/200% | ❌ | ❌ |
| Alt+Tab, focus loss/return | ❌ | ❌ |
| Real clipboard ↔ Notepad/browser | ❌ | ❌ |
| Settings at 768px height | ❌ | ❌ |
| About logo, credits, padding | ❌ | ❌ |
| All splitters/columns resize | ❌ | ❌ |
| Long URLs, scrollbars | ❌ | ❌ |
| All three density presets | ❌ | ❌ |
| Full app + dialogs screenshots | ❌ | ❌ |

**Per task requirements:** Block 8 of `gui-acceptance-corrections.md` explicitly requires physical Windows desktop. Headless CI does not replace this.

---

## Verification Gates (Passing)

| Check | Result |
|-------|--------|
| `cargo fmt --all --check` | ✅ |
| `cargo clippy --workspace --all-targets --locked -j2 -- -D warnings` | ✅ |
| `cargo test --workspace --locked -j2` | ✅ 346 tests (111 GUI + 235 core) |
| `cargo build --workspace --release --locked -j2` | ✅ (12 min) |

---

## Replaced / Discarded Solutions from `fix/gui-acceptance-regressions`

| Area | Old Approach | Replaced By |
|------|--------------|-------------|
| Table minimum width | `MIN_CONTENT_W = 720` forced horizontal scroll | Adaptive proportional shrink (Phase 1 + Block 5) |
| Sort arrow position | Relative to label rect right edge | Reserved zone from cell right edge |
| Right panel | Decorative Frame/card | Frameless on workspace background |
| Links editor | Outer ScrollArea::both + separate TextEdit | Single border, inset ScrollArea, frameless TextEdit |
| Bottom panel idle | "Idle" + "0 B/s" labels next to ring | Ring only (numeric speed + units) |
| Label selection | Global `selectable_labels = true` | `false`; opt-in for log/metadata values |
| Density/spacing | Scattered constants | Centralized `UiTokens` + `Density` enum |

---

## Remaining Phase 2 Work (gui-redesign-phase-2.md)

| Item | Status | Notes |
|------|--------|-------|
| Compact table: Time/Audio/Format columns | ✅ `bf5520e` | Done in Phase 1 |
| All columns resizable + autosize | ✅ `bf5520e` | Done |
| Settings navigation + search | ✅ `bf5520e` | Done in Phase 1 |
| Portable `data/` without old file migration | ✅ `9ac0950` | Done |
| SQLite cleanup (no partial/WAL artifacts) | ✅ `9ac0950` | Done |
| Binary rename | ✅ `cbb10fc` | Done |
| Windows visual acceptance | ⏳ pending | Requires physical Windows |
| Phase 2 remaining items | ⏳ pending | Per `gui-redesign-phase-2.md` §2–6 |

---

## Files Changed in Merge

| File | Origin | Notes |
|------|--------|-------|
| `crates/gui/src/main.rs` | Both | Major conflict resolution — Phase 1 architecture kept, Block 1–5 tokens integrated |
| `crates/gui/src/dialogs.rs` | acceptance | Native viewports + density selector |
| `crates/gui/src/panels.rs` | acceptance | Frameless right panel, links editor, bottom panel |
| `crates/gui/src/table.rs` | acceptance | Adaptive columns, reserved arrow, 10px resize |
| `crates/gui/src/theme.rs` | acceptance | `UiTokens`, `tokens_for()`, typography constants |
| `crates/gui/src/layout.rs` | acceptance | `normal_window_bounds()`, `dialog_size()`, `dialog_position()` |
| `crates/gui/src/widgets.rs` | acceptance | `framed_empty_state()` with explicit pad |
| `crates/core/src/config.rs` | acceptance | `Density` enum in `Settings` |
| `docs/tasks/gui-acceptance-corrections.md` | acceptance | Task document (added by remote) |
| `Cargo.lock`, `Cargo.toml` | Both | Dependency updates merged |

---

## Definition of Done — Consolidation Task

- [x] Both histories merged (merge commit `582e6df`)
- [x] Useful changes from both branches preserved
- [x] Non-verified solutions not auto-promoted (Windows status documented)
- [x] Unified acceptance checklist created (this document)
- [x] Full test suite passes (346 tests)
- [x] Release build passes
- [x] `master` unchanged
- [x] Final branch pushed to `github/feat/gui-complete-redesign`
- [x] Backup refs preserved: `fix/gui-acceptance-regressions-backup`, `feat/gui-complete-redesign-backup`
- [x] Integration report prepared (this document)

---

## Next Steps

1. **Physical Windows acceptance** — run full checklist on Windows desktop (DPI, clipboard, dialogs, splitters, density presets, screenshots)
2. **Continue Phase 2** in `feat/gui-complete-redesign` per `gui-redesign-phase-2.md`
3. **No new branches** unless independent parallel work is genuinely needed