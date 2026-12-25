#!/usr/bin/env bash
# Remove the native Arch package for the Webb-shell software backend while
# preserving administrative state and restoring any pre-existing paths captured
# by install-package.sh.
#
# Usage:
#   sudo bash packaging/arch/uninstall-package.sh --apply [--backup <install-backup-dir>]
set -euo pipefail

APPLY=0
BACKUP=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --backup) BACKUP="${2:-}"; shift 2 ;;
    *) echo "Usage: sudo bash $0 --apply [--backup <install-backup-dir>]" >&2; exit 2 ;;
  esac
done
[ "$(id -u)" -eq 0 ] || { echo "Run with sudo and explicit approval" >&2; exit 1; }
[ "$APPLY" -eq 1 ] || { echo "Refusing without --apply (stops services and removes package)" >&2; exit 2; }

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
REMOVE_BACKUP="/var/backups/webb-shell-arch-remove-$STAMP"
install -d -m 0700 -o root -g root "$REMOVE_BACKUP"
if [ -d /var/lib/webb-shell-admin ]; then
  cp -a /var/lib/webb-shell-admin "$REMOVE_BACKUP/state"
  echo "STATE_BACKUP=$REMOVE_BACKUP/state"
fi

systemctl disable --now webb-packages-admin.service 2>/dev/null || true
TARGET_USER="${SUDO_USER:-}"
if [ -n "$TARGET_USER" ] && [ "$TARGET_USER" != root ]; then
  TARGET_UID="$(id -u "$TARGET_USER")"
  if [ -S "/run/user/$TARGET_UID/bus" ]; then
    runuser -u "$TARGET_USER" -- env XDG_RUNTIME_DIR="/run/user/$TARGET_UID" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$TARGET_UID/bus" \
      systemctl --user disable --now webb-backend.service 2>/dev/null || true
  fi
fi
pacman -Rns --noconfirm webb-shell-backend
if [ -n "$BACKUP" ] && [ -f "$BACKUP/existing-paths.txt" ]; then
  while IFS= read -r p; do
    [ -n "$p" ] || continue
    if [ -e "$BACKUP/files$p" ]; then
      mkdir -p "$(dirname "$p")"
      cp -a "$BACKUP/files$p" "$p"
      echo "RESTORED=$p"
    fi
  done < "$BACKUP/existing-paths.txt"
fi
systemctl daemon-reload
echo "PACKAGE_REMOVED=webb-shell-backend"
echo "ADMIN_STATE_PRESERVED=/var/lib/webb-shell-admin (or $REMOVE_BACKUP/state)"
echo "UNINSTALL_OK"
