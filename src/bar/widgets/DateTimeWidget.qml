import QtQuick
import Quickshell
import "../../components"
import "../../state"
import "../../theme"

// The icon-only Clock module still owns the OSD, even when off the bar.
Rectangle {
    id: root

    implicitWidth: face.implicitWidth + Metrics.popupSpacing
    implicitHeight: Metrics.barHeight - Metrics.spacing
    radius: Metrics.radiusSmall
    color: Popups.clockOpen ? Colors.accentDim
         : hover.hovered ? Colors.surfaceContainerHigh : "transparent"
    Behavior on color { AnimColor { type: Anim.fast } }

    SystemClock {
        id: clock
        precision: SystemClock.Minutes
    }

    Row {
        id: face
        anchors.centerIn: parent
        spacing: Metrics.spacing

        AppText {
            anchors.verticalCenter: parent.verticalCenter
            variant: "large"
            font.bold: true
            color: Colors.accent
            text: Qt.formatTime(clock.date, "hh:mm AP").slice(0, 5)
        }
        AppText {
            anchors.verticalCenter: parent.verticalCenter
            variant: "label"
            font.bold: true
            color: Colors.accent
            text: Qt.formatTime(clock.date, "AP")
        }

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: Metrics.borderWidth
            height: Type.sizeTitle
            color: Colors.outline
        }

        AppText {
            anchors.verticalCenter: parent.verticalCenter
            variant: "label"
            font.bold: true
            color: Colors.tertiary
            text: Qt.formatDate(clock.date, "ddd").toUpperCase()
        }
        AppText {
            anchors.verticalCenter: parent.verticalCenter
            font.bold: true
            text: Qt.formatDate(clock.date, "MMM dd")
        }
    }

    Rectangle {
        anchors.bottom: parent.bottom
        anchors.horizontalCenter: parent.horizontalCenter
        width: Popups.clockOpen || hover.hovered ? face.width : 0
        height: 2
        color: Colors.accent
        Behavior on width { AnimNumber { type: Anim.fast } }
    }

    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
    TapHandler { onTapped: BarModules.toggle("clockOpen") }
}
