pragma ComponentBehavior: Bound
import QtQuick
import "../theme"
import "WallpaperMedia.js" as Media

// All manipulation is local to the frozen canvas. The original PNG is never
// painted over: the backing, shadow, front and reverse are separate passes.
Item {
    id: root
    required property var cut
    required property real ratio
    required property bool fromAlbum
    property int slot: -1
    property var placement: null
    property bool stayPeeled: true
    property vector2d grip: Qt.vector2d(0, 0)
    property real traced
    NumberAnimation on traced {
        id: trace
        from: 0; to: 1
        duration: Anim.duration(Anim.decelerate)
        easing.type: Easing.OutQuad
    }
    function preview(data) {
        // A discarded in-flight reply can advance both worker slots before
        // we repaint. Reset identical URLs so Qt also reloads those bytes.
        if (cut.path === data.path)
            cut = Object.assign({}, data, {path: "", field: ""})
        cut = data
        trace.restart()
    }
    readonly property real margin: cut.pad * ratio
    readonly property real homeX: placement ? placement.x * parent.width : fromAlbum ? parent.width / 2 : (cut.box[0] + cut.box[2]) * ratio / 2
    readonly property real homeY: placement ? placement.y * parent.height : fromAlbum ? parent.height / 2 : (cut.box[1] + cut.box[3]) * ratio / 2
    readonly property bool ready: art.status === Image.Ready && halo.status === Image.Ready
    property real goalX: homeX
    property real goalY: homeY
    property real zoom: 1
    property real turn: placement?.angle ?? 0
    property bool loose: fromAlbum && !placement
    property bool held: false
    property point start
    property point origin
    property real tension: 0
    property vector2d pull: Qt.vector2d(1, 0)
    readonly property bool gpu: GraphicsInfo.api !== GraphicsInfo.Software
                                && face.status !== ShaderEffect.Error

    width: (cut.box[2] - cut.box[0]) * ratio + 2 * margin
    height: (cut.box[3] - cut.box[1]) * ratio + 2 * margin
    x: homeX - width / 2
    y: homeY - height / 2
    visible: ready

    function hit(px, py) {
        const p = vinyl.mapFromItem(parent, px, py)
        const u = Math.floor(p.x * 48 / width), v = Math.floor(p.y * 48 / height)
        return ready && u >= 0 && u < 48 && v >= 0 && v < 48 && cut.hits[v * 48 + u] === "1"
    }

    function grab(px, py) {
        const contact = vinyl.mapFromItem(parent, px, py)
        grip = Qt.vector2d(contact.x - width / 2, contact.y - height / 2)
        start = Qt.point(px, py)
        origin = Qt.point(goalX, goalY)
        held = true
    }

    function move(px, py) {
        const dx = px - start.x, dy = py - start.y
        const distance = Math.hypot(dx, dy)
        if (!loose) {
            if (distance > 1) {
                const a = -turn * Math.PI / 180
                pull = Qt.vector2d((dy * Math.sin(a) - dx * Math.cos(a)) / distance,
                                   (-dy * Math.cos(a) - dx * Math.sin(a)) / distance)
            }
            const resistance = Math.max(48, Math.min(180, Math.hypot(width, height) * .28))
            tension = Math.min(1, distance / resistance)
            if (tension >= 1)
                loose = true
        }
        if (loose)
            tension = 0
        // Ease out of the adhesive instead of jumping a full resistance
        // length on the frame where the sticker becomes loose.
        const release = Math.max(0, (tension - .68) / .32)
        const give = loose ? 1 : tension * .18 + .82 * release * release * (3 - 2 * release)
        goalX = Math.max(0, Math.min(parent.width, origin.x + dx * give))
        goalY = Math.max(0, Math.min(parent.height, origin.y + dy * give))
    }

    function drop() {
        if (!loose && tension > .32)
            loose = true
        if (!loose) {
            goalX = homeX
            goalY = homeY
        }
        held = false
        tension = 0
    }

    Image {
        id: art
        visible: !root.gpu
        parent: vinyl
        anchors.fill: parent
        source: Media.localUrl(root.cut.path)
        sourceSize: Qt.size(root.cut.size[0], root.cut.size[1])
        cache: false
    }
    Image {
        id: halo
        visible: false
        source: Media.localUrl(root.cut.field)
        sourceSize: Qt.size(root.cut.size[0], root.cut.size[1])
        cache: false
    }

    ShaderEffect {
        anchors.fill: parent
        visible: root.gpu && !root.fromAlbum && (root.loose ? root.stayPeeled : root.held)
        property var source: art
        property color backing: Colors.surfaceVariant
        property size dims: Qt.size(width, height)
        fragmentShader: Qt.resolvedUrl("../../assets/sticker-bed.frag.qsb")
    }

    component Layer: ShaderEffect {
        required property real passId
        anchors.fill: parent
        mesh: Qt.size(84, 84)
        cullMode: ShaderEffect.NoCulling
        vertexShader: Qt.resolvedUrl("../../assets/sticker.vert.qsb")
        fragmentShader: Qt.resolvedUrl("../../assets/sticker.frag.qsb")
        property var artwork: art
        property var coverage: halo
        property real peel: vinyl.bend
        property real elevation: vinyl.lift
        property size sheetSize: Qt.size(width, height)
        property vector2d axis: root.pull
        property vector2d flex: Qt.vector2d(Math.max(-85, Math.min(85, root.goalX - root.homeX - vinyl.x)),
                                          Math.max(-85, Math.min(85, root.goalY - root.homeY - vinyl.y)))
        property vector2d inset: Qt.vector2d(root.margin, root.margin)
        property color paper: Qt.hsla(Colors.accent.hslHue, .18, .96, 1)
        property color ink: Colors.accentCyan
        property real drawAmount: root.traced
        property vector2d grip: root.grip
        property real focusAmount: root.loose || root.held ? 0 : 1
        Behavior on focusAmount { AnimNumber { type: Anim.fast } }
    }

    Item {
        id: vinyl
        width: root.width
        height: root.height
        x: root.goalX - root.homeX
        y: root.goalY - root.homeY
        scale: root.zoom
        rotation: root.turn
        property real bend: root.tension
        property real lift: root.held ? (root.loose ? 1 : root.tension * .55) : 0
        Behavior on x { SpringAnimation { spring: 7; damping: .65; epsilon: .2 } }
        Behavior on y { SpringAnimation { spring: 7; damping: .65; epsilon: .2 } }
        Behavior on bend { AnimNumber { type: root.held && !root.loose ? Anim.fast : Anim.emphasized } }
        Behavior on lift { SpringAnimation { spring: 4; damping: .45; epsilon: .005 } }
        Behavior on rotation { AnimNumber { type: Anim.fast } }
        Behavior on scale { AnimNumber { type: Anim.fast } }
        Layer { passId: 0; visible: root.gpu }
        Layer { id: face; passId: 1; visible: root.gpu }
        Layer { passId: 2; visible: root.gpu && vinyl.bend > 0 }
    }
}
