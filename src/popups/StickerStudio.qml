pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Hyprland
import Quickshell.Wayland
import "../state"
import "../theme"
import "WallpaperMedia.js" as Media

// One loader lifetime, one output, at most one compositor frame. The album
// never requests a capture, even when a saved sticker is being edited.
PanelWindow {
    id: root
    readonly property bool album: Popups.stickerCollectionOpen
    readonly property bool allowed: !Popups.lockOpen && !Popups.printAnimRunning &&
                                    !Popups.dmenuSelectionFile && (Popups.stickerStudioOpen || album)
    property var board: null
    property string currentWallpaper: ""
    property bool mapped: false
    property bool waitingForExit: false
    property string inputPath: ""
    property bool grabbing: false

    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    visible: mapped && allowed
    focusable: true
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: album ? "webb-shell:sticker-collection" : "webb-shell:sticker-studio"
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

    function dismiss() {
        Popups.stickerStudioOpen = false
        Popups.stickerCollectionOpen = false
    }

    Component.onCompleted: {
        const monitor = Hyprland.focusedMonitor
        const target = Quickshell.screens.find(s => s.name === (Popups.stickerPlacement?.screen ?? monitor?.name))
        if (!target || !allowed) {
            dismiss()
            return
        }
        screen = target
        mapped = true
        idle.start()
        deadline.start()
        worker.running = true
    }
    Connections {
        target: Quickshell
        function onScreensChanged() { root.dismiss() }
    }
    onAllowedChanged: {
        if (!allowed && mapped) {
            mapped = false
            settle.stop()
            freeze.pendingFrame = null
            freeze.captureSource = null
            if (worker.running)
                worker.signal(15)
            dismiss()
        }
    }
    Component.onDestruction: if (mapped && worker.running) worker.signal(15)

    Timer { id: idle; interval: 180000; onTriggered: root.dismiss() }
    Timer { id: deadline; interval: 6000; onTriggered: root.dismiss() }
    Timer {
        id: settle
        // Run the worker during exit, but never freeze an outgoing panel.
        running: root.mapped && root.allowed && !root.album && !root.waitingForExit && !root.grabbing
        interval: Anim.duration(Anim.instant)
        onTriggered: {
            if (!root.allowed || root.album || root.waitingForExit || Popups.menuOpen || Hyprland.focusedMonitor?.name !== root.screen.name)
                root.dismiss()
            else {
                // qmllint disable incompatible-type
                freeze.captureSource = root.screen
                // qmllint enable incompatible-type
                freeze.captureFrame()
            }
        }
    }

    ScreencopyView {
        id: freeze
        anchors.fill: parent
        live: false
        paintCursor: false
        // GPU readback and Python startup are independent. Keep the grab
        // in RAM only until the worker's private input handle arrives.
        property var pendingFrame: null
        function transfer() {
            if (!pendingFrame || !root.inputPath || !root.allowed || root.album || !worker.running)
                return
            const saved = pendingFrame.saveToFile(root.inputPath)
            pendingFrame = null
            if (saved)
                desk.send(["frame", "sam"])
            else
                root.dismiss()
        }
        onHasContentChanged: {
            if (!hasContent || root.grabbing || !root.allowed || root.album)
                return
            root.grabbing = true
            const path = root.currentWallpaper
            if (path && !Media.isVideo(path) && !/\.gif$/i.test(path))
                desk.wallpaperKey = Qt.md5(path)
            const scale = Math.min(root.screen.devicePixelRatio || 1, 4096 / Math.max(width, height),
                                   Math.sqrt(9000000 / (width * height)))
            const size = Qt.size(Math.round(width * scale), Math.round(height * scale))
            grabToImage(result => {
                if (!root.allowed || root.album || !worker.running)
                    return
                freeze.pendingFrame = result
                freeze.transfer()
            }, size)
        }
    }

    Process {
        id: worker
        command: ["systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=6G",
                  "-p", "MemorySwapMax=2G", "--", "python3", "-B", Quickshell.shellDir + "/bin/sticker-studio.py"]
        stdinEnabled: true
        stdout: SplitParser {
            onRead: line => {
                if (!root.allowed)
                    return
                const data = JSON.parse(line)
                if (data.input) {
                    root.inputPath = data.input
                    desk.hasModel = data.model
                    if (root.album)
                        desk.send(desk.placement ? ["load", desk.placement.path] : ["list"])
                    else
                        freeze.transfer()
                } else {
                    if ((desk.pending === "frame" && !data.size) ||
                            (desk.pending === "load" && desk.placement && !data.path)) {
                        root.dismiss()
                        return
                    }
                    deadline.stop()
                    desk.receive(data)
                }
            }
        }
        onExited: if (root.mapped) root.dismiss()
    }

    StickerDesk {
        id: desk
        anchors.fill: parent
        album: root.album
        board: root.board
        display: root.screen
        frozen: root.album ? null : freeze
        directory: ShellConfig.wallpaperDir
        current: root.currentWallpaper
        stayPeeled: ShellConfig.stayPeeled
        onWallpaper: path => {
            if (root.allowed && !root.album && Hyprland.focusedMonitor?.name === root.screen.name)
                Popups.startWallpaper(path, false, "sheet")
            else
                root.dismiss()
        }
        output: root.screen.name
        placement: Popups.stickerPlacement
        onPlaced: Popups.placementsChanged()
        visible: root.album || freeze.hasContent
        onDismiss: root.dismiss()
        onRequest: command => {
            if (root.allowed && worker.running) {
                idle.restart()
                worker.write(JSON.stringify(command) + "\n")
            }
        }
        HoverHandler { onPointChanged: idle.restart() }
    }

    Item {
        anchors.fill: parent
        focus: root.visible
        Keys.onPressed: event => {
            idle.restart()
            // On a compositor which reserves keys for the exclusive layer,
            // Super+S must still close it, not fall through to Save.
            if (event.key === Qt.Key_S && (event.modifiers & Qt.MetaModifier)) {
                event.accepted = true
                if (!event.isAutoRepeat && root.allowed)
                    BarModules.toggle((event.modifiers & Qt.AltModifier) ? "stickerCollectionOpen" : "stickerStudioOpen")
                return
            }
            if (!event.isAutoRepeat || [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down,
                    Qt.Key_Plus, Qt.Key_Equal, Qt.Key_Minus, Qt.Key_BracketLeft, Qt.Key_BracketRight].includes(event.key))
                desk.key(event.key, event.modifiers)
            event.accepted = true
        }
    }
}
