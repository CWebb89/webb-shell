pragma ComponentBehavior: Bound
import QtQuick
import "WallpaperMedia.js" as WallpaperMedia
import Quickshell
import Quickshell.Wayland
import Quickshell.Io
import "../state"
import "../theme"

// Print over the desktop, then uncover Background after set-wallpaper.sh
// has written the new path and the incoming still has faded in.
PanelWindow {
    id: root

    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    // The print shader samples an Image. Never map it or pass a video to
    // Qt's still decoder: commit the clip immediately for BackgroundVideo.
    readonly property bool videoTarget: WallpaperMedia.isVideo(Popups.printTarget)
    visible: Popups.printAnimRunning && !root.videoTarget && !Popups.lockOpen
    exclusionMode: ExclusionMode.Ignore
    focusable: true

    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "webb-shell:print"
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

    Item {
        id: content
        anchors.fill: parent

        readonly property int totalMs: 32000
        readonly property int passes: 32
        readonly property int coolingRows: 7
        readonly property real pitch: height / passes
        property real settle: 0
        property int completed: 0
        property real lift: 0
        property real travel: 0
        property bool running: false
        property string transition: ""
        readonly property bool drawable: root.visible && width > 0 && height > 0

        // Round shared boundaries, not strip heights: even on odd-sized
        // outputs there is neither a gap nor an overlap between passes.
        readonly property int bedY: Math.round(height * (passes - completed) / passes)
        readonly property int layerY: Math.max(0, Math.round(height * (passes - completed - 1) / passes))
        readonly property bool forward: completed % 2 === 0
        // Run the rounded end of the bead clear of the edge before the
        // Z step. The tip rides just above the strand, leaving a short neck.
        readonly property real tipX: (width + 2 * pitch) * (forward ? travel : 1 - travel) - pitch
        readonly property real tipY: bedY + (layerY - bedY) * lift

        Connections {
            target: Popups
            function onLockOpenChanged() {
                if (Popups.lockOpen && content.running)
                    content.cancel()
            }
            function onWallpaperReady(path, output) {
                if (content.transition !== "print" && revealTimer.running &&
                        path === Popups.printTarget && output === root.screen.name)
                    revealTimer.interval = Anim.duration(Anim.fast)
            }

            function onPrintAnimRunningChanged() {
                if (Popups.printAnimRunning) {
                    if (root.videoTarget) {
                        content.commit()
                        Popups.printAnimRunning = false
                        return
                    }
                    content.settle = 0
                    content.completed = 0
                    content.travel = 0
                    content.lift = 0
                    content.running = true
                    content.transition = Popups.stickerPick ? "sticker" : (Popups.transitionOverride || ShellConfig.wallpaperTransition)
                    if (content.transition === "print")
                        anim.restart()
                } else {
                    content.transition = ""
                }
            }
        }

        Item {
            id: keyCatcher
            anchors.fill: parent
            focus: content.running
            Keys.priority: Keys.BeforeItem
            Keys.onPressed: function(event) {
                if (!content.running)
                    return
                if (peel.item && peel.item.editing) {
                    event.accepted = true
                    if (!event.isAutoRepeat || [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down].includes(event.key))
                        peel.item.editKey(event.key, event.modifiers)
                } else if (event.key === Qt.Key_Escape) {
                    event.accepted = true
                    if (peel.item)
                        peel.item.finish()
                    else {
                        anim.stop()
                        cool.stop()
                        content.finishPrint()
                    }
                }
            }
        }

        Timer {
            interval: 100
            running: content.running
            onTriggered: keyCatcher.forceActiveFocus()
        }

        function cancel() {
            content.running = false
            anim.stop()
            cool.stop()
            Popups.printAnimRunning = false
        }

        function finishPrint() {
            if (!content.running)
                return
            content.running = false
            content.completed = content.passes
            content.travel = 0
            // Keep a hand-edited palette; otherwise re-seed from the image.
            if (ShellConfig.matugenSource !== "palette") {
                ShellConfig.matugenSource = "wallpaper"
                ShellConfig.persistTheme()
            }
            content.commit()
            // Keep the final frame over an asynchronous still decode. The
            // printer and animated GIF handoffs retain their original hold.
            revealTimer.interval = content.transition === "print" || /\.gif$/i.test(Popups.printTarget) ? 600 : 4000
            revealTimer.start()
        }

        function commit() {
            commitProc.command = ["bash", Quickshell.shellDir + "/bin/set-wallpaper.sh",
                                  Popups.printTarget, ShellConfig.matugenScheme, ShellConfig.matugenMode]
            commitProc.running = true
        }

        Process {
            id: commitProc
            onExited: ShellState.wallpaperChanged()
        }

        // Cover the background reload and its still-image crossfade.
        Timer { id: revealTimer; interval: 600; onTriggered: Popups.printAnimRunning = false }

        // The Studio pull has already animated. Hold its new still through
        // the normal native commit, without running a second transition.
        Image {
            anchors.fill: parent
            visible: content.drawable && content.transition === "sheet"
            source: visible ? WallpaperMedia.localUrl(Popups.printTarget) : ""
            sourceSize: Qt.size(width, height)
            fillMode: Image.PreserveAspectCrop
            cache: false
            asynchronous: true
            onStatusChanged: {
                if (status === Image.Ready) content.finishPrint()
                else if (status === Image.Error) content.cancel()
            }
        }

        // Snapshot the selected style on entry; a menu edit cannot change
        // renderers mid-frame. Only one loader owns a full-size still.
        Loader {
            id: peel
            anchors.fill: parent
            active: content.drawable && !["", "print", "sheet"].includes(content.transition)
            source: "WallpaperPeel.qml"
            onLoaded: {
                item.done.connect(content.finishPrint)
                item.cancelled.connect(content.cancel)
                item.start(content.transition)
            }
            onStatusChanged: {
                if (status === Loader.Error) {
                    if (content.transition === "sticker")
                        content.cancel()
                    else
                        content.finishPrint()
                }
            }
        }

        // Keep the uncached image through the reveal hold, not just motion.
        Loader {
            anchors.fill: parent
            active: content.drawable && content.transition === "print"

            sourceComponent: Item {
                id: deposition

                // Shade only the moving front and the last few layers.
                // Below them the ordinary image needs no effects or FBO.
                readonly property bool shaded: GraphicsInfo.api !== GraphicsInfo.Software
                                               && filament.status !== ShaderEffect.Error
                readonly property real clearance: shaded ? content.pitch * 0.58 : 0
                readonly property real nozzleY: content.tipY - clearance
                readonly property int cooledY: Math.round(content.pitch * Math.min(content.passes,
                        content.passes - content.completed + content.coolingRows))

                Item {
                    y: deposition.shaded && content.running ? deposition.cooledY : content.bedY
                    width: content.width
                    height: content.height - y
                    clip: true

                    Image {
                        id: wallpaper
                        anchors.bottom: parent.bottom
                        width: content.width
                        height: content.height
                        source: Popups.printTarget
                        fillMode: Image.PreserveAspectCrop
                        sourceSize.width: content.width
                        sourceSize.height: content.height
                        cache: false
                    }
                }

                ShaderEffect {
                    id: filament
                    visible: deposition.shaded && content.running
                    width: content.width
                    y: Math.max(0, Math.floor(content.layerY - deposition.clearance - 2))
                    height: deposition.cooledY - y
                    fragmentShader: "file://" + Quickshell.shellDir + "/assets/filament.frag.qsb"
                    property var source: wallpaper
                    // The exit is four pixels wide in the 306px hotend art.
                    property real boreRadius: Math.max(1.25, hotend.width * 2 / 306)
                    property vector4d surface: Qt.vector4d(width, content.height, y, height)
                    property vector4d crop: Qt.vector4d(Math.floor((width - wallpaper.paintedWidth) / 2),
                                                       Math.floor((content.height - wallpaper.paintedHeight) / 2),
                                                       wallpaper.paintedWidth, wallpaper.paintedHeight)
                    property vector4d layers: Qt.vector4d(content.passes, content.completed,
                                                         content.coolingRows, content.settle)
                    property vector4d tool: Qt.vector4d(content.tipX, deposition.nozzleY,
                                                       content.travel, content.forward ? 1 : -1)
                }

                // Software Qt Quick has no texture provider. Keep the same
                // toolpath and a clipped, bounded second decode on that backend.
                Loader {
                    active: !deposition.shaded && content.running
                    sourceComponent: Item {
                        readonly property int edge: Math.max(0, Math.min(content.width, Math.round(content.tipX)))
                        x: content.forward ? 0 : edge
                        y: content.layerY
                        width: content.forward ? edge : content.width - edge
                        height: content.bedY - y
                        clip: true

                        Image {
                            x: -parent.x
                            y: -parent.y
                            width: content.width
                            height: content.height
                            source: wallpaper.source
                            fillMode: wallpaper.fillMode
                            sourceSize: wallpaper.sourceSize
                            cache: false
                        }

                        Rectangle {
                            anchors.fill: parent
                            opacity: 1 - content.travel * content.travel
                            gradient: Gradient {
                                GradientStop { position: 0; color: "transparent" }
                                GradientStop { position: 0.14; color: Qt.alpha(Colors.textPrimary, 0.3) }
                                GradientStop { position: 0.42; color: "transparent" }
                                GradientStop { position: 1; color: Qt.alpha(Colors.shadow, 0.4) }
                            }
                        }
                    }
                }

                Image {
                    id: hotend
                    width: Math.round(Math.min(content.width, content.height) / 5)
                    height: Math.round(width * 299 / 306)
                    source: "file://" + Quickshell.shellDir + "/assets/hotend.png"
                    cache: false
                    // The brass tip ends at (153, 296) in the 306×299 asset.
                    x: content.tipX - width / 2
                    y: deposition.nozzleY - height * 296 / 299
                    visible: content.running && content.completed < content.passes
                }
            }
        }

        SequentialAnimation {
            id: anim
            loops: content.passes
            // Lift at the edge before extruding. The shallow S curve keeps
            // most of each traverse at cruise speed with short end ramps.
            NumberAnimation {
                id: rise
                target: content
                property: "lift"
                from: 0; to: 1
                duration: Anim.duration(Anim.fast)
                easing.type: Easing.InOutQuad
            }
            NumberAnimation {
                target: content
                property: "travel"
                from: 0; to: 1
                duration: Math.round(content.totalMs / content.passes) - rise.duration
                easing.type: Easing.BezierSpline
                easing.bezierCurve: [0.14, 0, 0.86, 1, 1, 1]
            }
            ScriptAction {
                script: {
                    content.completed++
                    content.travel = 0
                    content.lift = 0
                }
            }
            onFinished: cool.start()
        }

        NumberAnimation {
            id: cool
            target: content
            property: "settle"
            to: 1
            duration: Anim.duration(Anim.decelerate)
            easing.type: Easing.InOutQuad
            onFinished: content.finishPrint()
        }
    }
}
