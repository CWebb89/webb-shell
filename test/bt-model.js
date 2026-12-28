const assert = require('node:assert/strict')
const { deviceRows, isHeadphoneName } = require('../src/services/BtModel.js')

const a = '00:00:00:00:00:01'
const b = '00:00:00:00:00:02'
const c = '00:00:00:00:00:03'
const d = '00:00:00:00:00:04'
const buds = { address: a, name: 'My Buds', deviceName: 'Original', paired: true,
  connected: true, batteryAvailable: true, battery: 0.87 }
const keyboard = { address: b, name: b.replaceAll(':', '-'), deviceName: 'Keyboard', paired: true }
const other = { address: c, name: 'Alpha' }
const devices = [other, keyboard, buds]
const scan = [{ mac: a, name: 'Old name' }, { mac: d, name: d }]
const rows = () => deviceRows(devices, scan, {})

assert.deepEqual(deviceRows([], [], {}), [])
assert.deepEqual(rows().map(x => x.mac), [a, b, c, d], 'connected, paired, remembered, unnamed scan')
assert.deepEqual(rows()[0], { mac: a, name: 'My Buds', named: true, paired: true, connected: true, battery: 87 })
assert.equal(rows()[1].name, 'Keyboard', 'device name beats an address placeholder')
assert.equal(rows()[2].paired, false, 'remembered does not mean paired')
assert.equal(rows()[3].named, false)
assert.deepEqual(deviceRows(devices, scan, { [a]: true }).map(x => x.mac), [b, c, d],
  'a removing device cannot reappear via scan')
assert.equal(rows()[0].mac, a, 'clearing the removal mask restores a failed removal')
assert.equal(isHeadphoneName('My BUDS'), true)
assert.equal(isHeadphoneName('Gear'), false)

for (const [level, expected] of [[0, 0], [1, 100], [-1, -1], [NaN, -1]]) {
  buds.battery = level
  assert.equal(rows()[0].battery, expected)
}
buds.battery = 0.5
buds.batteryAvailable = false
assert.equal(rows()[0].battery, -1)
buds.batteryAvailable = true
buds.connected = false
assert.equal(rows().find(x => x.mac === a).battery, -1, 'no stale percentage on disconnect')
assert.ok(!rows().some(x => x.connected && isHeadphoneName(x.name)))
buds.connected = true
assert.equal(rows()[0].battery, 50)
assert.ok(rows().some(x => x.connected && isHeadphoneName(x.name)))

const merged = deviceRows([null, { address: 'invalid' }, { address: a }, { address: b, name: 'Same' }],
  [{ mac: a, name: 'Same' }, { mac: 'invalid' }], {})
assert.deepEqual(merged.map(x => x.name), ['Same', 'Same'], 'deduplicate by address, not by name')
assert.equal(merged.length, 2)
console.log('bt-model: OK')
