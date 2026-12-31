#!/usr/bin/env python3
"""Records with the real CamTux, as a user would, and looks at what comes out:
the red frame and the time are on the screen, and never in the video; one
window is recorded where it is, and in front.  packaging/try-record.py CAMTUX

(Needs a screen, ffmpeg next to CamTux or in the PATH, and nothing else that
uses CamTux's settings: it puts its own in their place for a moment.)"""
import base64, json, os, pathlib, shutil, subprocess, sys, tempfile, time

WIN, MAC = sys.platform == "win32", sys.platform == "darwin"
exe = str(pathlib.Path(sys.argv[1]).resolve())
home = pathlib.Path.home()
conf = pathlib.Path(os.environ["APPDATA"]) if WIN else home / "Library/Application Support" if MAC else pathlib.Path(os.environ.get("XDG_CONFIG_HOME", home / ".config"))
conf = conf / "camtux" / "settings.json"
out = pathlib.Path(tempfile.mkdtemp(prefix="try-record-"))
PART = [300, 200, 480, 320]
ffmpeg = shutil.which("ffmpeg", path=str(pathlib.Path(exe).parent)) or "ffmpeg"
ffprobe = shutil.which("ffprobe", path=str(pathlib.Path(exe).parent)) or "ffprobe"


def die(why):
    print("FAILED:", why, flush=True)
    sys.exit(1)


def picture(png, w=720):
    """In the log, too: nobody has to fetch a file to see it."""
    small = subprocess.run([ffmpeg, "-v", "error", "-i", str(png), "-frames:v", "1", "-vf", f"scale={w}:-2", "-f", "mjpeg", "-"], capture_output=True).stdout
    s = base64.b64encode(small).decode()
    print(f"=== SHOT {pathlib.Path(png).stem} BEGIN")
    for i in range(0, len(s), 4000):
        print(s[i:i + 4000])
    print(f"=== SHOT {pathlib.Path(png).stem} END", flush=True)


def rgb(video, at=None, size=(480, 320)):
    """The pictures of a video (or one), as rows of red, green and blue."""
    a = ["-ss", str(at)] if at is not None else []
    b = ["-frames:v", "1"] if at is not None else []
    d = subprocess.run([ffmpeg, "-v", "error", *a, "-i", str(video), *b, "-vf", f"scale={size[0]}:{size[1]}:flags=neighbor", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True).stdout
    n = size[0] * size[1] * 3
    return [d[i:i + n] for i in range(0, len(d) - n + 1, n)]


def reds(px):
    return sum(1 for i in range(0, len(px) - 2, 3) if px[i] > 170 and px[i + 1] < 100 and px[i + 2] < 100)


if WIN:
    import ctypes
    from ctypes import wintypes
    u = ctypes.windll.user32
    u.SetProcessDPIAware()
    u.FindWindowExW.restype = wintypes.HWND
    u.FindWindowExW.argtypes = [wintypes.HWND, wintypes.HWND, wintypes.LPCWSTR, wintypes.LPCWSTR]

    def marks(kind):
        """Windows keeps them out of every picture, so: are they there?"""
        found, w = [], None
        while w := u.FindWindowExW(None, w, kind, None):
            r = wintypes.RECT()
            u.GetWindowRect(wintypes.HWND(w), ctypes.byref(r))
            if u.IsWindowVisible(wintypes.HWND(w)):
                found.append((r.left, r.top, r.right - r.left, r.bottom - r.top))
        return found


def screenshot(name):
    f = pathlib.Path.cwd() / f"try-{name}.png"
    if WIN:
        subprocess.run([ffmpeg, "-v", "error", "-y", "-f", "gdigrab", "-i", "desktop", "-frames:v", "1", str(f)])
    elif MAC:
        subprocess.run(["screencapture", "-x", str(f)])
    else:
        subprocess.run([ffmpeg, "-v", "error", "-y", "-f", "x11grab", "-i", os.environ["DISPLAY"], "-frames:v", "1", str(f)])
    return f


def frame_seen(shot):
    """Red pixels where the frame's upper side has to be."""
    w, h = size_of(shot)
    k = scale() if MAC else 1
    x, y, pw, _ = [int(v * k) for v in PART]
    px = rgb(shot, 0, (w, h))[0]
    return max(reds(px[(row * w + x) * 3:(row * w + x + pw) * 3]) for row in range(max(0, int(y - 8 * k)), y))


def timer_seen(shot):
    """Is there white writing where the time has to be, above the frame?"""
    w, h = size_of(shot)
    k = scale() if MAC else 1
    x, y = int((PART[0] - 6) * k), int((PART[1] - 10 - 28) * k)
    px = rgb(shot, 0, (w, h))[0]
    rows = [px[(row * w + x) * 3:(row * w + x + int(92 * k)) * 3] for row in range(y, y + int(28 * k))]
    return sum(1 for r in rows for i in range(0, len(r) - 2, 3) if min(r[i:i + 3]) > 150)


def pink(px):
    return sum(1 for i in range(0, len(px) - 2, 3) if px[i] > 180 and px[i + 1] < 120 and px[i + 2] > 180) / (len(px) / 3)


def size_of(f):
    s = subprocess.run([ffprobe, "-v", "error", "-select_streams", "v", "-show_entries", "stream=width,height", "-of", "csv=p=0:s=x", str(f)], capture_output=True, text=True).stdout.strip()
    return tuple(int(v) for v in s.split("x")[:2])


def rate(f):
    s = subprocess.run([ffprobe, "-v", "error", "-select_streams", "v", "-show_entries", "stream=avg_frame_rate", "-of", "csv=p=0", str(f)], capture_output=True, text=True).stdout.strip().split("/")
    return float(s[0]) / float(s[-1] if len(s) > 1 else 1)


def scale():
    """Pixels per point of a Mac's main screen."""
    s = subprocess.run(["osascript", "-l", "JavaScript", "-e", 'ObjC.import("AppKit"); $.NSScreen.mainScreen.backingScaleFactor'], capture_output=True, text=True).stdout.strip()
    return float(s or 1)


def say(*a):
    subprocess.run([exe, *a], timeout=30)


def record(name, region, env, secs=5):
    conf.parent.mkdir(parents=True, exist_ok=True)
    folder = out / name
    conf.write_text(json.dumps({"record": {"region": region, "countdown": 2, "mic": None, "system_audio": False, "out_root": str(folder), "minimize": True}, "tutorial": False}))
    app = subprocess.Popen([exe, "--new-window"], env={**os.environ, "CAMTUX_REC_TEST": "1", **env})
    try:
        time.sleep(12)
        say("--toggle-record")
        time.sleep(2 + secs + (3 if WIN or MAC else 0))
        shot = screenshot(name)
        seen = (marks("CamTuxFrame"), marks("CamTuxTimer")) if WIN else frame_seen(shot) if region != {"Screen": 0} else 0
        say("--toggle-record")
        time.sleep(8)
        if app.poll() is not None:
            die(f"{name}: CamTux ended with {app.returncode}")
        left = (marks("CamTuxFrame") + marks("CamTuxTimer")) if WIN else frame_seen(screenshot("after")) if region != {"Screen": 0} else 0
    finally:
        app.terminate()
        try:
            app.wait(10)
        except subprocess.TimeoutExpired:
            app.kill()
    picture(shot)
    videos = sorted(folder.rglob("screen*.mp4"))
    if not videos:
        die(f"{name}: there is no video in {list(folder.rglob('*'))}")
    size = "x".join(map(str, size_of(videos[0])))
    still = pathlib.Path.cwd() / f"try-{name}-video.png"
    subprocess.run([ffmpeg, "-v", "error", "-y", "-ss", "3", "-i", str(videos[0]), "-frames:v", "1", str(still)])
    picture(still)
    print(f"{name}: a video of {size}, on the screen {seen}, afterwards {left}", flush=True)
    for f in videos:
        n = len(rgb(f, size=(16, 16)))
        # (some systems give a picture only when something changes)
        if n < 10:
            die(f"{name}: {f.name} has only {n} pictures")
    if left:
        die(f"{name}: the frame or the time stayed on the screen")
    time.sleep(2)
    return videos[0], tuple(int(v) for v in size.split("x")[:2]), seen


was = conf.read_bytes() if conf.exists() else None
try:
    # an area: a frame around it, nothing of it inside
    v, size, seen = record("area", {"Area": PART}, {})
    if WIN:
        if len(seen[0]) != 4 or len(seen[1]) != 1:
            die(f"the frame has four sides and there is one time, not {seen}")
    elif seen < PART[2] // 2:
        die(f"there is no frame around the area: {seen} red pixels")
    elif (n := timer_seen(pathlib.Path.cwd() / "try-area.png")) < 30:
        die(f"there is no time above the area: {n} white pixels")
    k = scale() if MAC else 1
    if size not in [(PART[2], PART[3]), (int(PART[2] * k), int(PART[3] * k))]:
        die(f"the video of the area is {size}")
    # (from the end of the countdown on: before it CamTux is on the screen, with
    # its own red button. The timeline begins there too)
    pics = rgb(v)[int(3.5 * rate(v)):]
    if len(pics) < 10:
        die(f"only {len(pics)} pictures to look at")
    for i, px in enumerate(pics):
        edge = px[:480 * 3 * 5] + px[-480 * 3 * 5:]
        if (r := reds(edge)) > 20:
            f = pathlib.Path.cwd() / "try-red.png"
            subprocess.run([ffmpeg, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "480x320", "-i", "-", str(f)], input=px)
            picture(f)
            die(f"the frame is in the video: {r} red pixels in picture {i}")
    print(f"area: {len(pics)} pictures, no frame in them", flush=True)

    # the whole screen: Windows shows the time on it, and keeps it out
    v, size, seen = record("whole", {"Screen": 0}, {})
    if WIN:
        if seen[0] or len(seen[1]) != 1:
            die(f"a whole screen has only the time: {seen}")
        x, y, w, h = seen[1][0]
        px = rgb(v, 3, size)[0]
        dark = sum(1 for row in range(y, y + h) for c in range(x, x + w) if all(abs(px[(row * size[0] + c) * 3 + n] - want) < 4 for n, want in enumerate((24, 24, 28))))
        print(f"whole: {dark} of {w * h} pixels where the time was look like it", flush=True)
        if dark > w * h // 3:
            die("the time is in the video")

    # one window, which another one lies on
    note = out / "try-window.txt"
    note.write_text("This window is recorded.\n" * 30)
    if WIN:
        other = [subprocess.Popen(["notepad", str(note)])]
    elif MAC:
        other = [subprocess.Popen(["open", "-a", "TextEdit", str(note)])]
    else:
        other = [subprocess.Popen(["ffplay", "-v", "quiet", "-window_title", "try-window", "-left", "200", "-top", "150", "-f", "lavfi", "color=blue:s=501x301:r=10"])]
    time.sleep(6)
    # a pink one over it, and larger
    over = "import tkinter as t; w = t.Tk(); w.title('over'); w.geometry('1000x660+20+30'); w.configure(bg='#ff30ff'); w.lift(); w.focus_force(); w.mainloop()"
    if WIN or MAC:
        other.append(subprocess.Popen([sys.executable, "-c", over]))
    else:
        other.append(subprocess.Popen(["ffplay", "-v", "quiet", "-window_title", "over", "-left", "120", "-top", "80", "-f", "lavfi", "color=0xff30ff:s=1000x660:r=10"]))
    time.sleep(6)
    covered = pink(rgb(screenshot("covered"), 0, (320, 200))[0])
    print(f"window: a pink one over it: {covered:.0%} of the screen", flush=True)
    if covered < 0.1 and not MAC:
        die("the pink window isn't there")
    v, size1, seen = record("window", {"Screen": 0}, {"CAMTUX_TRY_WINDOW": "try-window"})
    if size1 == size:
        die("the whole screen was recorded, not the window")
    if WIN and not seen[1]:
        die("no time next to the window")
    if (p := pink(rgb(v, 3, (320, 200))[0])) > 0.02:
        die(f"the window that lay over it is in the video: {p:.0%}")
    if not WIN and not MAC:
        px = rgb(v, 3, size1)[0]
        blue = sum(1 for i in range(0, len(px), 3) if px[i] < 40 and px[i + 2] > 200)
        if blue < size1[0] * size1[1] * 0.8:
            die("the window isn't in front")
    for o in other:
        o.terminate()
    if WIN:
        subprocess.run(["taskkill", "/f", "/im", "notepad.exe"], capture_output=True)
    if MAC:
        subprocess.run(["pkill", "-x", "TextEdit"])
finally:
    if was is None:
        conf.unlink(missing_ok=True)
    else:
        conf.write_bytes(was)
    shutil.rmtree(out, ignore_errors=True)
print("Recorded, with a frame and the time next to it, and neither in the video.")
