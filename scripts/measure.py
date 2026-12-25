"""Turns the photographs and films of scripts/lab.sh into numbers. Usage: measure.py <lab folder>
All lengths are in points, all colours 0-255."""
import json, re, subprocess, sys
from pathlib import Path
import numpy as np
from PIL import Image

lab = Path(sys.argv[1])
def load(name): return np.asarray(Image.open(lab / f"{name}.png").convert("RGB")).astype(float)
S = load("grey0").shape[1] / 402  # pixels per point
def at(img, x, y, r=1.5):
    a = img[int((y - r) * S):int((y + r) * S) + 1, int((x - r) * S):int((x + r) * S) + 1]
    return a.reshape(-1, 3).mean(0)
def say(name, value): print(f"M {name} {json.dumps(value)}")
def r(v, n=1): return [round(float(x), n) for x in np.ravel(v)]

say("scale", S); print((lab / "device.txt").read_text())
POINTS = {"bar": (170, 103), "circle": (343, 103), "panel": (200, 290), "small": (115, 510), "capsule": (290, 479), "clear": (200, 630), "tinted": (200, 720)}
FLAT = ["grey0", "grey15", "grey30", "grey45", "grey60", "grey75", "grey90", "grey100", "red", "green", "blue"]
for look in ("light", "dark"):
    for scene in FLAT:
        img = load(f"{scene}-{look}")
        say(f"flat {look} {scene}", {"plain": r(at(load(scene), 20, 440), 0), **{k: r(at(img, *p), 0) for k, p in POINTS.items()}})
    # From outside to inside across the left edge of the panel and the top of bar and panel, every half point.
    for scene in ("grey0", "grey45", "grey100"):
        img = load(f"{scene}-{look}")
        say(f"edge {look} {scene} panel-left", r([img[int(290 * S), int(x * S)].mean() for x in np.arange(20, 72, .5)], 0))
        say(f"edge {look} {scene} panel-top", r([img[int(y * S), int(200 * S)].mean() for y in np.arange(140, 192, .5)], 0))
        say(f"edge {look} {scene} panel-bottom", r([img[int(y * S), int(200 * S)].mean() for y in np.arange(388, 440, .5)], 0))
        say(f"edge {look} {scene} bar-top", r([img[int(y * S), int(170 * S)].mean() for y in np.arange(68, 138, .5)], 0))
        say(f"edge {look} {scene} corner", r([img[int((160 + t) * S), int((40 + t) * S)].mean() for t in np.arange(-6, 30, .5)], 0))
    # Red minus blue on the ramp tells where the light came from.
    img, plain = load(f"rampx-{look}"), load("rampx")
    def tone(a): return a[..., 0] - a[..., 2]
    inside = lambda im, y, xs: [tone(im[int(y * S) - 1:int(y * S) + 2, int(x * S)]).mean() for x in xs]
    say(f"ramp plain", r(inside(plain, 290, np.arange(20, 382, 10))))
    say(f"ramp {look} panel", r(inside(img, 290, np.arange(20, 382, 10))))
    say(f"ramp {look} panel-left", r(inside(img, 290, np.arange(36, 90, 1))))
    say(f"ramp {look} bar-left", r(inside(img, 103, np.arange(36, 90, 1))))
    say(f"ramp {look} clear-left", r(inside(img, 630, np.arange(36, 90, 1))))
    say(f"ramp {look} small-left", r(inside(img, 510, np.arange(36, 90, 1))))
    img, plain = load(f"rampy-{look}"), load("rampy")
    column = lambda im, x, ys: [tone(im[int(y * S), int(x * S) - 1:int(x * S) + 2]).mean() for y in ys]
    say(f"rampy plain", r(column(plain, 20, np.arange(76, 130, 1))))
    say(f"rampy {look} bar", r(column(img, 170, np.arange(76, 130, 1))))
    say(f"rampy {look} clear", r(column(img, 200, np.arange(596, 664, 1))))
    # How much of a pattern survives, and how wide a hard edge becomes.
    for scene in ("check4", "check16", "check48"):
        img = load(f"{scene}-{look}")
        def spread(x, y, w, h):
            a = img[int(y * S):int((y + h) * S), int(x * S):int((x + w) * S)].mean(-1); return round(float(a.std()), 1)
        say(f"contrast {look} {scene}", {"plain": round(float(load(scene)[int(850 * S):, :].mean(-1).std()), 1), "bar": spread(90, 97, 160, 12), "panel": spread(90, 210, 220, 160), "clear": spread(90, 620, 220, 20), "small": spread(70, 490, 90, 40)})
    img = load(f"edge-{look}")
    for k, y in (("panel", 290), ("bar", 103), ("clear", 630)):
        say(f"step {look} {k}", r([img[int(y * S), int(x * S)].mean() for x in np.arange(161, 242, 2)], 0))
    # Pairs of circles: how far down the middle the glass between them reaches.
    img, plain = load(f"merge-{look}"), load("check16")
    for i in range(8):
        x, y = 156 + 2 * i, 98 + 90 * i
        gap = np.abs(img - plain).mean(-1)[int((y - 34) * S):int((y + 34) * S), int(x * S) - 1:int(x * S) + 2].mean(1) > 25
        say(f"neck {look} gap={4 * i}", round(float(gap.sum() / S), 1))

def film(name):
    path = str(lab / f"{name}.mp4")
    times = [float(t) for t in re.findall(r"[\d.]+", subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v", "-show_entries", "frame=pts_time", "-of", "csv=p=0", path], capture_output=True, text=True).stdout)]
    h = round(load("grey0").shape[0] / S)
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-fps_mode", "passthrough", "-vf", f"scale=402:{h}:flags=area", "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True).stdout
    frames = np.frombuffer(raw, np.uint8).reshape(-1, h, 402).astype(float)
    return times[:len(frames)], frames
plain = np.asarray(Image.open(lab / "check16.png").convert("L").resize((402, round(load("grey0").shape[0] / S)), Image.BOX)).astype(float)

def box(frame, y0=0, y1=None):
    """Where the picture is not the bare background."""
    mask = np.abs(frame - plain) > 45
    mask[:26, :26] = False
    mask = mask[y0:y1]
    rows, cols = np.flatnonzero(mask.sum(1) > 5), np.flatnonzero(mask.sum(0) > 5)
    if len(rows) == 0 or len(cols) == 0: return None
    return [int(cols[0]), int(rows[0]) + y0, int(cols[-1] - cols[0] + 1), int(rows[-1] - rows[0] + 1)]

for name in ("morph", "smooth", "appear"):
    times, frames = film(name)
    flag = frames[:, 4:20, 4:20].mean((1, 2)) > 128
    starts = [i for i in range(1, len(flag)) if flag[i] != flag[i - 1]]
    say(f"film {name}", {"frames": len(frames), "seconds": times[-1], "starts": [round(times[i], 3) for i in starts]})
    # The first changes are the app starting.
    for i in starts[-6:-4]:
        # The square fades with the same animation, so the movement began before it turned.
        begin = next(j for j in range(len(times)) if times[j] >= times[i] - 0.5)
        t0 = times[begin]
        rows, last = [], None
        for j in range(begin, len(frames)):
            if times[j] - t0 > 1.2: break
            b = box(frames[j])
            level = round(float(frames[j][440:460, 190:210].mean()))
            if (b, level) != last: rows.append([round((times[j] - t0) * 1000), b, level])
            last = (b, level)
        say(f"move {name} {'on' if flag[i] else 'off'}", rows)
for name, areas in (("press", ((0, 420), (420, None))), ("menu", ((0, None),))):
    times, frames = film(name)
    for a in areas:
        rows, last = [], None
        for t, f in zip(times, frames):
            b = box(f, *a)
            if b != last: rows.append([round(t * 1000), b])
            last = b
        say(f"touch {name} {a}", rows[:260])
