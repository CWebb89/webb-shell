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

    // Publish a whole poll at once: load %, millidegrees C, fan RPMs.
    property var barSample: [0, 0, 0, 0]
    readonly property real cpuUsage: barSample[0]
    readonly property real cpuTemp: barSample[1] / 1000
    // GPU samples are only requested for System Monitor and the lock screen.
    property var gpuSample: ({name: "", temp: 0, usage: 0, power: 0, active: 0, max: 0})
    readonly property real gpuTemp: gpuSample.temp
    readonly property real gpuUsage: gpuSample.usage
    readonly property real gpuPower: gpuSample.power
    readonly property real gpuActMhz: gpuSample.active
    readonly property real gpuMaxMhz: gpuSample.max
    // Last complete monitor-only response: RAM in MiB and disk in bytes.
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
    readonly property string gpuName: gpuSample.name || ShellConfig.gpuName

    // The GPU card's subtitle. On Intel the clock is the only live number next
    // to the residency-derived load, so it goes where the model name would.
    readonly property string gpuDetail: {
        if (root.gpuName !== "Intel" || root.gpuMaxMhz <= 0)
            return root.gpuName
        return "Intel · " + Math.round(root.gpuActMhz) + "/"
               + Math.round(root.gpuMaxMhz) + " MHz"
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
        property int sent: 0
        // Send the recording check first on startup and the five-second
        // tick only. Popup opens and upgrades need no extra process scan.
        property bool expectingRecording: false
        function request(checkRecording) {
            sent = wanted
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
                if (!Array.isArray(values) || values.length !== [4, 5, 9][worker.sent])
                    return
                // Frame: four bar numbers, optional four monitor numbers,
                // then one GPU object on both lock and monitor requests.
                const gpu = worker.sent > 0 ? values.pop() : null
                if (worker.sent > 0 && (!gpu || typeof gpu.name !== "string"
                        || ![gpu.temp, gpu.usage, gpu.power, gpu.active, gpu.max].every(Number.isFinite)
                        || gpu.usage < 0 || gpu.usage > 100))
                    return
                if (!values.every(Number.isFinite) || values[0] < 0 || values[0] > 100)
                    return
                deadline.stop()
                root.barSample = values.slice(0, 4)
                if (gpu)
                    root.gpuSample = gpu
                if (worker.sent === 2)
                    root.monitorSample = values.slice(4)
                if (worker.wanted > worker.sent) {
                    // Upgrade a narrower in-flight poll immediately.
                    deadline.start()
                    worker.request()
                }
            }
        }
    }

    Component.onCompleted: {
        root.poll()
    }
}