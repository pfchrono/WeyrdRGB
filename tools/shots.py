#!/usr/bin/env python3
"""Pictures of every tab for the README, made from the window's own page with sample data.

    python -X utf8 tools/shots.py            all of them, into docs/
    python -X utf8 tools/shots.py mic        only docs/mic.png

Runs tools/mock/srv.py and Microsoft Edge without a window; nothing of this PC is in the pictures.
"""
import concurrent.futures
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SITE = "http://127.0.0.1:8772"
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
# picture: height of a view and the views, as srv.py takes them
SHEETS = {
    "main": (800, ["shot=rgb", "shot=mix", "shot=sound"]),
    "lights": (1680, ["shot=rgb"]),
    "sound": (1240, ["shot=mix", "shot=sound"]),
    "microphone": (1560, ["shot=micTab", "shot=micTab,st=denoise", "shot=micTab,st=comp"]),
    "settings": (1000, ["shot=settings", "shot=settings,sub=gen", "shot=settings,sub=look"]),
    "about": (1000, ["shot=settings,sub=about", "shot=settings,sub=help"]),
    "settings-more": (1000, ["shot=settings,sub=dev", "shot=settings,sub=hs", "shot=settings,sub=keys"]),
}
RAINBOW = {"fx": "rainbow", "c1": "#8A2BFF", "c2": "#00D0FF", "speed": 50}


def look(fx, c1, c2="#00D0FF"):
    return {"fx": fx, "c1": c1, "c2": c2, "speed": 50}


def post(path, body):
    urllib.request.urlopen(urllib.request.Request(SITE + path, json.dumps(body).encode(), {"Content-Type": "application/json"})).read()


def sample():
    s = json.load(urllib.request.urlopen(SITE + "/api/state"))
    version = re.search(r'^version = "(.+?)"', open(os.path.join(ROOT, "rust", "Cargo.toml"), encoding="utf-8").read(), re.M)[1]
    devs = [
        ("ASUS PRIME X570-PRO", 0, 126, [{"i": 1, "name": "Addressable RGB Header 1", "leds": 120, "max": 500}], RAINBOW),
        ("Corsair Vengeance RGB Pro DDR4", 1, 10, [], RAINBOW),
        ("SteelSeries Apex 3", 5, 10, [], RAINBOW),
        ("Razer Nommo Chroma", 12, 48, [], look("breathe", "#00D0FF")),
        ("HyperX Pulsefire Surge", 6, 33, [], look("wave", "#8A2BFF")),
        ("Sony DualSense", 10, 6, [], look("static", "#8A2BFF")),
    ]
    s["rgb"].update(connected=False, devs=[{"key": n, "name": n, "kind": k, "leds": l, "own": True, "seen": "HyperX" not in n, "zones": z, "look": o} for n, k, l, z, o in devs], profiles=["Night", "Raid"], games={"known": True, "live": True, "other": "s:shooter", "list": [{"app": "destiny2.exe", "name": "Destiny 2", "look": "auto"}, {"app": "factorio.exe", "name": "Factorio", "look": "p:Night"}]}, playing="", aura="missing", memory="on", service="on", all=RAINBOW)
    s["cfg"].update(theme="hole", profiles=["Counter-Strike 2", "Music"], lang="en")
    s["cfg"]["micFx"].update(on=True, denoise=True, denoiseKind="dfn", comp=True, cable=False, echo=True)
    s["cfg"]["micApp"] = {"exe": "spotify.exe", "level": 60, "duck": True}
    s["micApp"] = {"on": True, "state": "live"}
    s["micEcho"] = {"state": "live"}
    s["micMod"].update(inst=True, live=True, free=False)
    s["apoMod"].update(inst=True, live=True, free=False, arcmix=0)
    s.update(version=version, update={"avail": "", "page": "", "current": version}, eq=[4, 3, 1, 0, -1, 0, 2, 4, 4, 3], eqPreset="custom")
    post("/api/mock_set", {k: s[k] for k in ("rgb", "cfg", "micApp", "micEcho", "micMod", "apoMod", "version", "update", "eq", "eqPreset")})


def shoot(n):
    h, views = SHEETS[n]
    out = os.path.join(ROOT, "docs", n + ".png")
    size = "%d,%d" % (20 + 420 * len(views), h + 40)
    url = "%s/sheet?h=%d&v=%s" % (SITE, h, "%7C".join(views).replace("=", "%3D"))
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
        began = time.time()
        try:
            subprocess.run([EDGE, "--headless", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--user-data-dir=" + profile, "--force-device-scale-factor=1.5", "--window-size=" + size, "--disable-background-networking", "--disable-extensions", "--disable-sync", "--screenshot=" + out, url], timeout=30, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except subprocess.TimeoutExpired:
            pass  # Edge sometimes stays after saving the picture
    if not os.path.exists(out) or os.path.getmtime(out) < began - 2:
        raise SystemExit("no picture: " + n)
    return "%s %d" % (n, os.path.getsize(out))


def main():
    names = sys.argv[1:] or list(SHEETS)
    srv = subprocess.Popen([sys.executable, "-X", "utf8", os.path.join(ROOT, "tools", "mock", "srv.py")])
    try:
        for _ in range(50):
            try:
                urllib.request.urlopen(SITE + "/api/state").read()
                break
            except OSError:
                time.sleep(0.1)
        sample()
        with concurrent.futures.ThreadPoolExecutor(3) as pool:
            print("\n".join(pool.map(shoot, names)))
    finally:
        srv.terminate()


main()
