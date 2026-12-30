import QtQuick
import Quickshell
import Quickshell.Io

// Preparing a new clip can take longer than the user takes to pick
// another. Retire the old job before starting the latest request.
Process {
    id: job
    required property string helper
    required property string inputPath
    required property string sizeArg
    property string fallback: ""
    property string result: ""
    property bool pending: false

    function refresh() {
        job.result = ""
        if (job.running) {
            job.pending = true
            job.signal(15)
            return
        }
        job.pending = false
        if (job.inputPath !== "") {
            job.command = ["bash", Quickshell.shellDir + "/bin/" + job.helper,
                           job.inputPath, job.sizeArg]
            job.running = true
        }
    }
    onInputPathChanged: Qt.callLater(job.refresh)
    onSizeArgChanged: Qt.callLater(job.refresh)
    stdout: StdioCollector { id: output }
    onExited: function(code) {
        if (job.pending)
            Qt.callLater(job.refresh)
        else
            job.result = code === 0 && output.text.trim() ? output.text.trim() : job.fallback
    }
}
