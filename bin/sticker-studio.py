#!/usr/bin/env python3
"""One freeze or album session. JSON lines over inherited pipes; no listener."""
import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageOps

from birefnet import MODEL, PYTHON, matte
import mobilesam
from wallmaps import contour
from cutout_geometry import clean_prompt, components, snap, square_filter

LIBRARY = Path(os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share") / "webb-shell/stickers"
MAX_CARDS = 120
BUDGET = 256 << 20
MAX_SIDE = 2560
PAD = 32


def regions(frame):
    """Closed contours at two contrast scales plus their interior colour islands."""
    proxy = frame.copy()
    proxy.thumbnail((480, 480), Image.Resampling.BILINEAR)
    rgb = np.asarray(proxy.filter(ImageFilter.GaussianBlur(0.65)), dtype=np.float32)
    dy, dx = np.gradient(rgb, axis=(0, 1))
    strength = np.maximum(np.abs(dx), np.abs(dy)).max(axis=2)
    for threshold in (12, 30):
        flat = components(strength < threshold)
        outside = np.unique(np.concatenate((flat[0], flat[-1], flat[:, 0], flat[:, -1])))
        closed = ~np.isin(flat, outside)
        # Boundary pixels belong to neither flat region. Roll them back before
        # separating adjacent objects, so an edge network isn't one sticker.
        interior = square_filter(closed | (flat == 0), 2, np.minimum)
        yield components(interior), True
        flat[~closed] = 0
        yield flat, False


def outlines(layers):
    """Bound the passive hints to distinct, sizeable closed regions. No
    extra inference, no RGB from the frame and no per-object textures."""
    h, w = layers[0][0].shape
    occupied = np.zeros((h, w), dtype=bool)
    rims = np.zeros_like(occupied)
    found = 0
    for labels, whole in layers:
        if not whole:
            continue
        sizes = np.bincount(labels.ravel())
        valid = np.flatnonzero((sizes >= max(48, h*w//600)) & (sizes < h*w*.65))
        for label in valid[np.argsort(-sizes[valid])[:24]]:
            if not label:
                continue
            island = labels == label
            if (island & occupied).sum() > sizes[label] * .5:
                continue
            occupied |= island
            rims |= island & ~square_filter(island.copy(), 1, np.minimum)
            found += 1
            if found >= 12:
                break
        if found >= 12:
            break
    if found:
        return Image.fromarray(rims.astype("uint8") * 255)


def pick(layers, x, y, level):
    h, w = layers[0][0].shape
    px, py = int(x * w), int(y * h)
    options = []
    for labels, whole in layers:
        label = int(labels[py, px])
        if not label:
            continue
        inside = labels == label
        count = int(inside.sum())
        if 20 <= count <= h * w * 0.78:
            options.append((whole, count, label, labels))
    if not options:
        return None
    options.sort(key=lambda o: o[:2], reverse=True)
    distinct = []
    for option in options:
        if not distinct or option[1] < distinct[-1][1] * .93:
            distinct.append(option)
    whole, _, label, labels = distinct[level % len(distinct)]
    mask = Image.fromarray((labels == label).astype("uint8") * 255)
    return mask if whole else mask.filter(ImageFilter.MaxFilter(5))


def backdrop(mask):
    # A negative-space SAM answer often wraps the entire screen with
    # holes around objects. Leave that surface available to pull.
    a = np.asarray(mask) > 0
    return all(edge.mean() > .65 for edge in (a[0], a[-1], a[:, 0], a[:, -1]))


def snapped_cut(frame, mask):
    # The source can be 4K. Work on the prompt's bounding rectangle plus
    # enough proxy pixels for both sides of the edge normal, not the desktop.
    box = mask.getbbox()
    if not box:
        return None
    w, h = mask.size
    u, v = frame.width / w, frame.height / h
    x = max(0, int((box[0] - 6) * u))
    y = max(0, int((box[1] - 6) * v))
    right = min(frame.width, round((box[2] + 6) * u))
    bottom = min(frame.height, round((box[3] + 6) * v))
    local = mask.crop((max(0, box[0] - 6), max(0, box[1] - 6), min(w, box[2] + 6), min(h, box[3] + 6)))
    region = frame.crop((x, y, right, bottom))
    cut = selected(region, snap(region, local))
    if cut:
        image, (l, t, r, b) = cut
        return image, (x + l, y + t, x + r, y + b)


def selected(frame, mask):
    # Keep soft alpha at the boundary, but don't leave RGB from the desktop
    # hidden in transparent texels, metadata or outside the selected crop.
    alpha = mask.resize(frame.size, Image.Resampling.BILINEAR)
    box = alpha.getbbox()
    if not box or min(box[2] - box[0], box[3] - box[1]) < 3:
        return None
    crop = frame.crop(box).convert("RGBA")
    crop.putalpha(alpha.crop(box))
    result = Image.new("RGBA", crop.size)
    result.alpha_composite(crop)
    return result, box


class Subjects:
    """Reuse one on-demand matte, not the model. Split disconnected subjects
    on a proxy but keep the original soft alpha for the selected island."""
    def __init__(self, alpha):
        self.alpha = alpha.point(lambda a: 0 if a < 8 else a)
        small = self.alpha.copy()
        small.thumbnail((640, 640))
        self.labels = components(np.asarray(small) >= 128)
        self.counts = np.bincount(self.labels.ravel())

    def at(self, x, y):
        h, w = self.labels.shape
        index = self.labels[int(y * h), int(x * w)]
        if not index or not 12 <= self.counts[index] < w * h * .96:
            return None
        island = Image.fromarray((self.labels == index).astype("uint8") * 255)
        gate = island.filter(ImageFilter.MaxFilter(5)).resize(self.alpha.size, Image.Resampling.NEAREST)
        return Image.composite(self.alpha, Image.new("L", self.alpha.size), gate)


def refine(frame, box):
    # A crop makes the chosen subject salient instead of asking the model to
    # distinguish a small object from every other subject on the desktop.
    x, y, r, b = box
    pad = max(16, round(max(r - x, b - y) * 0.18))
    area = max(0, x - pad), max(0, y - pad), min(frame.width, r + pad), min(frame.height, b + pad)
    alpha = matte(frame.crop(area)).point(lambda a: 0 if a < 8 else a)
    mask = Image.new("L", frame.size)
    mask.paste(alpha, area)
    if not mask.point(lambda a: 255 if a >= 128 else 0).getbbox():
        return None
    return selected(frame, mask)


def render(image, zoom, angle):
    scale = min(max(float(zoom), 0.1), 4, MAX_SIDE / max(image.size))
    if scale != 1:
        image = image.resize(tuple(max(1, round(v * scale)) for v in image.size), Image.Resampling.LANCZOS)
    if angle % 360:
        image = image.rotate(-angle, resample=Image.Resampling.BICUBIC, expand=True)
    image = image.crop(image.getbbox())
    image.thumbnail((MAX_SIDE, MAX_SIDE))
    clean = Image.new("RGBA", image.size)
    clean.alpha_composite(image)
    out = io.BytesIO()
    clean.save(out, "PNG")
    return out.getvalue()


def cards():
    if not LIBRARY.is_dir():
        return []
    paths = [p for p in LIBRARY.iterdir() if re.fullmatch(r"[0-9a-f]{64}\.png", p.name)
             and not p.is_symlink() and p.is_file()]
    return sorted(paths, key=lambda p: p.stat().st_mtime_ns, reverse=True)


def save(data):
    LIBRARY.mkdir(parents=True, mode=0o700, exist_ok=True)
    dest = LIBRARY / (hashlib.sha256(data).hexdigest() + ".png")
    fd = os.open(LIBRARY, os.O_DIRECTORY | os.O_RDONLY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        existing = cards()
        if dest in existing:
            return "Already in collection"
        if len(existing) >= MAX_CARDS or sum(p.stat().st_size for p in existing) + len(data) > BUDGET:
            return "Collection full · no stickers removed"
        with tempfile.NamedTemporaryFile(dir=LIBRARY) as tmp:
            tmp.write(data)
            tmp.flush()
            os.link(tmp.name, dest)
    finally:
        os.close(fd)
    return "Saved to collection"


def pin_at(pins, point):
    """Hit the uppermost opaque sticker pixel, in Background's local space."""
    for pin in reversed(pins):
        if pin["screen"] != point["screen"] or not re.fullmatch(r"[0-9a-f]{64}\.png", pin["file"]):
            continue
        path = LIBRARY / pin["file"]
        if path.is_symlink() or not path.is_file():
            continue
        dx = point["x"] - pin["x"] * point["width"]
        dy = point["y"] - pin["y"] * point["height"]
        angle = np.deg2rad(pin["angle"])
        c, s = np.cos(angle), np.sin(angle)
        with Image.open(path) as png:
            if max(png.size) > MAX_SIDE or png.mode != "RGBA":
                continue
            scale = pin["width"] * point["width"] / png.width
            if not scale > 0:
                continue
            x = (dx*c + dy*s) / scale + png.width / 2
            y = (dy*c - dx*s) / scale + png.height / 2
            if 0 <= x < png.width and 0 <= y < png.height and png.getpixel((int(x), int(y)))[3] > 32:
                return pin["id"]
    return None


def desktop(data, pose, remove=False):
    """Placements are references. Moving or unpinning never edits a saved PNG."""
    manifest = LIBRARY / "desktop.json"
    previous = pose.get("previous", "")
    if remove and not manifest.is_file():
        return dict(message="No sticker here")
    if not remove:
        message = save(data)
        name = hashlib.sha256(data).hexdigest() + ".png"
        if not (LIBRARY / name).is_file():
            return dict(message=message)
    lock = os.open(LIBRARY, os.O_DIRECTORY | os.O_RDONLY)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX)
        pins = json.loads(manifest.read_bytes()) if manifest.exists() else []
        if not isinstance(pins, list):
            raise ValueError()
        if remove:
            if not previous:
                previous = pin_at(pins, pose)
            if not previous or not any(p["id"] == previous for p in pins):
                return dict(message="No sticker here")
        prior = next((p for p in pins if p["id"] == previous), None)
        pins = [p for p in pins if p["id"] != previous]
        if not remove:
            if len(pins) >= 12:
                return dict(message="Desktop full · unpin a sticker first")
            pins.append(dict(id=os.urandom(12).hex(), file=name, screen=pose["screen"],
                             x=max(0, min(1, pose["x"])), y=max(0, min(1, pose["y"])),
                             width=max(.01, min(1.5, pose["width"])), angle=pose["angle"] % 360))
            # Repositioning moves only the sticker. Its source stays fixed.
            bed = (prior or pose).get("bed")
            if bed:
                pins[-1]["bed"] = bed
        with tempfile.NamedTemporaryFile(dir=LIBRARY, delete=False) as temp:
            temp.write(json.dumps(pins, allow_nan=False).encode())
        os.replace(temp.name, manifest)
    finally:
        os.close(lock)
    return dict(placed=True, message="Unpinned" if remove else "Saved and pinned")


class Studio:
    def __init__(self, folder):
        self.folder = folder
        # Only private links live in the runtime directory. Even SIGKILL
        # cannot leave a readable frame or rejected selection on disk.
        self.buffers = {}
        self.input = self.buffer("frame.ppm")
        self.frame = self.cut = None
        self.layers = self.subjects = None
        self.slot = 0
        self.held = {}
        self.sam = None
        self.requested_sam = False
        self.proxy = self.mask = None

    def close(self):
        if self.sam:
            self.sam.close()
            self.sam = None

    def hover(self, x, y, level, extra):
        if self.sam:
            try:
                if self.sam.ready():
                    points = [[x, y, 1], *extra]
                    mask = self.sam.predict(points, level)
                    if mask is not None and not level and not extra and backdrop(mask):
                        mask = None
                    if mask is not None:
                        # A single SAM answer shouldn't make the part wheel
                        # inert on nested flat shapes such as icons and eyes.
                        if level and not extra and self.sam.stats["count"] == 1:
                            part = pick(self.layers, x, y, level)
                            if part and np.asarray(part).mean() < .93 * np.asarray(mask).mean():
                                return self.candidate(part)
                        return self.candidate(clean_prompt(mask, points))
                    if extra:
                        return dict(self.preview(None), message="No match for those points · try again")
                else:
                    mask = pick(self.layers, x, y, level)
                    preview = self.candidate(mask)
                    return dict(preview, encoding=True)
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
                self.close()
        if extra:
            return dict(self.preview(None), message="Point selection unavailable", unavailable=True)
        mask = pick(self.layers, x, y, level)
        result = self.candidate(mask)
        if self.requested_sam and not self.sam:
            result["unavailable"] = True
        return result

    def buffer(self, name):
        path = self.folder / name
        if name not in self.buffers:
            handle = tempfile.TemporaryFile(dir=self.folder)
            self.buffers[name] = handle
            path.symlink_to(f"/proc/{os.getpid()}/fd/{handle.fileno()}")
        return path

    def candidate(self, mask):
        # Keep the exact prompt mask until the grab. The preview and final
        # cut both snap edges, but only the latter touches original pixels.
        cut = snapped_cut(self.proxy, mask) if mask else None
        if not cut or self.proxy is self.frame:
            return self.preview(cut)
        image, box = cut
        scale = self.frame.width / self.proxy.width
        box = tuple(round(v * scale) for v in box)
        result = self.preview((image, box), scale)
        self.mask = mask
        return dict(result, draft=True)

    def materialize(self):
        if self.mask is not None:
            cut = snapped_cut(self.frame, self.mask)
            if not cut:
                raise ValueError("Empty selection")
            self.cut = cut
            self.mask = None
        return self.cut

    def preview(self, cut, scale=1):
        self.mask = None
        self.cut = cut
        if not cut:
            return {}
        image, box = cut
        self.slot = next(i for i in range(10) if i != self.slot and i not in self.held)
        path = self.buffer(f"cut-{self.slot}.png")
        self.buffer(f"cut-{self.slot}.ppm")
        # The second texture supplies a continuous die-cut rim and two shadow
        # radii without a full-screen blur or a pile of per-fragment lookups.
        pad = max(6, round(PAD / scale))
        art = ImageOps.expand(image, pad)
        art.thumbnail((1536, 1536))
        a = art.getchannel("A")
        small = a.copy()
        small.thumbnail((400, 400))
        pathmap = contour(np.asarray(small) >= 96, 2)
        field = Image.merge("RGB", (a.filter(ImageFilter.GaussianBlur(max(.8, 2 / scale))),
                                    a.filter(ImageFilter.GaussianBlur(8 / scale)),
                                    pathmap.resize(a.size) if pathmap else Image.new("L", a.size, 255)))
        art.save(path, compress_level=0)
        field.save(path.with_suffix(".ppm"))
        grid = np.asarray(a.resize((48, 48))) > 32
        return dict(path=str(path), field=str(path.with_suffix(".ppm")), box=box,
                    size=art.size, pad=pad * scale, hits="".join("1" if v else "0" for v in grid.flat))

    def handle(self, cmd):
        op = cmd[0]
        if op == "frame":
            with Image.open(self.input) as source:
                self.input.unlink()
                self.buffers.pop(self.input.name).close()
                if min(source.size) < 16 or max(source.size) > 8192 or source.width * source.height > 34_000_000:
                    raise ValueError()
                source.thumbnail((4096, 4096))
                self.frame = source.convert("RGB")
            self.proxy = self.frame
            if max(self.frame.size) > 1024:
                ratio = 720 / max(self.frame.size)
                size = tuple(max(2, round(v * ratio)) for v in self.frame.size)
                self.proxy = self.frame.resize(size, Image.Resampling.BOX)
            self.layers = list(regions(self.proxy))
            if cmd[1:] == ["sam"] and all((mobilesam.ROOT / n).is_file() for n in mobilesam.DIGEST):
                try:
                    self.requested_sam = True
                    self.sam = mobilesam.Session(self.frame)
                except (OSError, subprocess.SubprocessError):
                    pass
            result = dict(size=self.frame.size, sam=self.sam is not None)
            hints = outlines(self.layers)
            if hints:
                path = self.buffer("outlines.png")
                hints.save(path, compress_level=0)
                result["outlines"] = str(path)
            return result
        if op == "ready":
            if self.sam:
                try:
                    return dict(encoding=not self.sam.ready())
                except (OSError, ValueError):
                    self.close()
            return dict(unavailable=True)
        if op == "lift":
            return self.preview(self.materialize())
        if op == "keep":
            self.materialize()
            if not self.cut or len(self.held) >= 8 or sum(
                    im.width * im.height for im in [*self.held.values(), self.cut[0]]) > 12_000_000:
                return dict(message="Desk full · save or reset a sticker")
            self.held[self.slot] = self.cut[0]
            return dict(slot=self.slot)
        if op == "release":
            self.held.pop(cmd[1], None)
            return {}
        if op == "list":
            return dict(items=[str(p) for p in cards()[:MAX_CARDS]])
        if op == "load":
            path = Path(cmd[1])
            if path not in cards():
                raise ValueError()
            with Image.open(path) as saved:
                if max(saved.size) > MAX_SIDE:
                    raise ValueError()
                return self.preview((saved.convert("RGBA"), (0, 0, *saved.size)))
        if op == "scan":
            if self.subjects is None:
                self.subjects = Subjects(matte(self.frame))
            return dict(scanned=True)
        if op == "at":
            x, y, level = cmd[1:4]
            extra = cmd[4] if len(cmd) > 4 else []
            if not (0 <= x < 1 and 0 <= y < 1):
                return self.preview(None)
            if self.subjects and not extra:
                subject = self.subjects.at(x, y)
                if subject and not level:
                    return self.preview(selected(self.frame, subject))
                if subject:
                    level -= 1 if level > 0 else -1
            return self.hover(x, y, level, extra)
        if op == "trace":
            mask = Image.new("L", self.frame.size)
            points = [(x * mask.width, y * mask.height) for x, y in cmd[1][:4096]]
            if len(points) >= 3:
                ImageDraw.Draw(mask).polygon(points, fill=255)
            return self.preview(selected(self.frame, mask))
        if op == "refine":
            cut = refine(self.frame, self.cut[1])
            return self.preview(cut) if cut else dict(message="No foreground found · kept your selection")
        if op == "unpin":
            return desktop(None, cmd[4], remove=True)
        if op in ("copy", "save", "pin", "attach"):
            image = self.held[cmd[3]] if len(cmd) > 3 and cmd[3] >= 0 else self.materialize()[0]
            if op == "pin":
                return desktop(render(image, 1, 0), cmd[4])
            if op == "attach":
                # Only a deliberately dropped transparent cutout is kept.
                # Neither the destination window nor its identity goes on disk.
                data = render(image, 1, 0)
                message = save(data)
                dest = LIBRARY / (hashlib.sha256(data).hexdigest() + ".png")
                return dict(attached=str(dest)) if dest.is_file() else dict(message=message)
            data = render(image, *cmd[1:3])
            if op == "save":
                return dict(message=save(data))
            subprocess.run(["wl-copy", "--type", "image/png"], input=data,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=5)
            return dict(message="Transparent PNG copied")
        raise ValueError()


def main():
    os.umask(0o077)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    with tempfile.TemporaryDirectory(prefix="webb-studio-", dir=os.environ["XDG_RUNTIME_DIR"]) as folder:
        studio = Studio(Path(folder))
        import atexit
        atexit.register(studio.close)
        print(json.dumps(dict(input=str(studio.input), model=MODEL.is_file() and PYTHON.is_file())), flush=True)
        for line in sys.stdin:
            cmd = json.loads(line)
            try:
                result = studio.handle(cmd)
            except (ValueError, KeyError, OSError, RuntimeError, subprocess.SubprocessError):
                result = dict(message={"copy": "Copy failed · check wl-copy",
                                       "scan": "Scan unavailable · try tracing",
                                       "refine": "Refinement unavailable · kept your selection",
                                       "save": "Could not save sticker"}.get(cmd[0], "Sticker unavailable"))
            print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
