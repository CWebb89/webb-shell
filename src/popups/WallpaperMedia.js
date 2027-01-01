// Keep picker, transition and desktop on the same video/still boundary.
const videoExtensions = ["mp4", "m4v", "mov", "webm", "mkv", "avi"]

function isVideo(path) {
    const name = String(path || "").toLowerCase()
    return videoExtensions.some(ext => name.endsWith("." + ext))
}

// No image handling in this helper: two stat keys and bounded JSON only.
function lookupCommand(dir, path, style, width, height) {
    return ["python3", "-I", "-S", "-B", dir + "/bin/wallcache.py", path, style,
            String(Math.round(width)), String(Math.round(height))]
}

function cutoutCommand(dir, path, request, width, height) {
    const command = ["systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=6G",
                     "-p", "MemorySwapMax=2G", "--", "python3", "-B",
                     dir + "/bin/wallpaper-cutout.py", path, request]
    if (width && height)
        command.push(String(Math.round(width)), String(Math.round(height)))
    return command
}

function nameFilters() {
    return ["*.jpg", "*.jpeg", "*.png", "*.gif", "*.webp"].concat(videoExtensions.map(ext => "*." + ext))
}

// FolderListModel.filePath is a native path, not an already-escaped URL.
function localUrl(path) {
    return path ? "file://" + path.split("/").map(encodeURIComponent).join("/") : ""
}

if (typeof module !== "undefined" && module.exports)
    module.exports = { isVideo, nameFilters, localUrl, lookupCommand, cutoutCommand }
