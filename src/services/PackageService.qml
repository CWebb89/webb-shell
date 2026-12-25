pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

QtObject {
    id: root

    readonly property string helper:
        Quickshell.shellDir + "/bin/packages.sh"

    // Operating system and capability information

    property string os: "unknown"
    property string backend: "unknown"
    property string transport: "unknown"

    property bool supported: false
    property bool declarative: false
    property bool searchSupported: false
    property bool selectedSupported: false
    property bool generationsSupported: false
    property string selectedPackagesScope: "unsupported"
    property var operations: []
    property bool adminAvailable: false
    property string adminError: ""
    property bool capabilitiesReady: false

    // Package data

    property var results: []
    property var installed: []
    property var generations: []

    // Application state

    property string query: ""
    property string error: ""
    property string searchError: ""
    property bool selectionsReady: false

    // Operation state

    property var activeOperation: null
    property var lastOperation: null
    property var operationHistory: []
    property string operationName: ""
    property string operationStatusError: ""
    property bool operationRequestPending: false
    property bool operationRequestUncertain: false
    property string pendingAction: ""
    property string pendingAttribute: ""
    property string pendingToken: ""

    // Transaction preview state (preview is read-only and never mutates)

    property string operationPreview: ""
    property string operationPreviewError: ""
    property bool operationPreviewPending: false
    property string previewAction: ""
    property string previewAttribute: ""

    property int pollAttempts: 0

    signal previewReady(string action, string attribute, string preview, string error)

    readonly property var currentOperation:
        activeOperation !== null ? activeOperation : lastOperation

    readonly property bool searching: searchProc.running
    readonly property bool loadingInstalled: installedProc.running
    readonly property bool loadingGenerations: generationsProc.running

    readonly property bool operationRunning:
        operationRequestPending
        || (activeOperation !== null && isActiveOperation(activeOperation))

    readonly property bool operationAwaitingAuthorization:
        activeOperation !== null
        && (activeOperation.state === "queued"
            || activeOperation.state === "awaiting_authorization")

    readonly property bool canOperate:
        supported
        && capabilitiesReady
        && adminAvailable
        && operations.length > 0
        && !operationRunning

    readonly property int resultCount: results.length
    readonly property int installedCount: installed.length

    function supportsOperation(kind) {
        return root.operations.indexOf(kind) !== -1
    }

    function isActiveOperation(operation) {
        if (!operation || typeof operation !== "object")
            return false

        return operation.state === "queued"
            || operation.state === "awaiting_authorization"
            || operation.state === "running"
    }

    function operationKindLabel(kind) {
        switch (kind) {
        case "install": return "Install"
        case "remove": return "Remove"
        case "rebuild": return "Rebuild NixOS"
        case "update": return "Update flake inputs"
        case "rollback": return "Rollback NixOS"
        default: return String(kind || "Operation")
        }
    }

    function operationStateLabel(state) {
        switch (state) {
        case "queued": return "Queued"
        case "awaiting_authorization": return "Waiting for authorization"
        case "running": return "Running"
        case "succeeded": return "Succeeded"
        case "failed": return "Failed"
        case "cancelled": return "Cancelled"
        case "interrupted": return "Interrupted"
        default: return String(state || "Unknown")
        }
    }

    function operationLabel(operation) {
        if (!operation || typeof operation !== "object")
            return ""

        var label = root.operationKindLabel(operation.kind)

        if (operation.target && String(operation.target) !== "")
            label += ": " + String(operation.target)

        return label
    }

    function makeToken() {
        return "op-" + Date.now().toString(36) + "-"
            + Math.random().toString(36).slice(2, 12)
    }

    function isValidPackageTarget(value) {
        var pkg = String(value || "")
        if (pkg.length === 0 || pkg.length > 256)
            return false
        // Backend validation remains authoritative; this only rejects unsafe
        // characters while allowing Arch names containing + or @ and nested
        // Nix attributes containing dots.
        return /^[A-Za-z0-9@._+:-]+$/.test(pkg)
    }

    function clearPendingRequest() {
        root.pendingAction = ""
        root.pendingAttribute = ""
        root.pendingToken = ""
        root.operationRequestUncertain = false
    }

    function isDefiniteRequestRejection(message) {
        var lower = String(message || "").toLowerCase()
        var codes = [
            "invalid_target", "invalid_token", "unsupported_operation",
            "token_conflict", "busy", "access_denied",
            "caller_identity_unavailable", "lock_unavailable",
            "unknown_operation", "operation_running"
        ]
        return codes.some(function(code) {
            return lower.indexOf(code) !== -1
        })
    }

    function requestOperationPreview(action, attribute) {
        if (previewProc.running)
            return false

        root.operationPreview = ""
        root.operationPreviewError = ""
        root.operationPreviewPending = true
        root.previewAction = String(action || "")
        root.previewAttribute = String(attribute || "")
        root.error = ""

        previewProc.command = [
            root.helper,
            "preview-operation",
            root.previewAction,
            root.previewAttribute
        ]
        previewProc.running = true
        return true
    }

    function scheduleNextPoll() {
        if (!root.activeOperation || !root.isActiveOperation(root.activeOperation))
            return

        root.pollAttempts = Math.min(root.pollAttempts + 1, 8)
        var delay = Math.min(3000, Math.round(750 * Math.pow(1.5, root.pollAttempts)))
        pollTimerObj.interval = delay
        if (pollTimerObj.running)
            pollTimerObj.restart()
    }

    // JSON parsing

    function parseJson(text, fallback) {
        try {
            return JSON.parse(text)
        } catch (e) {
            root.error = "Invalid backend response: " + e
            return fallback
        }
    }

    function parseOperation(text) {
        var data = null

        try {
            data = JSON.parse(String(text || ""))
        } catch (e) {
            root.reportError("Package operation", "Invalid operation response: " + e)
            return null
        }

        if (!data || typeof data !== "object"
                || typeof data.id !== "string"
                || typeof data.state !== "string") {
            root.reportError("Package operation", "Malformed operation response")
            return null
        }

        return data
    }

    function reportError(operation, message) {
        root.error = operation + ": " +
            (String(message || "").trim() || "Unknown error")

        console.warn("PackageService:", root.error)
    }

    // Backend information

    function refreshInfo() {
        if (infoProc.running)
            return

        root.error = ""
        infoProc.running = true
    }

    function refreshOperationStatus() {
        if (!root.capabilitiesReady)
            return

        if (activeProc.running || recentProc.running)
            return

        if (!root.adminAvailable && root.activeOperation === null) {
            // Keep the last known history/last result while the service is
            // unavailable instead of discarding useful context.
            return
        }

        activeProc.running = true
    }

    function refreshRecentOperations() {
        if (recentProc.running)
            return

        if (!root.adminAvailable && root.activeOperation === null)
            return

        recentProc.running = true
    }

    // Package search

    function search(value) {
        if (!root.searchSupported || searchProc.running)
            return

        root.query = String(value || "").trim()
        root.error = ""
        root.searchError = ""
        root.results = []

        if (root.query === "")
            return

        searchProc.command = [
            root.helper,
            "search",
            root.query
        ]

        searchProc.running = true
    }

    // Selected/installed packages

    function refreshInstalled() {
        if (!root.selectedSupported || installedProc.running)
            return

        root.selectionsReady = false
        installedProc.running = true
    }

    function isInstalled(attribute) {
        return root.installed.indexOf(attribute) !== -1
    }

    // System generations

    function refreshGenerations() {
        if (!root.generationsSupported || generationsProc.running)
            return

        generationsProc.running = true
    }

    function refresh() {
        root.refreshInfo()
        root.refreshOperationStatus()
    }

    // Operation application

    function applyOperation(operation, fromPoll) {
        if (!operation || typeof operation !== "object" || !operation.id)
            return

        root.operationStatusError = ""
        root.operationName = root.operationLabel(operation)

        if (root.isActiveOperation(operation)) {
            root.activeOperation = operation
            if (!pollTimerObj.running) {
                root.pollAttempts = 0
                pollTimerObj.interval = 750
                pollTimerObj.start()
            }
            return
        }

        root.activeOperation = null
        root.lastOperation = operation
        root.pollAttempts = 0
        pollTimerObj.stop()

        root.refreshRecentOperations()

        if (operation.state === "succeeded") {
            if (root.selectedSupported)
                root.refreshInstalled()
            if (root.generationsSupported)
                root.refreshGenerations()
        }

        if (!fromPoll)
            root.operationStatusError = ""
    }

    function pollActiveOperation() {
        if (!root.activeOperation || pollProc.running)
            return

        if (!root.isActiveOperation(root.activeOperation)) {
            pollTimerObj.stop()
            return
        }

        pollProc.command = [
            root.helper,
            "operation",
            root.activeOperation.id
        ]
        pollProc.running = true
    }

    function cancelOperation() {
        if (!root.activeOperation || cancelProc.running)
            return false

        if (root.activeOperation.state !== "queued"
                && root.activeOperation.state !== "awaiting_authorization")
            return false

        cancelProc.command = [
            root.helper,
            "cancel-operation",
            root.activeOperation.id
        ]
        cancelProc.running = true
        return true
    }

    // Package operations

    function runOperation(action, attribute) {
        if (!root.canOperate || root.operationRequestPending)
            return false

        if (!root.supportsOperation(action)
                || ["install", "remove", "rebuild", "update", "rollback"].indexOf(action) === -1) {
            root.reportError("Package operation", "Unsupported operation")
            return false
        }

        var pkg = String(attribute || "")

        if (action === "install" || action === "remove") {
            if (!root.selectionsReady || root.loadingInstalled)
                return false

            if (!root.isValidPackageTarget(pkg)) {
                root.reportError("Package operation", "Invalid package target")
                return false
            }

            if (action === "install" && root.isInstalled(pkg))
                return false

            if (action === "remove" && !root.isInstalled(pkg))
                return false
        }

        if (requestProc.running)
            return false

        var token = root.pendingToken !== ""
                && root.pendingAction === action
                && root.pendingAttribute === pkg
            ? root.pendingToken
            : root.makeToken()

        root.pendingAction = action
        root.pendingAttribute = pkg
        root.pendingToken = token
        root.operationRequestUncertain = false
        root.operationName = root.operationKindLabel(action)
            + (pkg !== "" ? ": " + pkg : "")
        root.operationStatusError = ""
        root.error = ""
        root.operationRequestPending = true

        requestProc.command = [
            root.helper,
            "request-operation",
            action,
            pkg,
            token
        ]
        requestProc.running = true

        console.log("PackageService: Requesting operation", root.operationName)
        return true
    }

    function installPackage(attribute) {
        return root.runOperation("install", attribute)
    }

    function removePackage(attribute) {
        return root.runOperation("remove", attribute)
    }

    function rebuildSystem() {
        return root.runOperation("rebuild", "")
    }

    function updateInputs() {
        return root.runOperation("update", "")
    }

    function rollbackSystem() {
        return root.runOperation("rollback", "")
    }

    // Capability process

    property var infoProc: Process {
        command: [root.helper, "info"]

        stdout: StdioCollector {
            id: infoOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: infoError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            root.capabilitiesReady = true

            if (exitCode !== 0) {
                root.supported = false
                root.adminAvailable = false
                root.selectionsReady = false
                root.operations = []
                root.searchSupported = false
                root.selectedSupported = false
                root.generationsSupported = false
                root.transport = "unknown"
                root.selectedPackagesScope = "unsupported"

                root.reportError(
                    "Backend detection",
                    infoError.text
                )

                return
            }

            var data = root.parseJson(infoOutput.text, null)

            if (!data || typeof data !== "object") {
                root.supported = false
                root.adminAvailable = false
                root.selectionsReady = false
                root.operations = []
                root.selectedPackagesScope = "unsupported"
                return
            }

            root.os = data.os || "unknown"
            root.backend = data.backend || "unknown"
            root.transport = data.transport || "unknown"
            root.supported = data.supported === true
            root.declarative = data.declarative === true
            root.searchSupported = data.search === true
            root.selectedSupported = data.selectedPackages === true
            root.generationsSupported = data.generations === true
            root.selectedPackagesScope = String(
                data.selectedPackagesScope
                || (data.declarative === true
                    ? "declarative_selection"
                    : (data.backend === "pacman" || data.os === "arch"
                        ? "explicit_installed"
                        : "unsupported"))
            )
            root.operations = Array.isArray(data.operations)
                ? data.operations
                : []
            root.adminAvailable = data.adminAvailable === true
            root.adminError = String(data.adminError || "")

            console.log("PackageService: OS =", root.os)
            console.log("PackageService: Backend =", root.backend)
            console.log("PackageService: Transport =", root.transport)
            console.log("PackageService: Admin available =", root.adminAvailable)
            console.log("PackageService: Operations =", root.operations.join(","))

            if (root.supported) {
                if (root.selectedSupported)
                    root.refreshInstalled()
                if (root.generationsSupported)
                    root.refreshGenerations()
            } else {
                root.selectionsReady = false
            }

            root.refreshOperationStatus()
        }
    }

    // Search process

    property var searchProc: Process {
        stdout: StdioCollector {
            id: searchOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: searchError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            if (exitCode !== 0) {
                var message = String(searchError.text || "").trim()
                root.searchError = message || "Package search failed"
                root.reportError(
                    "Package search",
                    root.searchError
                )

                return
            }

            var data = root.parseJson(searchOutput.text, null)

            if (!Array.isArray(data)) {
                root.searchError = "Invalid package list"
                root.reportError(
                    "Package search",
                    root.searchError
                )

                return
            }

            root.searchError = ""
            root.results = data

            console.log(
                "PackageService: Search returned",
                root.resultCount,
                "packages"
            )
        }
    }

    // Installed/selected packages process

    property var installedProc: Process {
        command: [root.helper, "installed"]

        stdout: StdioCollector {
            id: installedOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: installedError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            if (exitCode !== 0) {
                root.selectionsReady = false

                root.reportError(
                    "Selected packages",
                    installedError.text
                )

                return
            }

            var data = root.parseJson(installedOutput.text, null)

            if (!Array.isArray(data)
                    || !data.every(function(value) {
                        return typeof value === "string"
                    })) {
                root.selectionsReady = false

                root.reportError(
                    "Selected packages",
                    "Invalid selected package list"
                )

                return
            }

            root.installed = data
            root.selectionsReady = true

            console.log(
                "PackageService: Selected packages =",
                root.installedCount
            )
        }
    }

    // System generations process

    property var generationsProc: Process {
        command: [root.helper, "generations"]

        stdout: StdioCollector {
            id: generationsOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: generationsError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            if (exitCode !== 0) {
                root.reportError(
                    "System generations",
                    generationsError.text
                )

                return
            }

            var data = root.parseJson(generationsOutput.text, null)

            if (!Array.isArray(data)) {
                root.reportError(
                    "System generations",
                    "Invalid generation list"
                )

                return
            }

            root.generations = data

            console.log(
                "PackageService: Generations =",
                root.generations.length
            )
        }
    }

    // Operation request process

    property var requestProc: Process {
        stdout: StdioCollector {
            id: requestOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: requestError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            root.operationRequestPending = false

            if (exitCode !== 0) {
                var message = String(requestError.text || "").trim()

                root.reportError(
                    "Package operation",
                    message
                )

                if (root.isDefiniteRequestRejection(message)) {
                    root.clearPendingRequest()
                    root.operationName = ""
                } else {
                    root.operationRequestUncertain = true
                    root.operationStatusError = "The request response was not "
                        + "received. Retrying the same operation reuses its "
                        + "request token; checking backend status."
                    root.refreshOperationStatus()
                }

                return
            }

            var operation = root.parseOperation(requestOutput.text)

            if (!operation) {
                root.operationRequestUncertain = true
                root.operationStatusError = "The operation response could not "
                    + "be read. Retrying the same operation reuses its request "
                    + "token; checking backend status."
                root.refreshOperationStatus()
                return
            }

            root.clearPendingRequest()
            root.applyOperation(operation, false)
            console.log(
                "PackageService: Operation accepted",
                operation.id,
                operation.state
            )
        }
    }

    // Operation status polling process

    property var pollProc: Process {
        stdout: StdioCollector {
            id: pollOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: pollError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            if (exitCode !== 0) {
                var message = String(pollError.text || "").trim()
                root.operationStatusError = "Operation status: " + message
                if (message.indexOf("unknown_operation") !== -1) {
                    root.refreshOperationStatus()
                } else {
                    root.scheduleNextPoll()
                }
                return
            }

            var operation = null

            try {
                operation = JSON.parse(String(pollOutput.text || "null"))
            } catch (e) {
                root.operationStatusError = "Operation status: malformed response: " + e
                root.scheduleNextPoll()
                return
            }

            if (!operation || typeof operation !== "object") {
                root.applyOperation(
                    {
                        id: root.activeOperation ? root.activeOperation.id : "",
                        state: "interrupted",
                        errorCode: "operation_not_found",
                        error: "The active operation is no longer recorded"
                    },
                    true
                )
                root.refreshOperationStatus()
                return
            }

            if (!operation.id) {
                root.operationStatusError = "Operation status: malformed response"
                root.scheduleNextPoll()
                return
            }

            root.applyOperation(operation, true)
            if (root.activeOperation !== null
                    && root.isActiveOperation(root.activeOperation))
                root.scheduleNextPoll()
        }
    }

    property var pollTimerObj: Timer {
        interval: 750
        repeat: true

        onTriggered: root.pollActiveOperation()
    }

    // Read-only transaction preview process

    property var previewProc: Process {
        stdout: StdioCollector {
            id: previewOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: previewError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            root.operationPreviewPending = false

            var preview = ""
            var errorText = ""

            if (exitCode !== 0) {
                errorText = String(previewError.text || "").trim()
                    || "Transaction preview unavailable"
                root.operationPreviewError = errorText
                root.reportError("Operation preview", errorText)
            } else {
                preview = String(previewOutput.text || "").trim()
                root.operationPreview = preview
            }

            root.previewReady(
                root.previewAction,
                root.previewAttribute,
                preview,
                errorText
            )
        }
    }

    // Operation cancellation process

    property var cancelProc: Process {
        stdout: StdioCollector {
            id: cancelOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: cancelError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            if (exitCode !== 0) {
                root.reportError("Cancellation", cancelError.text)
                return
            }

            var operation = root.parseOperation(cancelOutput.text)

            if (operation)
                root.applyOperation(operation, true)
        }
    }

    // Active/recent operation recovery processes

    property var activeProc: Process {
        command: [root.helper, "active-operation"]

        stdout: StdioCollector {
            id: activeOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: activeError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            if (exitCode !== 0) {
                if (root.activeOperation !== null)
                    root.operationStatusError = "Operation status: "
                        + String(activeError.text || "").trim()
                root.refreshRecentOperations()
                return
            }

            var operation = null

            try {
                operation = JSON.parse(String(activeOutput.text || "null"))
            } catch (e) {
                if (root.activeOperation !== null)
                    root.operationStatusError = "Operation status: malformed response: " + e
                root.refreshRecentOperations()
                return
            }

            if (operation && typeof operation === "object" && operation.id) {
                root.applyOperation(operation, false)
            } else if (root.activeOperation === null) {
                root.operationStatusError = ""
            }

            root.refreshRecentOperations()
        }
    }

    property var recentProc: Process {
        command: [root.helper, "recent-operations", "10"]

        stdout: StdioCollector {
            id: recentOutput
            waitForEnd: true
        }

        stderr: StdioCollector {
            id: recentError
            waitForEnd: true
        }

        onExited: function(exitCode) {
            if (exitCode !== 0)
                return

            var data = null

            try {
                data = JSON.parse(String(recentOutput.text || "[]"))
            } catch (e) {
                return
            }

            if (!Array.isArray(data))
                return

            root.operationHistory = data

            if (root.activeOperation === null && data.length > 0) {
                root.lastOperation = data[0]
                root.operationName = root.operationLabel(data[0])
            }

            if (!root.adminAvailable && data.length > 0)
                root.operationHistory = data
        }
    }

    Component.onCompleted: root.refresh()
}
