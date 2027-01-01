pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Effects
import Qt.labs.folderlistmodel
import Quickshell
import Quickshell.Hyprland
import Quickshell.Io
import Quickshell.Wayland
import "../theme"
import "../state"
import "../components"
import "WallpaperMedia.js" as Media

PanelWindow {
    id: root
    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    readonly property bool opened: Popups.wallpaperOpen && !Popups.lockOpen
    visible: !Popups.lockOpen && (opened || stage.opacity > 0)
    focusable: true
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "webb-shell:wallpaper"
    WlrLayershell.keyboardFocus: opened ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

    function focusPicker() {
        const output = Quickshell.screens.find(s => s.name === Hyprland.focusedMonitor?.name)
        if (output && output !== screen)
            screen = output
        stage.forceActiveFocus()
    }
    onOpenedChanged: {
        if (opened) {
            focusPicker()
        } else {
            warm.cancel()
        }
    }
    onVisibleChanged: {
        if (!visible) {
            dissolve.stop()
            change.stop()
            fore.source = ""
            back.source = ""
            stage.alternate = false
        }
    }
    Component.onCompleted: if (opened) focusPicker()

    // Preparation never owns the picker. Enter and closing both retire it.
    Timer {
        id: dwell
        interval: 480
        onTriggered: {
            const style = ShellConfig.wallpaperTransition
            if (style === "auto" || style === "peel")
                warm.prepare(false)
        }
    }
    Process {
        id: warm
        property string note: ""
        property string targetPath: ""
        property bool explicitJob: false
        property bool upgrade: false
        function cancel() {
            dwell.stop()
            targetPath = ""
            note = ""
            upgrade = false
            if (running)
                signal(15)
        }
        function prepare(quality) {
            if (!root.opened || !stage.selected || Media.isVideo(stage.selected))
                return
            dwell.stop()
            if (running) {
                if (quality && (!explicitJob || targetPath !== stage.selected)) {
                    upgrade = true
                    signal(15)
                }
                return
            }
            targetPath = stage.selected
            explicitJob = quality
            const style = ShellConfig.wallpaperTransition
            command = Media.cutoutCommand(Quickshell.shellDir, targetPath, style === "peel" ? "peel" : "auto",
                                           stage.width, stage.height).concat([quality ? "--quality" : "--dwell"])
            note = quality ? "Preparing locally…" : ""
            running = true
        }
        stdout: StdioCollector { id: prepared }
        onExited: code => {
            if (upgrade) {
                upgrade = false
                prepare(true)
            } else if (explicitJob && root.opened && targetPath && targetPath === stage.selected) {
                if (code !== 0 || !prepared.text.trim())
                    note = "Preparation unavailable"
                else
                    note = JSON.parse(prepared.text).outline ? "Outline prepared" : "No clear subject"
            }
        }
    }

    FolderListModel {
        id: files
        folder: root.visible ? Media.localUrl(ShellConfig.wallpaperDir) : ""
        caseSensitive: false
        nameFilters: Media.nameFilters()
        showDirs: false
        sortField: FolderListModel.Name
    }

    Item {
        id: stage
        anchors.fill: parent
        opacity: root.opened ? 1 : 0
        Behavior on opacity { AnimNumber { type: Anim.standard } }
        // Super+W always opens the original carousel. The skewed rail
        // remains available for this open only, without double decoding.
        property bool alternate: false
        readonly property var view: alternate ? rail : flow
        // Do not force PathView to instantiate a delegate while its
        // current item is changing. The folder model owns the selection.
        readonly property string selected: files.status === FolderListModel.Ready && view.currentIndex >= 0
                && view.currentIndex < files.count ? files.get(view.currentIndex, "filePath") : ""
        onSelectedChanged: {
            warm.cancel()
            if (root.opened && selected)
                dwell.restart()
        }
        function choose(sticker, style = "") {
            if (root.opened && selected && !(sticker && Media.isVideo(selected)))
                Popups.startWallpaper(selected, sticker, style)
        }
        focus: root.opened
        Keys.priority: Keys.BeforeItem
        Keys.onPressed: event => {
            switch (event.key) {
            case Qt.Key_Tab: {
                const index = view.currentIndex
                alternate = !alternate
                view.currentIndex = index
                break
            }
            case Qt.Key_Left: stage.view.decrementCurrentIndex(); break
            case Qt.Key_Right: stage.view.incrementCurrentIndex(); break
            case Qt.Key_Home: view.currentIndex = 0; break
            case Qt.Key_End: view.currentIndex = view.count - 1; break
            case Qt.Key_T:
            case Qt.Key_C:
                if (root.opened && !event.isAutoRepeat && !Popups.dmenuSelectionFile && !Popups.printAnimRunning)
                    BarModules.show(event.key === Qt.Key_T ? "stickerStudioOpen" : "stickerCollectionOpen")
                break
            case Qt.Key_1: stage.choose(false, "print"); break
            case Qt.Key_2: stage.choose(false, "peel"); break
            case Qt.Key_3: stage.choose(false, "bloom"); break
            case Qt.Key_4: stage.choose(false, "auto"); break
            case Qt.Key_W: warm.prepare(true); break
            case Qt.Key_S: stage.choose(true); break
            case Qt.Key_Return:
            case Qt.Key_Enter:
            case Qt.Key_Space: stage.choose(false); break
            case Qt.Key_Escape: Popups.wallpaperOpen = false; break
            default: return
            }
            event.accepted = true
        }

        // A small blurred copy of the poster, never a second original or
        // player. Keep the last complete frame underneath until the new one
        // finishes fading, coalescing selection changes during the fade.
        property bool front: false
        readonly property string wanted: alternate ? (rail.currentItem?.preview ?? "") : ""
        onWantedChanged: change.restart()
        Timer {
            id: change
            interval: Anim.duration(Anim.instant)
            onTriggered: {
                if (!stage.wanted || dissolve.running)
                    return
                const next = stage.front ? back : fore
                const previous = stage.front ? fore : back
                if (String(previous.source) === stage.wanted)
                    return
                next.opacity = 0
                next.z = -1
                previous.z = -2
                next.source = stage.wanted
            }
        }
        component Wash: Image {
            visible: stage.alternate
            anchors.centerIn: parent
            width: 384
            height: Math.max(1, Math.round(width * stage.height / Math.max(1, stage.width)))
            scale: stage.width / width * 1.14
            sourceSize: Qt.size(384, 180)
            fillMode: Image.PreserveAspectCrop
            cache: false
            opacity: 0
            asynchronous: true
            z: -2
            layer.enabled: source !== "" && GraphicsInfo.api !== GraphicsInfo.Software
            layer.effect: MultiEffect { blurEnabled: true; blur: .72; blurMax: 24 }
            onStatusChanged: {
                if (status === Image.Ready) {
                    dissolve.target = this
                    dissolve.start()
                }
            }
        }
        Wash { id: back }
        Wash { id: fore }
        NumberAnimation {
            id: dissolve
            property: "opacity"
            to: 1
            duration: Anim.duration(Anim.emphasized)
            easing.type: Easing.OutCubic
            onFinished: {
                stage.front = target === fore
                const old = stage.front ? back : fore
                old.source = ""
                change.restart()
            }
        }
        Rectangle {
            anchors.fill: parent
            color: Qt.rgba(0, 0, 0, stage.alternate ? .48 : .45)
            MouseArea {
                anchors.fill: parent
                onClicked: Popups.wallpaperOpen = false
            }
        }
        WheelHandler {
            acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
            property real carry: 0
            onWheel: event => {
                carry += event.angleDelta.y || event.angleDelta.x
                if (Math.abs(carry) >= 100) {
                    if (carry > 0)
                        stage.view.decrementCurrentIndex()
                    else
                        stage.view.incrementCurrentIndex()
                    carry = 0
                }
                event.accepted = true
            }
        }

        // Fixed slots, not a PathView: size, occlusion and depth are all
        // functions of the physical distance to the centre, even mid-fling.
        ListView {
            id: rail
            anchors.centerIn: parent
            anchors.verticalCenterOffset: Metrics.spacing
            width: parent.width
            readonly property real unit: Math.max(.15, Math.min(1.5, width / 1920, parent.height / 1080))
            readonly property real step: 360 * unit
            height: 560 * unit
            visible: stage.alternate
            model: stage.alternate ? files : null
            orientation: ListView.Horizontal
            boundsBehavior: Flickable.StopAtBounds
            snapMode: ListView.SnapToItem
            preferredHighlightBegin: (width - step) / 2
            preferredHighlightEnd: preferredHighlightBegin + step
            highlightRangeMode: ListView.StrictlyEnforceRange
            highlightMoveDuration: Anim.duration(Anim.decelerate)
            highlightMoveVelocity: 3000 * unit
            maximumFlickVelocity: 6000 * unit
            cacheBuffer: Math.round(step * 3)
            keyNavigationEnabled: false

            delegate: Item {
                id: slot
                required property int index
                required property string filePath
                required property string fileName
                readonly property real distance: Math.abs(x - rail.contentX - rail.preferredHighlightBegin) / width
                readonly property bool video: Media.isVideo(filePath)
                readonly property string preview: Media.localUrl(job.result)
                width: rail.step
                height: rail.height
                z: 10 - distance
                opacity: Math.max(0, Math.min(1, 1.15 - .34 * distance))

                WallpaperVideoJob {
                    id: job
                    helper: "wallpaper-thumb.sh"
                    inputPath: root.visible ? slot.filePath : ""
                    fallback: slot.video ? "" : slot.filePath
                    sizeArg: "card"
                }
                // Shear the aperture only; the inverse on the oversized
                // photograph keeps vertical lines in the artwork upright.
                Rectangle {
                    id: card
                    anchors.centerIn: parent
                    width: slot.width * 2
                    height: 406 * rail.unit
                    scale: .56 * Math.pow(.86, Math.max(0, slot.distance - 1))
                           + .44 * Math.pow(Math.max(0, 1 - slot.distance), 1.35)
                    color: Colors.surface
                    border.color: Colors.outlineVariant
                    transform: Matrix4x4 {
                        matrix: Qt.matrix4x4(1, -.35, 0, card.height * .175,
                                             0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)
                    }
                    Item {
                        anchors.fill: parent
                        anchors.margins: 3
                        clip: true
                        Image {
                            anchors.centerIn: parent
                            width: card.width + card.height * .35 + 12
                            height: card.height
                            sourceSize: Qt.size(900, 420)
                            fillMode: Image.PreserveAspectCrop
                            source: slot.preview
                            asynchronous: true
                            mipmap: true
                            cache: false
                            transform: Matrix4x4 {
                                matrix: Qt.matrix4x4(1, .35, 0, -card.height * .175,
                                                     0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)
                            }
                        }
                    }
                    MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            if (slot.distance < .5)
                                Popups.startWallpaper(slot.filePath, false)
                            else
                                rail.currentIndex = slot.index
                        }
                    }
                }
            }
        }
        PathView {
            id: flow
            anchors.fill: parent
            visible: !stage.alternate
            model: stage.alternate ? null : files
            pathItemCount: 9
            opacity: visible ? 1 : 0

            readonly property int cardWidth: Math.min(750, Math.round(width * 0.45))
            readonly property int cardHeight: Math.round(cardWidth * 480 / 750)
            readonly property string currentName: stage.selected.split("/").pop() || ""
            highlightRangeMode: PathView.StrictlyEnforceRange
            preferredHighlightBegin: 0.5
            preferredHighlightEnd: 0.5

            path: Path {
                startX: flow.width * 0.15
                startY: flow.height / 2
                PathAttribute { name: "itemScale"; value: 0.45 }
                PathAttribute { name: "itemZ"; value: 0 }
                PathLine { x: flow.width / 2; y: flow.height / 2 }
                PathPercent { value: 0.5 }
                PathAttribute { name: "itemScale"; value: 1.0 }
                PathAttribute { name: "itemZ"; value: 100 }
                PathLine { x: flow.width * 0.85; y: flow.height / 2 }
                PathAttribute { name: "itemScale"; value: 0.45 }
                PathAttribute { name: "itemZ"; value: 0 }
            }

            delegate: Rectangle {
                id: classicCard
                required property int index
                required property string fileName
                required property string filePath
                TapHandler {
                    onTapped: {
                        if (classicCard.index === flow.currentIndex)
                            stage.choose(false)
                        else
                            flow.currentIndex = classicCard.index
                    }
                }
                width: flow.cardWidth
                height: flow.cardHeight
                radius: Metrics.radiusMedium
                border.color: Colors.outlineVariant
                border.width: Metrics.borderWidth
                color: Colors.surface
                clip: true
                // Path attributes are undefined as a recycled card leaves the path.
                scale: PathView.itemScale ?? 1
                z: PathView.itemZ ?? 0

                readonly property bool isVideo: Media.isVideo(fileName)
                readonly property bool isGif: /\.gif$/i.test(String(fileName || ""))
                readonly property bool isAnimated: isVideo || isGif

                WallpaperVideoJob {
                    id: thumb
                    helper: "wallpaper-thumb.sh"
                    inputPath: root.opened ? classicCard.filePath : ""
                    fallback: classicCard.isVideo ? "" : classicCard.filePath
                    sizeArg: "classic"
                }

                Image {
                    anchors.fill: parent
                    source: Media.localUrl(thumb.result)
                    asynchronous: true
                    fillMode: Image.PreserveAspectCrop
                    // Three-quarter-resolution previews: a 750-wide card at 0.8 MB
                    // per delegate instead of 1.4 MB, and every card in the
                    // carousel is decoded while it is on the path.
                    sourceSize.width: Math.round(flow.cardWidth * 0.75)
                    sourceSize.height: Math.round(flow.cardHeight * 0.75)
                    cache: false
                }

                // Play disc over the poster: the frame makes the clip recognisable,
                // this says it moves. Until the first frame lands the card keeps
                // the same disc on the plain surface, so no blank slot.
                Rectangle {
                    anchors.centerIn: parent
                    visible: classicCard.isVideo
                    width: Math.round(flow.cardHeight * 0.22)
                    height: width
                    radius: width / 2
                    color: Qt.rgba(0, 0, 0, 0.5)

                    AppIcon {
                        anchors.centerIn: parent
                        text: "\uf04b"
                        variant: "xlarge"
                        color: Colors.textPrimary
                    }
                }

                // Corner badge for every animated wallpaper, video or GIF, so the
                // mover is recognisable without decoding a frame of it.
                Rectangle {
                    anchors {
                        right: parent.right
                        bottom: parent.bottom
                        margins: Metrics.spacing
                    }
                    visible: classicCard.isAnimated
                    width: badge.implicitWidth + Metrics.spacing * 1.5
                    height: badge.implicitHeight + Metrics.spacing / 2
                    radius: Metrics.radiusSmall
                    color: Qt.rgba(0, 0, 0, 0.55)

                    AppText {
                        id: badge
                        anchors.centerIn: parent
                        text: "Animated"
                        variant: "caption"
                        color: Colors.textPrimary
                    }
                }
            }
        }

        AppText {
            anchors.horizontalCenter: parent.horizontalCenter
            y: flow.height / 2 - flow.cardHeight / 2 - height - 20
            opacity: flow.opacity
            visible: flow.opacity > 0
            text: "Wallpaper"
            variant: "medium"
            color: Colors.textPrimary
        }

        AppText {
            anchors.horizontalCenter: parent.horizontalCenter
            y: flow.height / 2 + flow.cardHeight / 2 + 18
            opacity: flow.opacity
            visible: flow.opacity > 0
            variant: "small"
            color: Colors.surfaceVariantText
            text: warm.note || flow.currentName
        }

        // The cards either side are sliced by the screen edge mid-glyph. Fading the
        // outer bands into the scrim reads as "the carousel continues" instead.
        Rectangle {
            anchors { left: parent.left; top: parent.top; bottom: parent.bottom }
            width: Math.round(parent.width * 0.13)
            opacity: flow.opacity
            gradient: Gradient {
                GradientStop { position: 0.0; color: Qt.rgba(0, 0, 0, 0.45) }
                GradientStop { position: 1.0; color: Qt.rgba(0, 0, 0, 0.0) }
            }
        }

        Rectangle {
            anchors { right: parent.right; top: parent.top; bottom: parent.bottom }
            width: Math.round(parent.width * 0.13)
            opacity: flow.opacity
            gradient: Gradient {
                GradientStop { position: 0.0; color: Qt.rgba(0, 0, 0, 0.0) }
                GradientStop { position: 1.0; color: Qt.rgba(0, 0, 0, 0.45) }
            }
        }

        Column {
            visible: stage.alternate
            anchors.horizontalCenter: parent.horizontalCenter
            y: rail.y + rail.height - Metrics.spacing
            spacing: Metrics.spacing
            AppText {
                anchors.horizontalCenter: parent.horizontalCenter
                width: stage.width * .8
                horizontalAlignment: Text.AlignHCenter
                elide: Text.ElideMiddle
                text: rail.count ? (rail.currentItem?.fileName ?? "") : "No wallpapers found"
                variant: "medium"
                color: Colors.textPrimary
            }
            AppText {
                anchors.horizontalCenter: parent.horizontalCenter
                visible: rail.count > 0
                text: warm.note || ((rail.currentIndex + 1) + " / " + rail.count)
                variant: "small"
                color: Colors.textPrimary
            }
        }
    }
}
