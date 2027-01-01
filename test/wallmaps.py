"""Synthetic mask topology, propagation, visible crop and cache tests."""
import json
import os
import subprocess
from pathlib import Path
import runpy
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw

bin_dir = Path(__file__).resolve().parents[1] / "bin"
sys.path.insert(0, str(bin_dir))
import wallmaps as maps

build = runpy.run_path(str(bin_dir / "wallpaper-cutout.py"))["outline_maps"]
alpha = Image.new("L", (320, 192))
draw = ImageDraw.Draw(alpha)
draw.ellipse((20, 20, 170, 170), fill=255)
draw.ellipse((70, 70, 115, 115), fill=0)
draw.rectangle((210, 40, 290, 150), fill=255)
image = Image.new("RGBA", alpha.size, "red")
image.putalpha(alpha)
atlas, path, box = build(image, True, 16/9)
a = np.asarray(atlas)
line = np.asarray(path)[:, :, 0]
assert a[95, 95, 0] < 128 < a[95, 135, 0]
assert a[95, 230, 0] > 128 and line[95, 115] > 0
assert 0 < line[20, 95] < line[95, 170] < line[170, 95]
assert 0 < line[40, 210] < line[149, 290]
assert maps.profile(Image.new("L", (80, 80), 255), True, 1) is None
assert maps.profile(Image.new("L", (80, 80), 127), True, 1) is None
assert maps.profile(alpha.crop((0, 0, 50, 192)), True, 4) is None
# Diagonal contacts, holes at the frame boundary and serrated edges.
rng = np.random.default_rng(49)
for _ in range(20):
    maps.contour(rng.random((32, 50)) > .57)
m = np.asarray(maps.spread(160, 90, rng)).astype(int)
times = 256 * m[:, :, 0] + m[:, :, 1]
assert times.min() == 0 and times.max() == 65535
assert abs(np.mean(times < 32768) - .5) < .001
local = times[1:-1, 1:-1]
minima = np.logical_and.reduce([local < np.roll(times, (i, j), axis=(0, 1))[1:-1, 1:-1]
                                for i, j in [(0, 1), (0, -1), (1, 0), (-1, 0)]])
assert minima.sum() >= 3
with tempfile.TemporaryDirectory() as folder:
    os.environ["XDG_CACHE_HOME"] = folder
    file = Path(folder) / "subject.png"
    image.save(file)
    def prepare(fn, mode="auto"):
        return maps.prepare(file, mode, (960, 540), Path(folder) / "missing", fn)
    def unexpected(*args):
        raise AssertionError("uncached call")
    def probe(style="auto"):
        # No site packages, no model and, on the first call, no maps.
        return json.loads(subprocess.check_output([sys.executable, "-I", "-S", "-B",
            bin_dir / "wallcache.py", file, style, "960", "540"], env=dict(os.environ, HOME=folder)))
    def instant():
        return json.loads(subprocess.check_output([sys.executable, "-B",
            bin_dir / "wallpaper-cutout.py", file, "auto", "960", "540", "--instant"],
            env=dict(os.environ, HOME=folder, XDG_RUNTIME_DIR=folder)))
    assert probe() == {"outline": False}
    cold = instant()
    assert cold["outline"] and probe() == cold and not probe("bloom")["outline"]
    quick = maps.prepare(file, "auto", (960, 540), Path(folder) / "missing", build, True)
    assert quick["outline"] and probe() == quick and cold["path"] != quick["path"]
    assert maps.lookup(file, "auto", (540, 960), Path(folder) / "missing") is None
    first = prepare(build)
    assert first["path"] != quick["path"] and probe() == first
    assert probe("peel") == first and not probe("bloom")["outline"]
    assert maps.prepare(file, "auto", (960, 540), Path(folder) / "missing", unexpected, True) == first
    assert first["outline"] and first == prepare(unexpected)
    assert not prepare(unexpected, "bloom")["outline"]
    Image.new("RGB", (120, 80)).save(file)
    assert probe() == {"outline": False}
    landscape = instant()
    assert not landscape["outline"] and probe() == landscape
    assert not prepare(lambda *_: None)["outline"]
    assert not prepare(unexpected)["outline"]
    assert not probe("peel")["outline"]
    assert prepare(lambda *_: build(image, False, 16/9), "peel")["outline"]
    assert probe("peel")["outline"] and not probe()["outline"]
    opaque = Image.new("RGB", (960, 540), "skyblue")
    ImageDraw.Draw(opaque).ellipse((290, 90, 670, 450), fill="orangered")
    opaque.save(file)
    cold = instant()
    assert cold["outline"] and probe() == cold
    assert np.allclose(cold["bounds"], [.3, .17, .7, .83], atol=.02)
    assert not prepare(lambda *_: None)["outline"] and not probe()["outline"]
    cache = Path(first["path"]).parent
    for i in range(150):
        (cache / f"{i:064x}.json").touch()
    maps.prune(cache, "none")
    assert len(list(cache.iterdir())) <= 120
for i in range(2):
    with Image.open(bin_dir.parent / "assets" / f"colonies-{i}.png") as pool:
        assert pool.size == (480, 270)
        channels = np.asarray(pool).astype(int)
        order = channels[:, :, 0] * 256 + channels[:, :, 1]
        assert order.min() == 0 and order.max() == 65535
        assert abs(np.mean(order < 32768) - .5) < .001
print("contours, propagation, visible crop and map cache: OK")
