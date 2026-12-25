import QtQuick
import QtQuick.Layouts
import "../theme"

Item {
    id: root

    property string title: "Confirm operation"
    property string description: ""
    property string detail: ""
    property string confirmLabel: "Confirm"
    property string cancelLabel: "Cancel"
    property bool destructive: false

    signal confirmed()
    signal cancelled()

    anchors.fill: parent

    visible: false
    enabled: visible

    z: 1000
    focus: visible

    function open() {
        root.visible = true
        root.forceActiveFocus()
    }

    function close() {
        root.visible = false
    }

    function cancel() {
        root.close()
        root.cancelled()
    }

    function confirm() {
        root.close()
        root.confirmed()
    }

    Keys.priority: Keys.BeforeItem

    Keys.onPressed: function(event) {
        if (event.key === Qt.Key_Escape
                || (event.key === Qt.Key_Q
                    && event.modifiers === Qt.NoModifier)) {
            event.accepted = true
            root.cancel()
        }
    }

    // Dim the underlying interface.

    Rectangle {
        anchors.fill: parent
        color: "#99000000"
    }

    // Prevent interaction with the underlying interface.

    MouseArea {
        anchors.fill: parent
        onClicked: root.cancel()
    }

    // Confirmation card.

    Rectangle {
        id: card

        anchors.centerIn: parent

        width: Math.min(480, root.width - 48)

        height: content.implicitHeight
            + Metrics.popupContentMargin * 2

        radius: Metrics.radiusLarge

        color: Colors.cardSurface

        border.width: Metrics.borderWidth
        border.color: Colors.outlineVariant

        MouseArea {
            anchors.fill: parent
        }

        ColumnLayout {
            id: content

            anchors.fill: parent
            anchors.margins: Metrics.popupContentMargin

            spacing: Metrics.popupSpacing

            // Dialog heading.

            AppText {
                Layout.fillWidth: true

                text: root.title
                textFormat: Text.PlainText
                variant: "heading"

                wrapMode: Text.Wrap
            }

            Rectangle {
                Layout.fillWidth: true
                height: 1
                color: Colors.divider
            }

            // Operation description.

            AppText {
                Layout.fillWidth: true

                text: root.description
                textFormat: Text.PlainText

                variant: "body"
                color: Colors.textPrimary

                wrapMode: Text.Wrap
            }

            // Optional additional information.

            Rectangle {
                Layout.fillWidth: true

                visible: root.detail !== ""

                implicitHeight: Math.min(detailText.implicitHeight + 24, 220)

                radius: Metrics.radiusSmall

                color: root.destructive
                    ? Colors.errorDim
                    : Colors.surface

                Flickable {
                    anchors.fill: parent
                    anchors.margins: 12
                    contentWidth: width
                    contentHeight: detailText.implicitHeight
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds

                    AppText {
                        id: detailText

                        width: parent.width

                        text: root.detail
                        textFormat: Text.PlainText

                        variant: "caption"

                        color: root.destructive
                            ? Colors.error
                            : Colors.surfaceVariantText

                        wrapMode: Text.Wrap
                    }
                }
            }

            Rectangle {
                Layout.fillWidth: true
                height: 1
                color: Colors.divider
            }

            // Dialog actions.

            RowLayout {
                Layout.fillWidth: true

                spacing: Metrics.spacing

                Item {
                    Layout.fillWidth: true
                }

                PillButton {
                    label: root.cancelLabel
                    variant: "ghost"

                    onClicked: root.cancel()
                }

                PillButton {
                    label: root.confirmLabel

                    variant: root.destructive
                        ? "danger"
                        : "accent"

                    onClicked: root.confirm()
                }
            }
        }
    }
}
