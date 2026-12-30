pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io
import "../state"

// System telemetry: CPU/GPU temp+usage, memory, disk free/used, fan RPM.
QtObject {
    id: root

    // Recorder has its own fallback if the worker is unavailable or old.
    signal recordingSample(bool active)
    signal monitorSampled()

    // Publish a whole poll at once: load %, millidegrees C, fan RPMs.
    property var barSample: [0, 0, 0, 0]
    readonly property real cpuUsage: barSample[0]
    readonly property real cpuTemp: barSample[1] / 1000
    // GPU samples are only requested for System Monitor and the lock screen.
    // null is unavailable, not an idle GPU or a zero-degree sensor.
    readonly property var emptyGpu: ({name: "", temp: null, usage: null, power: null, active: 0, max: 0})
    property var gpuSample: emptyGpu
    readonly property var gpuTemp: gpuSample.temp
    readonly property var gpuUsage: gpuSample.usage
    readonly property var gpuPower: gpuSample.power
    // Monitor-only: RAM in MiB, disk in bytes and optional package watts.
    property var monitorSample: [0, 0, 0, 0]
    readonly property real ramTotal: monitorSample[0]
    readonly property real ramUsed: monitorSample[1]
    readonly property int fan1: barSample[2]
    readonly property int fan2: barSample[3]
    // yogafan hwmon reads 0 RPM even when the fans spin (EC auto-control), so
    // activity is derived from heat and sustained load only. Platform profile is
    // deliberately not a term: `balanced` is the default and would pin this true
    // at a 35 °C idle, and a profile name is not evidence the EC spun anything.
    readonly property bool fanActive: fan1 > 0 || fan2 > 0
                                      || cpuTemp >= 50
                                      || cpuUsage >= 25
    readonly property real diskTotal: monitorSample[2]
    readonly property real diskUsed: monitorSample[3]
    readonly property real diskUsedPct: diskTotal > 0 ? diskUsed / diskTotal : 0
    readonly property string cpuName: ShellConfig.cpuName
    readonly property string cpuDetail: monitorSample.length > 4 ? monitorSample[4].toFixed(1) + " W" : "— W"
    readonly property string gpuName: gpuSample.name || "GPU"
    readonly property string gpuDetail: {
        if (root.gpuPower !== null)
            return root.gpuPower.toFixed(1) + " W"
        if (root.gpuSample.max > 0)
            return root.gpuSample.active + "/" + root.gpuSample.max + " MHz"
        return ""
    }

    // Always on: the bar reads fanActive/cpuTemp live, so telemetry can't
    // freeze while only the monitor popup is closed.
    property var pollTimer: Timer {
        interval: 5000
        repeat: true
        running: true
        onTriggered: root.poll(true)
    }

    function poll(checkRecording) {
        // Share an in-flight sample. The lock screen needs the GPU but
        // only System Monitor requests RAM and mounted filesystem usage.
        if (!deadline.running) {
            deadline.start()
            if (worker.running)
                worker.request(checkRecording)
            else
                worker.running = true
        }
    }

    // A single unprivileged worker sleeps on stdin between polls. If it
    // exits or stalls, the next poll starts a fresh one, not a restart loop.
    property var sampleDeadline: Timer {
        id: deadline
        interval: 4000
        onTriggered: worker.running = false
    }

    property var telemetry: Process {
        id: worker
        command: [Quickshell.shellDir + "/bin/webb-telemetry"]
        stdinEnabled: true
        // Each level includes the previous level's readings. Capture the
        // requested level so a racing popup change can't misparse the reply.
        readonly property int wanted: Popups.systemMonitorOpen ? 2 : Popups.lockOpen ? 1 : 0
        // A rapid close/reopen can race even a full monitor reply. Don't
        // seed the new panel with a frame requested before it opened.
        property bool refreshPending: false
        onWantedChanged: {
            refreshPending = wanted === 2
            if (refreshPending) {
                root.gpuSample = root.emptyGpu
                root.monitorSample = root.monitorSample.slice(0, 4)
                root.poll()
            }
        }
        property int sent: 0
        // Send the recording check first on startup and the five-second
        // tick only. Popup opens and upgrades need no extra process scan.
        property bool expectingRecording: false
        function request(checkRecording) {
            sent = wanted
            refreshPending = false
            expectingRecording = !!checkRecording
            worker.write((expectingRecording ? "record\n" : "") + ["poll\n", "lock\n", "monitor\n"][sent])
        }
        onStarted: worker.request(true)
        onExited: deadline.stop()
        stdout: SplitParser {
            onRead: function(line) {
                if (!deadline.running)
                    return
                if (worker.expectingRecording) {
                    worker.expectingRecording = false
                    if (line === "true" || line === "false") {
                        root.recordingSample(line === "true")
                        return
                    }
                    // Older workers ignore "record" and send the array first.
                }
                let values
                try {
                    values = JSON.parse(line)
                } catch (e) {
                    return
                }
                // The monitor's optional fifth number is package watts,
                // immediately before the GPU object. Accept older workers.
                if (!Array.isArray(values) || (values.length !== [4, 5, 9][worker.sent]
                        && !(worker.sent === 2 && values.length === 10 && values[8] >= 0)))
                    return
                const gpu = worker.sent > 0 ? values.pop() : null
                if (worker.sent > 0 && (!gpu || typeof gpu.name !== "string"
                        || ![gpu.active, gpu.max].every(Number.isFinite)
                        || ![gpu.temp, gpu.usage, gpu.power].every(v => v === null || Number.isFinite(v))
                        || (gpu.usage !== null && (gpu.usage < 0 || gpu.usage > 100))))
                    return
                if (!values.every(Number.isFinite) || values[0] < 0 || values[0] > 100)
                    return
                deadline.stop()
                root.barSample = values.slice(0, 4)
                if (gpu && !worker.refreshPending)
                    root.gpuSample = gpu
                if (worker.refreshPending || worker.wanted > worker.sent) {
                    // Upgrade or refresh the in-flight poll immediately.
                    deadline.start()
                    worker.request()
                } else if (worker.sent === 2) {
                    root.monitorSample = values.slice(4)
                    if (Popups.systemMonitorOpen)
                        root.monitorSampled()
                }
            }
        }
    }

    Component.onCompleted: {
        root.poll()
    }
}