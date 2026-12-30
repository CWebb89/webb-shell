// Only display chords and descriptions. Lua dispatcher arguments can be
// opaque handles, shell commands or private user data; never display/run them.
function chord(binding) {
    const names = { SPACE: "Space", ESCAPE: "Esc", RETURN: "Enter", SEMICOLON: ";",
        LEFT: "Left", RIGHT: "Right", UP: "Up", DOWN: "Down", MOUSE_DOWN: "WheelDown",
        MOUSE_UP: "WheelUp", "MOUSE:272": "LMB", "MOUSE:273": "RMB" }
    const key = binding.key || (binding.keycode ? "Code " + binding.keycode : "")
    if (!key) return ""
    const parts = []
    for (const [mask, name] of [[64, "Super"], [4, "Ctrl"], [8, "Alt"], [1, "Shift"]])
        if (binding.modmask & mask) parts.push(name)
    parts.push(names[key.toUpperCase()] || (key.length === 1 ? key.toUpperCase() : key))
    return parts.join("+")
}

// Hyprland lists the actual registered chords, but most Lua binds have no
// description. Supply labels from the reference, not a second list of commands.
function desktop(reference, bindings) {
    const groups = { "Webb Shell": [], "Hyprland": [] }
    const labels = new Map()
    for (const group of Object.keys(groups))
        for (const [keys, label] of reference[group] || [])
            labels.set(keys, {group, label})

    for (const binding of bindings) {
        if (!binding || typeof binding.key !== "string") continue
        const keys = chord(binding)
        if (!keys || keys === "Super+B" || /chrom(e|ium)/i.test(binding.description)) continue
        const known = !binding.submap && labels.get(keys)
        const dispatcher = /^HL\.Dispatcher\((\w+)\)$/.exec(binding.dispatcher)
        const label = binding.description || (known && known.label)
            || (dispatcher ? dispatcher[1].replace(/_/g, " ") : "Custom binding")
        const scope = binding.submap ? binding.submap + " · " : ""
        groups[known ? known.group : "Hyprland"].push([keys, scope + label])
    }
    return groups
}

function build(reference, bindings) {
    const live = Array.isArray(bindings) ? desktop(reference, bindings) : {}
    const sections = [{ name: "All shortcuts", count: 0 }]
    const rows = []
    for (const group of Object.keys(reference)) {
        const entries = live[group] || reference[group]
        if (!entries.length) continue
        sections.push({ name: group, count: entries.length })
        for (const [keys, label] of entries) {
            const haystack = (group + " " + keys + " " + label).toLowerCase()
            rows.push({group, keys, label, haystack})
        }
    }
    sections[0].count = rows.length
    return {sections, rows}
}

function filter(rows, group, query) {
    const terms = query.toLowerCase().trim().replace(/\s*\+\s*/g, "+").split(/\s+/)
    return rows.filter(row => (!group || row.group === group)
        && terms.every(term => row.haystack.includes(term)))
}

if (typeof module !== "undefined") module.exports = {build, filter, chord}
