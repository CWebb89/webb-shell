pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import "../components"
import "../theme"
import "../state"
import "../menu/Keybinds.js" as Shortcuts

// Loaded only for a reference session. The rail and the results are both
// virtualized; selecting a shortcut copies its text, never the bound action.
PanelWindow {
    id: root

    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    visible: Popups.keybindsOpen || card.opacity > 0
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "webb-shell:keybinds"
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

    readonly property color hue: Colors.accentPurple
    readonly property int gap: Metrics.popupSpacing
    property var reference: ({})
    property var bindings: null
    readonly property var catalog: Shortcuts.build(reference, bindings)
    readonly property string group: rail.currentIndex > 0
        ? (catalog.sections[rail.currentIndex]?.name ?? "") : ""
    readonly property var matches: Shortcuts.filter(catalog.rows, group, query.text)
    property string copied: ""

    FileView {
        path: Quickshell.shellDir + "/src/menu/keybinds.json"
        onLoaded: root.reference = JSON.parse(text())
    }

    Process {
        command: ["hyprctl", "-j", "binds"]
        running: true
        stdout: StdioCollector {
            onStreamFinished: {
                try {
                    root.bindings = JSON.parse(text)
                } catch (_) {
                    // Keep the bundled desktop reference outside Hyprland.
                }
            }
        }
    }

    function choose(index) {
        rail.currentIndex = (index + rail.count) % rail.count
        rail.positionViewAtIndex(rail.currentIndex, ListView.Contain)
        query.forceActiveFocus()
    }

    function copy(index) {
        const row = matches[index]
        if (!row) return
        Quickshell.clipboardText = row.keys
        copied = row.keys
        feedback.restart()
    }

    Timer {
        id: feedback
        interval: 1500
        onTriggered: root.copied = ""
    }

    Rectangle {
        anchors.fill: parent
        color: Qt.rgba(0, 0, 0, 0.45)
        opacity: card.opacity
        TapHandler { onTapped: Popups.keybindsOpen = false }
    }

    Rectangle {
        id: card
        anchors.centerIn: parent
        width: Math.min(1140, root.width - 2 * root.gap)
        height: Math.min(800, Math.round(root.height * 0.84))
        radius: Metrics.radiusLarge
        color: Colors.cardSurface
        border.width: Metrics.borderWidth
        border.color: Colors.outlineVariant
        opacity: Popups.keybindsOpen ? 1 : 0
        scale: Popups.keybindsOpen ? 1 : 0.97
        Behavior on opacity { AnimNumber { type: Anim.standard } }
        Behavior on scale { AnimNumber { type: Anim.standard } }

        CardHighlight { wash: Qt.rgba(root.hue.r, root.hue.g, root.hue.b, 0.06) }
        MouseArea { anchors.fill: parent; onClicked: query.forceActiveFocus() }

        Item {
            anchors.fill: parent
            anchors.margins: Metrics.popupContentMargin

            Row {
                anchors.left: parent.left
                anchors.verticalCenter: search.verticalCenter
                spacing: Metrics.spacing
                AppIcon {
                    anchors.verticalCenter: parent.verticalCenter
                    variant: "heading"
                    color: root.hue
                    text: "\uf11c"
                }
                AppText {
                    variant: "medium"
                    font.bold: true
                    text: "Keybinds"
                }
            }

            Rectangle {
                id: search
                anchors.left: list.left
                anchors.right: close.left
                anchors.rightMargin: root.gap
                height: Metrics.controlHeight + Metrics.spacing
                radius: Metrics.radiusMedium
                color: Colors.surfaceContainer
                border.width: Metrics.borderWidth
                border.color: query.activeFocus ? root.hue : Colors.outlineVariant

                AppIcon {
                    id: glass
                    anchors.left: parent.left
                    anchors.leftMargin: root.gap
                    anchors.verticalCenter: parent.verticalCenter
                    text: "\uf002"
                    color: root.hue
                }

                TextInput {
                    id: query
                    anchors.left: glass.right
                    anchors.right: matchCount.left
                    anchors.margins: root.gap
                    anchors.verticalCenter: parent.verticalCenter
                    clip: true
                    focus: root.visible
                    // The Loader is still constructing its focus scope on first show.
                    onFocusChanged: if (focus) Qt.callLater(query.forceActiveFocus)
                    color: Colors.textPrimary
                    font.family: Type.family
                    font.pixelSize: Type.sizeBody
                    selectByMouse: true
                    selectionColor: root.hue
                    selectedTextColor: Colors.cardSurface

                    AppText {
                        anchors.fill: parent
                        text: "Search keys, actions or apps…"
                        visible: query.text === ""
                        elide: Text.ElideRight
                        color: Colors.surfaceVariantText
                    }

                    Keys.priority: Keys.BeforeItem
                    Keys.onPressed: event => {
                        const k = event.key
                        if (k === Qt.Key_Escape) {
                            if (text) clear()
                            else Popups.keybindsOpen = false
                        } else if (k === Qt.Key_Tab || k === Qt.Key_Backtab) {
                            const back = k === Qt.Key_Backtab || (event.modifiers & Qt.ShiftModifier)
                            root.choose(rail.currentIndex + (back ? -1 : 1))
                        } else if (k === Qt.Key_Return || k === Qt.Key_Enter) {
                            root.copy(list.currentIndex)
                        } else if ([Qt.Key_Down, Qt.Key_Up, Qt.Key_PageUp, Qt.Key_PageDown].includes(k)) {
                            const step = k === Qt.Key_Down || k === Qt.Key_Up ? 1
                                : Math.max(1, Math.floor(list.height / list.rowHeight))
                            const direction = k === Qt.Key_Up || k === Qt.Key_PageUp ? -1 : 1
                            list.currentIndex = Math.min(list.count - 1,
                                Math.max(0, list.currentIndex + step * direction))
                            if (list.currentIndex >= 0)
                                list.positionViewAtIndex(list.currentIndex, ListView.Contain)
                        } else {
                            return
                        }
                        event.accepted = true
                    }
                }

                AppText {
                    id: matchCount
                    anchors.right: parent.right
                    anchors.rightMargin: root.gap
                    anchors.verticalCenter: parent.verticalCenter
                    variant: "caption"
                    color: root.hue
                    text: root.matches.length + " / " + root.catalog.rows.length
                }
            }

            Rectangle {
                id: close
                anchors.right: parent.right
                anchors.verticalCenter: search.verticalCenter
                width: Metrics.controlHeight
                height: width
                radius: Metrics.radiusSmall
                color: closeHover.hovered ? Colors.surfaceContainerHigh : "transparent"
                AppIcon { anchors.centerIn: parent; text: "\uf00d"; color: Colors.surfaceVariantText }
                HoverHandler { id: closeHover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: Popups.keybindsOpen = false }
            }

            ListView {
                id: rail
                anchors.top: search.bottom
                anchors.topMargin: root.gap
                anchors.left: parent.left
                anchors.bottom: hints.top
                anchors.bottomMargin: root.gap
                width: Math.min(224, parent.width * 0.26)
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                model: root.catalog.sections
                spacing: 2

                delegate: Rectangle {
                    id: tab
                    required property int index
                    required property var modelData
                    readonly property bool selected: ListView.isCurrentItem
                    width: rail.width
                    height: Metrics.controlHeight + Metrics.spacing
                    radius: Metrics.radiusSmall
                    color: selected ? Qt.rgba(root.hue.r, root.hue.g, root.hue.b, 0.14)
                         : tabHover.hovered ? Colors.surfaceContainerHigh : "transparent"
                    AppText {
                        anchors.left: parent.left
                        anchors.leftMargin: root.gap
                        anchors.right: tally.left
                        anchors.rightMargin: Metrics.spacing
                        anchors.verticalCenter: parent.verticalCenter
                        elide: Text.ElideRight
                        text: tab.modelData.name
                        font.bold: tab.selected
                        color: tab.selected ? root.hue : Colors.textPrimary
                    }
                    AppText {
                        id: tally
                        anchors.right: parent.right
                        anchors.rightMargin: root.gap
                        anchors.verticalCenter: parent.verticalCenter
                        variant: "caption"
                        color: tab.selected ? root.hue : Colors.surfaceVariantText
                        text: tab.modelData.count
                    }
                    HoverHandler { id: tabHover; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: root.choose(tab.index) }
                }
            }
            ScrollFade { target: rail }

            ListView {
                id: list
                readonly property int rowHeight: Metrics.settingRowHeight
                anchors.left: rail.right
                anchors.leftMargin: root.gap
                anchors.right: parent.right
                anchors.top: rail.top
                anchors.bottom: rail.bottom
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                model: root.matches
                onModelChanged: {
                    currentIndex = count ? 0 : -1
                    positionViewAtBeginning()
                }

                delegate: Rectangle {
                    id: entry
                    required property int index
                    required property var modelData
                    readonly property bool selected: ListView.isCurrentItem
                    width: list.width
                    height: list.rowHeight
                    radius: Metrics.radiusSmall
                    color: selected ? Colors.surfaceContainerHigh
                         : hovered.hovered ? Colors.surfaceContainer : "transparent"

                    Column {
                        anchors.left: parent.left
                        anchors.leftMargin: root.gap
                        anchors.right: caps.left
                        anchors.rightMargin: Metrics.spacing
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 2
                        AppText {
                            width: parent.width
                            textFormat: Text.PlainText
                            text: entry.modelData.label
                            font.bold: entry.selected
                            elide: Text.ElideRight
                        }
                        AppText {
                            variant: "caption"
                            color: entry.selected ? root.hue : Colors.surfaceVariantText
                            text: entry.modelData.group
                        }
                    }

                    Row {
                        id: caps
                        anchors.right: parent.right
                        anchors.rightMargin: root.gap
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 4
                        Repeater {
                            model: entry.modelData.keys.includes(" / ") ? [entry.modelData.keys] : entry.modelData.keys.split("+")
                            delegate: Rectangle {
                                required property string modelData
                                width: cap.implicitWidth + Metrics.popupSpacing
                                height: Metrics.controlHeight - Metrics.spacing
                                radius: Metrics.radiusSmall
                                color: Colors.surfaceContainer
                                border.width: Metrics.borderWidth
                                border.color: entry.selected ? root.hue : Colors.outlineVariant
                                AppText {
                                    id: cap
                                    anchors.centerIn: parent
                                    textFormat: Text.PlainText
                                    text: parent.modelData
                                    font.bold: true
                                    color: entry.selected ? root.hue : Colors.textPrimary
                                }
                            }
                        }
                    }
                    HoverHandler { id: hovered; cursorShape: Qt.PointingHandCursor }
                    TapHandler {
                        onTapped: {
                            list.currentIndex = entry.index
                            root.copy(entry.index)
                        }
                    }
                }

                EmptyState {
                    anchors.centerIn: parent
                    visible: !list.count
                    glyph: "\uf002"
                    text: "No matching shortcuts"
                    hint: "Clear the search or try another section"
                }
            }
            ScrollFade { target: list }

            Item {
                id: hints
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                height: Metrics.controlHeight
                Rectangle { width: parent.width; height: Metrics.borderWidth; color: Colors.outlineVariant }
                AppText {
                    anchors.bottom: parent.bottom
                    variant: "caption"
                    color: root.hue
                    text: root.copied ? "Copied  " + root.copied : "Tab  Switch section"
                }
                AppText {
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    variant: "caption"
                    color: Colors.surfaceVariantText
                    text: "↑ ↓  Navigate     Enter  Copy     Esc  Close"
                }
            }
        }
    }
}
