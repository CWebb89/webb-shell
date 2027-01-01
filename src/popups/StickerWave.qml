pragma ComponentBehavior: Bound
import QtQuick
import "../theme"
import "WallpaperMedia.js" as Media

Item {
    id: wave
    required property string outlines
    property point origin
    property real distance: 0

    function start(x, y) {
        origin = Qt.point(x, y)
        sweep.restart()
    }

    NumberAnimation {
        id: sweep
        target: wave
        property: "distance"
        from: 0
        to: 1
        duration: Anim.duration(Anim.decelerate) * 2
        easing.type: Easing.OutQuad
    }
    Rectangle {
        visible: sweep.running
        width: wave.distance * Math.hypot(wave.width, wave.height) * 2
        height: width
        x: wave.origin.x - radius
        y: wave.origin.y - radius
        radius: width / 2
        color: "transparent"
        opacity: 1 - wave.distance
        border.width: Metrics.spacing
        border.color: Colors.accentCyan
    }
    Image {
        id: lines
        visible: false
        source: Media.localUrl(wave.outlines)
        sourceSize: Qt.size(480, 480)
        cache: false
    }
    ShaderEffect {
        anchors.fill: parent
        visible: lines.status === Image.Ready
        opacity: visible ? 1 : 0
        Behavior on opacity { AnimNumber { type: Anim.emphasized } }
        property var source: lines
        property color ink: Colors.textPrimary
        property real radius: wave.distance * Math.hypot(width, height)
        property vector2d center: Qt.vector2d(wave.origin.x, wave.origin.y)
        property size dims: Qt.size(width, height)
        fragmentShader: Qt.resolvedUrl("../../assets/sticker-wave.frag.qsb")
    }
}
