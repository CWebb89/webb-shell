"""Run with python3 test/wallpaper-cutout.py. No models, clipboard or desktop."""
from pathlib import Path
import runpy
import sys

import numpy as np
from PIL import Image, ImageDraw

bin_dir = Path(__file__).resolve().parents[1] / "bin"
sys.path.insert(0, str(bin_dir))
cut = runpy.run_path(str(bin_dir / "wallpaper-cutout.py"))
field = cut["field"]
field.__globals__["foreground"] = lambda image, cached_only: None

scene = Image.new("RGBA", (320, 180), "skyblue")
assert field(scene, []) is None
draw = ImageDraw.Draw(scene)
draw.ellipse((40, 40, 140, 140), fill="red")
draw.rectangle((200, 60, 270, 130), fill="green")
atlas, bounds = field(scene, [])
assert bounds[0] < 0.2 and bounds[2] > 0.8
assert atlas.getpixel((90, 90))[0] > 128 and atlas.getpixel((240, 90))[0] > 128

atlas, bounds = field(scene, [[90 / 320, 0.5]])
assert bounds[2] < 0.5
assert atlas.getpixel((90, 90))[2] > 240 and atlas.getpixel((240, 90))[1] > 0
sticker = cut["sticker"](scene, atlas)
assert sticker.getpixel((0, 0)) == (0, 0, 0, 0)
assert sticker.getpixel((50, 50)) == (255, 0, 0, 255)

atlas, bounds = field(scene, [[0.6, 0.2], [0.9, 0.2], [0.9, 0.9], [0.6, 0.9]])
assert bounds[0] == 0.6 and atlas.getpixel((90, 90))[0] == 0
assert field(scene, [[0.2, 0.2]] * 3) is None
alpha = Image.new("RGBA", (80, 80))
ImageDraw.Draw(alpha).rectangle((5, 10, 40, 50), fill="white")
atlas, bounds = field(alpha, [])
assert bounds == [5/80, 10/80, 41/80, 51/80]
assert np.all(np.diff(np.asarray(atlas)[30, 42:, 1].astype(int)) >= 0)
print("wallpaper cutouts: OK")
