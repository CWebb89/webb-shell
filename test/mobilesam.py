"""python3 -B test/mobilesam.py [--model] — only generated pixels."""
from pathlib import Path
import statistics
import sys
import time

import numpy as np
from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "bin"))
from mobilesam import Session, candidates, proxy
from cutout_geometry import clean_prompt

assert proxy(Image.new("RGB", (640, 1280))).size == (512, 1024)
assert proxy(Image.new("RGB", (1600, 400))).size == (1024, 256)
logits = np.full((4, 32, 32), -5., np.float32)
logits[0, 4:20, 4:20] = 4
logits[1, 6:13, 6:13] = 4
logits[2] = logits[1]
logits[3] = 4
scores = [.92, .84, .77, .96]
positive = [[.28, .28, 1]]
assert len(candidates(logits, scores, positive)) == 2
assert candidates(logits, scores, positive + [[.52, .52, 0]])[0].sum() == 49
assert candidates(logits, scores, positive + [[.52, .52, 1]])[0].sum() == 256
assert not candidates(logits, scores, positive + [[.26, .26, 0]])
noisy = Image.new("L", (100, 100))
ImageDraw.Draw(noisy).rectangle((20, 20, 60, 60), fill=255)
noisy.putpixel((1, 1), 255)
assert not clean_prompt(noisy, positive).getpixel((1, 1))
assert clean_prompt(noisy, positive + [[.01, .01, 1]]).getpixel((1, 1))
print("MobileSAM aspect, ranking and prompt filtering: OK")

if "--model" in sys.argv:
    enc, dec, rss, ious = [], [], [], []
    ready, repeat = [], []
    for width, height in [(960, 540), (540, 960), (1280, 540)]:
        frame = Image.new("RGB", (width, height), "skyblue")
        truth = Image.new("L", frame.size)
        r = min(frame.size) // 4
        x, y = width // 2, height // 2
        box = (x-r, y-r, x+r, y+r)
        ImageDraw.Draw(truth).ellipse(box, fill=255)
        frame.paste("orangered", mask=truth)
        started = time.perf_counter()
        session = Session(frame)
        try:
            assert session.ready(45)
            ready.append(time.perf_counter() - started)
            enc.append(session.encoded)
            for dx in (-.03, 0, .03):
                mask = session.predict([[.5 + dx, .5, 1], [.1, .1, 0]], 0)
                assert mask is not None
                dec.append(session.stats["decode"])
                rss.append(session.stats["rss"])
                expected = np.asarray(truth) > 0
                actual = np.asarray(mask.resize(frame.size)) >= 128
                ious.append((expected & actual).sum() / (expected | actual).sum())
            # Changing the requested part must not submit the prompts again.
            stats = session.stats
            started = time.perf_counter()
            session.predict([[.53, .5, 1], [.1, .1, 0]], 1)
            repeat.append(time.perf_counter() - started)
            assert len(session.cache) == 3 and session.stats is stats
        finally:
            session.close()
        assert session.child.poll() is not None
    print("Median encoder ms %.1f, decoder ms %.1f, peak RSS MiB %.1f, IoU %.3f" %
          (1000 * statistics.median(enc), 1000 * statistics.median(dec),
           statistics.median(rss) / 1024, statistics.median(ious)))
    print("Median ms: cold ready %.1f, first decode %.1f, warm decode %.1f, cached part %.3f" %
          tuple(1000 * statistics.median(row) for row in
                (ready, dec[::3], dec[1::3] + dec[2::3], repeat)))
    assert min(ious) > .8
