const assert = require('node:assert/strict')
const K = require('../src/menu/Keybinds.js')
const reference = require('../src/menu/keybinds.json')

const fallback = K.build(reference, null)
assert.ok(fallback.rows.length > 500)
assert.equal(fallback.sections[0].count, fallback.rows.length)
assert.equal(fallback.sections.slice(1).reduce((n, s) => n + s.count, 0), fallback.rows.length)
assert.equal(K.filter(fallback.rows, '', '').length, fallback.rows.length)
assert.ok(fallback.rows.every(r => r.keys && r.label && !/chrom(e|ium)/i.test(r.haystack)))
assert.equal(new Set(fallback.rows.map(r => r.haystack + r.keys)).size, fallback.rows.length)
assert.ok(K.filter(fallback.rows, 'Neovim', 'space git').length >= 8)
assert.equal(K.filter(fallback.rows, 'Kitty', 'neovim').length, 0)
assert.equal(K.filter(fallback.rows, '', '  Super + SHIFT + B  ')[0].label, 'Customize the bar')
assert.equal(K.filter(fallback.rows, '', 'neovim harpoon pin')[0].keys, 'Space a')
assert.equal(K.filter(fallback.rows, 'Hyprland', 'workspace 10').length, 2)
assert.equal(K.filter(fallback.rows, 'Webb Shell', 'freeze screen')[0].keys, 'Super+S')
assert.equal(K.filter(fallback.rows, 'Webb Shell', 'toggle sticker collection')[0].keys, 'Super+Alt+S')
assert.equal(K.filter(fallback.rows, 'Stickers', 'open studio')[0].keys, 'Super+W then T')
assert.equal(K.filter(fallback.rows, 'Stickers', 'open collection')[0].keys, 'Super+W then C')
assert.equal(K.filter(fallback.rows, 'Shell panels', 'wallpaper contagion')[0].keys, '1 / 2 / 3 / 4')

const current = K.build(reference, [
  {modmask: 64, key: '0'},
  {modmask: 65, key: 'B'},
  {modmask: 64, key: 'B'},
  {modmask: 64, key: 'mouse:272'},
  {modmask: 0, key: 'F9', description: 'Open Chrome'},
  {modmask: 4, key: 'F9', description: 'New mapping', submap: 'resize'},
  {modmask: 0, key: '', keycode: 42, dispatcher: 'HL.Dispatcher(exec_cmd)', arg: 'not for display'},
  null, {}
])
assert.deepEqual(current.rows.filter(r => r.group === 'Webb Shell').map(r => r.keys), ['Super+Shift+B'])
assert.deepEqual(current.rows.filter(r => r.group === 'Hyprland').map(r => r.label),
  ['Switch to workspace 10', 'Drag window', 'resize · New mapping', 'exec cmd'])
assert.equal(K.filter(current.rows, '', 'not for display').length, 0)
assert.equal(K.filter(current.rows, 'Webb Shell', 'clock').length, 0, 'do not invent absent bindings')
assert.equal(K.filter(K.build(reference, []).rows, 'Hyprland', '').length, 0)
assert.equal(K.chord({key: 'RETURN', modmask: 69}), 'Super+Ctrl+Shift+Enter')
console.log('Shortcut catalogue, filtering and live desktop bindings OK')
