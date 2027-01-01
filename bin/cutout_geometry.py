"""Proxy labels and RGB edge refinement shared by wallpaper and Studio."""
import numpy as np
from PIL import Image, ImageFilter

def square_filter(pixels, radius, operation):
    """In-place separable min/max without sorting a square at every pixel."""
    h, w = pixels.shape
    for axis in (0, 1):
        pad = [(0, 0), (0, 0)]
        pad[axis] = (radius, radius)
        expanded = np.pad(pixels, pad, mode="edge")
        for i in range(2 * radius + 1):
            if i != radius:
                strip = expanded[i:i+h] if axis == 0 else expanded[:, i:i+w]
                operation(pixels, strip, out=pixels)
    return pixels

def components(bits):
    """Four-connected labels on the selection proxy. Join runs, not pixels."""
    runs = np.cumsum(bits & ~np.pad(bits[:, :-1], ((0, 0), (1, 0)))).reshape(bits.shape)
    runs = np.where(bits, runs, 0)
    parent = list(range(int(runs.max()) + 1))

    def root(i):
        while i != parent[i]:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    above = runs[:-1]
    below = runs[1:]
    overlap = (above > 0) & (below > 0)
    start = overlap & ~np.pad(overlap[:, :-1], ((0, 0), (1, 0)))
    for a, b in zip(above[start].tolist(), below[start].tolist()):
        parent[root(b)] = root(a)
    return np.array([root(i) for i in range(len(parent))], dtype=np.int32)[runs]


def clean_prompt(mask, points):
    """Drop remote flecks, preserving holes, substantial islands and every seed."""
    labels = components(np.asarray(mask) > 0)
    counts = np.bincount(labels.ravel())
    keep = counts >= max(4, np.count_nonzero(labels) * .005)
    for x, y, label in points:
        if label:
            keep[labels[int(y * mask.height), int(x * mask.width)]] = True
    keep[0] = False
    return Image.fromarray(keep[labels].astype("uint8") * 255)

def snap(frame, mask):
    """Re-estimate edge coverage along the proxy normal at display resolution."""
    soft = mask.filter(ImageFilter.GaussianBlur(1.4))
    dy, dx = np.gradient(np.asarray(soft, dtype=np.float32))
    blurred = soft.resize(frame.size, Image.Resampling.BILINEAR)
    band = np.asarray(blurred)
    y, x = np.where((band > 24) & (band < 231))
    sx, sy = x * mask.width // frame.width, y * mask.height // frame.height
    nx, ny = dx[sy, sx], dy[sy, sx]
    reach = 2.6 * frame.width / mask.width / np.maximum(1, np.hypot(nx, ny))
    rgb = np.asarray(frame)

    def sample(k):
        u = np.clip(np.rint(x + nx * reach * k).astype(int), 0, frame.width - 1)
        v = np.clip(np.rint(y + ny * reach * k).astype(int), 0, frame.height - 1)
        return rgb[v, u].astype(np.float32)

    bg = sample(-1)
    axis = sample(1) - bg
    contrast = (axis * axis).sum(axis=1)
    mix = ((rgb[y, x] - bg) * axis).sum(axis=1) / np.maximum(contrast, 1)
    alpha = np.array(mask.resize(frame.size, Image.Resampling.BILINEAR))
    alpha[y, x] = np.where(contrast > 900, np.clip(mix * 275 - 10, 0, 255), alpha[y, x])
    return Image.fromarray(alpha)
