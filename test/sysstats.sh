#!/usr/bin/env bash
# Opt-in offscreen SysStats test; no real worker, desktop windows, or GPU.
set -euo pipefail
cd "$(dirname "$0")/.."
qs=$(command -v qs)
d=$(mktemp -d)
trap 'rm -rf -- "$d"' EXIT
mkdir "$d"/{services,state,bin}
cp src/services/SysStats.qml "$d/services/"
echo 'singleton SysStats 1.0 SysStats.qml' > "$d/services/qmldir"
printf '%s\n' 'singleton Popups 1.0 Popups.qml' 'singleton ShellConfig 1.0 ShellConfig.qml' > "$d/state/qmldir"
cat > "$d/state/Popups.qml" <<'QML'
pragma Singleton
import QtQuick
QtObject {
    property bool systemMonitorOpen: false
    property bool lockOpen: false
}
QML
cat > "$d/state/ShellConfig.qml" <<'QML'
pragma Singleton
import QtQuick
QtObject { property string cpuName: "test CPU" }
QML

cat > "$d/bin/webb-telemetry" <<'MOCK'
#!/bin/bash
i=0
while read -r request; do
    echo "$request" >> "$HOME/requests"
    case "$request" in
        record) echo false ;;
        poll) echo '[1,60000,1100,1200]' ;;
        monitor)
            case $((++i)) in
                1|6) gpu='"name":"Intel UHD Graphics 630","temp":61,"usage":null,"power":null,"active":300,"max":1150' ;;
                2) gpu='"name":"NVIDIA Quadro T1000","temp":52,"usage":30,"power":10.1,"active":0,"max":0' ;;
                3) gpu='"name":"NVIDIA Quadro T1000","temp":null,"usage":null,"power":null,"active":0,"max":0,"nvmlError":6' ;;
                4) gpu='"name":"NVIDIA Quadro T1000","temp":null,"usage":0,"power":null,"active":0,"max":0' ;;
                5) gpu='"name":"stale","temp":90,"usage":99,"power":20,"active":0,"max":0' ;;
                *) exit 1 ;;
            esac
            watts=""
            if (( i == 2 )); then watts=",12.54"; fi
            if (( i == 4 )); then watts=",0"; fi
            echo "[2,61000,1100,1200,8000,3000,5000,1000$watts,{$gpu}]" ;;
        *) exit 1 ;;
    esac
done
MOCK
chmod +x "$d/bin/webb-telemetry"
cat > "$d/shell.qml" <<'QML'
import QtQuick
import Quickshell
import "services"
import "state"
ShellRoot {
    property int frames: 0
    Component.onCompleted: SysStats.pollTimer.stop()
    Connections {
        target: SysStats
        // Open during the initial bar request, before its array arrives.
        function onRecordingSample(active: bool) { Popups.systemMonitorOpen = true }
        function onMonitorSampled() {
            console.log("frame", SysStats.gpuName, SysStats.gpuTemp, SysStats.gpuUsage,
                        SysStats.gpuDetail, SysStats.ramUsed, SysStats.fan2, SysStats.cpuDetail)
            frames++
            if (frames === 5) {
                Qt.quit()
                return
            }
            SysStats.poll()
            if (frames === 4) {
                // Reply 5 is already in flight. Reopen before it arrives.
                Popups.systemMonitorOpen = false
                Popups.systemMonitorOpen = true
            }
        }
    }
}
QML
timeout 5s env -i HOME="$d" XDG_RUNTIME_DIR="$d" PATH="$d/bin" LC_ALL=C.UTF-8 \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$d/no-bus" QT_QPA_PLATFORM=offscreen \
    QT_QUICK_BACKEND=software "$qs" -n --no-color -p "$d" > "$d/log" 2>&1 || {
    cat "$d/log" >&2
    exit 1
}
diff -u - <(sed -n 's/^.*frame /frame /p' "$d/log") <<'EXPECTED'
frame Intel UHD Graphics 630 61 null 300/1150 MHz 3000 1200 — W
frame NVIDIA Quadro T1000 52 30 10.1 W 3000 1200 12.5 W
frame NVIDIA Quadro T1000 null null  3000 1200 — W
frame NVIDIA Quadro T1000 null 0  3000 1200 0.0 W
frame Intel UHD Graphics 630 61 null 300/1150 MHz 3000 1200 — W
EXPECTED
diff -u <(printf '%s\n' record poll monitor{,,,,,}) "$d/requests"
echo 'PASS  SysStats frame parsing, GPU switches, missing readings and in-flight opens'
