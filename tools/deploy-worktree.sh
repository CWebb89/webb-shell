#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 <committed-source-tree> <tree-manifest> <target-worktree> <backup-tar> [--apply]" >&2
  exit 2
}
[ "$#" -ge 4 ] || usage
SRC="$1"; MANIFEST="$2"; TARGET="$3"; BACKUP="$4"; APPLY=0
if [ "${5:-}" = "--apply" ]; then APPLY=1; elif [ -n "${5:-}" ]; then usage; fi
[ -d "$SRC" ] && [ ! -L "$SRC" ] || { echo "Source tree must be a real directory: $SRC" >&2; exit 1; }
[ -f "$MANIFEST" ] && [ ! -L "$MANIFEST" ] || { echo "Manifest must be a regular file: $MANIFEST" >&2; exit 1; }
[ -d "$TARGET" ] && [ ! -L "$TARGET" ] || { echo "Target worktree must be a real directory: $TARGET" >&2; exit 1; }
case "$BACKUP" in "$TARGET"|"$TARGET"/*) echo "Backup must be outside target worktree" >&2; exit 1 ;; esac
case "$TARGET" in "$SRC"|"$SRC"/*|"$SRC"*) echo "Refusing source/target overlap" >&2; exit 1 ;; esac

python3 - "$SRC" "$MANIFEST" <<'PY'
from pathlib import Path
import hashlib, os, stat, sys
src=Path(sys.argv[1]); manifest=Path(sys.argv[2])
paths={}
for idx,line in enumerate(manifest.read_text().splitlines(),1):
    parts=line.split('  ',2)
    if len(parts)!=3: raise SystemExit(f'malformed manifest line {idx}')
    mode,h,rel=parts
    if mode not in ('100644','100755'): raise SystemExit(f'unsupported mode {mode} for {rel}')
    p=src/rel
    if not p.is_file() or p.is_symlink(): raise SystemExit(f'missing/nonregular source file: {rel}')
    got=hashlib.sha256(p.read_bytes()).hexdigest()
    if got!=h: raise SystemExit(f'source hash mismatch: {rel}')
    want=stat.S_IMODE(p.stat().st_mode)
    exp=0o755 if mode=='100755' else 0o644
    if want!=exp: raise SystemExit(f'source mode mismatch: {rel} expected {oct(exp)} got {oct(want)}')
    paths[rel]=mode
seen=set()
for dirpath,dirnames,filenames in os.walk(src, followlinks=False):
    for name in filenames:
        p=Path(dirpath)/name
        rel=p.relative_to(src).as_posix()
        if p.is_symlink(): raise SystemExit(f'source symlink rejected: {rel}')
        seen.add(rel)
extra=sorted(seen-set(paths))
if extra: raise SystemExit(f'source tree has extra files not in manifest: {extra[:10]}')
print('SOURCE_TREE_MANIFEST_OK files=%d'%len(paths))
PY

if [ "$APPLY" -eq 0 ]; then
  echo "DRY_RUN: no target changes made. Re-run with --apply after approval."
  echo "TARGET=$TARGET BACKUP=$BACKUP"
  exit 0
fi

[ ! -e "$BACKUP" ] || { echo "Backup path already exists: $BACKUP" >&2; exit 1; }
mkdir -p "$(dirname "$BACKUP")"
TARGET_PARENT="$(dirname "$TARGET")"
TARGET_BASE="$(basename "$TARGET")"
tar -C "$TARGET_PARENT" -czf "$BACKUP" "$TARGET_BASE"
chmod 600 "$BACKUP"
sha256sum "$BACKUP" > "$BACKUP.sha256"
chmod 600 "$BACKUP.sha256"
echo "WORKTREE_BACKUP=$BACKUP"
echo "WORKTREE_BACKUP_SHA256=$(cut -d' ' -f1 "$BACKUP.sha256")"

NEWLIST="${BACKUP}.new-files.txt"
: > "$NEWLIST"
while read -r mode hash rel; do
  if [ ! -e "$TARGET/$rel" ]; then
    printf '%s\n' "$rel" >> "$NEWLIST"
  fi
done < <(awk '{print $1, $2, $3}' "$MANIFEST")
chmod 600 "$NEWLIST"
echo "NEW_FILES_LIST=$NEWLIST"

python3 - "$SRC" "$TARGET" "$MANIFEST" <<'PY'
from pathlib import Path
import os, shutil, stat, sys
src=Path(sys.argv[1]); target=Path(sys.argv[2]); manifest=Path(sys.argv[3])
for line in manifest.read_text().splitlines():
    mode, _hash, rel = line.split('  ',2)
    perm=0o755 if mode=='100755' else 0o644
    dest=target/rel
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp=dest.with_name(dest.name + '.webb-deploy-tmp')
    if tmp.exists() or tmp.is_symlink(): tmp.unlink()
    shutil.copyfile(src/rel, tmp)
    os.chmod(tmp, perm)
    os.replace(tmp, dest)
print('COPIED_FILES=%d'%len(manifest.read_text().splitlines()))
PY

python3 - "$TARGET" "$MANIFEST" <<'PY'
from pathlib import Path
import hashlib, stat, sys
target=Path(sys.argv[1]); manifest=Path(sys.argv[2])
for line in manifest.read_text().splitlines():
    mode, h, rel = line.split('  ',2)
    p=target/rel
    if not p.is_file() or p.is_symlink(): raise SystemExit(f'target missing/nonregular: {rel}')
    if hashlib.sha256(p.read_bytes()).hexdigest()!=h: raise SystemExit(f'target hash mismatch: {rel}')
    exp=0o755 if mode=='100755' else 0o644
    if stat.S_IMODE(p.stat().st_mode)!=exp: raise SystemExit(f'target mode mismatch: {rel}')
print('TARGET_TREE_VERIFIED_OK files=%d'%len(manifest.read_text().splitlines()))
PY
echo "WORKTREE_DEPLOY_OK target=$TARGET backup=$BACKUP new_files=$NEWLIST"
