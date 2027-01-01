pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../theme"
import "StickerWindows.js" as Windows

// Input and rendering only. The panel owns capture, permissions and worker lifetime.
Item {
    id: root
    required property bool album
    property bool hasModel: false
    property bool sam: false
    property bool encoding: false
    property string output: ""
    property var board: null
    property var display: null
    property Item frozen: null
    property string directory: ""
    property string current: ""
    property bool stayPeeled: true
    property string wallpaperKey: ""
    property var capturedWindows: []
    property bool dropping: false
    property var pendingRemoval: null
    property string outlines: ""
    signal wallpaper(string path)
    property var placement: null
    property var prompts: []
    property var anchor: null
    property var parked: []
    property var nextSheet: null
    signal placed()
    property bool scanned: false
    property string pending: ""
    property string message: ""
    property int frameWidth: 0
    property var cards: []
    property var sheet: null
    property bool pinned: false
    property bool drawing: false
    property int level: 0
    property bool keyboard: false
    property point aim: Qt.point(width / 2, height / 2)
    readonly property bool loose: !!sheet && sheet.loose
    readonly property bool browsing: album && !sheet && !placement
    readonly property bool busy: pending !== "" && pending !== "at" && pending !== "ready" && pending !== "lift"
    readonly property bool picking: !album && frameWidth > 0 && !busy && !page.active && !drops.held
    signal request(var command)
    signal dismiss()

    function send(command) {
        if (pending)
            return
        message = ""
        pending = command[0]
        request(command)
    }

    function clear() {
        if (sheet) {
            if (sheet.slot >= 0)
                send(["release", sheet.slot])
            sheet.destroy()
        }
        sheet = null
        anchor = null
        prompts = []
        pinned = false
        level = 0
        message = ""
    }

    Component {
        id: paper
        StickerSheet { z: 1; stayPeeled: root.stayPeeled }
    }

    function backing() {
        if (album || !sheet || !wallpaperKey) return null
        return Windows.wallpaperBed(sheet.cut, sheet.ratio, width, height,
                                    capturedWindows, wallpaperKey, output)
    }

    function selectParked(item) {
        if (sheet?.loose) {
            if (sheet.slot < 0) {
                nextSheet = item
                send(["keep"])
                return
            }
            sheet.z = .9
            parked = parked.concat([sheet])
            sheet = null
        }
        clear()
        if (item) {
            parked = parked.filter(s => s !== item)
            sheet = item
            sheet.z = 1
            pinned = true
        } else {
            hover.restart()
        }
    }

    function receive(data) {
        const op = pending
        pending = ""
        message = data.message || ""
        if (pendingRemoval) {
            const pose = pendingRemoval
            pendingRemoval = null
            clear()
            send(["unpin", 1, 0, -1, pose])
            return
        }
        if (data.placed) {
            placed()
            dismiss()
            return
        }
        if (op === "attach" && data.attached) {
            drops.attach(data.attached)
            return
        }
        if (op === "lift") {
            if (sheet && data.path)
                sheet.cut = data
            if (dropping) {
                dropping = false
                if (data.path) place()
            }
            return
        }
        if (op === "keep") {
            if (data.slot !== undefined) {
                sheet.slot = data.slot
                selectParked(nextSheet)
            }
            nextSheet = null
            return
        }
        if ((op === "at" || op === "ready") && sam) {
            if (data.unavailable)
                sam = false
            encoding = !!data.encoding
            if (encoding)
                revisit.restart()
            else if (op === "ready" && sam)
                hover.restart()
        }
        if (op === "frame") {
            if (data.size) {
                capturedWindows = drops.windows
                outlines = data.outlines ?? ""
                frameWidth = data.size[0]
                sam = !!data.sam
                encoding = sam
                if (hand.containsMouse)
                    hover.sample()
                else
                    hover.restart()
            }
        } else if (op === "scan" && data.scanned) {
            scanned = true
            clear()
            hover.restart()
        } else if (op === "list") {
            cards = data.items || []
        } else if (op === "at" && (page.active || drops.held)) {
            return
        } else if (op === "at" && (drawing || pinned || hand.again)) {
            if (hand.again && !drawing && !pinned) {
                // Keep the last texture on screen until its replacement.
                // Dispatch synchronously: do not expose the stale cut to actions.
                hover.sample()
            }
        } else if (data.path) {
            const b = data.box
            const ratio = Qt.binding(() => root.placement ? root.width * root.placement.width / b[2] : root.album
                    ? Math.min(1, root.width * .64 / b[2], root.height * .64 / b[3])
                    : root.width / root.frameWidth)
            if (sheet && op === "at" && !sheet.loose) {
                sheet.preview(data)
            } else {
                if (sheet)
                    sheet.destroy()
                sheet = paper.createObject(root, { cut: data, ratio: ratio, fromAlbum: album, placement: placement })
            }
            pinned = op !== "at" || prompts.length > 0
            if (op === "at" && !prompts.length && hand.pressed && sheet.hit(hand.down.x, hand.down.y))
                hand.begin()
        } else if (op === "at" || op === "trace") {
            clear()
            if (op === "trace")
                message = "Draw a larger loop"
            else if (data.message)
                message = data.message
        }
    }

    function place() {
        if (!loose) return
        if (pending === "lift") {
            dropping = true
            return
        }
        if (pending) return
        if (!placement && drops.prepare(sheet, sheet.goalX, sheet.goalY, backing()))
            send(["attach", 1, 0, sheet.slot])
        else
            savePose("pin")
    }

    function savePose(op) {
        const pose = {screen: output, x: sheet.goalX / width, y: sheet.goalY / height,
                      width: (sheet.width - 2 * sheet.margin) * sheet.zoom / width,
                      angle: sheet.turn, previous: placement?.id ?? "",
                      bed: op === "pin" ? backing() : null}
        send([op, sheet.zoom, sheet.turn, sheet.slot, pose])
    }

    function action(op) {
        if (pending || hand.pressed || drawing)
            return
        if (op === "scan" && picking && hasModel && !loose && !scanned) {
            send([op])
            return
        }
        if (!sheet || sheet.held)
            return
        if (op === "more" && loose && !album) {
            selectParked(null)
        } else if ((op === "pin" && loose) || (op === "unpin" && placement)) {
            savePose(op)
        } else if (op === "refine" && hasModel && !loose && !album) {
            pinned = true
            send([op])
        } else if (loose && (op === "copy" || op === "save")) {
            send([op, sheet.zoom, sheet.turn, sheet.slot])
        }
    }

    function adjust(step, rotate) {
        if (drops.held)
            drops.adjust(step, rotate)
        else if (loose) {
            if (rotate)
                sheet.turn += step * 7.5
            else
                sheet.zoom = Math.max(.1, Math.min(4, sheet.zoom * Math.pow(1.1, step)))
        } else if (picking && !pinned) {
            level += step
            hover.restart()
        }
    }

    function prompt(x, y, modifiers) {
        if (!sam || encoding || !anchor || loose || prompts.length >= 15 || pending)
            return
        prompts = prompts.concat([[x / width, y / height, (modifiers & Qt.AltModifier) ? 0 : 1]])
        pinned = false
        send(["at", anchor[0], anchor[1], level, prompts])
    }

    function nudge(code, modifiers) {
        const step = modifiers & Qt.ShiftModifier ? 2 : 24
        const dx = code === Qt.Key_Left ? -step : code === Qt.Key_Right ? step : 0
        const dy = code === Qt.Key_Up ? -step : code === Qt.Key_Down ? step : 0
        if (drops.held)
            drops.move(drops.location.x + dx, drops.location.y + dy)
        else if (loose) {
            sheet.goalX = Math.max(0, Math.min(width, sheet.goalX + dx))
            sheet.goalY = Math.max(0, Math.min(height, sheet.goalY + dy))
        } else if (picking) {
            const p = !keyboard && anchor ? Qt.point(anchor[0] * width, anchor[1] * height) : aim
            keyboard = true
            aim = Qt.point(Math.max(0, Math.min(width - 1, p.x + dx)),
                           Math.max(0, Math.min(height - 1, p.y + dy)))
            if (!pinned && !(modifiers & (Qt.ControlModifier | Qt.AltModifier))) {
                level = 0
                hover.sample()
            }
        }
    }

    function removeAt(p) {
        if (drops.held) {
            drops.discard()
        } else if (placement) {
            action("unpin")
        } else if (loose) {
            if (!pending) clear()
        } else if (picking) {
            const target = drops.entryAt(p.x, p.y)
            if (target) {
                board.remove(target)
                dismiss()
            } else if (!drops.windowAt(p.x, p.y)) {
                // The frozen screenshot does not own the pin. Ask the
                // manifest for the topmost hit, even during hover inference.
                const pose = {x: p.x, y: p.y, width, height, screen: output}
                hover.stop()
                if (pending) pendingRemoval = pose
                else send(["unpin", 1, 0, -1, pose])
            } else {
                message = "No sticker here"
            }
        }
    }

    function key(code, modifiers = 0) {
        if (page.active) {
            if (code === Qt.Key_Escape) {
                hand.bare = false
                page.active = false
            }
            else if (code === Qt.Key_Return || code === Qt.Key_Enter) page.item?.release(true)
            return
        }
        if (code === Qt.Key_Escape)
            dismiss()
        else if (browsing)
            collection.navigate(code)
        else if (hand.pressed || drawing)
            return
        else if (code === Qt.Key_W && picking && !loose && frozen && directory) {
            page.active = true
            if (page.item) page.item.amount = .42
        } else if (code === Qt.Key_Delete || code === Qt.Key_U) {
            removeAt(keyboard || !hand.containsMouse ? aim : Qt.point(hand.mouseX, hand.mouseY))
        } else if (code === Qt.Key_V && picking && !loose) {
            const p = keyboard || !hand.containsMouse ? aim : Qt.point(hand.mouseX, hand.mouseY)
            if (drops.lift(p.x, p.y)) clear()
        } else if ([Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down].includes(code))
            nudge(code, modifiers)
        else if (code === Qt.Key_Enter || code === Qt.Key_Return || code === Qt.Key_Space) {
            if (drops.held) drops.release()
            else if (loose) place()
            else if (keyboard && (modifiers & (Qt.ControlModifier | Qt.AltModifier))) {
                prompt(aim.x, aim.y, modifiers)
            } else if (sheet && !loose && !pending) {
                pinned = true
                sheet.loose = true
                if (sheet.cut.draft)
                    send(["lift"])
            }
        } else if (code === Qt.Key_Plus || code === Qt.Key_Equal || code === Qt.Key_Minus)
            adjust(code === Qt.Key_Minus ? -1 : 1, false)
        else if ((loose || drops.held) && (code === Qt.Key_BracketLeft || code === Qt.Key_BracketRight))
            adjust(code === Qt.Key_BracketLeft ? -1 : 1, true)
        else if (drops.held) {
            if (code === Qt.Key_P) drops.release(true)
            else if (code === Qt.Key_Backspace) drops.held = null
        } else if (code === Qt.Key_B)
            action("scan")
        else if (code === Qt.Key_R)
            action("refine")
        else if (code === Qt.Key_N)
            action("more")
        else if (code === Qt.Key_P)
            action("pin")
        else if (code === Qt.Key_C)
            action("copy")
        else if (code === Qt.Key_S)
            action("save")
        else if (code === Qt.Key_Backspace && !pending && !hand.pressed) {
            if (placement) {
                dismiss()
            } else {
                clear()
                if (album)
                    send(["list"])
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        color: Colors.scrim
        opacity: root.browsing ? .45 : (root.sheet ? .36 : .17)
        MouseArea {
            anchors.fill: parent
            enabled: root.browsing
            onClicked: root.dismiss()
        }
        Behavior on opacity { AnimNumber { type: Anim.standard } }
    }

    StickerWave {
        id: wave
        anchors.fill: parent
        visible: !root.album && !root.drawing && !root.loose && !drops.held
        outlines: root.outlines
    }
    Timer {
        interval: 1
        running: root.visible && !root.album
        onTriggered: wave.start(hand.containsMouse ? hand.mouseX : root.width / 2,
                                hand.containsMouse ? hand.mouseY : root.height / 2)
    }
    StickerDrops {
        id: drops
        anchors.fill: parent
        visible: !root.album || !!held
        board: root.board
        display: root.display
        onCompleted: root.dismiss()
        onFailed: reason => root.message = reason
    }
    Loader {
        id: page
        z: 6
        anchors.fill: parent
        active: false
        sourceComponent: StickerPage {
            frozen: root.frozen
            directory: root.directory
            current: root.current
            onCancel: {
                hand.bare = false
                page.active = false
            }
            onCommit: path => root.wallpaper(path)
        }
    }

    Timer {
        id: revisit
        interval: 350
        onTriggered: {
            if (root.encoding && !root.pinned && !root.pending && !root.drawing && (hand.containsMouse || root.keyboard))
                root.send(["ready"])
        }
    }
    Timer {
        id: hover
        interval: 12
        onTriggered: sample()
        function sample() {
            stop()
            if (!root.picking || root.drawing || root.pinned)
                return
            if (!root.keyboard && !hand.containsMouse && !hand.pressed) {
                if (hand.again)
                    root.clear()
                hand.again = false
                return
            }
            if (root.pending) {
                hand.again = true
                return
            }
            hand.again = false
            const p = hand.pressed ? hand.down : root.keyboard ? root.aim : Qt.point(hand.mouseX, hand.mouseY)
            if (root.parked.some(s => s.hit(p.x, p.y))) {
                root.clear()
                return
            }
            root.anchor = [p.x / root.width, p.y / root.height]
            root.send(["at", root.anchor[0], root.anchor[1], root.level])
        }
    }

    MouseArea {
        id: hand
        z: 2
        anchors.fill: parent
        hoverEnabled: true
        enabled: !root.browsing && !root.busy
        acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.MiddleButton
        property bool bare: false
        property var samples: []
        cursorShape: root.drawing ? Qt.CrossCursor : (root.sheet && root.sheet.held
                     ? Qt.ClosedHandCursor : root.sheet ? Qt.OpenHandCursor : Qt.ArrowCursor)
        property point down
        property bool again: false
        property var points: []

        function begin() {
            root.pinned = true
            root.sheet.grab(down.x, down.y)
            if (root.sheet.cut.draft)
                root.send(["lift"])
            root.sheet.move(mouseX, mouseY)
        }

        onPositionChanged: event => {
            root.keyboard = false
            if (pressed) {
                const now = Date.now()
                samples = samples.filter(p => now - p.t <= 110).concat([{x:event.x, y:event.y, t:now}])
            }
            if (drops.held) {
                if (pressed) drops.move(event.x, event.y)
                return
            }
            if (pressed && bare && !root.sheet && !root.pending && root.frozen && root.directory
                    && Math.hypot(event.x - down.x, event.y - down.y) > 24)
                page.active = true
            if (page.active) {
                if (pressed && bare) page.item?.drag(event.x - down.x, event.y - down.y)
                return
            }
            if (root.drawing) {
                if (points.length < 4096) {
                    points.push([event.x / width, event.y / height])
                    lasso.requestPaint()
                }
            } else if (root.sheet && root.sheet.held) {
                root.sheet.move(event.x, event.y)
            } else if (!root.pinned && !pressed) {
                if (root.pending === "at") {
                    if (!root.prompts.length && root.anchor)
                        again = Math.hypot(event.x - root.anchor[0] * width, event.y - root.anchor[1] * height) > 8
                    return
                } else if (root.sheet && (root.sheet.hit(event.x, event.y) ||
                                        (root.sam && !root.encoding && (event.modifiers & (Qt.ControlModifier | Qt.AltModifier))))) {
                    hover.stop()
                    return
                }
                root.level = 0
                if (!hover.running)
                    hover.start()
            }
        }
        onPressed: event => {
            root.keyboard = false
            if (root.pending === "at" && !root.prompts.length)
                again = true
            down = Qt.point(event.x, event.y)
            samples = [{x:event.x, y:event.y, t:Date.now()}]
            bare = false
            hover.stop()
            if (page.active) return
            if (drops.held) {
                drops.move(event.x, event.y)
                return
            }
            if (root.picking && !root.loose && (event.button === Qt.MiddleButton || drops.entryAt(event.x, event.y))) {
                if (drops.lift(event.x, event.y)) root.clear()
                return
            }
            bare = root.picking && event.button === Qt.LeftButton && !root.loose &&
                    !event.modifiers && !drops.windowAt(event.x, event.y)
            if (root.pending)
                return
            if (root.sam && !root.encoding && root.anchor && !root.loose &&
                    (event.modifiers & (Qt.ControlModifier | Qt.AltModifier))) {
                root.prompt(event.x, event.y, event.modifiers)
                return
            }
            const other = root.parked.slice().reverse().find(s => s.hit(event.x, event.y))
            if (other && !root.sheet?.hit(event.x, event.y)) {
                root.selectParked(other)
                if (root.sheet === other)
                    begin()
            } else if (root.picking && !root.loose && (event.button === Qt.RightButton || (event.modifiers & Qt.ShiftModifier))) {
                root.clear()
                points = [[event.x / width, event.y / height]]
                root.drawing = true
                lasso.requestPaint()
            } else if (!root.pending && root.sheet && root.sheet.hit(event.x, event.y)) {
                begin()
            } else if (root.picking && !root.loose) {
                if (!root.pending)
                    root.clear()
                hover.restart()
            }
        }
        onReleased: event => {
            const thrown = Windows.thrown(samples, Date.now(), event.x, event.y)
            if (page.active) {
                if (bare && page.item) page.item.release(page.item.amount >= .32)
                bare = false
                return
            }
            if (drops.held) {
                if (thrown) drops.discard()
                else drops.release()
                return
            }
            if (root.sheet && root.sheet.held) {
                root.sheet.drop()
                if (root.loose && thrown) {
                    if (root.placement) root.savePose("unpin")
                    else root.clear()
                } else if (root.loose && Math.hypot(event.x-down.x, event.y-down.y) > 12) {
                    root.place()
                }
            } else if (bare && !root.sheet && !root.pending && !root.drawing) {
                root.dismiss()
            }
            bare = false
            if (root.drawing) {
                root.drawing = false
                root.send(["trace", points])
                points = []
            }
        }
        onCanceled: {
            bare = false
            root.drawing = false
            if (root.sheet && root.sheet.held)
                root.sheet.drop()
        }
        onWheel: event => root.adjust(Math.sign(event.angleDelta.y), !!(event.modifiers & Qt.ShiftModifier))
    }

    Rectangle {
        z: 3
        visible: root.keyboard && root.picking && !root.loose && !drops.held
        width: Metrics.spacing * 2
        height: width
        radius: width / 2
        x: root.aim.x - radius
        y: root.aim.y - radius
        color: Colors.accentCyan
        border.color: Colors.surface
        border.width: Metrics.borderWidth
    }

    Canvas {
        id: lasso
        z: 3
        anchors.fill: parent
        visible: root.drawing
        onPaint: {
            const c = getContext("2d")
            c.reset()
            c.clearRect(0, 0, width, height)
            c.beginPath()
            for (const p of hand.points)
                c.lineTo(p[0] * width, p[1] * height)
            c.closePath()
            c.fillStyle = Colors.secondaryDim
            c.fill()
            c.strokeStyle = Colors.accentCyan
            c.lineWidth = 2
            c.stroke()
        }
    }

    StickerAlbum {
        id: collection
        z: 4
        visible: root.browsing
        stickers: visible ? root.cards : []
        onSelected: path => root.send(["load", path])
        onCloseRequested: root.dismiss()
    }

    // No permanent control strip. Show only operation results and busy state.
    Timer {
        id: feedback
        interval: 1800
        onTriggered: root.message = ""
    }
    onMessageChanged: if (message) feedback.restart()
    Rectangle {
        z: 5
        visible: statusText.text !== "" && !root.browsing
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Metrics.popupSpacing
        width: statusText.implicitWidth + 2 * Metrics.popupSpacing
        height: statusText.height + Metrics.popupSpacing
        radius: Metrics.radiusMedium
        color: Colors.cardSurface
        border.color: Colors.outlineVariant
        CardHighlight { wash: Qt.alpha(Colors.accentCyan, .06) }
        AppText {
            id: statusText
            anchors.centerIn: parent
            variant: "small"
            text: root.pending === "scan" ? "Scanning…" : root.pending === "refine" ? "Refining…" : root.message
        }
    }
}
