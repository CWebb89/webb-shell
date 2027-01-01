pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import Quickshell.Io
import "../components"
import "../state"
import "../theme"
import "WallpaperMedia.js" as WallpaperMedia

// Loaded only during a still transition. S in the picker previews the cut
// without committing anything; Enter plays it through the normal handoff.
Item {
    id: root

    signal done()
    signal cancelled()
    property bool editing: false
    property bool outlineRequested: false
    property bool automatic: false
    property bool sensing: false
    readonly property bool inkPrint: outlineRequested && !cut
    property bool fromPreview: false
    property bool mapped: false
    property bool armed: false
    property bool loadingMaps: false
    property color ember: "transparent"
    property color stroke: Colors.textPrimary
    property bool finished: false
    property real progress: 0
    property string message: ""
    property vector4d bounds: Qt.vector4d(0, 0, 0, 0)
    readonly property bool cut: atlas.status === Image.Ready && bounds.z > bounds.x
    readonly property bool accelerated: GraphicsInfo.api !== GraphicsInfo.Software
                                        && effect.status !== ShaderEffect.Error

    function start(style) {
        editing = style === "sticker"
        outlineRequested = style === "peel"
        automatic = style === "auto"
        if (!accelerated && !editing)
            play()
        else
            request(editing ? "[]" : style)
    }

    function request(selection) {
        if (worker.running || finished)
            return
        worker.copying = selection === "copy"
        if (!worker.copying) {
            atlas.source = ""
            bounds = Qt.vector4d(0, 0, 0, 0)
        }
        message = worker.copying ? "Copying sticker…" : editing ? "Selecting…" : ""
        worker.command = editing
                ? WallpaperMedia.cutoutCommand(Quickshell.shellDir, Popups.printTarget, selection,
                                                  selection === "[]" ? width : 0, height)
                : WallpaperMedia.lookupCommand(Quickshell.shellDir, Popups.printTarget, selection, width, height)
        deadline.restart()
        worker.running = true
    }

    function play() {
        fromPreview = editing && cut
        editing = false
        message = ""
        armed = true
        present()
    }

    function present() {
        if (!armed || finished || wallpaper.status === Image.Loading)
            return
        if (loadingMaps) {
            if (atlas.status === Image.Loading || line.status === Image.Loading)
                return
            loadingMaps = false
            mapped = atlas.status === Image.Ready && line.status === Image.Ready
        }
        armed = false
        sensing = false
        if (accelerated && !mapped && !fromPreview) {
            bounds = Qt.vector4d(0, 0, 0, 0)
            if (outlineRequested) {
                mapped = true
            } else {
                atlas.source = Qt.resolvedUrl("../../assets/colonies-" + Math.floor(Math.random() * 2) + ".png")
                mapped = atlas.status === Image.Ready
            }
        }
        if (wallpaper.status === Image.Ready)
            motion.start()
        else {
            stop()
            cancelled()
        }
    }

    function stop() {
        finished = true
        deadline.stop()
        motion.stop()
        if (worker.running)
            worker.signal(15)
    }

    Component.onDestruction: stop()

    function tint(rgb) {
        return Qt.rgba(rgb[0] / 255, rgb[1] / 255, rgb[2] / 255, 1)
    }

    function finish() {
        if (finished)
            return
        stop()
        progress = 1
        done()
    }

    property point aim: Qt.point(width / 2, height / 2)
    property bool aiming: false

    function editKey(key, modifiers = 0) {
        if (key === Qt.Key_Escape) {
            stop()
            cancelled()
        } else if (!pointer.pressed && [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down].includes(key)) {
            const step = modifiers & Qt.ShiftModifier ? 2 : 24
            const dx = key === Qt.Key_Left ? -step : key === Qt.Key_Right ? step : 0
            const dy = key === Qt.Key_Up ? -step : key === Qt.Key_Down ? step : 0
            aiming = true
            aim = Qt.point(Math.max(0, Math.min(width - 1, aim.x + dx)),
                           Math.max(0, Math.min(height - 1, aim.y + dy)))
        } else if (!worker.running && !pointer.pressed) {
            if (key === Qt.Key_Space && wallpaper.status === Image.Ready) {
                const c = effect.crop
                request(JSON.stringify([[(aim.x - c.x) / c.z, (aim.y - c.y) / c.w]]))
                aiming = false
            } else if (key === Qt.Key_C && cut)
                request("copy")
            else if (key === Qt.Key_Return || key === Qt.Key_Enter)
                play()
        }
    }

    Process {
        id: worker
        property bool copying: false
        stdout: StdioCollector { id: result }
        onExited: function(code) {
            if (root.finished || !deadline.running)
                return
            deadline.stop()
            if (worker.copying) {
                root.message = code === 0 ? "Sticker copied as PNG" : "Could not copy · check wl-copy"
                return
            }
            if (code === 0 && result.text.trim()) {
                try {
                    const data = JSON.parse(result.text)
                    // Only a metadata miss lacks a palette. A cached negative
                    // decision is deliberate; do not try to second-guess it.
                    if (root.automatic && !root.sensing && !data.outline && !data.ember) {
                        root.sensing = true
                        worker.command = WallpaperMedia.cutoutCommand(Quickshell.shellDir, Popups.printTarget,
                                "auto", root.width, root.height).concat(["--instant"])
                        deadline.restart()
                        worker.running = true
                        return
                    }
                    const b = data.bounds
                    if (b)
                        root.bounds = Qt.vector4d(b[0], b[1], b[2], b[3])
                    if (data.ember) {
                        root.ember = root.tint(data.ember)
                        root.stroke = root.tint(data.ink)
                    }
                    root.loadingMaps = !!data.outline
                    if (data.path)
                        atlas.source = WallpaperMedia.localUrl(data.path)
                    if (data.outline)
                        line.source = WallpaperMedia.localUrl(data.route)
                } catch (error) {
                    root.message = "No cutout available"
                }
            }
            if (root.editing)
                root.message = root.cut ? "" : (code === 0 ? "No clear subject" : "Cutout unavailable · check Pillow and NumPy")
            else
                root.play()
        }
    }

    Timer {
        id: deadline
        // No inference on Enter. Only a cold Auto pick gets one bounded
        // proxy pass, while the shader is already drawing the artwork.
        interval: root.editing ? 6000 : root.sensing ? 650 : 120
        onTriggered: {
            if (worker.running)
                worker.signal(15)
            if (root.editing)
                root.message = "Cutout timed out"
            else
                root.play()
        }
    }

    Timer {
        running: root.armed && !root.finished
        interval: 6000
        onTriggered: {
            root.stop()
            root.cancelled()
        }
    }

    NumberAnimation {
        id: motion
        target: root
        property: "progress"
        from: root.fromPreview ? 0.48 : 0
        to: 1
        duration: root.mapped ? Anim.duration(Anim.standard) * (root.cut || root.inkPrint ? 10 : 9)
                              : Anim.duration(Anim.decelerate) * 5
        easing.type: Easing.Linear
        onFinished: root.finish()
    }

    Image {
        id: wallpaper
        asynchronous: true
        onStatusChanged: root.present()
        anchors.fill: parent
        source: WallpaperMedia.localUrl(Popups.printTarget)
        fillMode: Image.PreserveAspectCrop
        sourceSize: Qt.size(root.width, root.height)
        cache: false
        visible: root.finished || (!effect.visible && !reveal.visible)
        opacity: root.finished || root.editing ? 1 : root.progress
    }

    Image {
        id: atlas
        asynchronous: root.loadingMaps
        onStatusChanged: root.present()
        visible: false
        sourceSize: Qt.size(1440, 1440)
        smooth: true
        cache: false
    }
    Image {
        id: line
        asynchronous: true
        onStatusChanged: root.present()
        visible: false
        sourceSize: Qt.size(1440, 1440)
        cache: false
    }

    ShaderEffect {
        id: reveal
        anchors.fill: parent
        visible: wallpaper.status === Image.Ready && (prelude > 0 || (root.mapped && motion.running))
                 && status !== ShaderEffect.Error
        fragmentShader: Qt.resolvedUrl("../../assets/front.frag.qsb")
        property var source: wallpaper
        property var field: root.inkPrint || !root.mapped ? wallpaper : atlas
        property var route: root.mapped && root.cut ? line : field
        property real progress: root.progress
        property real outlineMode: root.inkPrint ? 2 : root.cut ? 1 : root.automatic ? -1 : 0
        property real prelude: root.sensing ? 1 : 0
        Behavior on prelude { AnimNumber { type: root.sensing ? Anim.decelerate : Anim.fast } }
        property real seed: Math.random()
        property real pixelScale: effect.pixelScale
        property size viewSize: Qt.size(width, height)
        property vector4d crop: effect.crop
        property color ember: root.ember
        property color ink: root.stroke
    }

    ShaderEffect {
        id: effect
        anchors.fill: parent
        visible: root.accelerated && !root.finished && (root.editing ? root.cut && !pointer.pressed : root.fromPreview && motion.running)
        fragmentShader: "file://" + Quickshell.shellDir + "/assets/peel.frag.qsb"
        property var source: wallpaper
        property var field: root.cut ? atlas : wallpaper
        property real progress: root.editing ? -1 : root.progress
        property real seed: Math.random()
        property real pixelScale: wallpaper.paintedWidth / Math.max(1, atlas.sourceSize.width)
        property size viewSize: Qt.size(width, height)
        property vector4d crop: Qt.vector4d(Math.floor((width - wallpaper.paintedWidth) / 2),
                                           Math.floor((height - wallpaper.paintedHeight) / 2),
                                           wallpaper.paintedWidth, wallpaper.paintedHeight)
        property vector4d bounds: root.cut ? root.bounds : Qt.vector4d(0, 0, 0, 0)
        property color ink: Colors.accent
    }

    Rectangle {
        visible: root.editing && root.aiming
        width: Metrics.spacing * 2
        height: width
        radius: width / 2
        x: root.aim.x - radius
        y: root.aim.y - radius
        color: Colors.accentCyan
        border.color: Colors.surface
        border.width: Metrics.borderWidth
    }

    MouseArea {
        id: pointer
        anchors.fill: parent
        enabled: root.editing && !worker.running && wallpaper.status === Image.Ready
        cursorShape: Qt.CrossCursor
        property var points: []

        function addPoint(event) {
            const c = effect.crop
            points.push([(event.x - c.x) / c.z, (event.y - c.y) / c.w])
            lasso.requestPaint()
        }
        onPressed: event => {
            root.aiming = false
            points = []
            addPoint(event)
        }
        onPositionChanged: event => {
            if (!pressed || points.length >= 2048)
                return
            const c = effect.crop
            const last = points[points.length - 1]
            if (last && Math.hypot(event.x - c.x - last[0] * c.z, event.y - c.y - last[1] * c.w) > 3)
                addPoint(event)
        }
        onReleased: {
            if (points.length)
                root.request(JSON.stringify(points.length < 3 ? points.slice(0, 1) : points))
            points = []
        }
    }

    Canvas {
        id: lasso
        anchors.fill: parent
        visible: pointer.pressed
        onPaint: {
            const ctx = getContext("2d")
            const c = effect.crop
            ctx.reset()
            ctx.clearRect(0, 0, width, height)
            ctx.beginPath()
            for (const p of pointer.points)
                ctx.lineTo(c.x + p[0] * c.z, c.y + p[1] * c.w)
            ctx.closePath()
            ctx.fillStyle = Colors.accentDim
            ctx.fill()
            ctx.strokeStyle = Colors.textPrimary
            ctx.lineWidth = 2
            ctx.stroke()
        }
    }

    Timer {
        interval: 1800
        running: root.editing && !worker.running && root.message !== ""
        onTriggered: root.message = ""
    }

    Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Metrics.popupContentMargin
        visible: root.editing && root.message !== ""
        width: Math.min(root.width, caption.implicitWidth + Metrics.popupContentMargin * 2)
        height: caption.height + Metrics.popupSpacing
        radius: Metrics.radiusMedium
        color: Colors.cardSurface
        AppText {
            id: caption
            anchors.centerIn: parent
            width: Math.min(implicitWidth, root.width - Metrics.popupContentMargin * 2)
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            variant: "small"
            text: root.message
            color: Colors.textPrimary
        }
    }
}
