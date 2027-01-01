"""Screen-space fronts and image-space silhouette paths, generated on demand."""
import heapq
import json
import math
import os
from pathlib import Path
import re
import subprocess
import tempfile

import numpy as np
from PIL import Image, ImageFilter

from wallcache import cached, entry, lookup
from cutout_geometry import square_filter

def contour(bits, radius=4):
    """Walk oriented pixel sides (including hole boundaries), not polar angle.
    At a diagonal contact turn right, so two islands have independent pens.
    """
    h, w = bits.shape
    padded = np.pad(bits, 1)
    pitch = w + 1
    edges = {}
    for side, (dy, dx, offset) in enumerate(((-1, 0, 0), (0, 1, 1),
                                             (1, 0, pitch + 1), (0, -1, pitch))):
        y, x = np.where(bits & ~padded[1+dy:1+dy+h, 1+dx:1+dx+w])
        if len(edges) + len(y) > 100000:
            return None
        for v, i in zip((y * pitch + x + offset).tolist(), (y * w + x).tolist()):
            edges[v, side] = i
    ink = np.zeros(h * w, np.uint8)
    strides = (1, pitch, -1, -pitch)
    while edges:
        start = vertex, direction = next(iter(edges))
        loop = []
        while True:
            loop.append(edges.pop((vertex, direction)))
            vertex += strides[direction]
            if vertex == start[0]:
                break
            direction = next(d % 4 for d in (direction+1, direction, direction-1)
                             if (vertex, d % 4) in edges)
        if len(loop) < 10:
            continue
        phase = (np.arange(len(loop)) - np.argmin(loop)) % len(loop) / len(loop)
        ink[loop] = 1 + np.rint(254 * (1 - abs(2 * phase - 1))).astype(np.uint8)
    # Pad the stroke in texture space to cover the antialiased rim.
    return Image.fromarray(square_filter(ink.reshape(h, w), radius, np.maximum))


def noise(rng, w, h, period):
    grid = rng.random((max(2, round(h / period)), max(2, round(w / period))), dtype=np.float32)
    return np.asarray(Image.fromarray(grid).resize((w, h), Image.Resampling.BICUBIC))


def ranks(values):
    flat = values.ravel()
    index = flat.argsort()
    out = np.empty(len(flat), np.uint16)
    out[index] = np.linspace(0, 65535, len(index), dtype=np.uint16)
    return out.reshape(values.shape)


def spread(w, h, rng):
    # Padded infinite moat lets the shortest-path loop run without wraparound.
    scale = math.sqrt(w * h) / 360
    terrain = sum(a * noise(rng, w, h, scale * size) for a, size in
                  ((.5, 39), (.31, 12), (.19, 3)))
    cost = .2 + np.exp((terrain - .5) * 7.5) + .5 * rng.random((h, w))
    cost = np.pad(cost, 1, constant_values=np.inf).ravel().tolist()
    stride = w + 2
    hops = [(y * stride + x, .5 * math.hypot(x, y))
            for x in (-1, 0, 1) for y in (-1, 0, 1) if x or y]
    eta = [math.inf] * len(cost)
    frontier = []
    for _ in range(rng.integers(7, 13)):
        cell = int(rng.integers(1, h + 1)) * stride + int(rng.integers(1, w + 1))
        eta[cell] = float(rng.uniform(0, scale * 40))
        heapq.heappush(frontier, (eta[cell], cell))
    while frontier:
        t, i = heapq.heappop(frontier)
        if t != eta[i]:
            continue
        for jump, length in hops:
            j = i + jump
            arrival = t + length * (cost[i] + cost[j])
            if arrival < eta[j]:
                eta[j] = arrival
                heapq.heappush(frontier, (arrival, j))
    order = ranks(np.asarray(eta).reshape(h + 2, stride)[1:-1, 1:-1])
    high = Image.fromarray((order >> 8).astype(np.uint8))
    return Image.merge("RGB", (high, Image.fromarray((order & 255).astype(np.uint8)),
                               high.filter(ImageFilter.GaussianBlur(2.4))))


def profile(alpha, automatic, aspect):
    a = np.asarray(alpha)
    h, w = a.shape
    # Judge only the visible, centred cover crop. Reject vague or border-
    # spanning segmentation rather than drawing a line around a landscape.
    x = max(0, int((w - h * aspect) / 2))
    y = max(0, int((h - w / aspect) / 2))
    view = a[y:h-y, x:w-x]
    bits = view >= 128
    frame = np.concatenate([bits[0], bits[-1], bits[:, 0], bits[:, -1]])
    if not .008 <= bits.mean() <= .74 or frame.mean() > (.22 if automatic else .4):
        return None
    if np.mean((view > 25) & (view < 230)) > (.06 if automatic else .12):
        return None
    # Reject scattered speckles. Do not close small holes or narrow strands.
    boundary = np.count_nonzero(np.diff(bits, axis=0)) + np.count_nonzero(np.diff(bits, axis=1))
    if boundary > 55 * math.sqrt(bits.sum()):
        return None
    return a >= 128


def route(bits, outward, rng):
    stroke = contour(bits, 3)
    if stroke is None or not stroke.getbbox():
        return None
    h, w = bits.shape
    long = max(h, w)
    sway = .7 * noise(rng, w, h, long / 10) + .3 * noise(rng, w, h, long / 32)
    warped = outward * (.72 + sway * .56) + sway * np.minimum(outward, long * .065)
    outside = ~bits
    order = np.zeros(bits.shape, np.uint16)
    order[outside] = ranks(warped[outside])
    return Image.merge("RGB", (stroke, Image.fromarray((order >> 8).astype(np.uint8)),
                               Image.fromarray((order & 255).astype(np.uint8))))


def palette(image):
    samples = np.asarray(image.convert("RGB").resize((40, 24)), np.float32).reshape(-1, 3)
    value = samples.mean(axis=1)
    vivid = np.ptp(samples, axis=1) - .35 * abs(value - 150)
    hot = samples[vivid.argsort()[-24:]].mean(axis=0)
    light = samples[value.argsort()[-32:]].mean(axis=0)
    return [[int(c) for c in np.clip(rgb, 0, 255)] for rgb in (hot * .73 + 68, light * .42 + 148)]


def publish(dest, content):
    with tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as f:
        try:
            if isinstance(content, dict):
                f.write(json.dumps(content).encode())
            else:
                content.save(f, "PNG", compress_level=2)
            f.flush()
            os.replace(f.name, dest)
        finally:
            Path(f.name).unlink(missing_ok=True)


def prune(folder, current):
    owned = re.compile(r"(?:[0-9a-f]{64}(?:-[fl]\.png|\.json)|pool-\d+x\d+-\d\.png)")
    files = [p for p in folder.iterdir() if owned.fullmatch(p.name) and p.is_file()]
    used = 0
    for i, p in enumerate(sorted(files, key=lambda p: (p.stem.split("-")[0] != current, -p.stat().st_mtime_ns))):
        used += p.stat().st_size
        if i >= 120 or used > 96 << 20:
            p.unlink(missing_ok=True)


def prepare(path, style, size, model, build, quick=False):
    """A deliberate high-quality preparation supersedes a dwell result."""
    w, h = size
    meta = entry(path, style, size, model, quick)
    folder, key = meta.parent, meta.stem
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    hit = lookup(path, style, size, model) if quick else cached(meta)
    if hit is None:
        with Image.open(path) as src:
            if src.width * src.height > 48_000_000 or min(src.size) < 8:
                raise ValueError("Unsupported wallpaper size")
            limit = {"bloom": 128, "instant": 384}.get(style, 1440)
            src.thumbnail((limit, limit))
            image = src.convert("RGBA")
        ember, ink = palette(image)
        hit = dict(outline=False, ember=ember, ink=ink)
        cacheable = True
        if style != "bloom":
            try:
                result = build(image, style in ("auto", "instant"), w / h)
            except (RuntimeError, OSError, subprocess.SubprocessError):
                result = None
                cacheable = False
            if result:
                atlas, line, bounds = result
                fieldfile, linefile = folder / (key + "-f.png"), folder / (key + "-l.png")
                publish(fieldfile, atlas)
                publish(linefile, line)
                hit.update(outline=True, path=str(fieldfile), route=str(linefile), bounds=bounds)
        if cacheable:
            publish(meta, hit)
            prune(folder, key)
    return hit

# Rebuild the two bundled, image-independent 1080p fronts offline with
# python3 -B bin/wallmaps.py --pool. The shader mirrors and resamples them
# at the destination's cell centres; no Dijkstra job on the selection path.
if __name__ == "__main__":
    import sys
    if sys.argv[1:] == ["--pool"]:
        for i in range(2):
            dest = Path(__file__).resolve().parents[1] / "assets" / f"colonies-{i}.png"
            spread(480, 270, np.random.default_rng(803 + i)).save(dest)
