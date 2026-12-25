#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 <worktree-backup-tar.gz> <target-worktree> <new-files-list> [--apply]" >&2
  exit 2
}
[ "$#" -ge 3 ] || usage
BACKUP="$1"; TARGET="$2"; NEWLIST="$3"; APPLY=0
if [ "${4:-}" = "--apply" ]; then APPLY=1; elif [ -n "${4:-}" ]; then usage; fi
[ -f "$BACKUP" ] || { echo "Backup missing: $BACKUP" >&2; exit 1; }
[ -d "$TARGET" ] && [ ! -L "$TARGET" ] || { echo "Target must be real directory: $TARGET" >&2; exit 1; }
[ -f "$NEWLIST" ] || { echo "New-files list missing: $NEWLIST" >&2; exit 1; }
if [ -f "${BACKUP}.sha256" ]; then
  (cd "$(dirname "$BACKUP")" && sha256sum -c "$(basename "$BACKUP").sha256")
fi
if [ "$APPLY" -eq 0 ]; then
  echo "DRY_RUN: would remove files from $NEWLIST and restore snapshot from $BACKUP into $TARGET."
  echo "Re-run with --apply after approval."
  exit 0
fi
TARGET_REAL="$(cd "$TARGET" && pwd -P)"
while IFS= read -r rel; do
  [ -n "$rel" ] || continue
  case "$rel" in /*|*..*) echo "Unsafe path in new-files list: $rel" >&2; exit 1 ;; esac
  p="$TARGET/$rel"
  if [ -f "$p" ] && [ ! -L "$p" ]; then rm -f "$p"; fi
done < "$NEWLIST"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
tar -C "$TMP" -xzf "$BACKUP"
TARGET_BASE="$(basename "$TARGET")"
if [ ! -d "$TMP/$TARGET_BASE" ]; then
  echo "Backup does not contain expected top directory $TARGET_BASE" >&2
  exit 1
fi
tar -C "$(dirname "$TARGET")" -xzf "$BACKUP"
echo "WORKTREE_RESTORE_OK target=$TARGET backup=$BACKUP"
