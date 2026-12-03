#!/usr/bin/env bash
# Freecamp build-cache cleanup utility.
#
# Safe, dry-run-by-default maintenance for the Cargo target directory.
# It NEVER deletes source files, the Cargo registry, Git history, other
# projects, or individual OUT_DIR hash directories based on age/size.
#
# Usage:
#   scripts/maintenance/clean-build-cache.sh [options]
#
# Options:
#   --incremental   Remove only target/debug/incremental (safe, fast).
#   --full          Run `cargo clean` (full target removal) after confirmation.
#   --yes           Skip the confirmation prompt (for automation).
#   --help          Show this help.
#
# With no options it is a DRY RUN: it only reports sizes and the breakdown.
#
# Exit codes: 0 success, 1 error (e.g. a build is in progress), 2 bad usage.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# Repo root is two levels up from scripts/maintenance.
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
TARGET="$ROOT/target"

MODE="dry"
ASSUME_YES=0

for arg in "$@"; do
  case "$arg" in
    --incremental) MODE="incremental" ;;
    --full) MODE="full" ;;
    --yes) ASSUME_YES=1 ;;
    --help|-h)
      sed -n '2,30p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

die() { echo "error: $*" >&2; exit 1; }

# 1) Refuse to run while a build is active for this workspace.
if pgrep -f "cargo (build|check|test|clippy|run).*freecamp" >/dev/null 2>&1 \
   || pgrep -x rustc >/dev/null 2>&1; then
  die "a Cargo/rustc build appears to be running; wait for it to finish"
fi

[ -d "$TARGET" ] || die "no target directory at $TARGET"

# 2) Human-readable size.
human() {
  local bytes=$1
  if   [ "$bytes" -ge 1073741824 ]; then awk "BEGIN{printf \"%.2f GB\", $bytes/1073741824}"
  elif [ "$bytes" -ge 1048576 ];    then awk "BEGIN{printf \"%.1f MB\", $bytes/1048576}"
  else awk "BEGIN{printf \"%.0f KB\", $bytes/1024}"; fi
}
dir_bytes() { du -sb "$1" 2>/dev/null | awk '{print $1}'; }

TOTAL=$(dir_bytes "$TARGET")
echo "Target: $TARGET"
echo "Total target size: $(human "$TOTAL")"
echo
echo "Breakdown (top-level):"
for d in "$TARGET"/*; do
  [ -e "$d" ] || continue
  printf "  %-20s %s\n" "$(basename "$d")" "$(human "$(dir_bytes "$d")")"
done
echo

# 3) Show the incremental cache size specifically.
INC="$TARGET/debug/incremental"
if [ -d "$INC" ]; then
  echo "Incremental cache: $(human "$(dir_bytes "$INC")")  ($INC)"
  echo
fi

confirm() {
  [ "$ASSUME_YES" -eq 1 ] && return 0
  read -r -p "Proceed? [y/N] " reply
  [[ "$reply" =~ ^[Yy]$ ]]
}

before_free=$(df -Pk "$ROOT" | awk 'NR==2{print $4}')

case "$MODE" in
  dry)
    echo "Dry run only. Re-run with --incremental or --full to clean."
    ;;
  incremental)
    if [ -d "$INC" ]; then
      echo "Will remove ONLY: $INC ($(human "$(dir_bytes "$INC")"))"
      confirm || { echo "aborted"; exit 0; }
      rm -rf "$INC"
      echo "Removed incremental cache."
    else
      echo "No incremental cache to remove."
    fi
    ;;
  full)
    echo "Will run: cargo clean  (removes the entire target directory)"
    echo "This does NOT touch source, registry, or other projects."
    confirm || { echo "aborted"; exit 0; }
    ( cd "$ROOT" && cargo clean )
    echo "Full target cleaned."
    ;;
esac

after_free=$(df -Pk "$ROOT" | awk 'NR==2{print $4}')
reclaimed=$(( after_free - before_free ))
echo "Space reclaimed: $(human "$reclaimed")"