// Keep picker, transition and desktop on the same video/still boundary.
const videoExtensions = ["mp4", "m4v", "mov", "webm", "mkv", "avi"]

function isVideo(path) {
    const name = String(path || "").toLowerCase()
    return videoExtensions.some(ext => name.endsWith("." + ext))
}

function nameFilters() {
    return ["*.jpg", "*.jpeg", "*.png", "*.gif"].concat(videoExtensions.map(ext => "*." + ext))
}

// FolderListModel.filePath is a native path, not an already-escaped URL.
function localUrl(path) {
    return path ? "file://" + path.split("/").map(encodeURIComponent).join("/") : ""
}

if (typeof module !== "undefined" && module.exports)
    module.exports = { isVideo, nameFilters, localUrl }
