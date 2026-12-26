"""Drives the Linux app: reads the screen as text through AT-SPI, and uses it with a
real mouse and keyboard (XTest). For scripts that session.sh runs."""
import ctypes
import json
import os
import subprocess
import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT, HOME, PROGRAM = os.environ["UI_ROOT"], os.environ["HOME"], os.environ["PROGRAM"]
WIDTH, HEIGHT = int(os.environ["UI_WIDTH"]), int(os.environ["UI_HEIGHT"])
DOWNLOADS = HOME + "/Descargas"

X = ctypes.CDLL("libX11.so.6")
TEST = ctypes.CDLL("libXtst.so.6")
X.XOpenDisplay.restype = ctypes.c_void_p
X.XStringToKeysym.restype = ctypes.c_ulong
X.XDefaultRootWindow.restype = ctypes.c_ulong
DISPLAY = ctypes.c_void_p(X.XOpenDisplay(None))


class XError(ctypes.Structure):
    _fields_ = [("type", ctypes.c_int), ("display", ctypes.c_void_p), ("resource", ctypes.c_ulong), ("serial", ctypes.c_ulong), ("code", ctypes.c_ubyte), ("request", ctypes.c_ubyte), ("minor", ctypes.c_ubyte)]


@ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.POINTER(XError))
def x_error(_display, error):
    """Xlib ends the program with any error. A window can close after it is listed, and then it only has no size."""
    if error[0].code not in (3, 9):  # BadWindow and BadDrawable.
        print(f"X error {error[0].code} in the request {error[0].request}", file=sys.stderr, flush=True)
        os._exit(1)
    return 0


X.XSetErrorHandler(x_error)

# The app only publishes its screen when something asks for it.
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
for name in ("IsEnabled", "ScreenReaderEnabled"):
    value = GLib.Variant("(ssv)", ("org.a11y.Status", name, GLib.Variant("b", True)))
    bus.call_sync("org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Set", value, None, 0, 3000)

app = None


def start(*arguments, env={}):
    """Opens the app, with the id of a tool if given, and waits for it."""
    global app
    app = subprocess.Popen([PROGRAM, *arguments], env={**os.environ, **env}, stderr=open(ROOT + "/app.txt", "w"))
    wait(lambda: find("Buscar herramienta"), 20)
    time.sleep(0.4)
    focus()
    return app


def stop():
    app.terminate()
    app.wait()


# The screen.


def programs():
    desktop = Atspi.get_desktop(0)
    return [child for child in (desktop.get_child_at_index(at) for at in range(desktop.get_child_count())) if child]


def process_of(node):
    try:
        return node.get_process_id()
    except GLib.Error:
        return None  # It has just ended.


def nodes():
    pending = [child for child in programs() if process_of(child) == app.pid][:1]
    while pending:
        node = pending.pop()
        if node is None:
            continue
        node.clear_cache_single() if hasattr(node, "clear_cache_single") else node.clear_cache()
        yield node
        try:
            pending.extend(reversed([node.get_child_at_index(at) for at in range(node.get_child_count())]))
        except GLib.Error:
            pass  # It has just gone.


def name_of(node):
    try:
        return node.get_name() or ""
    except GLib.Error:
        return ""


def role_of(node):
    try:
        # Its name before at-spi2-core 2.53, as in Ubuntu 24.04.
        return "button" if (role := node.get_role_name()) == "push button" else role
    except GLib.Error:
        return ""


def has_state(node, state):
    """For example has_state(find("Slug"), "SELECTED")."""
    return node.get_state_set().contains(getattr(Atspi.StateType, state))


def find(name=None, role=None, exact=True):
    for node in nodes():
        known = name_of(node)
        if (name is None or (known == name if exact else name in known)) and role in (None, role_of(node)):
            return node


def names(role=None):
    return [name_of(node) for node in nodes() if name_of(node) and role in (None, role_of(node))]


def texts():
    """What can be read, in order, without repeating."""
    out = []
    for node in nodes():
        found = [name_of(node)]
        try:
            if node.get_text_iface():
                found.append(Atspi.Text.get_text(node, 0, -1).replace("\ufffc", ""))
        except GLib.Error:
            pass
        for text in found:
            if text.strip() and (not out or out[-1] != text.strip()):
                out.append(text.strip())
    return out


def text():
    return " | ".join(texts())


def value(name):
    node = find(name, "entry") or find(name, "text")
    return Atspi.Text.get_text(node, 0, -1) if node else None


def wait(condition, seconds=30, step=0.15):
    end = time.time() + seconds
    while time.time() < end:
        result = condition()
        if result:
            return result
        time.sleep(step)
    raise TimeoutError(text()[:1500] if app else "")


def wait_text(part, seconds=30):
    wait(lambda: part in text(), seconds)
    return text()


# Mouse and keyboard.


def move(x, y):
    TEST.XTestFakeMotionEvent(DISPLAY, -1, int(x), int(y), 0)
    X.XSync(DISPLAY, 0)
    time.sleep(0.03)


def button(down, number=1):
    TEST.XTestFakeButtonEvent(DISPLAY, number, down, 0)
    X.XSync(DISPLAY, 0)
    time.sleep(0.05)


def click_at(x, y, number=1):
    move(x, y)
    button(1, number)
    button(0, number)


def box(node):
    area = node.get_extents(Atspi.CoordType.SCREEN)
    return area.x, area.y, area.width, area.height


def wheel(times):
    """Down, or up when negative."""
    move(WIDTH - 40, HEIGHT // 2)
    for _ in range(abs(times)):
        button(1, 5 if times > 0 else 4)
        button(0, 5 if times > 0 else 4)
    time.sleep(0.2)


def bring(name, role=None, seconds=10):
    """Waits for a control and scrolls the page until it can be pressed."""
    end = time.time() + seconds
    before, looked = None, 0
    while True:
        node = find(name, role)
        if node:
            x, y, width, height = box(node)
            # What does not move is not in the page, but in the bar or in the menu.
            if 55 < y + height / 2 < HEIGHT - 8 or before == y:
                return node
            before = y
            wheel(2 if y > HEIGHT / 2 else -2)
        elif time.time() > end:
            raise TimeoutError(f"no «{name}» in {text()[:1500]}")
        else:
            # What is out of sight is not published. Down to the end, and then up.
            time.sleep(0.2)
            looked += 1
            if looked > 3:
                wheel(3 if looked % 40 < 20 else -3)


def click(name, role=None, seconds=10):
    x, y, width, height = box(bring(name, role, seconds))
    click_at(x + width // 2, y + height // 2)


KEYS = {":": "colon", "/": "slash", ".": "period", "?": "question", "=": "equal", "-": "minus", "_": "underscore", " ": "space", ",": "comma"}


def key(symbol, *modifiers):
    """For example key("k", "Control_L")."""
    code = lambda name: X.XKeysymToKeycode(DISPLAY, ctypes.c_ulong(X.XStringToKeysym(name.encode())))
    for modifier in modifiers:
        TEST.XTestFakeKeyEvent(DISPLAY, code(modifier), 1, 0)
    for down in (1, 0):
        TEST.XTestFakeKeyEvent(DISPLAY, code(symbol), down, 0)
    for modifier in modifiers:
        TEST.XTestFakeKeyEvent(DISPLAY, code(modifier), 0, 0)
    X.XSync(DISPLAY, 0)
    time.sleep(0.02)


def write(text):
    """Types ASCII text. For any other, use fill."""
    for letter in text:
        key(KEYS.get(letter, letter), *(["Shift_L"] if letter.isupper() or letter in ":?_" else []))


def focus():
    """Gives the keyboard to the window, since there is no window manager here."""
    root, parent, count = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.c_uint()
    children = ctypes.POINTER(ctypes.c_ulong)()
    X.XQueryTree(DISPLAY, ctypes.c_ulong(X.XDefaultRootWindow(DISPLAY)), ctypes.byref(root), ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count))
    widest = (0, 0)
    for at in range(count.value):
        area = [ctypes.c_ulong(), ctypes.c_int(), ctypes.c_int()] + [ctypes.c_uint() for _ in range(4)]
        X.XGetGeometry(DISPLAY, ctypes.c_ulong(children[at]), *map(ctypes.byref, area))
        widest = max(widest, (area[3].value, children[at]))
    if widest[0] != WIDTH:
        X.XMoveResizeWindow(DISPLAY, ctypes.c_ulong(widest[1]), 0, 0, WIDTH, HEIGHT)
        X.XSync(DISPLAY, 0)
        time.sleep(0.3)
    X.XSetInputFocus(DISPLAY, ctypes.c_ulong(widest[1]), 1, 0)
    X.XSync(DISPLAY, 0)
    time.sleep(0.15)


_clipboard = None


def clipboard(text=None):
    """Sets the clipboard, or reads it without a text."""
    global _clipboard
    if _clipboard is None:
        _clipboard = subprocess.Popen([sys.executable, HERE + "/clipboard.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**os.environ, "GDK_BACKEND": "x11"})
    _clipboard.stdin.write(json.dumps(text) + "\n")
    _clipboard.stdin.flush()
    answer = _clipboard.stdout.readline()
    return json.loads(answer) if text is None else None


def fill(name, text):
    """Replaces the text of a field with the clipboard, so any letter works."""
    clipboard(text)
    x, y, width, height = box(bring(name, "entry") if find(name, "entry") else bring(name, "text"))
    click_at(x + min(30, width // 2), y + min(18, height // 2))
    key("a", "Control_L")
    key("v", "Control_L")
    time.sleep(0.25)


def drop(*files):
    """Drops files on the place for them that the tool has."""
    source = subprocess.Popen([sys.executable, HERE + "/drag.py", str(WIDTH - 60), "0", *files], stdout=subprocess.PIPE, env={**os.environ, "GDK_BACKEND": "x11"})
    assert source.stdout.readline(), "drag.py ended"  # It is on the screen.
    zone = next(node for node in nodes() if "suélta" in name_of(node))
    x, y, width, height = box(zone)
    move(WIDTH - 30, 20)
    button(1)
    for step in range(16):
        move(WIDTH - 30 + (x + width / 2 - WIDTH + 30) * step / 15, 20 + (y + min(height / 2, 60) - 20) * step / 15)
    time.sleep(0.2)
    button(0)
    time.sleep(0.7)
    source.terminate()
    source.wait()


def windows():
    """Those of the app that are on the screen: identifier and width."""
    root, parent, count = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.c_uint()
    children = ctypes.POINTER(ctypes.c_ulong)()
    X.XQueryTree(DISPLAY, ctypes.c_ulong(X.XDefaultRootWindow(DISPLAY)), ctypes.byref(root), ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count))
    out = []
    for at in range(count.value):
        attributes = (ctypes.c_byte * 256)()
        X.XGetWindowAttributes(DISPLAY, ctypes.c_ulong(children[at]), attributes)
        width, shown = ctypes.c_int.from_buffer(attributes, 8).value, ctypes.c_int.from_buffer(attributes, 92).value
        if shown == 2 and width > 200:
            out.append(children[at])
    return out


def close():
    """What a window manager does when the user closes the window."""
    atom = lambda name: X.XInternAtom(DISPLAY, name.encode(), 0)
    X.XInternAtom.restype = ctypes.c_ulong
    event = (ctypes.c_long * 24)(33, 0, 0, 0, windows()[0], atom("WM_PROTOCOLS"), 32, atom("WM_DELETE_WINDOW"), 0)
    X.XSendEvent(DISPLAY, ctypes.c_ulong(windows()[0]), 0, 0, event)
    X.XSync(DISPLAY, 0)


_fakes = None


def fake(*command):
    """Asks something to fakes.py, which starts the first time."""
    global _fakes
    if _fakes is None:
        _fakes = subprocess.Popen([sys.executable, HERE + "/fakes.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    _fakes.stdin.write(json.dumps(command) + "\n")
    _fakes.stdin.flush()
    return json.loads(_fakes.stdout.readline())


def mini(command="dump"):
    """The small window, which draws itself and so is not in AT-SPI. Needs a program with
    the feature `inspect`. "dump" gives its controls, "place" its place and size."""
    import socket

    with socket.socket(socket.AF_UNIX) as connection:
        try:
            connection.connect("\0tools-slint-inspect")
            connection.sendall(f"mini\t{command}\n".encode())
            answer = b"".join(iter(lambda: connection.recv(65536), b"")).decode()
        except ConnectionError:  # It is starting, or it has ended.
            answer = "closed\n"
    if command == "place":
        return None if answer == "closed\n" else tuple(map(int, answer.split()))
    if command != "dump":
        return answer.strip()
    return [] if answer == "closed\n" else [json.loads(line) for line in answer.splitlines()]


def mini_texts():
    return [node["label"] or node["value"] for node in mini()]


def shot(name):
    """Only for what cannot be checked as text."""
    from PIL import ImageGrab

    path = f"{ROOT}/shots/{name}.png"
    ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).save(path)
    return path


def memory():
    """Private and proportional memory, in MB."""
    lines = dict(line.split(":") for line in open(f"/proc/{app.pid}/smaps_rollup").read().splitlines()[1:])
    amount = lambda name: int(lines[name].split()[0]) / 1024
    return round(amount("Private_Clean") + amount("Private_Dirty"), 1), round(amount("Pss"), 1)
