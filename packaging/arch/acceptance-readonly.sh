#!/usr/bin/env bash
# Read-only acceptance check for the native Arch Webb-shell package.
#
# Run as the desktop user, not root:
#   bash packaging/arch/acceptance-readonly.sh
# Optional expected release digests may be supplied in the environment:
#   WEBB_ADMIN_SHA256, WEBB_BACKEND_SHA256, WEBB_DBUS_CONF_SHA256, WEBB_POLKIT_SHA256
set -euo pipefail

EXPECTED_ADMIN_PKG_SHA="${WEBB_ADMIN_SHA256:-}"
EXPECTED_BACKEND_PKG_SHA="${WEBB_BACKEND_SHA256:-}"
EXPECTED_DBUS_CONF_SHA="${WEBB_DBUS_CONF_SHA256:-}"
EXPECTED_POLKIT_SHA="${WEBB_POLKIT_SHA256:-}"
SERVICE=org.webbshell.Packages
OBJECT=/org/webbshell/Packages
IFACE=org.webbshell.Packages1

call() {
  busctl --user --json=short --timeout=60s call "$SERVICE" "$OBJECT" "$IFACE" "$@"
}

check_sha() {
  local file="$1" expected="$2" label="$3"
  [ -f "$file" ] || { echo "FAIL $label missing: $file" >&2; exit 1; }
  if [ -n "$expected" ]; then
    [ "$(sha256sum "$file" | cut -d' ' -f1)" = "$expected" ] || { echo "FAIL $label checksum" >&2; exit 1; }
  fi
}

[ "$(id -u)" -ne 0 ] || { echo "Run this read-only acceptance script as the desktop user, not root." >&2; exit 1; }
pacman -Qkk webb-shell-backend >/dev/null || { echo "FAIL installed package files" >&2; exit 1; }
check_sha /usr/bin/webb-admin "$EXPECTED_ADMIN_PKG_SHA" "webb-admin"
check_sha /usr/bin/webb-backend "$EXPECTED_BACKEND_PKG_SHA" "webb-backend"
check_sha /usr/share/dbus-1/system.d/org.webbshell.PackagesAdmin.conf "$EXPECTED_DBUS_CONF_SHA" "D-Bus policy"
check_sha /usr/share/polkit-1/actions/org.webbshell.Packages.policy "$EXPECTED_POLKIT_SHA" "PolicyKit action"
[ -x /usr/bin/systemd-run ] || { echo "FAIL /usr/bin/systemd-run missing" >&2; exit 1; }
ENV="$(systemctl show -p Environment --value webb-packages-admin.service)"
SERVICE_PATH="$(printf '%s\n' "$ENV" | tr ' ' '\n' | sed -n 's/^PATH=//p' | head -1)"
FOUND_SYSTEMD_RUN=0
old_ifs=$IFS; IFS=:
for d in $SERVICE_PATH; do if [ -x "$d/systemd-run" ]; then FOUND_SYSTEMD_RUN=1; break; fi; done
IFS=$old_ifs
[ "$FOUND_SYSTEMD_RUN" -eq 1 ] || { echo "FAIL systemd-run not in admin service PATH=$SERVICE_PATH" >&2; exit 1; }
systemctl is-active --quiet webb-packages-admin.service || { echo "FAIL webb-packages-admin inactive" >&2; exit 1; }
systemctl --user is-active --quiet webb-backend.service || { echo "FAIL user webb-backend inactive" >&2; exit 1; }
pkaction --action-id org.webbshell.Packages.admin --verbose 2>&1 | grep -q 'auth_admin_keep' || { echo "FAIL PolicyKit action defaults" >&2; exit 1; }

OS="$(call GetOs | jq -er '.data[0]')"
[ "$OS" = arch ] || { echo "FAIL GetOs=$OS" >&2; exit 1; }
BACKEND="$(call GetBackend | jq -er '.data[0]')"
[ "$BACKEND" = pacman ] || { echo "FAIL GetBackend=$BACKEND" >&2; exit 1; }
CAPS="$(call GetCapabilities | jq -er '.data[0] | fromjson')"
printf '%s' "$CAPS" | jq -e '.os=="arch" and .backend=="pacman" and .selectedPackages==true and .generations==false and .selectedPackagesScope=="explicit_installed" and (.operations | index("install")) != null and (.operations | index("remove")) != null' >/dev/null || { echo "FAIL capabilities=$CAPS" >&2; exit 1; }
SELECTED="$(call GetSelectedPackages | jq -cer '.data[0]')"
python3 - "$SELECTED" <<'PY'
import json, subprocess, sys
selected = set(json.loads(sys.argv[1]))
explicit = set(subprocess.check_output(['pacman','-Qqe'], text=True).splitlines())
if selected != explicit:
    raise SystemExit(f'FAIL selected packages differ: missing={sorted(explicit-selected)[:5]} extra={sorted(selected-explicit)[:5]}')
if len(selected) == 0:
    raise SystemExit('FAIL explicit installed package list is empty')
print(f'EXPLICIT_PACKAGES_OK count={len(selected)}')
PY
SEARCH="$(call Search s bash | jq -er '.data[0] | fromjson')"
printf '%s' "$SEARCH" | jq -e 'type=="array" and length > 0' >/dev/null || { echo "FAIL Search bash" >&2; exit 1; }
PREVIEW="$(call PreviewOperation ss install bash | jq -er '.data[0]')"
printf '%s' "$PREVIEW" | grep -q 'pacman transaction preview (install' || { echo "FAIL preview marker" >&2; exit 1; }
printf '%s' "$PREVIEW" | grep -q 'No database refresh' || { echo "FAIL preview no-refresh note" >&2; exit 1; }
ACTIVE="$(call GetActiveOperation | jq -er '.data[0]')"
[ "$ACTIVE" = null ] || { echo "FAIL active operation not null: $ACTIVE" >&2; exit 1; }
echo "ARCH_READONLY_ACCEPTANCE_OK os=$OS backend=$BACKEND selected_scope=explicit_installed active=null"
echo "Preview excerpt:"
printf '%s\n' "$PREVIEW" | head -5
