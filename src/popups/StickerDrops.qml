pragma ComponentBehavior: Bound
import QtQuick
import "../theme"
import "StickerWindows.js" as Windows

// Window mirrors and their attachments are separate from the image worker.
// No window handles ever cross the worker pipe or enter a saved pose.
Item {
    id: drops
    required property var board
    required property var display
    readonly property var windows: board && display ? board.layout(display) : []
    property var held: null
    property var original: null
    property var destination: null
    property point start
    property real folding: 0
    property point location
    property real zoom: 1
    property real angle: 0
    signal completed()
    signal failed(string reason)

    function windowAt(x, y) { return Windows.at(windows, x, y) }

    function entryAt(x, y) {
        return board?.entries.slice().reverse().find(s => {
            if (!s.host && windowAt(x, y)) return false
            return Windows.hit(s, Windows.position(s, windows, display), x, y)
        })
    }

    function lift(x, y) {
        const previous = entryAt(x, y)
        const source = windowAt(x, y)
        if (!previous && !source?.client?.wayland) return false
        original = previous ?? null
        const k = previous ? 1 : Math.min(1, .55 * width / source.w, .55 * height / source.h)
        held = previous ?? {mirror: source.client, live: true, width: source.w*k, height: source.h*k}
        curl.restart()
        start = Qt.point(x, y)
        location = start
        zoom = 1
        angle = held.angle ?? 0
        return true
    }

    function move(x, y) {
        location = Qt.point(Math.max(0, Math.min(width - 1, x)), Math.max(0, Math.min(height - 1, y)))
    }
    function adjust(step, rotate) {
        if (rotate) angle += step * 7.5
        else zoom = Math.max(.1, Math.min(3, zoom * Math.pow(1.1, step)))
    }
    function discard() {
        if (original) board.remove(original)
        held = null
        if (original) completed()
    }

    function pose(host, x, y, w, h, turn) {
        return {attached: !!host, host: host?.client ?? null, u: (x - (host?.x ?? 0)) / (host?.w ?? width),
                v: (y - (host?.y ?? 0)) / (host?.h ?? height),
                output: display.name, width: w, height: h, angle: turn}
    }
    function release(desktop = false) {
        const x = location.x, y = location.y
        const target = desktop ? null : windowAt(x, y)
        const record = pose(target, x, y,
                            held.width * zoom, held.height * zoom, angle)
        record.live = !!held.live
        record.mirror = held.mirror
        record.path = held.path
        record.bed = held.bed
        if (board.put(record, original)) completed()
        else failed("Window unavailable or board full")
    }

    function prepare(sheet, x, y, bed) {
        const target = windowAt(x, y)
        if (!target) return false
        destination = pose(target, x, y, (sheet.width - 2*sheet.margin)*sheet.zoom,
                           (sheet.height - 2*sheet.margin)*sheet.zoom, sheet.turn)
        destination.bed = bed
        return true
    }
    function attach(path) {
        if (destination && board.put(Object.assign({}, destination, {path, live: false}), null)) completed()
        else failed("Saved to collection · window unavailable or board full")
        destination = null
    }

    Repeater {
        model: drops.windows
        delegate: Rectangle {
            required property var modelData
            x: modelData.x
            y: modelData.y
            width: modelData.w
            height: modelData.h
            color: "transparent"
            border.width: Metrics.borderWidth
            border.color: Colors.textPrimary
            radius: Metrics.radiusMedium
            opacity: drops.held && modelData === drops.windowAt(drops.location.x, drops.location.y) ? .95 : .32
            Behavior on opacity { AnimNumber { type: Anim.fast } }
        }
    }
    SequentialAnimation {
        id: curl
        NumberAnimation { target: drops; property: "folding"; from: 0; to: .62; duration: Anim.duration(Anim.fast) }
        NumberAnimation { target: drops; property: "folding"; to: 0; duration: Anim.duration(Anim.emphasized); easing.type: Easing.OutCubic }
    }
    Loader {
        id: lifted
        active: !!drops.held
        x: drops.location.x - width/2
        y: drops.location.y - height/2
        width: (drops.held?.width ?? 0) * drops.zoom
        height: (drops.held?.height ?? 0) * drops.zoom
        rotation: drops.angle
        scale: active ? 1 : .8
        Behavior on scale { AnimNumber { type: Anim.standard } }
        sourceComponent: StickerFace { sticker: drops.held ?? ({}) }
        // Reuse the vinyl mesh for live frames. Only the lift needs a
        // temporary texture; stationary mirrors use screencopy directly.
        layer.enabled: active && curl.running && GraphicsInfo.api !== GraphicsInfo.Software
        layer.effect: ShaderEffect {
            mesh: Qt.size(64, 64)
            vertexShader: Qt.resolvedUrl("../../assets/sticker.vert.qsb")
            fragmentShader: Qt.resolvedUrl("../../assets/sticker-mirror.frag.qsb")
            property var source
            property real passId: 1
            property real peel: drops.folding
            property real elevation: 1
            property vector2d sheetSize: Qt.vector2d(lifted.width, lifted.height)
            property vector2d axis: Qt.vector2d(-.8, -.6)
            property vector2d flex: Qt.vector2d(Math.max(-60, Math.min(60, drops.location.x - drops.start.x)),
                                               Math.max(-60, Math.min(60, drops.location.y - drops.start.y)))
            property vector2d inset: Qt.vector2d(0, 0)
            property color paper: Colors.textPrimary
            property color ink: Colors.accentCyan
            property real focusAmount: 0
            property real drawAmount: 1
            property vector2d grip: Qt.vector2d(-lifted.width * .4, -lifted.height * .4)
        }
    }
}
