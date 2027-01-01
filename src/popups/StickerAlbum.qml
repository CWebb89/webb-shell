pragma ComponentBehavior: Bound
import QtQuick
import "../theme"
import "../components"
import "WallpaperMedia.js" as Media

Rectangle {
    id: root
    required property var stickers
    signal selected(string path)
    signal closeRequested()
    readonly property color hue: Colors.accentCyan

    function navigate(key) {
        if (grid.count === 0)
            return
        switch (key) {
        case Qt.Key_Left: grid.moveCurrentIndexLeft(); break
        case Qt.Key_Right: grid.moveCurrentIndexRight(); break
        case Qt.Key_Up: grid.moveCurrentIndexUp(); break
        case Qt.Key_Down: grid.moveCurrentIndexDown(); break
        case Qt.Key_Home: grid.currentIndex = 0; break
        case Qt.Key_End: grid.currentIndex = grid.count - 1; break
        case Qt.Key_Space:
        case Qt.Key_Enter:
        case Qt.Key_Return:
            if (grid.currentIndex >= 0)
                selected(stickers[grid.currentIndex])
            break
        }
    }
    width: Math.min(parent.width - 2 * Metrics.popupSpacing, Metrics.audioWidth)
    height: Math.min(parent.height * .8, 2 * Metrics.popupContentMargin + Metrics.settingRowHeight
                     + Math.max(1, Math.min(3, Math.ceil(stickers.length / grid.columns))) * grid.cellHeight)
    property bool entered: false
    onVisibleChanged: entered = visible
    Component.onCompleted: entered = true
    opacity: entered ? 1 : 0
    scale: entered ? 1 : .97
    Behavior on scale { AnimNumber { type: Anim.standard } }
    Behavior on opacity { AnimNumber { type: Anim.standard } }
    Behavior on height { AnimNumber { type: Anim.standard } }
    anchors.centerIn: parent
    radius: Metrics.radiusLarge
    color: Colors.cardSurface
    border.color: Colors.outlineVariant
    border.width: Metrics.borderWidth
    MouseArea { anchors.fill: parent }
    CardHighlight { wash: Qt.alpha(root.hue, .06) }

    Item {
        anchors.fill: parent
        anchors.margins: Metrics.popupContentMargin

        Row {
            anchors.verticalCenter: closeButton.verticalCenter
            spacing: Metrics.spacing
            AppIcon {
                anchors.verticalCenter: parent.verticalCenter
                text: "\uf02d"
                variant: "heading"
                color: root.hue
            }
            AppText {
                anchors.verticalCenter: parent.verticalCenter
                text: "Sticker Collection"
                variant: "medium"
                font.bold: true
            }
            AppText {
                anchors.verticalCenter: parent.verticalCenter
                text: root.stickers.length
                color: root.hue
                variant: "small"
            }
        }
        PillButton {
            id: closeButton
            anchors.right: parent.right
            label: "Close"
            variant: "ghost"
            onClicked: root.closeRequested()
        }
        EmptyState {
            anchors.centerIn: parent
            width: parent.width
            visible: root.stickers.length === 0
            glyph: "\uf249"
            text: "Your collection is empty"
            anchors.verticalCenterOffset: Metrics.settingRowHeight / 2
            tone: root.hue
        }
        GridView {
            id: grid
            anchors.fill: parent
            anchors.topMargin: Metrics.settingRowHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            readonly property int columns: Math.max(1, Math.floor(width / (3 * Metrics.controlHeight)))
            cellWidth: width / columns
            cellHeight: cellWidth
            model: root.stickers
            onCountChanged: if (count > 0 && currentIndex < 0) currentIndex = 0
            delegate: Item {
                id: tile
                required property string modelData
                required property int index
                readonly property bool active: hover.hovered || grid.currentIndex === index
                width: grid.cellWidth
                height: grid.cellHeight
                Rectangle {
                    anchors.fill: parent
                    anchors.margins: Metrics.spacing / 2
                    color: tile.active ? Colors.surfaceContainerHighest : Colors.surfaceContainer
                    border.color: tile.active ? root.hue : Colors.outlineVariant
                    radius: Metrics.radiusMedium
                    Behavior on color { AnimColor { type: Anim.fast } }
                    Image {
                        anchors.fill: parent
                        anchors.margins: Metrics.popupSpacing
                        source: Media.localUrl(tile.modelData)
                        sourceSize: Qt.size(grid.cellWidth, grid.cellHeight)
                        asynchronous: true
                        cache: false
                        fillMode: Image.PreserveAspectFit
                        rotation: tile.active ? 0 : ((tile.index * 7) % 11) - 5
                        scale: tile.active ? 1.09 : 1
                        Behavior on rotation { AnimNumber { type: Anim.standard } }
                        Behavior on scale { AnimNumber { type: Anim.standard } }
                    }
                    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: root.selected(tile.modelData) }
                }
            }
        }
        ScrollFade { target: grid }
    }
}
