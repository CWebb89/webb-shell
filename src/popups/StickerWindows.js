// Local logical coordinates. Keep object identity, not a reusable client
// address or an application title, for the lifetime of an attachment.
function layout(clients, screen, monitor) {
    if (!screen || !monitor) return []
    const special = monitor.lastIpcObject?.specialWorkspace?.id
    const result = []
    for (const client of clients) {
        const c = client.lastIpcObject
        if (!c?.at || !c.size || !c.mapped || c.hidden || client.monitor?.name !== screen.name)
            continue
        const overlay = !!special && c.workspace?.id === special
        if (!overlay && !c.pinned && c.workspace?.id !== monitor.activeWorkspace?.id)
            continue
        result.push({client, x: c.at[0] - screen.x, y: c.at[1] - screen.y,
                     w: c.size[0], h: c.size[1], rank: (overlay ? 4 : 0)
                         + (c.fullscreen ? 2 : c.floating ? 1 : 0), order: c.focusHistoryID ?? 0})
    }
    return result.sort((a, b) => b.rank - a.rank || a.order - b.order)
}

function at(windows, x, y) {
    return windows.find(r => x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)
}

function position(sticker, windows, screen) {
    if (!screen || (sticker.attached && !sticker.host) || (sticker.live && !sticker.mirror)) return null
    const host = sticker.host ? windows.find(w => w.client === sticker.host)
                             : {x: 0, y: 0, w: screen.width, h: screen.height}
    if (!host || (!sticker.host && sticker.output !== screen.name)) return null
    if (sticker.mirror && !windows.some(w => w.client === sticker.mirror)) return null
    const x = host.x + sticker.u * host.w, y = host.y + sticker.v * host.h
    if (sticker.host && at(windows, x, y) !== host) return null
    return {x, y}
}

function hit(sticker, point, x, y) {
    if (!point) return false
    const a = sticker.angle * Math.PI / 180, c = Math.cos(a), s = Math.sin(a)
    const dx = x - point.x, dy = y - point.y
    return Math.abs(dx*c + dy*s) <= sticker.width/2 && Math.abs(dy*c - dx*s) <= sticker.height/2
}

// Capture the untransformed silhouette, not its eventual drop position.
// The hit grid includes the transparent padding around the preview.
function wallpaperBed(cut, ratio, width, height, windows, key, screen) {
    if (!key || !screen || width <= 0 || height <= 0) return null
    const [l, t, r, b] = cut.box
    const w = r - l, h = b - t
    if (windows.length) {
        for (let i = 0; i < cut.hits.length; ++i) {
            if (cut.hits[i] !== "1") continue
            const x = l - cut.pad + (i % 48 + .5) * (w + 2 * cut.pad) / 48
            const y = t - cut.pad + (Math.floor(i / 48) + .5) * (h + 2 * cut.pad) / 48
            if (at(windows, x * ratio, y * ratio)) return null
        }
    }
    return {key, screen, aspect: width / height, x: l * ratio / width, y: t * ratio / height,
            w: w * ratio / width, h: h * ratio / height}
}

// PreserveAspectCrop centres the full image. Convert the original viewport
// into the current one so a change of resolution doesn't stretch the cut.
function project(bed, width, height, imageAspect) {
    const scale = Math.max(height, width / imageAspect) / Math.max(1, bed.aspect / imageAspect)
    const span = bed.aspect * scale
    return {x: (width - span)/2 + bed.x * span, y: (height - scale)/2 + bed.y * scale,
            width: bed.w * span, height: bed.h * scale}
}

function thrown(samples, now, x, y) {
    const start = samples.find(p => now - p.t <= 110)
    if (!start) return false
    const distance = Math.hypot(x - start.x, y - start.y)
    return distance >= 120 && distance > 2.1 * Math.max(16, now - start.t)
}

if (typeof module !== "undefined") module.exports = {layout, at, position, hit, thrown, wallpaperBed, project}
