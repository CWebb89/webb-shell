#!/usr/bin/env bash
# webb-shell verification gate — the AGENTS.md command list as one command.
# Blocking (any failure exits 1): qmllint errors, shell syntax, every node
# test and the Rust telemetry tests. Advisory: the same qmllint pass with
# warnings visible — a --silent clean run says nothing about warnings.
#
# qmllint is always given ABSOLUTE paths. 6.12.0 fails to resolve a file's own
# directory qmldir when the path is relative, "${REPO}/src/theme/Type.qml" and
# "Type.qml" from inside the directory both included, so every `pragma Singleton`
# file reports "not declared as singleton in qmldir". Absolute paths silence all
# ten of those false reports and leave only the real warnings. Do not
# "tidy" the paths below back to relative.
#
# It must also be the Qt6 qmllint. Where qt5-declarative is installed it owns
# /usr/bin/qmllint ("qmllint 1.0"), which cannot parse Qt6 QML at all: it exits
# 255 with no output on every file, so the gate fails while reporting nothing.
# The Qt6 tool ships in /usr/lib/qt6/bin and is not on a non-login PATH.
# Usage: ./tools/verify.sh
set -uo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
export REPO

QMLINT=""
if [ -x /usr/lib/qt6/bin/qmllint ]; then
  QMLINT=/usr/lib/qt6/bin/qmllint
elif command -v qmllint >/dev/null 2>&1; then
  QMLINT="$(command -v qmllint)"
elif [ -x /run/current-system/sw/bin/qmllint ]; then
  QMLINT=/run/current-system/sw/bin/qmllint
else
  QMLINT=qmllint
fi
export QMLINT

QS_BIN="${QS_BIN:-$(command -v qs 2>/dev/null || true)}"
if [ -z "$QS_BIN" ]; then
  for candidate in /usr/bin/qs /usr/lib/qt6/bin/qs /run/current-system/sw/bin/qs; do
    if [ -x "$candidate" ]; then
      QS_BIN="$candidate"
      break
    fi
  done
fi
export QS_BIN

fail=0
fail_step() { printf '%s\n' "$1" | sed 's/^/      /'; }

check() {
  local name="$1"; shift
  local out code
  out="$("$@" 2>&1)"; code=$?
  if [ "$code" -eq 0 ]; then
    printf 'PASS  %-18s\n' "$name"
  else
    printf 'FAIL  %-18s\n' "$name"
    fail_step "$out"
    fail=1
  fi
}

check "qmllint" bash -O globstar -c '"$QMLINT" --silent "$REPO"/shell.qml "$REPO"/Bar.qml "$REPO"/src/**/*.qml'
# bin/webb-shell has no .sh suffix because that is the name the compositor's
# autostart and the docs call it by, so the glob does not reach it.
check "shell syntax" bash -c 'bash -n install.sh portabilize.sh bin/*.sh bin/webb-shell'

check "telemetry syntax" bash -n tools/build-telemetry.sh
check "telemetry tests" ./tools/build-telemetry.sh --test
check "allocator scope" ./tools/build-allocator.sh --test
if command -v c++ >/dev/null && pkg-config --exists Qt6Qml libavutil 2>/dev/null &&
   [[ -x $(pkg-config --variable=libexecdir Qt6Core)/moc ]]; then
  check "video budget scope" bash tools/build-video-budget.sh --test
else
  echo "SKIP  video budget scope (optional: C++, pkg-config, Qt6Qml, moc and libavutil)"
fi

# The systemd unit is the shell's launch path, and it is the one artifact whose
# breakage costs a login rather than a restart. Rendered to a temp dir because
# the checked-in copy still carries the @QS@ / @REPO@ placeholders.
if [ -z "$QS_BIN" ]; then
  printf 'FAIL  %-18s\n' "systemd unit"
  fail_step "qs binary not found (set QS_BIN or add qs to PATH)"
  fail=1
else
  check "systemd unit" bash -c '
    d="$(mktemp -d)"; t="$d/webb-shell.service"
    sed -e "s|@QS@|$QS_BIN|g" -e "s|@REPO@|$REPO|g" "$REPO/systemd/webb-shell.service" > "$t"
    out="$(systemd-analyze --user verify "$t" 2>&1)"; rc=$?
    rm -rf "$d"
    if [ -n "$out" ]; then
      printf "%s\n" "$out"
      exit 1
    fi
    exit $rc
  '
fi

# Every path in the repo resolves from $HOME, Quickshell.shellDir or ShellConfig.
# A literal /home/<user> works on exactly one machine, so the development box's
# own path is precisely what must not ship. The documented placeholders are
# allowed; the files that exist to explain or rewrite the pattern are skipped.
check "portable paths" bash -c '
  hits="$(grep -rEn "/home/[A-Za-z0-9_.-]+" "$REPO" \
    --exclude-dir=.git --exclude-dir=.pi --exclude-dir=reference --exclude-dir=node_modules \
    --exclude=AGENTS.md --exclude=AGENTS-REFERENCE.md --exclude=portabilize.sh \
    --exclude=find-backend.js --exclude=OTHER-PC.md 2>/dev/null \
    | grep -vE "/home/(you|<olduser>|olduser|testuser)" || true)"
  if [ -n "$hits" ]; then
    printf "%s\n" "$hits"
    exit 1
  fi
'

for t in test/*.js; do
  check "$(basename "$t" .js)" node "$t"
done

echo
echo "--- qmllint warnings (advisory, not a failure) ---"
warnings="$(bash -O globstar -c '"$QMLINT" "$REPO"/shell.qml "$REPO"/Bar.qml "$REPO"/src/**/*.qml' 2>&1 || true)"
summary="$(printf '%s\n' "$warnings" | grep -E '^(Warning|Error):' || true)"
if [ -n "$summary" ]; then
  printf '%s\n' "$summary" | sed 's/^/      /'
  printf '      (%s line(s); full output: qmllint "$REPO"/shell.qml "$REPO"/Bar.qml "$REPO"/src/**/*.qml)\n' \
    "$(printf '%s\n' "$summary" | wc -l)"
else
  echo "      none"
fi

echo
if [ "$fail" -eq 0 ]; then
  echo "verify: OK"
else
  echo "verify: FAILED"
fi
exit "$fail"
