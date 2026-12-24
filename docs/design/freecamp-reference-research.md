# Freecamp Design Reference Research

**Date:** 2026-12-22  
**Purpose:** Document design patterns from reference desktop applications to inform Freecamp's visual direction.

---

## 1. Motrix

**Application:** Motrix — modern open-source download manager (Electron/Vue)  
**Platform:** Windows, macOS, Linux  
**Version studied:** 1.8.x (2024)

### 1.1 Useful Interface Patterns

| Pattern | Description | Adaptation for Freecamp |
|---------|-------------|-------------------------|
| **Three-pane layout** | Left sidebar (categories), center (download list), right (task details) | Matches Freecamp's existing three-column architecture. Keep sidebar for Queue/Collection navigation, center for table, right for metadata. |
| **Top toolbar with primary actions** | "Add URL", "Pause All", "Resume All", "Remove" grouped left; view toggle right | Freecamp already has "Fetch Links" in centre top bar. Add "Pause All"/"Resume All"/"Clear Completed" as secondary toolbar actions. |
| **Tabbed download views** | "Downloading", "Completed", "All" tabs above list | Freecamp uses Queue/Collection tabs. Consider adding status filter tabs within Queue (Active/Paused/Completed/Failed). |
| **Task detail panel (right)** | Shows file info, progress, speed, peers, options when task selected | Freecamp's right panel already does this for metadata. Extend to show download-specific info (speed, ETA, peers) when download selected. |
| **Bottom status bar** | Global speed, active task count, storage info | Freecamp has bottom panel with Path/Pattern + speed ring. Keep speed ring as primary indicator, add global stats. |
| **Context menus on rows** | Right-click: pause, resume, remove, open folder, copy link, properties | Freecamp has context menus. Ensure all relevant actions present. |
| **Compact density option** | "Compact mode" toggle reduces row height | Already implemented via `Density` enum (Standard/Compact/UltraCompact). |

### 1.2 Elements to Adapt

- **Toolbar icon + label pattern** — use for primary actions, not just text buttons
- **Speed display in status bar** — Freecamp's ring is better; keep ring but add numeric summary
- **Empty state illustrations** — Motrix uses friendly illustrations; Freecamp should have designed empty states
- **Progress ring on task rows** — consider for Queue table rows (currently only in bottom panel)

### 1.3 Elements NOT to Copy

- **Electron-style frameless window with custom titlebar** — Freecamp uses native titlebars (correct for desktop)
- **Web-like card-based layout** — Freecamp is a dense table app; cards waste space
- **Heavy left sidebar with many categories** — Freecamp only needs Queue/Collection + maybe Settings link
- **Settings as modal overlay** — Freecamp correctly uses native dialog

### 1.4 Problems Solved

- Clear separation between task list and task details
- Primary actions always visible, not buried in menus
- Status filtering without leaving the main view
- Compact mode for power users

### 1.5 Screenshots/References

- Main window: https://motrix.app/ (official screenshots)
- GitHub: https://github.com/agalwood/Motrix

---

## 2. Free Download Manager (FDM)

**Application:** FDM — feature-rich download manager  
**Platform:** Windows, macOS, Linux  
**Version studied:** 6.x (2024)

### 2.1 Useful Interface Patterns

| Pattern | Description | Adaptation for Freecamp |
|---------|-------------|-------------------------|
| **Category sidebar** | Left tree: All Downloads, Video, Audio, Documents, Archives, Torrents, etc. | Freecamp only needs Queue/Collection. Don't add fake categories. |
| **Detailed column set** | Name, Size, Progress, Speed, Time Left, Status, Server, Type | Freecamp's columns are metadata-focused (Year, Artist, Album, Title, Time, Audio, Format). Different domain. |
| **Bottom tabbed detail panel** | General, Log, Files, Browser, Scheduler tabs | Freecamp's right panel could use tabs: Metadata / Tracks / Download Options / Log |
| **Toolbar with dropdown menus** | "New Download", "Paste URL", "Batch Download" with dropdowns | Freecamp's "Fetch Links" is the primary entry point. Keep simple. |
| **Speed limiter in status bar** | Global speed limit toggle with dropdown | Not needed for Freecamp (Bandcamp downloads are polite). |
| **Scheduler panel** | Built-in scheduler for timed downloads | Out of scope for Freecamp. |

### 2.2 Elements to Adapt

- **Tabbed detail panel** — Right panel should switch contexts based on selection type
- **Column visibility customization** — Allow hiding Format/Audio columns if not needed
- **Status badges with color** — Use semantic colors for RowDlState (Idle/Downloading/Completed/Failed)

### 2.3 Elements NOT to Copy

- **Overcrowded toolbar with 20+ buttons** — Freecamp should stay minimal
- **Multiple download categories** — Freecamp is music-specific
- **Built-in browser** — Freecamp uses external browser + link paste
- **Complex scheduler UI** — Not applicable

### 2.4 Problems Solved

- Information density without clutter (tabbed detail panel)
- Customizable columns for different workflows
- Clear visual status communication

### 2.5 Screenshots/References

- Official: https://www.freedownloadmanager.org/
- Feature tour screenshots on website

---

## 3. qBittorrent

**Application:** qBittorrent — open-source BitTorrent client (Qt)  
**Platform:** Windows, macOS, Linux, FreeBSD  
**Version studied:** 4.6.x (2024)

### 3.1 Useful Interface Patterns

| Pattern | Description | Adaptation for Freecamp |
|---------|-------------|-------------------------|
| **Information-dense table** | 15+ columns, all resizable, sortable, persistent widths | Freecamp's table is the core. Ensure all 8 columns (Checkbox, Year, Artist, Album, Title, Time, Audio, Format) are fully functional. |
| **Sidebar with filters** | Left: All, Downloading, Seeding, Completed, Paused, Active, Inactive | Freecamp: Queue (with status sub-filters) / Collection. |
| **Bottom tabbed panel** | General, Trackers, Peers, HTTP Sources, Content, RSS, Execution Log | Freecamp right panel: Metadata / Tracks / Download Log |
| **Status bar** | DHT/UTP/PEX status, connection count, global speed, alternative speed limits | Freecamp bottom panel: speed ring + path/pattern + global stats |
| **Context menu richness** | 20+ actions per torrent: force re-check, set location, category, tags, speed limits | Freecamp: keep focused on music-specific actions (download, open folder, copy URL, edit metadata) |
| **Column autosize** | Double-click divider → autosize to content | Already implemented in Freecamp |
| **Search filter above table** | Toolbar search filters visible rows in real-time | Freecamp needs this for Queue/Collection |

### 3.2 Elements to Adapt

- **Table-first design** — The table IS the application. Everything serves the table.
- **Persistent column widths + sort state** — Critical for workflow
- **Semantic status colors** — Green (downloading), Blue (seeding), Red (error), Gray (paused)
- **Bottom panel tabs** — Right panel should use tabs for different detail views
- **Responsive splitter behavior** — qBittorrent's splitters never break layout

### 3.3 Elements NOT to Copy

- **Overwhelming column count** — 8 columns is right for Freecamp
- **Torrent-specific columns (seeds, peers, ratio)** — Not applicable
- **Menu bar with 50+ items** — Freecamp uses toolbar + native dialogs
- **Multiple bottom panel tabs (7+)** — 3 tabs max for Freecamp

### 3.4 Problems Solved

- High information density remains usable
- Expert features accessible but not in the way
- Layout survives extreme window sizes
- Keyboard-driven workflow (sort, select, action)

### 3.5 Screenshots/References

- Official: https://www.qbittorrent.org/
- GitHub: https://github.com/qbittorrent/qBittorrent
- Screenshots on SourceForge project page

---

## 4. MusicBee

**Application:** MusicBee — advanced music manager/player (Windows, .NET)  
**Platform:** Windows (Wine on Linux/macOS)  
**Version studied:** 3.5.x (2023-2024)

### 4.1 Useful Interface Patterns

| Pattern | Description | Adaptation for Freecamp |
|---------|-------------|-------------------------|
| **Artwork-centric views** | Album cover grid, artist pictures, theatre mode | Freecamp Collection view should show artwork prominently |
| **Metadata hierarchy** | Artist → Album → Tracks with expandable rows | Freecamp already has album→track expansion |
| **Tag/metadata editing panel** | Right panel: fields grouped by type (Basic, Audio, Artwork, Lyrics) | Freecamp's metadata panel should group: Basic (Artist/Album/Year), Audio (Format/Bit Depth/Sample Rate), Artwork |
| **Flexible layout presets** | "Artwork", "Details", "Compact", "Theatre" layouts | Freecamp's Density presets + potential View modes |
| **Column browser** | Multi-panel browser: Genre → Artist → Album | Overkill for Freecamp; keep simple Queue/Collection tabs |
| **Customizable toolbar** | User can add/remove/reorder toolbar buttons | Not needed; Freecamp toolbar is minimal |
| **Status bar with stats** | Library stats, playback info, volume | Freecamp bottom panel: download stats + speed |

### 4.2 Elements to Adapt

- **Artwork display** — Collection view MUST show album covers
- **Metadata grouping** — Don't dump all fields in one list; group logically
- **Typography hierarchy** — Artist name larger than album, album larger than tracks
- **Expansion animation** — Smooth expand/collapse of album rows
- **Color-coded status** — Use accent color for active downloads, muted for completed

### 4.3 Elements NOT to Copy

- **Player controls** — Freecamp doesn't play music
- **Complex layout switching** — Density presets are sufficient
- **Skinnable/themable UI** — Freecamp uses system theme + Dark/Light
- **Auto-tagging UI** — Not in scope

### 4.4 Problems Solved

- Making metadata readable and scannable
- Artwork as first-class visual element
- Hierarchical data presentation
- Balancing density with breathing room

### 4.5 Screenshots/References

- Official: https://getmusicbee.com/
- Forum screenshots: https://getmusicbee.com/forum/

---

## 5. Cross-Reference Synthesis

### 5.1 Common Patterns Across All References

| Pattern | Motrix | FDM | qBittorrent | MusicBee | **Freecamp Decision** |
|---------|--------|-----|-------------|----------|----------------------|
| Three-pane layout | ✅ | ✅ | ✅ | ✅ (variant) | **Keep** — core architecture |
| Table as primary view | ✅ | ✅ | ✅ | ✅ | **Keep** — Queue/Collection are tables |
| Right detail panel | ✅ | ✅ | ✅ | ✅ | **Keep** — metadata + download info |
| Bottom status/info bar | ✅ | ✅ | ✅ | ✅ | **Keep** — speed ring + path/pattern |
| Tabbed views | ✅ | ✅ | ✅ | ✅ | **Queue/Collection tabs + detail panel tabs** |
| Context menus | ✅ | ✅ | ✅ | ✅ | **Keep** — row actions |
| Persistent column state | ✅ | ✅ | ✅ | ✅ | **Keep** — already implemented |
| Density/compact mode | ✅ | ❌ | ❌ | ✅ (layouts) | **Keep** — Density enum implemented |
| Search/filter above table | ✅ | ✅ | ✅ | ✅ | **Add** — missing in current Freecamp |
| Artwork display | ❌ | ❌ | ❌ | ✅ | **Add** — critical for Collection |
| Status color coding | ✅ | ✅ | ✅ | ✅ | **Add** — semantic RowDlState colors |
| Native titlebar | ✅ (custom) | ✅ | ✅ | ✅ | **Keep** — already native |

### 5.2 Freecamp-Specific Adaptations

| Freecamp Feature | Source Inspiration | Implementation Note |
|------------------|-------------------|---------------------|
| Bandcamp URL list (left panel) | Motrix "Add URL" + FDM batch | Keep as distinct panel; it's Freecamp's unique entry point |
| Speed ring indicator | Motrix/FDM status bar + MusicBee volume | Unique Freecamp element; refine visual design |
| Pattern/Path template | FDM save path + MusicBee naming templates | Group compactly in bottom panel |
| Collection as read-only library | MusicBee library view | Collection = purchased items browser |
| Queue as download manager | All four references | Queue = active download management |

---

## 6. Design Decisions Summary

### 6.1 Visual Direction: "Functional Hybrid"

**Classic desktop clarity** (qBittorrent, MusicBee):
- Information-dense tables with full keyboard control
- Persistent column state, semantic colors, clear hierarchy
- Native window chrome, standard menus/dialogs

**Modern visual refinement** (Motrix, FDM):
- Clean typography, consistent spacing system
- Purposeful use of color (not decoration)
- Smooth interactions (expand/collapse, hover states)
- Well-designed empty states

**Freecamp-specific:**
- Music/album artwork as visual anchor in Collection
- Speed ring as distinctive brand element
- Left panel = link input + log (unique workflow)
- Three density presets for different screen sizes/workflows

### 6.2 What NOT to Do

| Anti-Pattern | Why Avoid | Freecamp Guard |
|--------------|-----------|----------------|
| Web-style cards in place of tables | Wastes horizontal space, breaks keyboard workflow | Table-first |
| Custom titlebar / frameless window | Breaks OS window management, accessibility | Native viewport |
| Excessive whitespace / "airy" design | Reduces information density, requires more scrolling | Density presets |
| Hidden actions behind hamburger menus | Discoverability loss, extra clicks | Toolbar + context menus |
| Inconsistent spacing/typography | Looks unprofessional, breaks visual scanning | Design tokens (UiTokens) |
| Modal dialogs for Settings/About | Can't move, no system chrome, breaks Alt+Tab | Native viewports (done) |

---

## 7. Next Steps

1. **Define Freecamp Visual System** (`docs/design/freecamp-visual-direction.md`)
   - Color palette, typography scale, geometry tokens, component specs
   
2. **Build Working Prototype** (isolated egui example)
   - Main/Queue, Collection, Settings, About, Detail screens
   - Realistic sample data, no backend

3. **Visual Validation**
   - Screenshots at 1280×800, 1440×900, 1920×1080
   - Light/dark themes
   - Edge cases (narrow window, dense content)

4. **User Review Gate** — Stop and present for approval before Phase 2 production work.

---

## Appendix: License & Copyright Notes

- All reference applications are used for **design pattern analysis only**
- No proprietary assets, icons, logos, or source code copied
- General UI patterns (table layout, splitters, tabs, context menus) are not copyrightable
- Freecamp implementation will be clean-room Rust/egui code
- Screenshots in this document are referenced via links only; not embedded