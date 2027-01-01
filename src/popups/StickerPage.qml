pragma ComponentBehavior: Bound
import QtQuick
import Qt.labs.folderlistmodel
import "../theme"
import "WallpaperMedia.js" as Media

// Created only for a deliberate pull. Decode one still, never the directory.
Item {
    id: page
    required property Item frozen
    required property string directory
    required property string current
    signal commit(string path)
    signal cancel()
    property string chosen: ""
    property real amount: 0
    property vector2d normal: Qt.vector2d(1, 0)
    property bool released: false
    readonly property bool ready: next.status === Image.Ready

    function drag(dx, dy) {
        if (released || settle.running) return
        const length = Math.hypot(dx, dy)
        if (length > 0) normal = Qt.vector2d(dx/length, dy/length)
        amount = Math.min(.96, length / (Math.abs(normal.x)*width + Math.abs(normal.y)*height))
    }
    function release(accept) {
        if (released || settle.running) return
        released = accept
        if (!accept || ready) settle.start()
    }
    onReadyChanged: if (ready && released) settle.start()
    NumberAnimation {
        id: settle
        target: page
        property: "amount"
        to: page.released ? 1 : 0
        duration: Anim.duration(Anim.decelerate)
        easing.type: Easing.OutCubic
        onFinished: page.released ? page.commit(page.chosen) : page.cancel()
    }
    Timer { running: !page.ready; interval: 4000; onTriggered: page.cancel() }
    FolderListModel {
        id: files
        folder: Media.localUrl(page.directory)
        caseSensitive: false
        nameFilters: ["*.jpg", "*.jpeg", "*.png", "*.webp"]
        showDirs: false
        sortField: FolderListModel.Name
        onStatusChanged: {
            if (status !== FolderListModel.Ready || page.chosen) return
            const start = Math.floor(Math.random() * count)
            for (let i = 0; i < count; ++i) {
                const path = get((i + start) % count, "filePath")
                if (path && path !== page.current) {
                    page.chosen = path
                    return
                }
            }
            page.cancel()
        }
    }
    Image {
        id: next
        visible: page.ready
        anchors.fill: parent
        source: Media.localUrl(page.chosen)
        sourceSize: Qt.size(width, height)
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: false
        onStatusChanged: if (status === Image.Error) page.cancel()
    }
    ShaderEffectSource {
        id: shot
        sourceItem: page.frozen
        live: false
        visible: false
    }
    ShaderEffect {
        anchors.fill: parent
        visible: page.ready
        property var source: shot
        property real amount: page.amount
        property vector2d normal: page.normal
        property size dims: Qt.size(width, height)
        fragmentShader: Qt.resolvedUrl("../../assets/sticker-page.frag.qsb")
        onStatusChanged: if (status === ShaderEffect.Error) page.cancel()
    }
}
