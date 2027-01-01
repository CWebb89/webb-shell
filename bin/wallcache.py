"""Metadata probe for a single wallpaper. No image or inference imports."""
import hashlib
import json
import os
from pathlib import Path

def entry(path, style, size, model, quick=False):
    folder = Path(os.getenv("XDG_CACHE_HOME") or Path.home() / ".cache") / "webb-shell/fields-v1"
    stat = path.stat()
    models = [model]
    if quick:
        models = [model.parent / name for name in ("mobile_sam_image_encoder.onnx", "sam_mask_decoder_multi.onnx")]
    version = tuple((m.name, m.stat().st_mtime_ns, m.stat().st_size) for m in models if m.is_file())
    identity = ("maps-v2", quick, str(path.resolve()), stat.st_size, stat.st_mtime_ns, version, style, *size)
    key = hashlib.sha256(repr(identity).encode()).hexdigest()
    return folder / (key + ".json")

def cached(meta):
    try:
        if not meta.is_file() or meta.stat().st_size > 8192:
            return None
        hit = json.loads(meta.read_bytes())
        files = [meta]
        if hit["outline"]:
            for suffix, k in (("-f.png", "path"), ("-l.png", "route")):
                p = meta.with_name(meta.stem + suffix)
                if str(p) != hit[k] or not p.is_file():
                    return None
                files.append(p)
        for p in files:
            os.utime(p)
        return hit
    except (OSError, KeyError, TypeError, ValueError):
        return None

def lookup(path, style, size, model):
    for quick in (False, True):
        hit = cached(entry(path, style, size, model, quick))
        if hit is not None:
            return hit

def probe(args):
    model = Path.home() / ".local/share/webb-shell/cutout/birefnet-general-lite.onnx"
    try:
        size = tuple(max(1, min(16384, int(n))) for n in args[2:4])
        path, style = Path(args[0]), args[1]
        hit = lookup(path, style, size, model)
        # The fast contour is a last resort, not a substitute for a
        # later MobileSAM dwell or an explicit quality preparation.
        if style == "auto" and hit is None:
            hit = cached(entry(path, "instant", size, model))
        # W with the printer selected prepares an Automatic outline. It
        # also qualifies for the one-shot Outline key, never vice versa.
        if style == "peel" and not (hit and hit["outline"]):
            strict = lookup(path, "auto", size, model)
            if strict and strict["outline"]:
                hit = strict
    except (OSError, ValueError):
        hit = None
    print(json.dumps(hit or dict(outline=False)))

if __name__ == "__main__":
    import sys
    probe(sys.argv[1:])
