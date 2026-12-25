#!/usr/bin/env bash
# Install the native Arch package for the Webb-shell software backend.
#
# Usage:
#   WEBB_BACKEND_PKG_SHA256=<sha256> sudo bash packaging/arch/install-package.sh \
#     --apply [--enable-services] [package.pkg.tar.zst]
#
# --apply is mandatory for any system change. The expected package digest comes
# from WEBB_BACKEND_PKG_SHA256 or from a <package>.sha256 sidecar file. Existing
# files are backed up under /var/backups/webb-shell-arch-install-<stamp> before
# installing. Only the local package transaction is used (no -Sy/-Syu).
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd)"
PKG=""
APPLY=0
ENABLE=0
for arg in "$@"; do
  case "$arg" in
    --apply) APPLY=1 ;;
    --enable-services) ENABLE=1 ;;
    -*) ;;
    *) PKG="$arg" ;;
  esac
done
[ "$(id -u)" -eq 0 ] || { echo "Run with sudo and explicit approval: WEBB_BACKEND_PKG_SHA256=<sha256> sudo bash $0 --apply [--enable-services] [package]" >&2; exit 1; }
[ "$APPLY" -eq 1 ] || { echo "Refusing without --apply (installs package files and reloads systemd units)" >&2; exit 2; }

if [ -z "$PKG" ]; then
  PKG="$(find "$SCRIPT_DIR" -maxdepth 1 -type f -name 'webb-shell-backend-*.pkg.tar.zst' -printf '%T@ %p\n' 2>/dev/null | sort -nr | head -1 | cut -d' ' -f2- || true)"
fi
[ -n "$PKG" ] || { echo "Package path not supplied and no packaging/arch/webb-shell-backend-*.pkg.tar.zst found" >&2; exit 1; }
[ -f "$PKG" ] || { echo "Package missing: $PKG" >&2; exit 1; }
PKG="$(readlink -f "$PKG")"

EXPECTED_PKG_SHA="${WEBB_BACKEND_PKG_SHA256:-}"
if [ -z "$EXPECTED_PKG_SHA" ] && [ -f "$PKG.sha256" ]; then
  EXPECTED_PKG_SHA="$(awk 'NF {print $1; exit}' "$PKG.sha256")"
fi
[ -n "$EXPECTED_PKG_SHA" ] || {
  echo "Set WEBB_BACKEND_PKG_SHA256 or place a .sha256 sidecar next to $PKG" >&2
  exit 1
}
PKG_SHA="$(sha256sum "$PKG" | cut -d' ' -f1)"
[ "$PKG_SHA" = "$EXPECTED_PKG_SHA" ] || { echo "Package checksum mismatch expected=$EXPECTED_PKG_SHA actual=$PKG_SHA" >&2; exit 1; }

for p in /usr/bin/webb-admin /usr/bin/webb-backend /usr/share/dbus-1/system.d/org.webbshell.PackagesAdmin.conf /usr/share/polkit-1/actions/org.webbshell.Packages.policy /usr/lib/systemd/system/webb-packages-admin.service /usr/lib/systemd/user/webb-backend.service /etc/dbus-1/system.d/org.webbshell.PackagesAdmin.conf; do
  if [ -e "$p" ]; then echo "EXISTING_PATH=$p"; fi
done
if [ -e /etc/dbus-1/system.d/org.webbshell.PackagesAdmin.conf ]; then
  if ! cmp -s /etc/dbus-1/system.d/org.webbshell.PackagesAdmin.conf "$REPO_ROOT/backend/policies/org.webbshell.PackagesAdmin.conf"; then
    echo "Existing /etc D-Bus policy differs; refusing to overwrite" >&2
    exit 1
  fi
fi
if [ -e /usr/share/polkit-1/actions/org.webbshell.Packages.policy ]; then
  if ! cmp -s /usr/share/polkit-1/actions/org.webbshell.Packages.policy "$REPO_ROOT/backend/policies/org.webbshell.Packages.policy"; then
    echo "Existing PolicyKit action differs; refusing to overwrite" >&2
    exit 1
  fi
fi

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP="/var/backups/webb-shell-arch-install-$STAMP"
install -d -m 0700 -o root -g root "$BACKUP"
install -d -m 0700 -o root -g root "$BACKUP/files"
for p in /usr/bin/webb-admin /usr/bin/webb-backend /usr/share/dbus-1/system.d/org.webbshell.PackagesAdmin.conf /usr/share/polkit-1/actions/org.webbshell.Packages.policy /usr/lib/systemd/system/webb-packages-admin.service /usr/lib/systemd/user/webb-backend.service /etc/dbus-1/system.d/org.webbshell.PackagesAdmin.conf; do
  if [ -e "$p" ]; then
    mkdir -p "$BACKUP/files$(dirname "$p")"
    cp -a "$p" "$BACKUP/files$p"
    echo "$p" >> "$BACKUP/existing-paths.txt"
  fi
done
if [ -d /var/lib/webb-shell-admin ]; then
  cp -a /var/lib/webb-shell-admin "$BACKUP/state"
fi
(
  cd "$BACKUP"
  find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 -r sha256sum > SHA256SUMS
  if [ -s SHA256SUMS ]; then
    sha256sum -c SHA256SUMS --quiet
  fi
)
echo "ARCH_INSTALL_BACKUP=$BACKUP"

# Local package transaction only: no -Sy, no -Syu, no database refresh.
pacman -U --noconfirm "$PKG"
pacman -Qkk webb-shell-backend

for p in /usr/bin/webb-admin /usr/bin/webb-backend /usr/share/dbus-1/system.d/org.webbshell.PackagesAdmin.conf /usr/share/polkit-1/actions/org.webbshell.Packages.policy; do
  [ -e "$p" ] || { echo "Missing installed path: $p" >&2; exit 1; }
done
[ -x /usr/bin/webb-admin ] && [ -x /usr/bin/webb-backend ] || { echo "Installed binaries are not executable" >&2; exit 1; }
systemctl daemon-reload
echo "PACKAGE_INSTALLED=webb-shell-backend"
if [ "$ENABLE" -eq 1 ]; then
  systemctl enable --now webb-packages-admin.service
  echo "ADMIN_SERVICE_ENABLED=webb-packages-admin.service"
else
  echo "Services not enabled/started. After approval run:"
  echo "  sudo systemctl enable --now webb-packages-admin.service"
fi
echo "After approval as the desktop user run:"
echo "  systemctl --user daemon-reload && systemctl --user enable --now webb-backend.service"
echo "Removal: sudo bash $SCRIPT_DIR/uninstall-package.sh --apply [--backup $BACKUP]"
echo "INSTALL_OK backup=$BACKUP"
