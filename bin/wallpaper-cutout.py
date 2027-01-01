#!/usr/bin/env python3
"""Make one short-lived wallpaper distance field. No screen capture or network."""
import hashlib
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile

# Optional, isolated CPU runtime. Never start an installer or model downloader
# from the shell. Colour/alpha and freehand need only Pillow and NumPy.
MODEL_DIR = Path.home() / ".local/share/webb-shell/cutout"
MODEL = MODEL_DIR / "birefnet-general-lite.onnx"
def geometry():
    return tuple(max(1, min(16384, int(n))) for n in sys.argv[3:5])

# Plain lookups are metadata only. Even a cold Automatic switch never
# starts neural inference on Enter.
if __name__ == "__main__" and len(sys.argv) == 5 and sys.argv[2] in ("auto", "peel", "bloom"):
    from wallcache import probe
    probe(sys.argv[1:])
    sys.exit(0)

try:
    import numpy as np
    from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageOps, PngImagePlugin
except ImportError:
    python = MODEL_DIR / "venv/bin/python"
    if __name__ == "__main__" and python.is_file() and Path(sys.executable) != python:
        os.execv(python, [str(python), "-B", *sys.argv])
    raise


def write_png(image, path, **options):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        image.save(tmp, "PNG", **options)
    os.replace(tmp.name, path)


def foreground(image, cached_only=False):
    """BiRefNet General Lite, when available. Cache only masks, in 16 session slots."""
    if not MODEL.is_file():
        return None
    key = "soft:" + hashlib.blake2s(image.tobytes()).hexdigest() + str(MODEL.stat().st_mtime_ns)
    cache = Path(os.environ["XDG_RUNTIME_DIR"]) / f"webb-mask-{key[5]}.png"
    if cache.exists():
        with Image.open(cache) as old:
            if old.info.get("key") == key and old.size == image.size:
                return old.copy()

    if cached_only:
        return None
    from birefnet import matte
    result = matte(image)
    info = PngImagePlugin.PngInfo()
    info.add_text("key", key)
    write_png(result, cache, pnginfo=info)
    return result


def point(size, xy):
    return tuple(max(0, min(n - 1, int(v * n))) for n, v in zip(size, xy))


def silhouette(image, points):
    """Use a hand-drawn contour, transparency, or closed colour boundaries."""
    if len(points) >= 3:
        mask = Image.new("L", image.size)
        ImageDraw.Draw(mask).polygon([point(image.size, p) for p in points], fill=255)
        return mask

    # Work on a small proxy: join tiny gaps, then flood the background from
    # all four sides. A click instead floods just the region around the seed.
    small = image.copy()
    small.thumbnail((352, 352))
    alpha = small.getchannel("A")
    mask = None
    if alpha.getextrema()[0] < 32:
        mask = image.getchannel("A")
    else:
        try:
            mask = foreground(image, cached_only=True)
        except Exception:
            # A missing runtime or incompatible model must not block switching.
            pass
    if mask is not None:
        mask = mask.point(lambda a: 255 if a > 100 else 0)
    if mask is None or (points and not mask.getpixel(point(mask.size, points[0]))):
        rgb = np.asarray(small.convert("RGB").filter(ImageFilter.GaussianBlur(0.9)), dtype=np.int16)
        gy, gx = np.gradient(rgb.astype(np.float32), axis=(0, 1))
        contrast = np.max(np.hypot(gx, gy), axis=2)
        threshold = np.clip(np.percentile(contrast, 82) * 1.6, 12, 44)
        edges = Image.fromarray((contrast >= threshold).astype("uint8") * 255)
        edges = edges.filter(ImageFilter.MaxFilter(5))
        outside = ImageOps.expand(edges, 1)
        ImageDraw.floodfill(outside, (0, 0), 128)
        inside = np.asarray(ImageOps.crop(outside, 1)) != 128
        # Remove the dilation and reject empty line art with no enclosed area.
        mask = Image.fromarray(inside.astype("uint8") * 255)
        mask = mask.filter(ImageFilter.MinFilter(9)).filter(ImageFilter.MaxFilter(3))

        # Gaps enclosed by the subject (e.g. under a car) can still be sky
        # or ground. Reject flat colours that recur along the frame edges.
        full = np.asarray(image)[:, :, :3]
        bins = (full // 8) @ np.array([1024, 32, 1], dtype=np.int32)
        border = np.concatenate((bins[0], bins[-1], bins[:, 0], bins[:, -1]))
        common = np.bincount(border, minlength=32768) >= max(5, border.size // 120)
        mask = mask.resize(image.size, Image.Resampling.BILINEAR)
        core = (np.asarray(mask) > 128) & ~common[bins]
        # Recover low-contrast parts touching the ground, but only for
        # colours overwhelmingly on the subject side of the boundary.
        count = np.bincount(bins.ravel(), minlength=32768)
        hits = np.bincount(bins[core], minlength=32768)
        confident = (hits > 32) & (hits > 0.8 * count)
        mask = Image.fromarray((core | confident[bins]).astype("uint8") * 255)
        mask = mask.filter(ImageFilter.MinFilter(3))
        if points and not mask.getpixel(point(mask.size, points[0])):
            seed = point(small.size, points[0])
            # Open silhouettes: let a click isolate a contiguous colour.
            delta = np.max(np.abs(rgb - rgb[seed[1], seed[0]]), axis=2)
            mask = Image.fromarray((delta < 48).astype("uint8") * 255)
    if points:
        seed = point(mask.size, points[0])
        if not mask.getpixel(seed):
            return None
        from cutout_geometry import components
        labels = components(np.asarray(mask) > 0)
        mask = Image.fromarray((labels == labels[seed[1], seed[0]]).astype("uint8") * 255)
    elif not 0.025 < np.mean(np.asarray(mask) > 0) < 0.78:
        return None
    return mask.resize(image.size, Image.Resampling.BILINEAR)


def distance(seeds):
    """Two chamfer sweeps. Each row relaxes diagonals then both horizontals."""
    d = np.where(seeds, 0., 4096.).astype(np.float32)
    x = np.arange(d.shape[1], dtype=np.float32)
    for rows in (d, d[::-1]):
        for i, row in enumerate(rows):
            if i:
                prev = rows[i - 1]
                np.minimum(row, prev + 1, out=row)
                np.minimum(row[1:], prev[:-1] + 1.4142, out=row[1:])
                np.minimum(row[:-1], prev[1:] + 1.4142, out=row[:-1])
            np.minimum.accumulate(row - x, out=row)
            row += x
            np.minimum.accumulate((row + x)[::-1], out=row[::-1])
            row -= x
    return d


def field(image, points):
    mask = silhouette(image, points)
    if mask is None:
        return None
    return distances(np.asarray(mask) >= 128)


def distances(inside, outline=False):
    if not inside.any() or inside.all():
        return None
    left, top, right, bottom = Image.fromarray(inside).getbbox()
    h, w = inside.shape
    if min(right - left, bottom - top) < 3:
        return None
    # R: subpixel edge for the paper rim; G/B: outside/inside reveal clocks.
    outward = distance(inside)
    inward = distance(~inside)
    signed = np.where(inside, inward - 0.5, 0.5 - outward)
    scale = max(1, np.percentile(inward[inside], 99)) if outline else inward.max()
    data = np.stack((np.clip(0.5 + signed / 32, 0, 1),
                     outward / outward.max(), np.minimum(1, inward / scale)), axis=-1)
    atlas = Image.fromarray(np.rint(data * 255).astype("uint8"))
    bounds = [left / w, top / h, right / w, bottom / h]
    if outline:
        from wallmaps import route
        line = route(inside, outward, np.random.default_rng())
        return (atlas, line, bounds) if line else None
    return atlas, bounds


def quick_alpha(image, automatic, aspect):
    """Only prompt on salient interiors, never an unconditional centre point."""
    import mobilesam
    from cutout_geometry import clean_prompt, snap
    from wallmaps import profile

    if not all((MODEL_DIR / n).is_file() for n in mobilesam.DIGEST):
        return None
    rgb = image.convert("RGB")
    small = rgb.copy()
    small.thumbnail((96, 96))
    pixels = np.asarray(small, np.float32)
    border = np.concatenate([pixels[0], pixels[-1], pixels[:, 0], pixels[:, -1]])
    # Distance to the closest sampled edge colour. Blur to favour solid
    # interiors over isolated highlights and high-frequency texture.
    contrast = np.minimum.reduce([np.max(abs(pixels - c), axis=2) for c in border[::max(1, len(border)//48)]])
    saliency = Image.fromarray(contrast.astype("uint8")).filter(ImageFilter.GaussianBlur(2))
    weights = np.array(saliency)
    if weights.max() < 42:
        return None
    session = mobilesam.Session(rgb)
    combined = None
    try:
        if not session.ready(45):
            raise TimeoutError()
        for _ in range(3):
            y, x = np.unravel_index(weights.argmax(), weights.shape)
            if weights[y, x] < 42:
                break
            prompt = [[(x + .5) / small.width, (y + .5) / small.height, 1]]
            weights[max(0, y-6):y+7, max(0, x-6):x+7] = 0
            mask = session.predict(prompt, 0)
            if mask is None or profile(mask, automatic, aspect) is None:
                continue
            mask = clean_prompt(mask, prompt)
            region = np.asarray(mask.resize(small.size, Image.Resampling.NEAREST)) > 0
            if not region.any() or contrast[region].mean() < (36 if automatic else 24):
                continue
            weights[region] = 0
            combined = mask if combined is None else ImageChops.lighter(combined, mask)
    finally:
        session.close()
    if combined:
        return snap(rgb, combined)

def instant_maps(image, automatic, aspect):
    """A cold pick can still have alpha or a strong closed contour."""
    from wallmaps import profile
    alpha = silhouette(image, [])
    if alpha is None:
        return None
    bits = profile(alpha, automatic, aspect)
    return distances(bits, True) if bits is not None else None


def outline_maps(image, automatic, aspect, quick=False):
    from wallmaps import profile
    alpha = image.getchannel("A")
    if alpha.getextrema()[0] >= 32:
        alpha = quick_alpha(image, automatic, aspect) if quick else foreground(image)
    if alpha is None:
        return None
    bits = profile(alpha, automatic, aspect)
    return distances(bits, True) if bits is not None else None


def sticker(image, atlas):
    edge = atlas.getchannel("R").resize(image.size, Image.Resampling.BILINEAR)
    alpha = np.clip((np.asarray(edge, np.float32) - 123) * 28, 0, 255)
    image.putalpha(Image.fromarray(np.minimum(alpha, image.getchannel("A")).astype("uint8")))
    # Transparent pixels in a clipboard PNG must not carry hidden background RGB.
    image = image.crop(image.getbbox())
    clean = Image.new("RGBA", image.size)
    clean.alpha_composite(image)
    return clean


def main():
    # One private, replaceable map per shell process, never the wallpaper.
    if sys.argv[2] in ("auto", "peel", "bloom"):
        if sys.argv[2] == "auto" and sys.argv[5:] == ["--instant"]:
            from wallmaps import prepare
            print(json.dumps(prepare(Path(sys.argv[1]), "instant", geometry(), MODEL, instant_maps)))
            return
        if sys.argv[5:] not in (["--dwell"], ["--quality"]):
            raise ValueError("Missing preparation mode")
        from wallmaps import prepare
        quick = sys.argv[5] == "--dwell"
        result = prepare(Path(sys.argv[1]), sys.argv[2], geometry(), MODEL,
                         lambda *args: outline_maps(*args, quick=quick), quick)
        print(json.dumps(result))
        return
    dest = Path(os.environ["XDG_RUNTIME_DIR"]) / f"webb-cutout-{os.getppid()}.png"
    if sys.argv[2] == "[]" and len(sys.argv) == 5:
        from wallcache import lookup
        for style in ("peel", "auto"):
            hit = lookup(Path(sys.argv[1]), style, geometry(), MODEL)
            if hit and hit["outline"]:
                with tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as tmp:
                    with open(hit["path"], "rb") as src:
                        shutil.copyfileobj(src, tmp)
                os.replace(tmp.name, dest)
                print(json.dumps(dict(path=str(dest), bounds=hit["bounds"])))
                return
    copying = sys.argv[2] == "copy"
    size = 2048 if copying else 1440
    with Image.open(sys.argv[1]) as source:
        if source.width * source.height > 48_000_000:
            raise ValueError("image too large")
        source.thumbnail((size, size))
        if min(source.size) < 8:
            raise ValueError("image too small")
        image = source.convert("RGBA")
    if copying:
        with Image.open(dest) as atlas, tempfile.TemporaryFile() as tmp:
            sticker(image, atlas).save(tmp, "PNG")
            tmp.seek(0)
            subprocess.run(["wl-copy", "--type", "image/png"], stdin=tmp,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=4)
        return
    result = field(image, json.loads(sys.argv[2]))
    if result:
        atlas, bounds = result
        write_png(atlas, dest)
        print(json.dumps({"path": str(dest), "bounds": bounds}))


if __name__ == "__main__":
    import signal
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError, Image.DecompressionBombError):
        sys.exit(1)
