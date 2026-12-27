# GUI Review Screenshots

Real screenshots of the running Freecamp application (Thunderbird-inspired GUI
redesign), captured on Linux/X11 via Xvfb + Openbox at 1920x1200x24.

## About window

| Image | Theme | Conditions |
|-------|-------|------------|
| `about-dark.png` | Dark | About window open, horizontal layout: logo left, name/version right, credits grid, footer with license links |
| `about-light.png` | Light | Same, light theme |

## Settings window

| Image | Theme | Conditions |
|-------|-------|------------|
| `settings-appearance-dark.png` | Dark | Settings open, Appearance tab (two-column data-sheet, left navigation with active category highlighted) |
| `settings-appearance-light.png` | Light | Same, light theme |
| `settings-downloads-dark.png` | Dark | Settings open, Downloads tab |
| `settings-downloads-light.png` | Light | Same, light theme |
| `settings-artwork-dark.png` | Dark | Settings open, Artwork tab |
| `settings-artwork-light.png` | Light | Same, light theme |
| `settings-free-dark.png` | Dark | Settings open, Free downloads tab |
| `settings-free-light.png` | Light | Same, light theme |
| `settings-config-dark.png` | Dark | Settings open, Configuration tab |
| `settings-config-light.png` | Light | Same, light theme |
| `settings-defaults-dark.png` | Dark | Settings open, Defaults tab (last tab) |
| `settings-defaults-light.png` | Light | Same, light theme |

## Custom numeric-drag cursor

| Image | Conditions |
|-------|------------|
| `cursor-hover-dark.png` | Dark theme, mouse hovering over a numeric drag parameter (custom 44×22 procedural cursor with opposing arrows and central point) |
| `cursor-hover-light.png` | Same, light theme |
| `cursor-drag-dark.png` | Dark theme, active drag in progress (custom cursor persists while dragging) |
| `cursor-drag-light.png` | Same, light theme |
| `cursor-away-dark.png` | Dark theme, mouse moved away from parameter (cursor reverted to standard arrow) |
| `cursor-away-light.png` | Same, light theme |

## Splitter cursors

| Image | Conditions |
|-------|------------|
| `splitter-h-dark.png` | Dark theme, mouse over horizontal splitter between left/center panels |
| `splitter-h-light.png` | Same, light theme |
| `splitter-v-dark.png` | Dark theme, mouse over vertical splitter between center/right panels |
| `splitter-v-light.png` | Same, light theme |

## Capture method

All images are real screenshots of the running application (`import -window root`,
cropped to the window geometry), not illustrations or mockups. Captured with
`xdotool` for input simulation and ImageMagick `import` for screen capture,
running under Xvfb (:99) with Openbox window manager.

Build: `cargo build -p freecamp` (debug), commit `efb4245` plus terminal
integration fixes.
