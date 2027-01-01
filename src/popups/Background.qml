import QtQuick
import "WallpaperMedia.js" as WallpaperMedia
import Quickshell
import Quickshell.Hyprland
import Quickshell.Io
import Quickshell.Wayland
import "../theme"
import "../state"
import "../services"

// The desktop wallpaper, drawn by the shell on the Background layer: one
// surface per output showing either a still image or a looping video
// (QtMultimedia, no audio). The path comes from
// ~/.local/state/webb-shell/background (written by bin/set-wallpaper.sh).
// Video decode pauses whenever nothing can see the wallpaper — the shell is
// locked, the screen's active workspace has a fullscreen window — so an
// unseen player doesn't burn CPU decoding frames. Each renderer only receives
// a file it can actually draw: handing a still image to the QtMultimedia-
// backed AnimatedImage or MediaPlayer makes ffmpeg treat the still as a
// one-frame video and re-decode it forever, invisible, at full CPU. With no
// wallpaper set the surface shows the themed matugen background color.
Item {
    id: root

    readonly property string stateDir: (function() {
        var h = Quickshell.env("HOME")
        return h && h !== "null" ? h + "/.local/state/webb-shell" : ""
    })()
    readonly property string backgroundPath: root.stateDir + "/background"

    property string currentBackground: ""

    // Flat saved PNGs share the existing background surface. No session
    // capture, input overlay, window following or live shader while pinned.
    readonly property string album: (Quickshell.env("XDG_DATA_HOME") || Quickshell.env("HOME") + "/.local/share")
                                    + "/webb-shell/stickers/"
    property var placements: []
    property var attachments: []
    readonly property string wallpaperKey: currentBackground ? Qt.md5(currentBackground) : ""
    FileView {
        id: pins
        path: root.album + "desktop.json"
        printErrors: false
        onLoaded: {
            try {
                const records = JSON.parse(text())
                root.placements = records.filter(p => /^[0-9a-f]{64}\.png$/.test(p.file)
                        && [p.width, p.x, p.y, p.angle].every(Number.isFinite)
                        && p.width > 0 && p.width <= 1.5).slice(0, 12)
            } catch (error) {
                root.placements = []
            }
        }
    }
    Connections {
        target: Popups
        function onPlacementsChanged() { pins.reload() }
    }

    // The still that is being replaced, kept on screen under the incoming one
    // for the length of the crossfade. Only a still-to-still change is worth
    // crossfading: a video or GIF has its own motion, and holding its last frame
    // under a new still just looks like a smear.
    property string shownBackground: ""
    property string leavingBackground: ""

    Timer {
        id: crossfadeTimer
        interval: 320
        onTriggered: root.leavingBackground = ""
    }

    function isGif(path) {
        return /\.gif$/i.test(String(path || ""))
    }

    // One cache shared by all outputs. Size for the largest physical extent
    // on each axis, not just the first monitor's logical resolution.
    readonly property string screenBox: {
        let w = 0, h = 0
        for (const output of Quickshell.screens) {
            const ratio = output.devicePixelRatio || 1
            w = Math.max(w, Math.ceil(output.width * ratio))
            h = Math.max(h, Math.ceil(output.height * ratio))
        }
        return w + "x" + h
    }
    readonly property string videoPath: WallpaperMedia.isVideo(currentBackground) ? currentBackground : ""
    readonly property string videoSource: proxyProc.result

    WallpaperVideoJob {
        id: proxyProc
        helper: "wallpaper-proxy.sh"
        inputPath: root.videoPath
        sizeArg: root.screenBox
        fallback: root.videoPath
    }

    // Set the FFmpeg CPU hint before assigning the source. The optional
    // helper is parented to this player, so unloading it releases the hint.
    function limitDecoder(player) {
        if (Quickshell.env("QT_FFMPEG_DECODING_HW_DEVICE_TYPES") !== "vaapi"
                || Quickshell.env("WEBB_DISABLE_VIDEO_BUDGET") === "1")
            return
        const url = WallpaperMedia.localUrl(Quickshell.shellDir + "/bin/video-budget/Budget.qml")
        const budget = Qt.createComponent(url)
        if (budget.status === Component.Ready)
            budget.createObject(player)
    }

    function setBackground(raw) {
        var path = String(raw || "").trim()
        if (path === root.currentBackground)
            return
        const wasStill = root.shownBackground !== ""
            && !WallpaperMedia.isVideo(root.shownBackground) && !root.isGif(root.shownBackground)
        const isStill = path !== "" && !WallpaperMedia.isVideo(path) && !root.isGif(path)
        root.leavingBackground = (wasStill && isStill) ? root.shownBackground : ""
        root.shownBackground = path
        crossfadeTimer.restart()
        root.currentBackground = path
    }

    property FileView backgroundFile: FileView {
        path: root.backgroundPath
        watchChanges: true
        onFileChanged: reload()
        onLoaded: root.setBackground(text())
    }

    // watchChanges only establishes its watcher for files that exist at read
    // time, so a wallpaper picked after shell start (file created later) is
    // never seen. The picker's own commit raises ShellState.wallpaperChanged,
    // which reloads immediately; this poll is the fallback for a record
    // written by hand (bin/set-wallpaper.sh outside the shell), so it can be
    // slow instead of ticking every second forever.
    Connections {
        target: ShellState
        function onWallpaperChanged() { root.backgroundFile.reload() }
    }

    Timer {
        interval: 5000
        repeat: true
        running: root.currentBackground === ""
        onTriggered: root.backgroundFile.reload()
    }

    Variants {
        model: Quickshell.screens

        PanelWindow {
            id: panel
            required property var modelData
            screen: modelData

            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            // With no wallpaper set the surface shows the custom solid colour
            // when the scheme picker has one, otherwise the themed matugen
            // background role.
            color: root.currentBackground ? "transparent"
                : (ShellConfig.solidColor !== "" ? ShellConfig.solidColor : Colors.background)
            visible: true
            updatesEnabled: true
            exclusionMode: ExclusionMode.Ignore

            WlrLayershell.namespace: "webb-shell:background"
            WlrLayershell.layer: WlrLayer.Background
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

            readonly property var hyprlandMonitor: Hyprland.monitorFor(modelData)
            readonly property var visibleWorkspace: hyprlandMonitor ? hyprlandMonitor.activeWorkspace : null
            readonly property bool fullscreenHere: visibleWorkspace ? visibleWorkspace.hasFullscreen : false
            readonly property bool coverRequested: Popups.lockOpen || IdleState.displayOff || panel.fullscreenHere

            // Pause immediately. Keep the decoder for quick workspace hops,
            // but return its frame pool during sustained fullscreen/lock/DPMS.
            property bool released: false
            property int resumePosition: 0
            onCoverRequestedChanged: {
                panel.released = panel.coverRequested && !videoLoader.item
            }
            Timer {
                interval: 5000
                running: panel.coverRequested && videoLoader.active
                onTriggered: {
                    if (videoLoader.item)
                        panel.resumePosition = videoLoader.item.position
                    panel.released = true
                }
            }
            Connections {
                target: root
                function onVideoPathChanged() {
                    panel.resumePosition = 0
                    panel.released = panel.coverRequested
                }
            }

            // sourceSize caps the decode at the surface's own size. Without it a
            // 3840x2160 wallpaper decodes to 33 MB and a 7680x4320 one to 130 MB,
            // only for PreserveAspectCrop to throw the excess away at upload.
            // The outgoing still, held underneath until the incoming one has
            // decoded. It has no opacity animation of its own: it is simply
            // replaced by the front image fading in above it.
            Image {
                anchors.fill: parent
                source: root.leavingBackground
                visible: source !== ""
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                cache: false
                sourceSize.width: panel.width
                sourceSize.height: panel.height
            }

            // Neither a video nor a GIF belongs in the still decoder.
            Image {
                anchors.fill: parent
                readonly property bool still: root.currentBackground !== ""
                    && !WallpaperMedia.isVideo(root.currentBackground) && !root.isGif(root.currentBackground)
                source: still ? root.currentBackground : ""
                visible: still
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                cache: false
                sourceSize.width: panel.width
                sourceSize.height: panel.height
                opacity: status === Image.Ready ? 1 : 0
                id: stillImage
                function acknowledge() {
                    if (status === Image.Ready && opacity === 1 && still && Popups.printAnimRunning)
                        Popups.wallpaperReady(root.currentBackground, panel.screen.name)
                }
                onOpacityChanged: acknowledge()
                onStatusChanged: acknowledge()
                Connections {
                    target: ShellState
                    function onWallpaperChanged() { stillImage.acknowledge() }
                }

                Behavior on opacity { AnimNumber { type: Anim.standard } }
            }

            // AnimatedImage is the GIF-animating type; plain Image decodes
            // only the first frame (worse with asynchronous loading).
            AnimatedImage {
                anchors.fill: parent
                source: root.isGif(root.currentBackground) ? root.currentBackground : ""
                visible: source !== ""
                playing: !panel.coverRequested
                fillMode: Image.PreserveAspectCrop
                cache: false
            }

            // Built only while a video wallpaper is active. Keeping the
            // QtMultimedia import out of this file matters in hybrid mode: its
            // FFmpeg backend probes CUDA/VDPAU and opens the NVIDIA device
            // nodes, which would keep the offload-only dGPU awake even for a
            // still image.
            Loader {
                id: videoLoader
                anchors.fill: parent
                active: root.videoSource !== "" && !panel.released
                source: active ? "BackgroundVideo.qml" : ""
                visible: active && item !== null && item.hasVideo

                onLoaded: {
                    root.limitDecoder(item)
                    item.resumePosition = panel.resumePosition
                    item.coverRequested = Qt.binding(function() { return panel.coverRequested })
                    item.source = Qt.binding(function() { return WallpaperMedia.localUrl(root.videoSource) })
                }
            }

            // Beneath all stickers, never above application windows. A
            // setting change restores the intact still without editing it.
            Repeater {
                model: panel.coverRequested || !ShellConfig.stayPeeled || !stillImage.still
                       || stillImage.status !== Image.Ready ? []
                       : root.placements.concat(root.attachments).filter(p => {
                           const b = p.bed
                           return b && b.screen === panel.screen.name && b.key === root.wallpaperKey
                               && [b.x, b.y, b.w, b.h, b.aspect].every(Number.isFinite)
                               && b.aspect > 0 && b.aspect < 32 && b.w > 0 && b.w <= 1.01 && b.h > 0 && b.h <= 1.01
                       })
                delegate: StickerBed {
                    required property var modelData
                    path: modelData.file ? root.album + modelData.file : modelData.path
                    bed: modelData.bed
                    imageAspect: stillImage.paintedWidth / Math.max(1, stillImage.paintedHeight)
                    opacity: stillImage.opacity
                }
            }

            Repeater {
                model: panel.coverRequested ? [] : root.placements.filter(p => p.screen === panel.screen.name)
                delegate: Image {
                    id: pinned
                    required property var modelData
                    source: WallpaperMedia.localUrl(root.album + modelData.file)
                    sourceSize: Qt.size(1024, 1024)
                    fillMode: Image.PreserveAspectFit
                    cache: false
                    asynchronous: true
                    width: panel.width * modelData.width
                    height: width * implicitHeight / Math.max(1, implicitWidth)
                    x: panel.width * modelData.x - width / 2
                    y: panel.height * modelData.y - height / 2
                    rotation: modelData.angle
                    visible: Popups.stickerPlacement?.id !== modelData.id
                    TapHandler {
                        onTapped: {
                            if (Popups.lockOpen || Popups.printAnimRunning || Popups.dmenuSelectionFile)
                                return
                            Popups.stickerPlacement = Object.assign({}, pinned.modelData,
                                    {path: root.album + pinned.modelData.file})
                            BarModules.show("stickerCollectionOpen")
                        }
                    }
                }
            }
        }
    }
}