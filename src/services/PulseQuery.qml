import QtQuick
import Quickshell.Io
import "../state"

// Coalesce bursts without postponing a read indefinitely. Keep one
// trailing read if a request races an in-flight snapshot. A transient
// failure must recover even if the server sends no further events.
Process {
    id: query
    required property bool retryEnabled
    property bool listResult: true
    property bool pending: false
    property double lastRead: 0
    signal result(var value)

    property Timer deferred: Timer {
        onTriggered: {
            if (query.retryEnabled)
                query.request()
        }
    }

    function changed() {
        if (deferred.running) return
        const period = Popups.audioOpen ? 2000 : 10000
        const elapsed = Math.max(0, Date.now() - lastRead)
        deferred.interval = Math.max(120, period - elapsed)
        deferred.start()
    }

    function request() {
        deferred.stop()
        if (running) {
            pending = true
            return
        }
        lastRead = Date.now()
        running = true
    }

    stdout: StdioCollector { id: output }
    onExited: function(code) {
        if (pending) {
            pending = false
            Qt.callLater(query.request)
            return
        }
        const text = output.text.trim()
        if (code === 0 && text) {
            if (!listResult) {
                result(text)
                return
            }
            let rows
            try {
                rows = JSON.parse(text)
            } catch (e) { /* retry below */ }
            if (Array.isArray(rows)) {
                result(rows)
                return
            }
        }
        changed()
    }
}
