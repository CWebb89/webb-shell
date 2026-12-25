import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import "../theme"
import "../state"
import "../services"
import "../components"

PanelWindow {
    id: root

    property int activeTab: 0

    property string pendingAction: ""
    property string pendingAttribute: ""

    readonly property var tabs: [
        "Browse",
        "Selected",
        "System",
        "Activity"
    ]

    function tabAllowed(index) {
        if (index === 1)
            return PackageService.selectedSupported

        if (index === 2)
            return PackageService.generationsSupported

        return true
    }

    function ensureActiveTab() {
        if (!root.tabAllowed(root.activeTab))
            root.activeTab = 0
    }

    function formatTimestamp(value) {
        if (!value)
            return ""

        var date = new Date(Number(value))

        if (isNaN(date.getTime()))
            return ""

        return date.toLocaleString()
    }

    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }

    color: "transparent"
    visible: Popups.softwareOpen
    focusable: true
    exclusionMode: ExclusionMode.Ignore

    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "webb-shell:software"
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

    function close() {
        Popups.softwareOpen = false
    }

    function runSearch() {
        PackageService.search(searchInput.text)
    }

    // Native operation confirmation.

    function clearPendingOperation() {
        root.pendingAction = ""
        root.pendingAttribute = ""
    }

    function cancelConfirmation() {
        confirmDialog.close()
        root.clearPendingOperation()

        if (root.visible)
            focusTimer.restart()
    }

    function openConfirmation(action, pkg, preview) {
        confirmDialog.destructive = false
        confirmDialog.cancelLabel = "Cancel"

        var previewDetail = String(preview || "").trim()
        var extra = previewDetail !== "" ? "\n\n" + previewDetail : ""

        switch (action) {
        case "install":
            confirmDialog.title = "Install package"
            confirmDialog.description = PackageService.declarative
                ? "Add " + pkg + " to your NixOS configuration?"
                : "Install " + pkg + " with pacman?"
            confirmDialog.detail = (PackageService.declarative
                ? "A system rebuild is required to install this package."
                : "This package transaction requires administrative authorization.") + extra
            confirmDialog.confirmLabel = "Install"
            break

        case "remove":
            confirmDialog.title = "Remove package"
            confirmDialog.description = PackageService.declarative
                ? "Remove " + pkg + " from your NixOS configuration?"
                : "Remove " + pkg + " with pacman?"
            confirmDialog.detail = (PackageService.declarative
                ? "A system rebuild is required to apply the removal."
                : "This package transaction requires administrative authorization.") + extra
            confirmDialog.confirmLabel = "Remove"
            confirmDialog.destructive = true
            break

        case "rebuild":
            confirmDialog.title = "Rebuild NixOS"
            confirmDialog.description =
                "Build and activate your current NixOS configuration?"
            confirmDialog.detail =
                "This may download packages and restart system services." + extra
            confirmDialog.confirmLabel = "Rebuild"
            break

        case "update":
            confirmDialog.title = "Update flake inputs"
            confirmDialog.description =
                "Update your pinned flake dependencies?"
            confirmDialog.detail =
                "The current lock file will be backed up. "
                + "A rebuild is required to activate updates." + extra
            confirmDialog.confirmLabel = "Update inputs"
            break

        case "rollback":
            confirmDialog.title = "Rollback NixOS"
            confirmDialog.description =
                "Activate the previous NixOS system generation?"
            confirmDialog.detail =
                "Your configuration source files and flake.lock "
                + "will not be reverted." + extra
            confirmDialog.confirmLabel = "Rollback"
            confirmDialog.destructive = true
            break

        default:
            root.clearPendingOperation()
            return
        }

        root.pendingAction = action
        root.pendingAttribute = pkg

        focusTimer.stop()
        confirmDialog.open()
    }

    function requestOperation(action, attribute) {
        if (!root.visible
                || Popups.lockOpen
                || !PackageService.canOperate
                || confirmDialog.visible)
            return

        var pkg = String(attribute || "")

        if (action === "install" || action === "remove") {
            if (!PackageService.selectionsReady
                    || PackageService.loadingInstalled)
                return

            if (!PackageService.isValidPackageTarget(pkg))
                return
        }

        root.pendingAction = action
        root.pendingAttribute = pkg
        focusTimer.stop()

        if (!PackageService.requestOperationPreview(action, pkg)) {
            root.clearPendingOperation()
            if (root.visible)
                focusTimer.restart()
        }
    }

    function executePendingOperation() {
        var action = root.pendingAction
        var attribute = root.pendingAttribute

        root.clearPendingOperation()

        if (!root.visible
                || Popups.lockOpen
                || !PackageService.canOperate)
            return

        var started = PackageService.runOperation(
            action,
            attribute
        )

        if (started)
            root.close()
        else
            focusTimer.restart()
    }

    function installPackage(attribute) {
        root.requestOperation("install", attribute)
    }

    function removePackage(attribute) {
        root.requestOperation("remove", attribute)
    }

    function rebuildSystem() {
        root.requestOperation("rebuild", "")
    }

    function updateInputs() {
        root.requestOperation("update", "")
    }

    function rollbackSystem() {
        root.requestOperation("rollback", "")
    }

    onVisibleChanged: {
        if (visible) {
            root.ensureActiveTab()
            PackageService.refresh()
            PackageService.refreshOperationStatus()
            focusTimer.restart()
        } else {
            focusTimer.stop()
            confirmDialog.close()
            root.clearPendingOperation()
        }
    }

    Connections {
        target: PackageService

        function onCapabilitiesReadyChanged() {
            root.ensureActiveTab()
        }

        function onSelectedSupportedChanged() {
            root.ensureActiveTab()
        }

        function onGenerationsSupportedChanged() {
            root.ensureActiveTab()
        }

        function onPreviewReady(action, attribute, preview, errorText) {
            if (action !== root.pendingAction
                    || attribute !== root.pendingAttribute)
                return

            if (errorText !== "") {
                root.clearPendingOperation()
                if (root.visible)
                    focusTimer.restart()
                return
            }

            root.openConfirmation(action, attribute, preview)
        }
    }

    Timer {
        id: focusTimer
        interval: 100
        repeat: false

        onTriggered: {
            if (!root.visible || confirmDialog.visible)
                return

            if (root.activeTab === 0)
                searchInput.forceActiveFocus()
            else
                keyboardTarget.forceActiveFocus()
        }
    }

    MouseArea {
        anchors.fill: parent
        onClicked: root.close()
    }

    Rectangle {
        id: card

        anchors.centerIn: parent

        width: Math.min(1040, root.width - 48)
        height: Math.min(780, root.height - 80)

        color: Colors.cardSurface
        border.color: Colors.outlineVariant
        border.width: Metrics.borderWidth
        radius: Metrics.radiusLarge
        clip: true

        MouseArea {
            anchors.fill: parent
        }

        ColumnLayout {
            id: keyboardTarget

            enabled: !confirmDialog.visible
            focus: enabled

            anchors.fill: parent
            anchors.margins: Metrics.popupContentMargin

            spacing: Metrics.popupSpacing

            Keys.priority: Keys.AfterItem

            Keys.onPressed: function(event) {
                if (confirmDialog.visible)
                    return

                if (event.key === Qt.Key_Escape) {
                    event.accepted = true
                    root.close()
                } else if (event.key === Qt.Key_Q
                           && !searchInput.activeFocus
                           && event.modifiers === Qt.NoModifier) {
                    event.accepted = true
                    root.close()
                }
            }

            // Header

            RowLayout {
                Layout.fillWidth: true

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 4

                    AppText {
                        text: "Software Manager"
                        variant: "heading"
                    }

                    AppText {
                        text: {
                            if (!PackageService.capabilitiesReady)
                                return "Detecting package backend..."

                            if (!PackageService.supported)
                                return "Package backend unavailable"

                            if (PackageService.declarative)
                                return "Declarative package management"

                            return "Package management · " + PackageService.backend
                        }

                        variant: "caption"
                        color: Colors.surfaceVariantText
                    }
                }

                Rectangle {
                    implicitWidth: backendLabel.implicitWidth + 24
                    implicitHeight: 32

                    radius: Metrics.radiusSmall
                    color: Colors.accentDim

                    AppText {
                        id: backendLabel
                        anchors.centerIn: parent

                        text: PackageService.os === "nixos"
                            ? "NixOS"
                            : PackageService.os

                        color: Colors.accent
                    }
                }

                PillButton {
                    label: "Close"
                    variant: "ghost"

                    onClicked: root.close()
                }
            }

            Rectangle {
                Layout.fillWidth: true
                height: 1
                color: Colors.divider
            }

            // Navigation tabs

            RowLayout {
                Layout.fillWidth: true
                spacing: Metrics.spacing

                Repeater {
                    model: root.tabs

                    delegate: Rectangle {
                        required property int index
                        required property string modelData

                        visible: root.tabAllowed(index)
                        Layout.fillWidth: root.tabAllowed(index)
                        implicitHeight: 40

                        radius: Metrics.radiusSmall

                        color: root.activeTab === index
                            ? Colors.accentDim
                            : tabHover.hovered
                                ? Colors.rowHover
                                : "transparent"

                        AppText {
                            anchors.centerIn: parent
                            text: modelData

                            color: root.activeTab === index
                                ? Colors.accent
                                : Colors.textPrimary
                        }

                        HoverHandler {
                            id: tabHover
                        }

                        TapHandler {
                            enabled: root.tabAllowed(index)

                            onTapped: {
                                root.activeTab = index

                                focusTimer.restart()

                                if (index === 1)
                                    PackageService.refreshInstalled()

                                if (index === 2)
                                    PackageService.refreshGenerations()

                                if (index === 3)
                                    PackageService.refreshOperationStatus()
                            }
                        }
                    }
                }
            }

            // Backend errors

            Rectangle {
                Layout.fillWidth: true

                implicitHeight: errorLabel.implicitHeight + 24

                visible: PackageService.error !== ""
                color: Colors.errorDim
                radius: Metrics.radiusSmall

                AppText {
                    id: errorLabel

                    anchors.fill: parent
                    anchors.margins: 12

                    text: PackageService.error
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: Colors.error
                }
            }

            // Administration service availability

            Rectangle {
                Layout.fillWidth: true

                implicitHeight: adminNoticeText.implicitHeight + 24

                visible: PackageService.capabilitiesReady
                    && PackageService.supported
                    && !PackageService.adminAvailable
                    && PackageService.operations.length > 0

                color: Colors.errorDim
                radius: Metrics.radiusSmall

                AppText {
                    id: adminNoticeText

                    anchors.fill: parent
                    anchors.margins: 12

                    text: "Administration service unavailable — package changes are disabled. "
                        + (PackageService.adminError || "")

                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    variant: "caption"
                    color: Colors.error
                }
            }

            // Active/recent operation status and bounded output

            Rectangle {
                id: operationPanel

                Layout.fillWidth: true

                implicitHeight: operationContent.implicitHeight + 24

                visible: PackageService.currentOperation !== null
                    || PackageService.operationRunning
                    || PackageService.operationRequestPending
                    || PackageService.operationRequestUncertain

                color: Colors.accentDim
                radius: Metrics.radiusSmall

                readonly property var operation:
                    PackageService.currentOperation

                ColumnLayout {
                    id: operationContent

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.margins: 12

                    spacing: 6

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 12

                        AppText {
                            Layout.fillWidth: true

                            text: {
                                if (PackageService.operationRequestPending)
                                    return "Operation: " + PackageService.operationName
                                        + " (submitting)"

                                if (PackageService.operationRequestUncertain)
                                    return "Operation: " + PackageService.operationName
                                        + " (response not received)"

                                if (operationPanel.operation)
                                    return "Operation: " + PackageService.operationLabel(operationPanel.operation)

                                return "Operation: " + PackageService.operationName
                            }

                            textFormat: Text.PlainText
                            color: Colors.accent
                            font.bold: true
                            wrapMode: Text.Wrap
                        }

                        AppText {
                            visible: operationPanel.operation !== null
                                || PackageService.operationRequestPending
                                || PackageService.operationRequestUncertain
                            text: PackageService.operationRequestPending
                                ? "Submitting"
                                : (PackageService.operationRequestUncertain
                                    ? "Unconfirmed"
                                    : (operationPanel.operation
                                        ? PackageService.operationStateLabel(operationPanel.operation.state)
                                        : ""))

                            textFormat: Text.PlainText
                            variant: "caption"
                            color: operationPanel.operation
                                && operationPanel.operation.state === "failed"
                                    ? Colors.error
                                    : Colors.accent
                        }

                        AppText {
                            visible: operationPanel.operation !== null
                                && !!operationPanel.operation.actor
                            text: operationPanel.operation
                                && operationPanel.operation.actor
                                    ? String(operationPanel.operation.actor)
                                    : ""
                            textFormat: Text.PlainText
                            variant: "caption"
                            color: Colors.surfaceVariantText
                        }

                        PillButton {
                            visible: PackageService.operationAwaitingAuthorization
                            label: "Cancel"

                            variant: "ghost"

                            enabled: PackageService.operationAwaitingAuthorization

                            onClicked: PackageService.cancelOperation()
                        }
                    }

                    AppText {
                        Layout.fillWidth: true

                        visible: PackageService.operationRequestPending

                        text: "Submitting the package operation request..."
                        textFormat: Text.PlainText
                        variant: "caption"
                        color: Colors.surfaceVariantText
                        wrapMode: Text.Wrap
                    }

                    AppText {
                        Layout.fillWidth: true

                        visible: PackageService.operationRequestUncertain

                        text: "The response was not received. The previous result "
                            + "below is separate from this pending request; "
                            + "checking backend status or retrying reuses the "
                            + "same request token so no duplicate transaction is created."
                        textFormat: Text.PlainText
                        variant: "caption"
                        color: Colors.accent
                        wrapMode: Text.Wrap
                    }

                    AppText {
                        Layout.fillWidth: true

                        visible: PackageService.operationStatusError !== ""

                        text: PackageService.operationStatusError
                        textFormat: Text.PlainText
                        variant: "caption"
                        color: Colors.error
                        wrapMode: Text.Wrap
                    }

                    AppText {
                        Layout.fillWidth: true

                        visible: PackageService.operationAwaitingAuthorization

                        text: "Authorize or cancel the request in the system "
                            + "authorization prompt. Closing this popup does not "
                            + "cancel the operation."

                        variant: "caption"
                        color: Colors.surfaceVariantText
                        wrapMode: Text.Wrap
                    }

                    AppText {
                        Layout.fillWidth: true

                        visible: operationPanel.operation !== null
                            && operationPanel.operation.state === "running"

                        text: "The operation is running in the administration "
                            + "backend. Closing this popup does not cancel it."

                        variant: "caption"
                        color: Colors.surfaceVariantText
                        wrapMode: Text.Wrap
                    }

                    AppText {
                        Layout.fillWidth: true

                        visible: operationPanel.operation !== null
                            && !!operationPanel.operation.error

                        text: operationPanel.operation
                            && operationPanel.operation.error
                                ? (operationPanel.operation.errorCode
                                    ? "[" + operationPanel.operation.errorCode + "] "
                                    : "")
                                    + String(operationPanel.operation.error)
                                : ""

                        textFormat: Text.PlainText
                        variant: "caption"
                        color: Colors.error
                        wrapMode: Text.Wrap
                    }

                    Flickable {
                        Layout.fillWidth: true

                        visible: operationPanel.operation !== null
                            && !!operationPanel.operation.output
                            && String(operationPanel.operation.output) !== ""

                        implicitHeight: Math.min(operationOutput.contentHeight + 8, 150)
                        contentWidth: width
                        contentHeight: operationOutput.contentHeight
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds

                        TextEdit {
                            id: operationOutput

                            width: parent.width

                            readOnly: true
                            selectByMouse: true
                            text: operationPanel.operation
                                && operationPanel.operation.output
                                    ? String(operationPanel.operation.output)
                                    : ""
                            textFormat: TextEdit.PlainText
                            wrapMode: TextEdit.Wrap
                            color: Colors.surfaceVariantText
                            font.family: Type.family
                            font.pixelSize: Type.sizeCaption
                            selectionColor: Colors.accent
                            selectedTextColor: Colors.textPrimary
                        }
                    }
                }
            }

            // Main content

            StackLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true

                currentIndex: root.activeTab

                // ==============================
                // BROWSE
                // ==============================

                ColumnLayout {
                    spacing: Metrics.spacing

                    RowLayout {
                        Layout.fillWidth: true

                        Rectangle {
                            Layout.fillWidth: true
                            implicitHeight: 44

                            color: Colors.surface
                            radius: Metrics.radiusSmall

                            border.width: 1

                            border.color: searchInput.activeFocus
                                ? Colors.accent
                                : Colors.outlineVariant

                            AppText {
                                anchors.left: parent.left
                                anchors.leftMargin: 14
                                anchors.verticalCenter: parent.verticalCenter

                                text: PackageService.declarative
                                    ? "Search Nixpkgs..."
                                    : "Search packages..."
                                color: Colors.surfaceVariantText

                                visible: searchInput.text.length === 0
                            }

                            TextInput {
                                Keys.onEscapePressed: function(event) {
                                    event.accepted = true
                                    root.close()
                                }

                                id: searchInput

                                anchors.fill: parent
                                anchors.leftMargin: 14
                                anchors.rightMargin: 14

                                verticalAlignment: TextInput.AlignVCenter

                                font.family: Type.family
                                font.pixelSize: Type.sizeBody

                                color: Colors.textPrimary
                                selectionColor: Colors.accent
                                selectedTextColor: Colors.primaryText

                                clip: true
                                selectByMouse: true

                                onAccepted: root.runSearch()
                            }
                        }

                        PillButton {
                            label: PackageService.searching
                                ? "Searching..."
                                : "Search"

                            variant: "accent"

                            enabled: PackageService.searchSupported
                                && !PackageService.searching
                                && searchInput.text.trim() !== ""

                            onClicked: root.runSearch()
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true

                        AppText {
                            Layout.fillWidth: true

                            text: PackageService.searching
                                ? "Searching package repository..."
                                : (PackageService.searchError !== ""
                                    ? "Search failed"
                                    : PackageService.resultCount + " packages")

                            variant: "caption"
                            color: Colors.surfaceVariantText
                        }

                        AppText {
                            text: PackageService.declarative
                                ? "Pinned Nixpkgs"
                                : (PackageService.backend === "pacman"
                                    ? "pacman repositories"
                                    : "Packages")
                            variant: "caption"
                            color: Colors.surfaceVariantText
                        }
                    }

                    ListView {
                        id: packageList

                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        clip: true
                        spacing: Metrics.spacing

                        model: PackageService.results

                        delegate: Rectangle {
                            id: packageRow

                            required property var modelData

                            width: packageList.width
                            height: packageContent.implicitHeight + 28

                            radius: Metrics.radiusSmall

                            color: packageHover.hovered
                                ? Colors.rowHover
                                : Colors.surface

                            border.width: 1
                            border.color: Colors.outlineVariant

                            HoverHandler {
                                id: packageHover
                            }

                            RowLayout {
                                id: packageContent

                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.margins: 14

                                spacing: 16

                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 6

                                    AppText {
                                        Layout.fillWidth: true

                                        text: packageRow.modelData.attribute
                                        textFormat: Text.PlainText
                                        variant: "body"
                                        font.bold: true

                                        elide: Text.ElideRight
                                    }

                                    AppText {
                                        Layout.fillWidth: true

                                        text: "Version "
                                            + packageRow.modelData.version
                                            + (packageRow.modelData.repository
                                                ? " · " + packageRow.modelData.repository
                                                : "")

                                        textFormat: Text.PlainText
                                        variant: "caption"
                                        color: Colors.accent
                                    }

                                    AppText {
                                        Layout.fillWidth: true

                                        text: packageRow.modelData.description
                                            || "No description available"

                                        textFormat: Text.PlainText
                                        variant: "caption"
                                        color: Colors.surfaceVariantText

                                        wrapMode: Text.Wrap
                                        maximumLineCount: 2
                                        elide: Text.ElideRight
                                    }
                                }

                                PillButton {
                                    label: PackageService.isInstalled(
                                        packageRow.modelData.attribute
                                    )
                                        ? (PackageService.declarative
                                            ? "Selected"
                                            : "Installed")
                                        : "Install"

                                    variant: "tonal"

                                    enabled: PackageService.canOperate
                                        && PackageService.supportsOperation("install")
                                        && PackageService.selectionsReady
                                        && !PackageService.loadingInstalled
                                        && !PackageService.isInstalled(
                                            packageRow.modelData.attribute
                                        )

                                    onClicked: root.installPackage(
                                        packageRow.modelData.attribute
                                    )
                                }
                            }
                        }

                        AppText {
                            anchors.centerIn: parent

                            visible: packageList.count === 0

                            text: PackageService.searching
                                ? (PackageService.declarative
                                    ? "Searching Nixpkgs..."
                                    : "Searching packages...")
                                : PackageService.searchError !== ""
                                    ? "Search failed: " + PackageService.searchError
                                    : PackageService.query === ""
                                        ? "Search for a package to get started"
                                        : "No matching packages"

                            color: Colors.surfaceVariantText
                        }
                    }
                }

                // ==============================
                // SELECTED
                // ==============================

                ColumnLayout {
                    spacing: Metrics.spacing

                    RowLayout {
                        Layout.fillWidth: true

                        AppText {
                            Layout.fillWidth: true

                            text: PackageService.installedCount
                                + (PackageService.declarative
                                    ? " selected packages"
                                    : (PackageService.selectedPackagesScope
                                            === "explicit_installed"
                                        ? " explicitly installed packages"
                                        : " installed packages"))

                            variant: "large"
                        }

                        PillButton {
                            label: "Refresh"
                            variant: "tonal"

                            enabled: PackageService.selectedSupported
                                && !PackageService.loadingInstalled

                            onClicked:
                                PackageService.refreshInstalled()
                        }
                    }

                    AppText {
                        Layout.fillWidth: true

                        text: PackageService.declarative
                            ? "Packages managed declaratively by Webb-shell "
                                + "(selection stored in packages.json; applied "
                                + "system packages differ until rebuilt). "
                                + "Changes require a NixOS rebuild."
                            : (PackageService.selectedPackagesScope
                                    === "explicit_installed"
                                ? "Explicitly installed system packages "
                                    + "(pacman -Qqe). Automatically installed "
                                    + "dependencies and the full installed set "
                                    + "are not listed here. Changes require "
                                    + "administrative authorization."
                                : "System packages installed through pacman. "
                                    + "Changes require administrative authorization.")

                        variant: "caption"
                        color: Colors.surfaceVariantText
                        wrapMode: Text.Wrap
                    }

                    ListView {
                        id: selectedList

                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        clip: true
                        spacing: Metrics.spacing

                        model: PackageService.installed

                        delegate: Rectangle {
                            id: selectedRow

                            required property string modelData

                            width: selectedList.width
                            height: 64

                            radius: Metrics.radiusSmall
                            color: Colors.surface

                            border.width: 1
                            border.color: Colors.outlineVariant

                            RowLayout {
                                anchors.fill: parent
                                anchors.margins: 14

                                AppText {
                                    Layout.fillWidth: true

                                    text: selectedRow.modelData
                                    textFormat: Text.PlainText
                                    font.bold: true
                                    elide: Text.ElideRight
                                }

                                PillButton {
                                    label: "Remove"
                                    variant: "danger"

                                    enabled: PackageService.canOperate
                                        && PackageService.supportsOperation("remove")
                                        && PackageService.selectionsReady
                                        && !PackageService.loadingInstalled

                                    onClicked: root.removePackage(
                                        selectedRow.modelData
                                    )
                                }
                            }
                        }

                        AppText {
                            anchors.centerIn: parent

                            visible: selectedList.count === 0

                            text: PackageService.loadingInstalled
                                ? "Loading selected packages..."
                                : !PackageService.selectionsReady
                                    ? "Selected packages unavailable"
                                    : (PackageService.declarative
                                        ? "No packages selected through Webb-shell"
                                        : "No explicitly installed packages")

                            color: Colors.surfaceVariantText
                        }
                    }
                }

                // ==============================
                // SYSTEM
                // ==============================

                ColumnLayout {
                    spacing: Metrics.spacing

                    RowLayout {
                        Layout.fillWidth: true

                        AppText {
                            Layout.fillWidth: true
                            text: "System generations"
                            variant: "large"
                        }

                        PillButton {
                            label: "Refresh"
                            variant: "tonal"

                            enabled: PackageService.generationsSupported
                                && !PackageService.loadingGenerations

                            onClicked:
                                PackageService.refreshGenerations()
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true

                        PillButton {
                            label: "Rebuild"
                            variant: "accent"

                            enabled: PackageService.canOperate
                                && PackageService.supportsOperation("rebuild")

                            onClicked: root.rebuildSystem()
                        }

                        PillButton {
                            label: "Update inputs"
                            variant: "tonal"

                            enabled: PackageService.canOperate
                                && PackageService.supportsOperation("update")

                            onClicked: root.updateInputs()
                        }

                        PillButton {
                            label: "Rollback"
                            variant: "danger"

                            enabled: PackageService.canOperate
                                && PackageService.supportsOperation("rollback")
                                && !PackageService.loadingGenerations
                                && PackageService.generations.length > 1

                            onClicked: root.rollbackSystem()
                        }

                        Item {
                            Layout.fillWidth: true
                        }
                    }

                    AppText {
                        Layout.fillWidth: true

                        text: PackageService.generations.length
                            + " available generations"

                        variant: "caption"
                        color: Colors.surfaceVariantText
                    }

                    ListView {
                        id: generationList

                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        clip: true
                        spacing: Metrics.spacing

                        model: PackageService.generations

                        delegate: Rectangle {
                            id: generationRow

                            required property var modelData

                            width: generationList.width
                            height: generationContent.implicitHeight + 28

                            radius: Metrics.radiusSmall

                            color: modelData.current
                                ? Colors.accentDim
                                : Colors.surface

                            border.width: 1

                            border.color: modelData.current
                                ? Colors.accent
                                : Colors.outlineVariant

                            RowLayout {
                                id: generationContent

                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.margins: 14

                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 5

                                    AppText {
                                        text: "Generation "
                                            + generationRow.modelData.generation

                                        font.bold: true
                                        variant: "body"
                                    }

                                    AppText {
                                        text: generationRow.modelData.date
                                        textFormat: Text.PlainText
                                        variant: "caption"
                                        color: Colors.surfaceVariantText
                                    }

                                    AppText {
                                        Layout.fillWidth: true

                                        text: "NixOS "
                                            + generationRow.modelData.nixosVersion
                                            + "  |  Kernel "
                                            + generationRow.modelData.kernelVersion

                                        textFormat: Text.PlainText
                                        variant: "caption"
                                        color: Colors.surfaceVariantText

                                        elide: Text.ElideRight
                                    }
                                }

                                AppText {
                                    visible:
                                        generationRow.modelData.current === true

                                    text: "CURRENT"
                                    variant: "caption"
                                    color: Colors.accent
                                    font.bold: true
                                }
                            }
                        }
                    }
                }

                // ==============================
                // ACTIVITY
                // ==============================

                ColumnLayout {
                    spacing: Metrics.spacing

                    RowLayout {
                        Layout.fillWidth: true

                        AppText {
                            Layout.fillWidth: true
                            text: "Recent operations"
                            variant: "large"
                        }

                        PillButton {
                            label: "Refresh"
                            variant: "tonal"

                            enabled: !PackageService.operationRequestPending

                            onClicked: PackageService.refreshOperationStatus()
                        }
                    }

                    AppText {
                        Layout.fillWidth: true

                        text: "Operation history is owned by the administration "
                            + "backend and survives popup close/reopen and session "
                            + "service reconnection."

                        variant: "caption"
                        color: Colors.surfaceVariantText
                        wrapMode: Text.Wrap
                    }

                    ListView {
                        id: historyList

                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        clip: true
                        spacing: Metrics.spacing

                        model: PackageService.operationHistory

                        delegate: Rectangle {
                            id: historyRow

                            required property var modelData

                            width: historyList.width
                            height: historyContent.implicitHeight + 28

                            radius: Metrics.radiusSmall

                            color: historyRow.modelData.state === "failed"
                                ? Colors.errorDim
                                : historyRow.modelData.state === "succeeded"
                                    ? Colors.surface
                                    : Colors.surface

                            border.width: 1
                            border.color: historyRow.modelData.state === "failed"
                                ? Colors.error
                                : Colors.outlineVariant

                            ColumnLayout {
                                id: historyContent

                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.margins: 14

                                spacing: 4

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 10

                                    AppText {
                                        Layout.fillWidth: true

                                        text: PackageService.operationLabel(historyRow.modelData)
                                        textFormat: Text.PlainText
                                        font.bold: true
                                        elide: Text.ElideRight
                                    }

                                    AppText {
                                        text: PackageService.operationStateLabel(
                                            historyRow.modelData.state
                                        )
                                        textFormat: Text.PlainText
                                        variant: "caption"
                                        color: historyRow.modelData.state === "failed"
                                            ? Colors.error
                                            : Colors.accent
                                    }
                                }

                                AppText {
                                    Layout.fillWidth: true

                                    text: {
                                        var parts = []
                                        if (historyRow.modelData.id)
                                            parts.push("id " + historyRow.modelData.id)
                                        if (historyRow.modelData.actor)
                                            parts.push("actor " + historyRow.modelData.actor)
                                        if (historyRow.modelData.createdAt)
                                            parts.push(root.formatTimestamp(historyRow.modelData.createdAt))
                                        if (historyRow.modelData.exitCode !== undefined
                                                && historyRow.modelData.exitCode !== null)
                                            parts.push("exit " + historyRow.modelData.exitCode)
                                        return parts.join(" · ")
                                    }

                                    textFormat: Text.PlainText
                                    variant: "caption"
                                    color: Colors.surfaceVariantText
                                    elide: Text.ElideRight
                                }

                                AppText {
                                    Layout.fillWidth: true

                                    visible: !!historyRow.modelData.error

                                    text: historyRow.modelData.error
                                        ? (historyRow.modelData.errorCode
                                            ? "[" + historyRow.modelData.errorCode + "] "
                                            : "")
                                            + String(historyRow.modelData.error)
                                        : ""

                                    textFormat: Text.PlainText
                                    variant: "caption"
                                    color: Colors.error
                                    wrapMode: Text.Wrap
                                }
                            }
                        }

                        AppText {
                            anchors.centerIn: parent

                            visible: historyList.count === 0

                            text: PackageService.adminAvailable
                                ? "No operations recorded"
                                : "Administration service unavailable"

                            color: Colors.surfaceVariantText
                        }
                    }
                }

            }

            // Footer

            Rectangle {
                Layout.fillWidth: true
                height: 1
                color: Colors.divider
            }

            RowLayout {
                Layout.fillWidth: true

                Rectangle {
                    width: 8
                    height: 8
                    radius: 4

                    color: PackageService.supported
                        ? Colors.accent
                        : Colors.error
                }

                AppText {
                    text: {
                        if (!PackageService.supported)
                            return "Backend unavailable"

                        if (PackageService.transport === "dbus") {
                            if (!PackageService.adminAvailable)
                                return "Rust backend · read-only (administration unavailable)"

                            return "Rust backend · D-Bus"
                        }

                        if (PackageService.transport === "shell")
                            return "Shell backend · Fallback"

                        return "Backend connected"
                    }

                    variant: "caption"
                    color: Colors.surfaceVariantText
                }

                Item {
                    Layout.fillWidth: true
                }

                AppText {
                    text: {
                        if (PackageService.operationRequestPending)
                            return "Operation: Requesting"

                        if (PackageService.operationRequestUncertain)
                            return "Operation: Response not received"

                        if (PackageService.operationRunning)
                            return "Operation: "
                                + (PackageService.currentOperation
                                    ? PackageService.operationStateLabel(
                                        PackageService.currentOperation.state
                                    )
                                    : "Requesting")

                        return "Webb-shell Software Manager"
                    }

                    variant: "caption"

                    color: PackageService.operationRunning
                        ? Colors.accent
                        : Colors.surfaceVariantText
                }
            }
        }
    }

    // Shared native confirmation overlay.

    ConfirmDialog {
        id: confirmDialog

        onConfirmed: root.executePendingOperation()
        onCancelled: root.cancelConfirmation()
    }
}
