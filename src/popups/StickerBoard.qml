pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import "../state"
import "../services"
import "StickerWindows.js" as Windows

// Session-only window associations. Static desktop pins use Background
// instead, so they need neither a client query nor an extra surface.
Item {
    id: board
    property var entries: []
    readonly property var clients: [...Hyprland.toplevels.values]
    readonly property bool paused: Popups.lockOpen || IdleState.displayOff
    readonly property bool tracking: !paused && (entries.length > 0 || Popups.stickerStudioOpen || Popups.stickerCollectionOpen)
    onTrackingChanged: if (tracking) Hyprland.refreshToplevels()
    onClientsChanged: {
        const alive = entries.filter(s => (!s.attached || clients.includes(s.host))
                                         && (!s.live || clients.includes(s.mirror)))
        if (alive.length !== entries.length) entries = alive
    }
    Timer {
        // Dragging a floating window does not emit a move event.
        interval: board.entries.some(s => s.host && s.host === Hyprland.activeToplevel) ? 50 : 300
        running: board.tracking && board.entries.length > 0
        repeat: true
        onTriggered: Hyprland.refreshToplevels()
    }

    function layout(screen) {
        return screen ? Windows.layout(clients, screen, Hyprland.monitorFor(screen)) : []
    }
    function remove(entry) {
        entries = entries.filter(s => s !== entry)
    }
    function put(entry, previous) {
        if (paused || (entry.attached && !clients.includes(entry.host))
                || (entry.live && !clients.includes(entry.mirror))) return false
        const rest = entries.filter(s => s !== previous)
        if (rest.length >= 8) return false
        entries = rest.concat([entry])
        return true
    }

    component Stickers: PanelWindow {
        id: surface
        required property bool above
        // Mapping a PanelWindow changes its native screen property. Never
        // feed that change back into the decision to map the window.
        required property var outputScreen
        screen: outputScreen
        readonly property var windows: board.layout(outputScreen)
        visible: !board.paused && !!outputScreen && board.entries.some(s => s.attached === above
                    && Windows.position(s, windows, outputScreen))
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        color: "transparent"
        focusable: false
        mask: Region {}
        WlrLayershell.layer: above ? WlrLayer.Top : WlrLayer.Bottom
        WlrLayershell.namespace: above ? "webb-shell:window-stickers" : "webb-shell:desktop-mirrors"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        Repeater {
            // Keep delegates stable as the host moves. Replacing a model
            // every geometry update would restart live screencopy.
            model: board.entries
            delegate: StickerFace {
                required property var modelData
                sticker: modelData
                readonly property var pos: surface.visible && sticker.attached === surface.above
                                           ? Windows.position(sticker, surface.windows, surface.outputScreen) : null
                visible: !!pos
                width: sticker.width
                height: sticker.height
                x: (pos?.x ?? 0) - width / 2
                y: (pos?.y ?? 0) - height / 2
                rotation: sticker.angle
            }
        }
    }
    Variants {
        model: board.paused || !board.entries.length ? [] : Quickshell.screens
        Scope {
            required property var modelData
            id: output
            Stickers { outputScreen: output.modelData; above: true }
            Stickers { outputScreen: output.modelData; above: false }
        }
    }
}
