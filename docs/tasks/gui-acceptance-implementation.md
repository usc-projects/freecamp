# GUI acceptance regressions — implementation work order

## Purpose and relationship to the acceptance specification

This is the **implementation assignment**, not another requirements-only document. Execute it by changing application code and tests in this branch.

The authoritative expected UX and the detailed defect inventory are in [gui-acceptance-corrections.md](gui-acceptance-corrections.md). Read that document first and treat it as the acceptance contract. This file turns it into an actionable engineering sequence and defines the evidence required to call the work complete. Do not merely edit documentation, add TODOs, or claim completion because a component or test exists.

Branch: `fix/gui-acceptance-regressions`  
Baseline: the GUI foundation implementation identified in the acceptance specification (commit `cc57ecc4cc15a704c9d55b2ff3180fe1fba19bb3`).  
Target: repair the application GUI without changing the core/CLI behavior or publishing a release.

## Non-negotiable working rules

1. **Make program changes.** Every completed phase must contain production-code changes and meaningful regression tests, except a phase explicitly marked blocked by an external platform capability.
2. Inspect the current implementation before editing. Verify every reported root cause against the current branch; the acceptance document records the initial findings, not permission to assume the code has remained unchanged.
3. Preserve existing download, queue, collection, metadata editing, search, settings persistence, localization, and other working behavior. Do not simplify away functionality to make a visual test pass.
4. Use the actual eframe/egui 0.38 API and platform capabilities. Check official API/source/docs and Cargo feature resolution before designing a workaround. Do not invent APIs or rely on undocumented assumptions.
5. Keep changes focused in `crates/gui` and workspace GUI dependency/configuration as needed. Do not refactor `crates/core` or `crates/cli` unless a demonstrated GUI integration defect makes a narrowly scoped change unavoidable; explain such a case in the handoff.
6. Commit each logical phase separately. Do not squash unrelated fixes into one enormous commit. Use descriptive commit messages.
7. Never treat a headless egui test as proof of native window-manager behavior, operating-system clipboard integration, DPI correctness, or visual acceptance.
8. Do not update version numbers, create a release, publish artifacts, or merge this branch as part of this task.
9. Keep the implementation and tests honest. Mark a test as skipped/unsupported when it genuinely cannot run in CI; provide a real manual platform check instead of a fake pass.
10. Before declaring a phase complete, run its focused tests and relevant formatting/lint checks. At the end run the complete validation matrix.

## Phase 0 — baseline and defect reproduction

Before changing code:

- Inspect `Cargo.toml`, `Cargo.lock`, all modules under `crates/gui/src`, GUI tests/examples, and the existing task/audit documents.
- Identify the actual implementation locations for: window geometry persistence; eframe feature configuration; Settings/About hosting; Settings layout/search; theme/layout tokens; splitters; right metadata panel; links editor; bottom status panel; table sizing/sorting/resizing; SVG and credits.
- Reproduce each defect that can be reproduced in the available environment. Where the environment is not Windows desktop, record that native reproduction is pending rather than asserting it.
- Create `docs/tasks/gui-acceptance-checklist.md` as a concise status ledger. For every acceptance item include: ID, expected behavior, test/evidence, status (`NOT RUN`, `PASS`, `FAIL`, `BLOCKED`), environment, and notes. Initial status must be `NOT RUN` or `BLOCKED`, never PASS.
- Record the exact baseline commands and results, including current build/test failures. Do not “fix” unrelated baseline failures silently.

**Exit criteria:** baseline report and checklist exist; defects are mapped to source files and test strategy. This phase alone does not complete the task.

## Phase 1 — window geometry and clipboard

### Window geometry

Implement separate, semantically named inner-size and outer-position persistence. Save normal geometry only while the window is in normal state; do not overwrite it with maximized/minimized/transient viewport data. Preserve last valid values when a viewport rectangle is unavailable. Restore with inner dimensions when using `with_inner_size`. Audit clamp/DPI/monitor behavior and avoid cumulative rounding drift.

Add deterministic unit/regression tests using deliberately different inner and outer rectangles. Include state transitions and invalid/missing geometry. A test must fail against the old outer-size-to-inner-size algorithm.

### OS clipboard

Enable the correct eframe 0.38 clipboard feature in the workspace dependency while preserving required renderer and platform features. Verify with:

```sh
cargo tree -e features -i egui-winit
```

Remove or unify any custom clipboard path that causes the context menu to disagree with TextEdit keyboard shortcuts. Do not add manual shortcut interception unless a documented backend limitation requires it.

Add tests for application clipboard command routing where practical, plus a **real Windows desktop integration checklist** using Notepad/browser in both directions. Cover Ctrl+C/X/V, Unicode/Cyrillic, CRLF/LF, multiline and long text, and ensure a previous internal copy cannot shadow a newer external clipboard value.

**Exit criteria:** geometry regression tests fail on the old logic and pass on the fix; dependency graph includes the intended system clipboard backend; platform clipboard check is recorded honestly.

## Phase 2 — native Settings/About windows (prove the host first)

This is the highest-risk architectural item. Do not first port all content and discover later that the chosen window mechanism cannot satisfy the requirement.

1. Build a minimal isolated prototype using eframe 0.38 native secondary viewports / `show_viewport_deferred` where supported.
2. Verify that Settings/About are genuinely separate top-level native windows, not `egui::Modal`, an in-main-window `egui::Window`, or a Win32 child control.
3. On Windows, investigate owner/owned top-level semantics and modal input blocking. If eframe/winit does not expose the required owner relationship or parent-disable behavior, implement a small, isolated Windows platform adapter. Use documented APIs and preserve normal top-level ownership; do not use `SetParent` to turn the dialog into a child.
4. Define platform adapters/limitations for Linux and macOS. Do not silently advertise identical behavior where a platform backend cannot provide it.
5. Prove drag outside the parent bounds, native titlebar/system buttons, always-above-owner behavior, modal input blocking, focus return, Alt+Tab, parent minimize/restore, Escape/close, and repeated open/close without duplicate windows.
6. Do not create/destroy the secondary native window every repaint. Keep stable viewport identity and window bounds.

Only after the prototype passes the native behavior checks should the application Settings/About content be migrated to the new host. Preserve independent state and bounds.

**Required evidence:** prototype or integration test code; a short design note documenting owner/modal strategy per platform and any limitations; Windows desktop screenshots and checklist results.

**Stop condition:** if the selected backend cannot provide the required native ownership/modal behavior, do not disguise the limitation with a fake in-window modal. Document the exact missing capability and implement the narrowest supported platform adapter before proceeding.

## Phase 3 — Settings and About content

### Settings

Retain all five existing categories and the existing settings model: Appearance, Downloads, Artwork, Free downloads, Configuration.

Implement a stable two-region layout: navigation on the left, selected category/search results on the right. Keep category selection visibly distinct; keep search in a fixed navigation footer. The content region must own vertical scrolling; navigation must not move with it. Respect monitor work area and minimum supported window size—no fixed content height that clips controls.

Preserve all existing settings, search across 49+ options, synonyms, jump-to-field, empty state, draft/apply/cancel behavior, and selected category after clearing search. Group controls by meaning; align labels, help text and values consistently. Do not duplicate controls when displaying search results.

### About and logo

Fix the source SVG/viewBox or asset pipeline so the logo has actual transparent safety padding. Do not merely reduce the displayed widget size. Add an automated rasterization test that inspects the non-transparent pixel bounding box and minimum padding. Check all asset uses, including app icon paths.

Render credits with clear role/name hierarchy and grouped spacing. Preserve all required credits and repository authorship policy. Make description/license secondary. Ensure all content is visible or internally scrollable at the minimum supported size.

**Exit criteria:** Settings interaction tests preserve search and apply/cancel behavior; SVG padding test passes; About credit set is verified against README/policy; real native-window visual evidence recorded.

## Phase 4 — design tokens and density

Create a genuine shared token system in the GUI theme/layout layer; do not leave scattered numeric literals while claiming a design system exists.

Define centralized tokens for:
- spacing scale based on a consistent logical-point base;
- outer/window, pane, panel, group and control padding;
- gaps between adjacent widgets and groups;
- splitter content insets and hit zones;
- row/control heights and pointer hit-target dimensions;
- typography roles (window/section heading, body, secondary/help, table header/cell, metadata label/value, log/monospace);
- borders, radii and stroke widths where applicable.

Add persisted density presets: Standard, Compact, Ultra-compact. A single density selection must drive spacing, panel padding, row heights, control heights and group gaps across the whole GUI, including Settings/About. Do not create three separate copied UIs. Density must not silently shrink fonts below readable typography tokens.

Audit and replace relevant local literals in all GUI modules, especially `main.rs`, `panels.rs`, `dialogs.rs`, `table.rs`, `widgets.rs`, `layout.rs`, and `theme.rs`. Keep exceptions explicit and justified.

Add tests for token derivation, preset persistence and bounds. Visually verify DPI 100/125/150/200% on Windows and record screenshots.

**Exit criteria:** tokens are consumed by real components throughout the GUI; all three presets work and persist; typography remains consistent; visual DPI evidence is attached.

## Phase 5 — main panes, splitters, metadata and links editor

- Normalize all outer/pane/panel insets through tokens, including bottom and both sides of each splitter.
- Preserve existing splitter ratios and persistence. Give each splitter a sufficiently wide interaction hit zone while keeping its visible line restrained. Content must not overlap the hit zone.
- Remove the external decorative Frame/card from the right metadata panel; retain meaningful internal separators, cover sizing, metadata editing, conflict state, scrolling and context menus.
- Rebuild the links field as one editor occupying the allocated pane rectangle. It must have one border only; its scrollbars must remain inside its bounds; both axes must work for multiline and very long URLs; parent pane must not steal editor scrolling. Remove the outer `ScrollArea::both` and duplicated stroke if the TextEdit's native scrolling can satisfy the requirement. If not, add a focused editor wrapper whose single scroll state owns both axes and demonstrate why it is necessary.
- Static labels/headings/tabs are non-selectable globally. Explicitly retain selectable log/data/URL/metadata content where copying is useful. Avoid making ordinary labels selectable simply to make them clickable.

Add component-level tests for geometry, scroll ownership, selection flags and splitter hit zones where supported; retain manual visual verification.

## Phase 6 — bottom panel

Remove idle `Idle` text and duplicate speed text adjacent to the speed ring. The ring remains the single authoritative numeric speed display. During active downloads, show useful status/progress without duplicating speed. In idle, leave the area quiet unless a useful status is available.

Add tests for idle and active states, ensuring no duplicate speed or meaningless idle label.

## Phase 7 — Queue/Collection table

Preserve the existing specialized virtualized table renderer. Do not replace it with TableBuilder as a shortcut.

### Width and empty state
- Remove unconditional artificial minimum content width (currently reported as 720 logical points) and the resulting empty-table overflow.
- Calculate a shared header/body width from available pane width and actual column constraints.
- Default widths should fit when their meaningful minimums fit. If user-customized widths exceed the pane, horizontal scrolling appears because of actual overflow.
- Header and body widths must remain identical.

### Sorting header
- Reserve a fixed arrow slot within the active header cell.
- Clip/ellipsize title text within the remaining slot; keep arrow position independent of title length.
- Arrow must stay inside the cell and parent clip at narrow widths.
- Entire header hit region remains sortable.

### Resize/autosize
- Every resizable column has a usable drag hit target, correct resize cursor, min/max constraints and no accidental sort/cell activation.
- Double-click autosizes using the complete data model, not only currently visible virtualized rows.
- Persist widths across Queue/Collection and restart as specified.
- If a column is intentionally non-resizable, document it and do not draw a misleading handle.

Keep the required columns and existing sorting semantics. Add tests for empty/populated layouts, narrow sort headers, resizing bounds, autosize over off-screen rows and persistence. Where pointer/visual behavior cannot be faithfully covered by kittest, add a platform/manual case.

## Phase 8 — full regression, builds and desktop acceptance

Run and record:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

Also run release builds for all five supported targets from the project build matrix/workflow. Do not change the build workflow merely to hide a failing target. Record target, command, exit status and relevant output/artifact link.

The Windows acceptance pass must cover at minimum:
- ten launch/close cycles with measured inner dimensions;
- normal/maximized/minimized/restore geometry;
- Settings/About native titlebars, move beyond parent bounds, system buttons, Alt+Tab, focus loss/return, parent minimize/restore and modal input blocking;
- OS clipboard with Notepad and browser, copy/cut/paste in both directions;
- Settings on a 768 px-high display and a standard display, all content reachable;
- About logo, credits and license footer;
- splitters and all resizable table columns;
- empty and populated Queue/Collection;
- long URL, multiline content, internal horizontal/vertical scrollbars;
- DPI 100/125/150/200%;
- Standard/Compact/Ultra-compact density;
- all previously working GUI workflows touched by the changed components.

Attach screenshots of the full application, Settings, About, table empty/populated, links editor and all density presets (where relevant). Update `docs/tasks/gui-acceptance-checklist.md` with actual results. A screenshot is evidence, not a replacement for interaction checks.

## Required commit structure

Use separate commits for logical units, for example:

1. `fix(gui): preserve normal inner window geometry`
2. `fix(gui): use the system clipboard backend`
3. `feat(gui): host settings and about in native owned windows`
4. `fix(gui): restore settings navigation and about layout`
5. `feat(gui): centralize layout tokens and density presets`
6. `fix(gui): align panes and contain links editor scrolling`
7. `fix(gui): remove duplicate idle transfer status`
8. `fix(gui): correct queue table overflow and column interactions`
9. `test(gui): add acceptance regression coverage`

The exact number may differ if a coherent phase must be split further. Do not combine unrelated phases.

## Handoff requirements

At completion, provide:
- summary of actual code behavior changes, grouped by phase;
- commit list and changed production/test files;
- test/build matrix with exact commands, target, pass/fail/blocked state;
- link to the updated acceptance checklist;
- Windows acceptance screenshots and any platform-specific limitations;
- explicit list of unresolved issues, not hidden under “known limitations”.

The task is **not done** while any critical item in the acceptance specification is unresolved, any platform behavior is only simulated, or Windows desktop acceptance evidence is missing. A documentation-only commit, passing CI alone, or a newly numbered build is not completion.
