pragma ComponentBehavior: Bound
import QtQuick
import Quickshell.Wayland
import "../theme"
import "WallpaperMedia.js" as Media

// A window sticker is a read-only Wayland mirror, never a saved screenshot.
Item {
    id: root
    required property var sticker
    Rectangle {
        anchors.fill: parent
        anchors.margins: -Metrics.spacing / 2
        visible: !!root.sticker.mirror
        color: Colors.textPrimary
        radius: Metrics.radiusMedium
    }
    Loader {
        anchors.fill: parent
        active: !!root.sticker.mirror && root.visible
        sourceComponent: ScreencopyView {
            // qmllint disable incompatible-type
            captureSource: root.sticker.mirror?.wayland ?? null
            // qmllint enable incompatible-type
            live: true
            paintCursor: false
            constraintSize: Qt.size(Math.min(width, 1280), Math.min(height, 960))
        }
    }
    Image {
        anchors.fill: parent
        source: root.visible ? Media.localUrl(root.sticker.path) : ""
        sourceSize: Qt.size(1024, 1024)
        cache: false
    }
}
