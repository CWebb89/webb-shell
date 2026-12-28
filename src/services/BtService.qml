pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Bluetooth
import Quickshell.Io
import "BtModel.js" as BtModel

// BlueZ pushes state through Quickshell. Only explicit actions spawn commands.
// Keep adapter and device operations in separate, timeout-bounded queues so a
// slow pairing cannot block the radio controls or incoming device updates.
QtObject {
    id: root

    // 0.3.2's qmltypes returns an unqualified BluetoothAdapter here, but
    // declares qs::bluetooth::BluetoothAdapter and an opaque devices model.
    // qmllint disable unresolved-type
    readonly property var adapter: Bluetooth.defaultAdapter
    // qmllint enable unresolved-type
    readonly property string adapterName: adapter ? adapter.name : ""

    // Show the requested toggle state until the adapter queue drains. Never
    // assign to the native properties here: bluetoothctl owns the write.
    property var _powerRequest: null
    property var _discoverableRequest: null
    property var _pairableRequest: null
    readonly property bool btEnabled: _powerRequest ?? (!!adapter && adapter.enabled)
    readonly property bool discoverable: _discoverableRequest ?? (!!adapter && adapter.discoverable)
    readonly property bool pairable: _pairableRequest ?? (!!adapter && adapter.pairable)

    property var discoveredDevices: []
    property var _removing: ({})
    onAdapterChanged: root.discoveredDevices = []
    onBtEnabledChanged: if (!root.btEnabled) root.discoveredDevices = []

    readonly property var allDevices: adapter
        ? BtModel.deviceRows(adapter.devices.values, root.discoveredDevices, root._removing)
        : []
    readonly property bool headphonesConnected: root.btEnabled && root.allDevices.some(
        device => device.connected && BtModel.isHeadphoneName(device.name))

    property bool scanning: false
    // MAC of the device whose action is running; "" when that queue is idle.
    property string busyMac: ""
    // Last failed command's message, shown in the popup until it ages out.
    property string lastError: ""

    property var errorTimer: Timer {
        interval: 8000
        repeat: false
        running: false
        onTriggered: root.lastError = ""
    }

    // ── Scan timer (auto-stop scanning after 12s) ───────────
    property var scanTimer: Timer {
        interval: 12000
        repeat: false
        running: false
        onTriggered: root.stopScan()
    }

    // ── Scan process (bounded; --timeout flushes device lines over a pipe) ──
    property var scanProc: Process {
        command: ["bluetoothctl", "--timeout", "12", "scan", "on"]
        running: false
        stdout: SplitParser {
            onRead: function(line) {
                // Lines bluetoothctl emits during discovery:
                //   [NEW] Device <MAC> <Name>      (name is the dashes MAC if none)
                //   [CHG] Device <MAC> Name: <Name>
                //   [CHG] Device <MAC> RSSI: -50   (every other property)
                // Only NEW and a Name/Alias change carry a name; treating any
                // other CHG tail as the name put "RSSI: -50" in the list.
                var t = line.replace(/\x1b\[[0-9;]*m/g, "").trim()
                var di = t.indexOf("Device ")
                if (di < 0) return
                var rest = t.substring(di + 7).trim()
                var sp = rest.indexOf(" ")
                var mac = (sp < 0 ? rest : rest.substring(0, sp)).trim()
                if (!BtModel.isAddress(mac)) return

                var tail = sp < 0 ? "" : rest.substring(sp + 1).trim()
                var name = ""
                if (t.indexOf("[NEW]") === 0) {
                    if (tail !== "" && !/^[A-Za-z][A-Za-z ]*: /.test(tail)) name = tail
                } else if (tail.indexOf("Name:") === 0) {
                    name = tail.substring(5).trim()
                } else if (tail.indexOf("Alias:") === 0) {
                    name = tail.substring(6).trim()
                } else {
                    return
                }
                name = BtModel.displayName(name)

                var current = root.discoveredDevices.slice()
                for (var i = 0; i < current.length; i++) {
                    if (current[i].mac !== mac) continue
                    if (name === "" || current[i].name !== "") return
                    current[i] = { mac: mac, name: name }
                    root.discoveredDevices = current
                    return
                }
                current.push({ mac: mac, name: name })
                root.discoveredDevices = current
            }
        }
        onStarted: { root.scanning = true; root.scanTimer.restart() }
        onExited: {
            root.scanning = false
            root.scanTimer.stop()
        }
    }

    // ── Adapter queue ───────────────────────────────────────
    property var systemProc: Process {
        command: []
        running: false
        stdout: StdioCollector { onStreamFinished: root._sysOutput = this.text || "" }
        stderr: StdioCollector { onStreamFinished: root._sysErrors = this.text || "" }
        onExited: function(exitCode) {
            var job = root._systemQueue.shift()
            root._systemBusy = false
            root._finish(job, exitCode, root._sysOutput, root._sysErrors)
            root._pumpSystem()
            if (root._systemQueue.length === 0) {
                root._powerRequest = null
                root._discoverableRequest = null
                root._pairableRequest = null
            }
        }
    }
    property var _systemQueue: []
    property bool _systemBusy: false
    property string _sysOutput: ""
    property string _sysErrors: ""

    // ── Device queue ────────────────────────────────────────
    property var actionProc: Process {
        command: []
        running: false
        stdout: StdioCollector { onStreamFinished: root._actOutput = this.text || "" }
        stderr: StdioCollector { onStreamFinished: root._actErrors = this.text || "" }
        onExited: function(exitCode) {
            var job = root._deviceQueue.shift()
            root._deviceBusy = false
            if (job.label === "remove")
                root._removing = root._withoutKey(root._removing, job.mac)
            root._finish(job, exitCode, root._actOutput, root._actErrors)
            root._pumpDevice()
            if (root._deviceQueue.length === 0)
                root.busyMac = ""
        }
    }
    property var _deviceQueue: []
    property bool _deviceBusy: false
    property string _actOutput: ""
    property string _actErrors: ""

    function _enqueueSystem(command, label, quiet) {
        _systemQueue.push({ command: command, label: label, quiet: quiet === true })
        _pumpSystem()
    }

    function _pumpSystem() {
        if (_systemBusy || _systemQueue.length === 0) return
        _systemBusy = true
        systemProc.command = _systemQueue[0].command
        systemProc.running = true
    }

    function _enqueueDevice(command, mac, label) {
        _deviceQueue.push({ command: command, mac: mac, label: label, quiet: false })
        _pumpDevice()
    }

    function _pumpDevice() {
        if (_deviceBusy || _deviceQueue.length === 0) return
        var job = _deviceQueue[0]
        _deviceBusy = true
        root.busyMac = job.mac
        actionProc.command = job.command
        actionProc.running = true
    }

    function _finish(job, exitCode, out, err) {
        if (exitCode === 0) {
            if (!job.quiet) root.lastError = ""
            return
        }
        if (job.quiet) return
        root.lastError = root._errorText(job, out, err)
        root.errorTimer.restart()
        root._dropQueued(job.mac)
    }

    function _dropQueued(mac) {
        if (!mac || mac === "") return
        var kept = []
        for (var i = 0; i < _deviceQueue.length; i++) {
            if (_deviceQueue[i].mac !== mac) kept.push(_deviceQueue[i])
        }
        _deviceQueue = kept
        root._removing = root._withoutKey(root._removing, mac)
    }

    function _withoutKey(map, key) {
        var out = ({})
        for (var k in map) if (k !== key) out[k] = map[k]
        return out
    }

    function _errorText(job, out, err) {
        var raw = (String(err || "").trim() !== "" ? err : out).replace(/\x1b\[[0-9;]*m/g, "")
        var lines = String(raw).trim().split("\n")
        for (var i = 0; i < lines.length; i++) {
            var line = lines[i].trim()
            if (line !== "") return line
        }
        return "Bluetooth " + job.label + " failed"
    }

    // ── Public API ───────────────────────────────────────────
    function startScan() {
        if (root.scanning || !root.btEnabled) return
        root.discoveredDevices = []
        // rfkill unblock is a no-op if already unblocked; ensures a soft-blocked
        // radio (stale between toggle and scan) doesn't fail silently.
        _enqueueSystem(["timeout", "5", "rfkill", "unblock", "bluetooth"], "scan", true)
        Delay.run(400, function() { scanProc.running = false; scanProc.running = true })
    }

    function stopScan() {
        if (!root.scanning) return
        // BlueZ answers `scan off` with org.bluez.Error.Failed when discovery
        // already ended on its own, which is the normal end of a bounded scan
        // rather than a failure worth showing.
        _enqueueSystem(["timeout", "5", "bluetoothctl", "scan", "off"], "scan", true)
        scanProc.running = false
        root.scanning = false
    }

    function setPowered(on) {
        // Unblock rfkill when turning on — a soft-blocked radio rejects `power on`
        // with org.bluez.Error.Failed. No-op if already unblocked; no sudo needed.
        if (on)
            _enqueueSystem(["timeout", "5", "rfkill", "unblock", "bluetooth"], "power")
        _enqueueSystem(["timeout", "8", "bluetoothctl", "power", on ? "on" : "off"], "power")
        root._powerRequest = on
        if (!on) root.scanning = false
    }

    function setDiscoverable(on) {
        _enqueueSystem(["timeout", "8", "bluetoothctl", "discoverable", on ? "on" : "off"], "discoverable")
        root._discoverableRequest = on
    }

    function setPairable(on) {
        _enqueueSystem(["timeout", "8", "bluetoothctl", "pairable", on ? "on" : "off"], "pairable")
        root._pairableRequest = on
    }

    function connectDevice(mac) {
        _enqueueDevice(["timeout", "25", "bluetoothctl", "connect", mac], mac, "connect")
    }

    function disconnectDevice(mac) {
        _enqueueDevice(["timeout", "10", "bluetoothctl", "disconnect", mac], mac, "disconnect")
    }

    function removeDevice(mac) {
        root.discoveredDevices = root.discoveredDevices.filter(function(d) { return d.mac !== mac })
        var removing = Object.assign({}, root._removing)
        removing[mac] = true
        root._removing = removing
        _enqueueDevice(["timeout", "8", "bluetoothctl", "remove", mac], mac, "remove")
    }

    // Pairing without trust leaves a device that will not reconnect on its own;
    // pair, then trust, then connect, the same sequence blueman and gnome run.
    function pairDevice(mac) {
        _enqueueDevice(["timeout", "35", "bluetoothctl", "pair", mac], mac, "pair")
        _enqueueDevice(["timeout", "10", "bluetoothctl", "trust", mac], mac, "trust")
        _enqueueDevice(["timeout", "25", "bluetoothctl", "connect", mac], mac, "connect")
    }

    function deviceIcon(name) {
        if (!name) return "\uf294"
        var lower = name.toLowerCase()
        if (BtModel.isHeadphoneName(name)) return "\uf025"
        if (lower.indexOf("speaker") >= 0 || lower.indexOf("sound") >= 0) return "\uf028"
        if (lower.indexOf("keyboard") >= 0 || lower.indexOf("key") >= 0) return "\uf11c"
        if (lower.indexOf("mouse") >= 0) return "\uf245"
        if (lower.indexOf("phone") >= 0 || lower.indexOf("mobile") >= 0) return "\uf3cd"
        if (lower.indexOf("watch") >= 0 || lower.indexOf("band") >= 0) return "\uf21e"
        if (lower.indexOf("game") >= 0 || lower.indexOf("controller") >= 0) return "\uf11b"
        return "\uf294"
    }
}
