const assert = require('node:assert/strict')
const W = require('../src/popups/StickerWindows.js')

const screen = { name: 'fixture', x: -1280, y: 20, width: 1280, height: 720 }
const monitor = { activeWorkspace: { id: 3 } }
function client(x, y, ws, floating = false) {
    return { monitor: screen, lastIpcObject: { mapped: true, workspace: { id: ws },
        at: [screen.x + x, screen.y + y], size: [400, 300], floating } }
}
const host = client(100, 100, 3)
const cover = client(220, 120, 3, true)
const hidden = client(100, 100, 2)
const source = client(550, 0, 3)
const windows = () => W.layout([host, cover, hidden, source], screen, monitor)
const sticker = { host, attached: true, u: .5, v: .25, width: 100, height: 50, angle: 90 }
const position = () => W.position(sticker, windows(), screen)
assert.equal(windows().length, 3)
assert.equal(W.at(windows(), 240, 145).client, cover)
assert.equal(W.at(windows(), 2, 2), undefined)
assert.equal(position(), null, 'covered sticker stays out of the way')
cover.lastIpcObject.hidden = true
assert.deepEqual(position(), {x: 300, y: 175})
host.lastIpcObject.at[0] += 40
host.lastIpcObject.size[1] = 400
assert.deepEqual(position(), {x: 340, y: 200})
assert.ok(W.hit(sticker, position(), 340, 240))
assert.ok(!W.hit(sticker, position(), 380, 200))
sticker.live = true
sticker.mirror = source
source.lastIpcObject.workspace.id = 1
assert.equal(position(), null, 'do not mirror an inactive workspace')
source.lastIpcObject.workspace.id = 3
assert.ok(position())
sticker.host = null
assert.equal(position(), null, 'a destroyed host must not turn into a desktop placement')
assert.ok(W.thrown([{x:0, y:0, t:10}], 100, 250, 0))
assert.ok(!W.thrown([{x:0, y:0, t:10}], 200, 250, 0))
assert.ok(!W.thrown([{x:0, y:0, t:10}], 20, 40, 0))
// The hole is the original *unrotated* alpha, not the final pose.
const cut = { box: [240, 120, 720, 360], pad: 32, hits: '1'.repeat(48*48) }
const bed = W.wallpaperBed(cut, .5, 640, 360, [], 'still', 'fixture')
assert.deepEqual(W.project(bed, 640, 360, 16/9), {x:120, y:60, width:240, height:120})
assert.deepEqual(W.project(bed, 360, 360, 16/9), {x:-20, y:60, width:240, height:120})
assert.deepEqual(W.project(bed, 1280, 720, 1), {x:240, y:120, width:480, height:240})
assert.equal(W.wallpaperBed(cut, .5, 640, 360, [], '', 'fixture'), null)
const app = {x:130, y:90, w:100, h:80}
assert.equal(W.wallpaperBed(cut, .5, 640, 360, [app], 'still', 'fixture'), null)
assert.deepEqual(W.wallpaperBed(cut, .5, 640, 360, [{...app, x:500}], 'still', 'fixture'), bed)
console.log('Sticker targets, visibility, motion, throws and wallpaper cutouts OK')
