"""Acly/MobileSAM (MIT export of Apache-2.0 MobileSAM, Zhang et al.).
Stage the two files from BASE, then explicitly run --install DIRECTORY.
Only the standard four-mask decoder works here, not a cropped 16:9 graph.
"""
from collections import OrderedDict
import hashlib
import json
import os
from pathlib import Path
import resource
import select
import subprocess
import sys
import tempfile
import time
import threading

import numpy as np
from PIL import Image

ROOT = Path.home() / ".local/share/webb-shell/cutout"
BASE = "https://huggingface.co/Acly/MobileSAM/resolve/0d3b403339b4674a82493d5e97964dd78089ddc8/"
ENC = "mobile_sam_image_encoder.onnx"
DEC = "sam_mask_decoder_multi.onnx"
DIGEST = {
    ENC: "580f5fb648ea1062c0aabc26217aed56921985f03f0cbbd852bba81d760cc749",
    DEC: "8976b90a87ba50a6a72217a5ff994f7d25ce16f2229fcc1ed259e1294c622ffe",
}


def verified(path):
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != DIGEST[path.name]:
            raise ValueError("Incorrect MobileSAM model: " + path.name)


def install(folder):
    if not (ROOT / "venv/bin/python").is_file():
        raise SystemExit("Missing cutout environment")
    for name in DIGEST:
        verified(folder / name)
        if (ROOT / name).exists():
            verified(ROOT / name)
    for name in DIGEST:
        dest = ROOT / name
        if not dest.exists():
            with tempfile.NamedTemporaryFile(dir=ROOT) as tmp:
                data = (folder / name).read_bytes()
                if hashlib.sha256(data).hexdigest() != DIGEST[name]:
                    raise ValueError(name)
                tmp.write(data)
                tmp.flush()
                os.link(tmp.name, dest)


def proxy_size(frame):
    return tuple(max(1, round(n * 1024 / max(frame.size))) for n in frame.size)

def proxy(frame):
    # Dynamic HWC input. Acly embeds normalization and bottom/right padding.
    return frame.resize(proxy_size(frame), Image.Resampling.BILINEAR)


def candidates(logits, scores, points):
    # Ignore padded rows/columns before ranking. A valid answer must honour
    # both kinds of prompts, and survive a small logit threshold change.
    h, w = logits.shape[1:]
    answers = []
    for mask, quality in zip(logits, scores):
        if not np.isfinite(quality) or quality < .48:
            continue
        region = mask > 0
        if not .0004 < region.mean() < .84:
            continue
        if any(region[int(y * h), int(x * w)] != bool(label) for x, y, label in points):
            continue
        stability = (mask > .6).sum() / max(1, (mask > -.6).sum())
        if stability > .56:
            answers.append((quality + .2 * stability, region))
    distinct = []
    for _, region in sorted(answers, key=lambda a: a[0], reverse=True):
        if all((region & other).sum() < .91 * (region | other).sum() for other in distinct):
            distinct.append(region)
    return distinct


def serve(folder, width, height):
    import onnxruntime as ort

    ort.disable_telemetry_events()
    options = ort.SessionOptions()
    options.intra_op_num_threads = 4
    options.add_session_config_entry("session.intra_op.allow_spinning", "0")

    def session(name):
        verified(folder / name)
        return ort.InferenceSession(str(folder / name), options, providers=["CPUExecutionProvider"])

    stream = sys.stdin.buffer
    image = np.frombuffer(stream.read(width * height * 3), np.uint8).reshape(height, width, 3)
    encoder = session(ENC)
    start = time.perf_counter()
    embedding, = encoder.run(["image_embeddings"], {"input_image": image.astype(np.float32)})
    elapsed = time.perf_counter() - start
    del encoder, image
    if embedding.shape != (1, 256, 64, 64):
        raise ValueError("Unexpected embedding")
    decoder = session(DEC)
    feeds = dict(image_embeddings=embedding, mask_input=np.zeros((1, 1, 256, 256), np.float32),
                 has_mask_input=np.zeros(1, np.float32), orig_im_size=np.array([height, width], np.float32))
    print(json.dumps({"encode": elapsed}), flush=True)
    run = ort.RunOptions()
    run.only_execute_path_to_fetches = True
    for line in stream:
        points = json.loads(line)
        coords = [[x * width, y * height] for x, y, _ in points] + [[0, 0]]
        labels = [p[2] for p in points] + [-1]
        feeds.update(point_coords=np.array([coords], np.float32), point_labels=np.array([labels], np.float32))
        start = time.perf_counter()
        scores, low = decoder.run(["iou_predictions", "low_res_masks"], feeds, run)
        elapsed = time.perf_counter() - start
        valid = low[0, :, :max(1, round(height / 4)), :max(1, round(width / 4))]
        masks = candidates(valid, scores[0], points)
        print(json.dumps(dict(shape=valid.shape[1:], decode=elapsed, count=len(masks),
                              rss=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)), flush=True)
        for mask in masks:
            sys.stdout.buffer.write(mask.tobytes())
        sys.stdout.buffer.flush()


class Session:
    """One offline CPU child per freeze. No screen data, files or socket in argv."""
    def __init__(self, frame):
        size = proxy_size(frame)
        cmd = ["systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=6G",
               "-p", "MemorySwapMax=2G", "--", "bwrap", "--die-with-parent", "--unshare-net",
               "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/run",
               "--tmpfs", "/tmp", "--setenv", "HOME", "/tmp", "--setenv", "OPENBLAS_NUM_THREADS", "1",
               str(ROOT / "venv/bin/python"), "-I", "-B", str(Path(__file__).resolve()),
               "--serve", str(ROOT), str(size[0]), str(size[1])]
        self.child = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.DEVNULL)
        self.encoded = None
        self.deadline = time.monotonic() + 45
        self.cache = OrderedDict()
        # The child's imports take much longer than a pipe buffer can hide.
        # Never make frame acknowledgement depend on the reader being ready.
        def feed():
            try:
                self.child.stdin.write(proxy(frame).tobytes())
                self.child.stdin.flush()
            except (OSError, ValueError):
                pass
        self.writer = threading.Thread(target=feed, daemon=True)
        self.writer.start()

    def ready(self, wait=0):
        if self.encoded is None:
            if not select.select([self.child.stdout], [], [], wait)[0]:
                if time.monotonic() > self.deadline:
                    raise TimeoutError()
                return False
            self.encoded = json.loads(self.child.stdout.readline())["encode"]
        return True

    def predict(self, points, level):
        if not 1 <= len(points) <= 16 or not all(0 <= x < 1 and 0 <= y < 1 and label in (0, 1)
                                                for x, y, label in points):
            raise ValueError("Invalid prompts")
        key = tuple(map(tuple, points))
        if key not in self.cache:
            self.child.stdin.write((json.dumps(points) + "\n").encode())
            self.child.stdin.flush()
            if not select.select([self.child.stdout], [], [], 5)[0]:
                raise TimeoutError()
            stats = json.loads(self.child.stdout.readline())
            h, w = stats["shape"]
            masks = []
            for _ in range(stats["count"]):
                bits = np.frombuffer(self.child.stdout.read(h * w), np.uint8).reshape(h, w)
                if min(h, w) >= 2:
                    masks.append(Image.fromarray(bits * 255))
            if len(self.cache) >= 12:
                self.cache.popitem(last=False)
            self.cache[key] = stats, masks
        self.stats, masks = self.cache[key]
        self.cache.move_to_end(key)
        return masks[level % len(masks)] if masks else None

    def close(self):
        if self.child.poll() is None:
            self.child.terminate()
        try:
            self.child.wait(timeout=1)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
        self.writer.join()
        try:
            self.child.stdin.close()
        except BrokenPipeError:
            pass
        self.child.stdout.close()
        self.cache.clear()


if __name__ == "__main__":
    if sys.argv[1:2] == ["--install"]:
        install(Path(sys.argv[2]))
    elif sys.argv[1:2] == ["--serve"]:
        serve(Path(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]))
