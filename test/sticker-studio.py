"""Synthetic session through the real pipes. No display, clipboard or user album.
Run with python3 test/sticker-studio.py [--model].
"""
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw

BIN = Path(__file__).resolve().parents[1] / "bin"
sys.path.insert(0, str(BIN))
spec = importlib.util.spec_from_file_location("studio", BIN / "sticker-studio.py")
studio = importlib.util.module_from_spec(spec)
spec.loader.exec_module(studio)
background = Image.new("L", (256, 144), 255)
ImageDraw.Draw(background).ellipse((82, 29, 174, 115), fill=0)
assert studio.backdrop(background)
ImageDraw.Draw(background).line((0, 0, 255, 0), fill=0)
assert not studio.backdrop(background)



def ask(*command):
    worker.stdin.write(json.dumps(command) + "\n")
    worker.stdin.flush()
    return json.loads(worker.stdout.readline())


def launch():
    return subprocess.Popen([sys.executable, "-B", BIN / "sticker-studio.py"], env=env,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)


def clean(png):
    with Image.open(io.BytesIO(png)) as result:
        assert result.mode == "RGBA"
        pixels = np.asarray(result)
        clear = pixels[:, :, 3] == 0
        assert clear.any() and not pixels[clear].any()
        assert not result.info
        return result.size


with tempfile.TemporaryDirectory() as scratch:
    base = Path(scratch)
    env = dict(os.environ, XDG_RUNTIME_DIR=scratch, XDG_DATA_HOME=scratch,
               PATH=scratch + os.pathsep + os.environ["PATH"])
    if "--model" in sys.argv:
        # systemd-run --user needs the real session bus for the inference cap.
        env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("DISPLAY", None)
    copy = base / "wl-copy"
    copy.write_text('#!/bin/sh\n[ "$*" = "--type image/png" ] || exit 1\ncat > "$XDG_DATA_HOME/out.png"\n')
    copy.chmod(0o700)
    scene = Image.new("RGB", (960, 540), "skyblue")
    draw = ImageDraw.Draw(scene)
    draw.rounded_rectangle((275, 120, 685, 420), 60, fill="orangered")
    draw.rounded_rectangle((315, 150, 645, 320), 46, fill="midnightblue")
    for x in (410, 550):
        draw.ellipse((x - 32, 198, x + 32, 270), fill="cyan")
    draw.ellipse((40, 200, 200, 360), fill="purple")

    with launch() as worker:
        init = json.loads(worker.stdout.readline())
        frame = Path(init["input"])
        assert frame.is_symlink() and frame.parent.stat().st_mode & 0o077 == 0
        scene.save(frame)
        captured = ask("frame")
        assert captured["size"] == list(scene.size)
        hints = Path(captured["outlines"])
        assert hints.is_symlink() and hints.parent == frame.parent
        with Image.open(hints) as outlines:
            assert outlines.mode == "L" and max(outlines.size) <= 480
            rims = np.asarray(outlines)
            assert set(np.unique(rims)) == {0, 255}
            assert rims[:, :110].any() and rims[:, 135:].any()
            assert not rims[:, 110:130].any()
        assert not frame.exists()
        assert not ask("at", .97, .8, 0)
        assert ask("at", .1, .5, 0)["box"] == [40, 200, 201, 361]
        part = ask("at", .5, .4, 1)["box"]
        assert 300 < part[0] < part[2] < 670
        for _ in range(3):
            cut = ask("at", .5, .4, 0)
            assert cut["box"] == [275, 120, 686, 421]
            assert len(cut["hits"]) == 48 * 48
        assert {p.name for p in frame.parent.iterdir()} == {
            hints.name, "cut-0.png", "cut-0.ppm", "cut-1.png", "cut-1.ppm"}
        slot = ask("keep")["slot"]
        other = ask("at", .1, .5, 0)
        assert other["path"] != cut["path"]
        assert "copied" in ask("copy", 1, 0, slot)["message"]
        assert clean((base / "out.png").read_bytes()) == (411, 301)
        assert ask("release", slot) == {}
        cut = ask("at", .5, .4, 0)
        assert ask("list") == {"items": []}
        assert "copied" in ask("copy", 1, 0)["message"]
        assert clean((base / "out.png").read_bytes()) == (411, 301)
        if "--model" in sys.argv:
            assert init["model"]
            assert ask("scan") == {"scanned": True}
            subject = ask("at", .5, .4, 0)
            assert np.max(np.abs(np.array(subject["box"]) - cut["box"])) <= 6
            refined = ask("refine")
            assert "box" in refined, refined.get("message")
            assert np.max(np.abs(np.array(refined["box"]) - cut["box"])) <= 5
        assert "Saved" in ask("save", .5, 90)["message"]
        assert "Already" in ask("save", .5, 90)["message"]
        saved, = ask("list")["items"]
        path = Path(saved)
        assert path.stat().st_mode & 0o077 == 0
        sw, sh = clean(path.read_bytes())
        assert abs(sw - 150) < 6 and abs(sh - 206) < 6
        assert ask("trace", [[.1, .4], [.2, .4], [.2, .7]])["box"] == [96, 216, 193, 379]
        assert not ask("trace", [[.1, .2], [.2, .4]])
        worker.stdin.close()
        assert worker.wait(timeout=5) == 0
    assert not frame.parent.exists()
    # Full-size exports must not accidentally use the cheap hover texture.
    with launch() as worker:
        frame = Path(json.loads(worker.stdout.readline())["input"])
        scene.resize((1920, 1080), Image.Resampling.NEAREST).save(frame)
        assert ask("frame")["size"] == [1920, 1080]
        draft = ask("at", .5, .4, 0)
        assert draft["draft"] and draft["size"][0] < 500
        final = ask("lift")
        assert "draft" not in final and final["size"][0] > 800
        assert "copied" in ask("copy", 1, 0)["message"]
        assert clean((base / "out.png").read_bytes()) == (822, 602)
        worker.stdin.close()
        assert worker.wait(timeout=5) == 0
    with launch() as worker:
        frame = Path(json.loads(worker.stdout.readline())["input"])
        assert ask("list")["items"] == [saved]
        assert not ask("load", str(base / "out.png")).get("path")
        assert ask("load", saved)["box"] == [0, 0, sw, sh]
        assert "copied" in ask("copy", 1, 0)["message"]
        assert clean((base / "out.png").read_bytes()) == (sw, sh)
        assert ask("attach", 1, 0, -1) == {"attached": saved}
        assert not (path.parent / "desktop.json").exists()
        pose = dict(x=.4, y=.5, screen="fixture", angle=30, width=.2)
        assert ask("pin", 1, 0, -1, pose)["placed"]
        manifest = path.parent / "desktop.json"
        placement, = json.loads(manifest.read_bytes())
        assert placement["angle"] == 30 and placement["screen"] == "fixture"
        assert ask("unpin", 1, 0, -1, dict(pose, previous=placement["id"]))["placed"]
        assert json.loads(manifest.read_bytes()) == [] and path.is_file()
        bed = dict(key="synthetic", screen="fixture", aspect=2, x=.2, y=.2, w=.1, h=.3)
        assert ask("pin", 1, 0, -1, dict(pose, bed=bed, angle=0, x=.8))["placed"]
        first, = json.loads(manifest.read_bytes())
        assert first["bed"] == bed
        assert ask("pin", 1, 0, -1, dict(pose, previous=first["id"], bed=None))["placed"]
        moved, = json.loads(manifest.read_bytes())
        assert moved["bed"] == bed and moved["angle"] == 30 and moved["x"] == .4
        # A later Super+S session has no active cut. Delete uses the
        # monitor-local pointer, including rotation and transparent corners.
        assert moved["file"] == path.name
        worker.stdin.close()
        assert worker.wait(timeout=5) == 0
    with launch() as worker:
        frame = Path(json.loads(worker.stdout.readline())["input"])
        point = dict(screen="fixture", x=400, y=250, width=1000, height=500)
        before = manifest.read_bytes()
        for miss in (dict(point, screen="other"), dict(point, x=20),
                     dict(point, x=382, y=89)):
            assert not ask("unpin", 1, 0, -1, miss).get("placed")
            assert manifest.read_bytes() == before
        assert ask("unpin", 1, 0, -1, point)["placed"]
        assert json.loads(manifest.read_bytes()) == [] and path.is_file()
        assert ask("list")["items"] == [saved]
        worker.terminate()
        assert worker.wait(timeout=5) == 0
    assert not frame.parent.exists()
print("sticker studio: OK")
