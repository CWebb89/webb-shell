pragma Singleton
import QtQuick
import Quickshell.Io

// Both the dot and idle inhibition follow this state, even for recorders
// launched outside webb-shell. A failed check is not evidence of an exit.
QtObject {
    id: root

    readonly property bool recording: root._active
    property bool _active: false

    property var samples: Connections {
        target: SysStats
        function onRecordingSample(active) {
            fallback.acceptResult = false
            root._active = active
            watchdog.interval = 5500
            watchdog.restart()
        }
    }

    // Allow startup and a little jitter beyond each five-second tick.
    // Missing, old or stalled worker: revert to the original cadence.
    property Timer watchdog: Timer {
        id: watchdog
        interval: 500
        repeat: true
        running: true
        onTriggered: {
            interval = 5000
            if (!fallback.running) {
                fallback.acceptResult = true
                fallback.running = true
            }
        }
    }

    property var check: Process {
        id: fallback
        property bool acceptResult: false
        command: ["pgrep", "-f", "gpu[-]screen-recorder|wf[-]recorder"]
        stdout: StdioCollector {}
        onExited: function(code, status) {
            // A fresh native sample supersedes an in-flight fallback.
            if (acceptResult && status === 0 && (code === 0 || code === 1))
                root._active = code === 0
        }
    }
}
