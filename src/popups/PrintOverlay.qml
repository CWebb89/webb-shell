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
    visible: Popups.printAnimRunning && !root.videoTarget
    exclusionMode: ExclusionMode.Ignore
    focusable: true

    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "webb-shell:print"
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

    Item {
        id: content
        anchors.fill: parent

        readonly property int totalMs: 15000
        readonly property int passes: 26
        property int completed: 0
        property real lift: 0
        property real travel: 0
        property bool running: false

        // Round shared boundaries, not strip heights: even on odd-sized
        // outputs there is neither a gap nor an overlap between passes.
        readonly property int bedY: Math.round(height * (passes - completed) / passes)
        readonly property int layerY: Math.max(0, Math.round(height * (passes - completed - 1) / passes))
        readonly property bool forward: completed % 2 === 0
        readonly property int tipX: Math.round(width * (forward ? travel : 1 - travel))
        readonly property real tipY: bedY + (layerY - bedY) * lift

        Connections {
            target: Popups
            function onPrintAnimRunningChanged() {
                if (Popups.printAnimRunning) {
                    if (root.videoTarget) {
                        content.commit()
                        Popups.printAnimRunning = false
                        return
                    }
                    content.completed = 0
                    content.travel = 0
                    content.lift = 0
                    content.running = true
                    anim.restart()
                }
            }
        }

        Item {
            id: keyCatcher
            anchors.fill: parent
            focus: content.running
            Keys.priority: Keys.BeforeItem
            Keys.onPressed: function(event) {
                if (event.key === Qt.Key_Escape && content.running) {
                    event.accepted = true
                    anim.stop()
                    content.finishPrint()
                }
            }
        }

        Timer {
            interval: 100
            running: content.running
            onTriggered: keyCatcher.forceActiveFocus()
        }

        function finishPrint() {
            content.running = false
            content.completed = content.passes
            content.travel = 0
            // Keep a hand-edited palette; otherwise re-seed from the image.
            if (ShellConfig.matugenSource !== "palette") {
                ShellConfig.matugenSource = "wallpaper"
                ShellConfig.persistTheme()
            }
            content.commit()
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

        // Keep the uncached image through the reveal hold, not just motion.
        Loader {
            anchors.fill: parent
            active: root.visible && content.width > 0 && content.height > 0

            sourceComponent: Item {
                // The image stays fixed in screen coordinates. Only its
                // scissor advances, once per completed pass.
                Item {
                    y: content.bedY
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

                // Only the part of the current pass behind the tip is visible.
                Item {
                    x: content.forward ? 0 : content.tipX
                    y: content.layerY
                    width: content.forward ? content.tipX : content.width - content.tipX
                    height: content.bedY - y
                    clip: true

                    // Software Qt Quick has no texture provider. Only that
                    // backend needs a second, equally bounded image.
                    Loader {
                        active: GraphicsInfo.api === GraphicsInfo.Software
                        x: -parent.x
                        y: -parent.y
                        width: content.width
                        height: content.height
                        sourceComponent: Image {
                            source: wallpaper.source
                            fillMode: wallpaper.fillMode
                            sourceSize: wallpaper.sourceSize
                            cache: false
                        }
                    }

                    // Default pass-through samples the existing texture without
                    // an offscreen layer. Qt rounds odd crop offsets down.
                    ShaderEffect {
                        property var source: wallpaper
                        width: wallpaper.paintedWidth
                        height: wallpaper.paintedHeight
                        x: Math.floor((content.width - width) / 2) - parent.x
                        y: Math.floor((content.height - height) / 2) - parent.y
                    }

                    // A narrow glint on the newest material, trailing the tip.
                    Rectangle {
                        width: hotend.width * 0.5
                        height: 1
                        x: content.forward ? parent.width - width : 0
                        rotation: content.forward ? 0 : 180
                        opacity: 0.3
                        gradient: Gradient {
                            orientation: Gradient.Horizontal
                            GradientStop { position: 0; color: "transparent" }
                            GradientStop { position: 1; color: Colors.textPrimary }
                        }
                    }
                }

                Image {
                    id: hotend
                    width: Math.round(Math.min(content.width, content.height) / 6)
                    height: Math.round(width * 299 / 306)
                    source: "file://" + Quickshell.shellDir + "/assets/hotend.png"
                    cache: false
                    // The brass tip ends at (153, 296) in the 306×299 asset.
                    // Allow the carriage to leave the screen, not the nozzle path.
                    x: content.tipX - width / 2
                    y: content.tipY - height * 296 / 299
                    visible: content.running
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
                duration: Anim.duration(Anim.instant)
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
            onFinished: content.finishPrint()
        }
    }
}
