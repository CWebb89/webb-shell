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

// Only the metadata reader may run outside the resource cap.
const file = '/pictures/unusual #1.jpg'
assert.deepEqual(media.lookupCommand('/app', file, 'auto', 1920, 1080),
  ['python3', '-I', '-S', '-B', '/app/bin/wallcache.py', file, 'auto', '1920', '1080'])
const job = media.cutoutCommand('/app', file, 'auto', 1920, 1080)
assert.equal(job[0], 'systemd-run')
assert(job.includes('MemoryMax=6G') && job.includes('MemorySwapMax=2G'))
