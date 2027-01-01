pragma ComponentBehavior: Bound
import QtQuick
import "../theme"
import "StickerWindows.js" as Windows
import "WallpaperMedia.js" as Media

// Reuse the saved PNG's alpha at the original scale and orientation.
// Only the themed backing is drawn, never a second copy of the cutout.
Item {
    id: root
    required property var bed
    required property string path
    required property real imageAspect
    readonly property var rect: Windows.project(bed, parent.width, parent.height, imageAspect)
    x: rect.x
    y: rect.y
    width: rect.width
    height: rect.height

    Image {
        id: matte
        visible: false
        source: Media.localUrl(root.path)
        sourceSize: Qt.size(Math.min(1440, Math.ceil(root.width)), Math.min(1440, Math.ceil(root.height)))
        asynchronous: true
        cache: false
    }
    ShaderEffect {
        anchors.fill: parent
        visible: matte.status === Image.Ready
        property var source: matte
        property color backing: Colors.surfaceVariant
        property size dims: Qt.size(width, height)
        fragmentShader: Qt.resolvedUrl("../../assets/sticker-bed.frag.qsb")
    }
}
