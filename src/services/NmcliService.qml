pragma Singleton
import QtQuick
import Quickshell.Io
import "../state"

// Nmcli service — pure QML Process-based network management
QtObject {
    id: root

    // ── Public state ─────────────────────────────────────────
    property var networks: []
    property bool wifiEnabled: true
    property bool scanning: false
    property bool connecting: false
    property string connectingSsid: ""
    property string activeSsid: ""
    property string ipAddress: ""
    property string gateway: ""
    property string dns: ""
    property string macAddress: ""
    property string interfaceName: ""
    property string connectError: ""
    property string _connectErrText: ""
    property bool _initialScanDone: false
    // Rolling history of the connected network's signal %, newest last.
    // Updated on every rescan while the popup is open → the strength graph.
    property var signalHistory: []

    // ── Scan timer (rescan while popup open) ────────────────
    property var scanTimer: Timer {
        interval: 3000
        repeat: true
        running: Popups.wifiOpen
        onTriggered: rescan()
    }

    // ── Scan process ─────────────────────────────────────────
    // Each scan is built into a scratch list and committed on exit, so networks
    // that vanished disappear, and a disconnect clears every inUse flag instead
    // of leaving the old active row true whenever its signal did not improve.
    property var _scanNets: []
    property bool _rescanQueued: false

    property var scanProc: Process {
        command: ["nmcli", "-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list"]
        running: false
        stdout: SplitParser {
            onRead: function(line) {
                var t = line.trim()
                var i, idx, cur, nextSignal
                if (t === "") return
                var parts = root.splitTerse(t)
                if (parts.length < 4) return
                var inUseStr = parts[0].trim()
                var ssid = parts[1]
                var signalStr = parts[2].trim()
                var security = parts.slice(3).join(":").trim()
                if (ssid === "" || ssid === "--") return
                var inUse = inUseStr === "*"
                var signal = parseInt(signalStr) || 0
                var secured = security !== "" && security !== "--"

                var nets = root._scanNets
                idx = -1
                for (i = 0; i < nets.length; i++) {
                    if (nets[i].ssid === ssid) { idx = i; break }
                }
                if (idx === -1) {
                    nets.push({ ssid: ssid, signal: signal, secured: secured, inUse: inUse })
                } else {
                    cur = nets[idx]
                    nextSignal = cur.signal
                    if (inUse) nextSignal = signal
                    else if (!cur.inUse && signal > cur.signal) nextSignal = signal
                    nets[idx] = {
                        ssid: ssid,
                        signal: nextSignal,
                        secured: cur.secured || secured,
                        inUse: cur.inUse || inUse
                    }
                }
                root._scanNets = nets
            }
        }
        onStarted: {
            root.scanning = true
            root._scanNets = []
        }
        onExited: {
            var j, active, hist
            root.scanning = false
            var nets = root._scanNets.slice()
            nets.sort(function(a, b) {
                if (a.inUse !== b.inUse) return a.inUse ? -1 : 1
                return b.signal - a.signal
            })
            root.networks = nets

            active = null
            for (j = 0; j < nets.length; j++) {
                if (nets[j].inUse) { active = nets[j]; break }
            }
            root.activeSsid = active ? active.ssid : ""

            if (active) {
                hist = root.signalHistory.slice()
                hist.push(active.signal)
                if (hist.length > 40) hist.shift()
                root.signalHistory = hist
                refreshDetails()
            } else {
                if (root.signalHistory.length > 0)
                    root.signalHistory = []
                clearDetails()
            }

            if (root._rescanQueued) {
                root._rescanQueued = false
                scanProc.running = true
            }
        }
    }

    // ── Connection process ──────────────────────────────────
    // The PSK is written to nmcli's stdin, never argv: `nmcli device wifi
    // connect <ssid> password <psk>` leaves the passphrase readable in
    // /proc/<pid>/cmdline for the life of the call. --ask is what makes nmcli
    // read the secret from stdin, and this nmcli has no --passwd-file.
    property string _pendingSsid: ""
    property string _pendingPassword: ""
    property string _connectSsid: ""

    property var connectProc: Process {
        command: []
        running: false
        stdinEnabled: true
        stderr: StdioCollector { onStreamFinished: root._connectErrText = text }
        onStarted: {
            root.connecting = true
            root.connectingSsid = root._connectSsid
            root.connectError = ""
            root._connectErrText = ""
            if (root._pendingPassword !== "") {
                connectProc.write(root._pendingPassword + "\n")
                root._pendingPassword = ""
            }
        }
        onExited: function(exitCode) {
            root.connecting = false
            if (exitCode !== 0) {
                var msg = (root._connectErrText || "").trim().split("\n")[0] || ""
                root.connectError = msg.length > 0
                    ? (msg.length > 72 ? msg.substring(0, 72) + "…" : msg)
                    : "Could not connect to network"
                if (root.connectingSsid !== "")
                    root._pendingSsid = root.connectingSsid
            }
            Delay.run(1500, function() { rescan() })
        }
    }

    // ── Detail fetch process ─────────────────────────────────
    // The device is resolved in the same call rather than cached from a previous
    // answer. `nmcli device show` with no device argument prints every device,
    // loopback included, and the parse below keeps the LAST match — so the first
    // refresh cached `lo` and every later one asked about loopback, reporting
    // 127.0.0.1 as the Wi-Fi address for the rest of the session.
    property var detailProc: Process {
        command: []
        running: false
        stdout: StdioCollector {
            onStreamFinished: {
                var text = detailProc.stdout.text || ""
                if (text === "") {
                    root.ipAddress = ""
                    root.gateway = ""
                    root.dns = ""
                    root.macAddress = ""
                    root.interfaceName = ""
                    return
                }
                var ip = "", gw = "", dnsList = "", mac = ""
                var lines = text.split("\n")
                for (var i = 0; i < lines.length; i++) {
                    var line = lines[i].trim()
                    if (line.indexOf("IP4.ADDRESS") === 0) {
                        var val = line.substring(line.indexOf(":") + 1).trim()
                        ip = val.split("/")[0] || ""
                    }
                    if (line.indexOf("IP4.GATEWAY") === 0) {
                        gw = line.substring(line.indexOf(":") + 1).trim()
                        if (gw === "--") gw = ""
                    }
                    if (line.indexOf("IP4.DNS") === 0) {
                        var d = line.substring(line.indexOf(":") + 1).trim()
                        if (d !== "--") dnsList = dnsList ? dnsList + ", " + d : d
                    }
                    if (line.indexOf("GENERAL.HWADDR") === 0) {
                        mac = line.substring(line.indexOf(":") + 1).trim()
                    }
                    if (line.indexOf("GENERAL.DEVICE") === 0) {
                        root.interfaceName = line.substring(line.indexOf(":") + 1).trim()
                    }
                }
                root.ipAddress = ip
                root.gateway = gw
                root.dns = dnsList
                root.macAddress = mac
            }
        }
    }

    // ── Wi-Fi radio toggle ──────────────────────────────────
    property var radioProc: Process {
        command: []
        running: false
        onExited: {
            checkProc.running = true
        }
    }

    property var checkProc: Process {
        command: ["nmcli", "radio", "wifi"]
        running: false
        stdout: SplitParser {
            onRead: function(line) {
                var trimmed = line.trim()
                root.wifiEnabled = (trimmed === "enabled")
                if (root.wifiEnabled && !root._initialScanDone) {
                    root._initialScanDone = true
                    Delay.run(300, function() { rescan() })
                }
            }
        }
    }

    // ── Disconnect process ─────────────────────────────────
    // Disconnect the device rather than a profile named by SSID: the active
    // NetworkManager connection name need not equal the SSID (renamed or
    // externally created profiles), and connection down <ssid> then fails.
    property var discProc: Process {
        command: []
        running: false
        onExited: function(exitCode) {
            if (exitCode === 0) {
                clearLinkState()
                Delay.run(300, function() { rescan() })
            } else {
                Delay.run(1000, function() { rescan() })
            }
        }
    }

    // ── Public API ───────────────────────────────────────────
    // nmcli -t escapes colons INSIDE values as \:; split on unescaped
    // colons only so SSIDs/names containing ':' keep field alignment.
    function splitTerse(line) {
        var parts = [], cur = ""
        for (var i = 0; i < line.length; i++) {
            var c = line.charAt(i)
            if (c === "\\" && i + 1 < line.length) { cur += line.charAt(++i); continue }
            if (c === ":") { parts.push(cur); cur = ""; continue }
            cur += c
        }
        parts.push(cur)
        return parts
    }

    function rescan() {
        if (scanProc.running) { root._rescanQueued = true; return }
        root._rescanQueued = false
        scanProc.running = true
    }

    function connectTo(ssid, password) {
        root._connectSsid = ssid
        root._pendingSsid = ""
        root._pendingPassword = password || ""
        connectProc.command = root._pendingPassword !== ""
            ? ["nmcli", "--ask", "device", "wifi", "connect", ssid]
            : ["nmcli", "device", "wifi", "connect", ssid]
        connectProc.running = false
        connectProc.running = true
    }

    function clearDetails() {
        root.ipAddress = ""
        root.gateway = ""
        root.dns = ""
        root.macAddress = ""
        root.interfaceName = ""
    }

    function clearLinkState() {
        var nets = root.networks.slice()
        var i
        for (i = 0; i < nets.length; i++)
            nets[i] = { ssid: nets[i].ssid, signal: nets[i].signal,
                        secured: nets[i].secured, inUse: false }
        root.networks = nets
        root.activeSsid = ""
        root.signalHistory = []
        clearDetails()
    }

    function disconnect() {
        if (root.activeSsid === "") return
        discProc.command = ["sh", "-c",
            "dev=$(nmcli -t -f DEVICE,TYPE,STATE device status "
            + "| grep -m1 -E ':wifi:connected$' | cut -d: -f1); "
            + "[ -z \"$dev\" ] && exit 0; "
            + "exec nmcli device disconnect \"$dev\""]
        discProc.running = false
        discProc.running = true
    }

    function refreshDetails() {
        detailProc.command = ["sh", "-c",
            "dev=$(nmcli -t -f DEVICE,TYPE,STATE device status "
            + "| grep -m1 -E ':(wifi|ethernet):connected$' | cut -d: -f1); "
            + "[ -n \"$dev\" ] && nmcli -t device show \"$dev\""]
        detailProc.running = false
        detailProc.running = true
    }

    function toggleWifi() {
        radioProc.command = root.wifiEnabled
            ? ["nmcli", "radio", "wifi", "off"]
            : ["nmcli", "radio", "wifi", "on"]
        radioProc.running = false
        radioProc.running = true
    }

    // Current signal % of the connected network (0 if none).
    function activeSignal() {
        var nets = root.networks
        for (var i = 0; i < nets.length; i++) {
            if (nets[i].inUse) return nets[i].signal || 0
        }
        var h = root.signalHistory
        return h.length > 0 ? h[h.length - 1] : 0
    }
}