// Build the popup's rows from live Quickshell.Bluetooth objects. Keep the
// property reads inside the binding so BlueZ changes invalidate the result.
const ADDRESS = /^([0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}$/

function isAddress(value) {
  return ADDRESS.test(value)
}

function displayName(value) {
  const name = String(value || "").trim()
  return ADDRESS.test(name.replace(/-/g, ":")) ? "" : name
}

function isHeadphoneName(name) {
  // "ear" alone would also match Gear, Wearable, Linear and Clear.
  return /headphone|headset|earbud|earphone|airpods|buds/i.test(name || "")
}

function deviceRows(devices, discovered, removing) {
  const rows = []
  const scanNames = {}
  const seen = {}
  for (const item of discovered)
    scanNames[item.mac] = item.name

  function add(mac, device) {
    if (!ADDRESS.test(mac) || removing[mac] || seen[mac]) return
    seen[mac] = true
    const name = (device && (displayName(device.name) || displayName(device.deviceName)))
      || displayName(scanNames[mac])
    const connected = !!(device && device.connected)
    const battery = connected && device.batteryAvailable ? device.battery : -1
    rows.push({
      mac, name: name || mac, named: !!name, connected,
      paired: !!(device && device.paired),
      battery: typeof battery === "number" && battery >= 0 && battery <= 1 ? Math.round(battery * 100) : -1
    })
  }

  // Remembered does not mean paired. A scan may also have reported a
  // transient device that BlueZ no longer has in its object model.
  for (let i = 0; i < devices.length; i++) {
    const device = devices[i]
    if (device) add(device.address, device)
  }
  for (const item of discovered)
    add(item.mac, null)

  rows.sort(function(a, b) {
    if (a.connected !== b.connected) return a.connected ? -1 : 1
    if (a.paired !== b.paired) return a.paired ? -1 : 1
    if (a.named !== b.named) return a.named ? -1 : 1
    return a.name.localeCompare(b.name)
  })
  return rows
}

if (typeof module !== "undefined" && module.exports)
  module.exports = { deviceRows, isHeadphoneName }
