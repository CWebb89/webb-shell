#!/usr/bin/env bash
# Opt-in QML smoke test, not a second desktop shell. No session bus, windows,
# live Pulse server or physical devices. Run: bash test/pulse-service.sh
set -euo pipefail
cd "$(dirname "$0")/.."
qs=$(command -v qs)
d=$(mktemp -d)
trap 'if [[ -n ${pid:-} ]]; then wait "$pid" || :; fi; rm -rf -- "$d"' EXIT
mkdir "$d"/{services,state,mock}
cp src/services/{PulseService,PulseQuery,Delay}.qml "$d/services/"
grep -E ' (PulseService|Delay) |^PulseQuery ' src/services/qmldir > "$d/services/qmldir"
echo 'singleton Popups 1.0 Popups.qml' > "$d/state/qmldir"
printf '%s\n' 'pragma Singleton' 'import QtQuick' 'QtObject { property bool audioOpen: false }' > "$d/state/Popups.qml"

# Even an accidental new command cannot find a real pactl on this PATH.
ln -s "$(command -v env)" "$d/mock/env"
mkfifo "$d/events"
cat > "$d/mock/pactl" <<'MOCK'
#!/bin/bash
echo "$*" >> "$HOME/calls"
case "${!#}" in
    subscribe)
        exec 3<> "$HOME/events"
        while read -r line <&3; do echo "$line"; done ;;
    sinks) echo "$(<"$HOME/sinks")" ;;
    cards|sources) echo '[]' ;;
    get-default-*) echo test ;;
    *) exit 1 ;;
esac
MOCK
chmod +x "$d/mock/pactl"

cat > "$d/shell.qml" <<'QML'
import QtQuick
import Quickshell
import "services"
import "state"
ShellRoot {
    property bool phones: PulseService.headphonesConnected
    Connections {
        target: PulseService
        function onSinksChanged() {
            const rows = PulseService.usableDevices(PulseService.sinks)
            console.log("state", rows.length, rows[0]?.index, PulseService.headphonesConnected)
            if (PulseService.headphonesConnected && !Popups.audioOpen) {
                Popups.audioOpen = true
                PulseService.refresh()
            } else if (Popups.audioOpen && !rows.length) {
                Qt.quit()
            }
        }
    }
}
QML

echo '[{"index":1,"name":"test","active_port":"speaker"}]' > "$d/sinks"
# Hold both ends so a slow or failed launch cannot block the driver.
exec 3<> "$d/events"
timeout 10s env -i HOME="$d" XDG_RUNTIME_DIR="$d" PATH="$d/mock" LC_ALL=C.UTF-8 \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$d/no-bus" QT_QPA_PLATFORM=offscreen \
    QT_QUICK_BACKEND=software "$qs" -n --no-color -p "$d" > "$d/log" 2>&1 3>&- &
pid=$!
await_line() {
    for ((i=0; i<100; ++i)); do
        if [[ $(grep -Fc "$1" "$d/log") -ge ${2:-1} ]]; then return; fi
        sleep .05
    done
    cat "$d/log" >&2
    return 1
}
await_line 'state 1 1 false'
printf '%s\n' '{"on":"client","event":"new"}' '{"on":"source","event":"new"}' >&3
sleep .3
[[ $(wc -l < "$d/calls") == 2 ]] # subscribe + initial sink only
echo '[{"index":1,"name":"test"},{"index":8,"name":"test","active_port":"jack","ports":[{"name":"jack","type":"Headphones"}]}]' > "$d/sinks"
echo '{"on":"sink","event":"new"}' >&3
# Hot-plug snapshot, then the immediate open refresh.
await_line 'state 1 8 true' 2
sleep .1
[[ $(wc -l < "$d/calls") == 8 ]]
echo '[{"index":8,"name":"test","active_port":"speaker"}]' > "$d/sinks"
for ((i=0; i<25; ++i)); do echo '{"on":"sink","event":"change"}' >&3; done
await_line 'state 1 8 false'
[[ $(wc -l < "$d/calls") == 9 ]]
echo '[]' > "$d/sinks"
echo '{"on":"sink","event":"remove"}' >&3
wait "$pid"
pid=
await_line 'state 0 undefined false'
echo 'PASS  PulseService event filtering, ports, open, coalescing and removal'
