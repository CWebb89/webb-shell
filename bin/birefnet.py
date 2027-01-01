"""One offline BiRefNet General Lite job. Only pixels cross the pipe."""
import fcntl
from pathlib import Path
import subprocess
import sys

from PIL import Image

ROOT = Path.home() / ".local/share/webb-shell/cutout"
MODEL = ROOT / "birefnet-general-lite.onnx"
PYTHON = ROOT / "venv/bin/python"


def matte(image):
    # This graph has a large transient working set. Never queue a second
    # copy or fall back to an uncapped run. No session/picture cache here.
    rgb = image.convert("RGB")
    with MODEL.open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        command = [
            "systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=6G",
            "-p", "MemorySwapMax=2G", "--", "bwrap", "--die-with-parent",
            "--unshare-net", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc",
            "--tmpfs", "/run", "--tmpfs", "/tmp", "--setenv", "HOME", "/tmp",
            "--setenv", "OPENBLAS_NUM_THREADS", "1", str(PYTHON), "-I", "-B",
            str(Path(__file__).resolve()), str(MODEL), str(rgb.width), str(rgb.height),
        ]
        with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as job:
            try:
                data, _ = job.communicate(rgb.tobytes(), timeout=45)
            finally:
                if job.poll() is None:
                    job.kill()
        if job.returncode or len(data) != rgb.width * rgb.height:
            raise RuntimeError("BiRefNet unavailable")
        return Image.frombytes("L", rgb.size, data)


def infer(image, model):
    import numpy as np
    import onnxruntime as ort

    ort.disable_telemetry_events()
    options = ort.SessionOptions()
    options.intra_op_num_threads = 3
    options.enable_cpu_mem_arena = False
    options.enable_mem_pattern = False
    options.add_session_config_entry("session.intra_op.allow_spinning", "0")
    session = ort.InferenceSession(model, options, providers=["CPUExecutionProvider"])
    # General Lite, Swin Tiny epoch 232: RGB NCHW, ImageNet normalization.
    rgb = image.resize((1024, 1024), Image.Resampling.BILINEAR)
    tensor = np.asarray(rgb, np.float32) / 255
    tensor -= [0.485, 0.456, 0.406]
    tensor /= [0.229, 0.224, 0.225]
    logits, = session.run(["output_image"], {"input_image": tensor.transpose(2, 0, 1)[None]})
    if logits.shape != (1, 1, 1024, 1024) or not np.isfinite(logits).all():
        raise ValueError("invalid matte")
    # Logits, even if a particular frame's values all lie between 0 and 1.
    alpha = 255 / (1 + np.exp(-np.clip(logits[0, 0], -80, 80)))
    return Image.fromarray(np.rint(alpha).astype("uint8")).resize(image.size, Image.Resampling.BICUBIC)


if __name__ == "__main__":
    size = tuple(map(int, sys.argv[2:4]))
    source = Image.frombytes("RGB", size, sys.stdin.buffer.read())
    sys.stdout.buffer.write(infer(source, sys.argv[1]).tobytes())
