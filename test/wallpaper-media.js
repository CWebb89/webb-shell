const assert = require('node:assert/strict')
const { fileURLToPath } = require('node:url')
const media = require('../src/popups/WallpaperMedia.js')

for (const ext of ['mp4', 'm4v', 'mov', 'webm', 'mkv', 'avi']) {
  assert(media.nameFilters().includes('*.' + ext))
  for (const suffix of [ext, ext.toUpperCase()]) {
    const path = '/clips #1/port – sunset 100% ?.' + suffix
    assert(media.isVideo(path))
    assert.equal(fileURLToPath(media.localUrl(path)), path)
  }
}
for (const path of ['', 'still.jpg', 'still.MP4.png', 'loop.gif', 'clip.mp4/cover.png'])
  assert(!media.isVideo(path))
assert.equal(media.localUrl(''), '')
