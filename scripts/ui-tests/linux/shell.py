"""What the scripts for real desktops on Wayland share. The mouse and the keyboard are those
of GNOME, for the scripts that gnome.sh runs, or with INPUT=uinput the ones of uinput.py."""
import driver
from driver import *

SETTINGS = HOME + "/.config/tools-slint/settings"
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[:900], flush=True)
    failed += not value


def soon(condition, seconds=8):
    try:
        return bool(wait(condition, seconds))
    except TimeoutError:
        return False


def call(name, path, interface, method, arguments=None):
    return bus.call_sync(name, path, interface, method, arguments, None, 0, 10000, None).unpack()


REMOTE = "org.gnome.Mutter.RemoteDesktop"
IS_GNOME = os.environ.get("INPUT") != "uinput"
if IS_GNOME:
    keyboard = call(REMOTE, "/org/gnome/Mutter/RemoteDesktop", REMOTE, "CreateSession")[0]
    call(REMOTE, keyboard, REMOTE + ".Session", "Start")
CONTROL, SHIFT, ALT, SPACE, ESCAPE, F4 = 0xFFE3, 0xFFE1, 0xFFE9, 0x20, 0xFF1B, 0xFFC1


def press(*symbols):
    for down, each in ((True, symbols), (False, symbols[::-1])):
        for symbol in each:
            call(REMOTE, keyboard, REMOTE + ".Session", "NotifyKeyboardKeysym", GLib.Variant("(ub)", (symbol, down)))
            time.sleep(0.03)
    time.sleep(0.3)


def frame():
    return next((node for node in nodes() if role_of(node) == "frame"), None)


def is_shown():
    return frame() is not None and any(name_of(node) == "Tema del sistema. Cambiar" for node in nodes())


def is_active():
    node = frame()
    return node is not None and has_state(node, "ACTIVE")


def act(name):
    """The accessibility action of a control, since the mouse of XTest does not reach Wayland."""
    node = wait(lambda: find(name, "button") or find(name, "push button") or find(name, "toggle button") or find(name, "check box") or find(name, "list item"))
    Atspi.Action.do_action(node, 0)
    time.sleep(0.4)


def others():
    """What the other programs show, such as the question about the shortcut."""
    pending = [child for child in programs() if process_of(child) != driver.app.pid and name_of(child) not in ("gnome-shell", "mutter-x11-frames")]
    while pending:
        node = pending.pop()
        if node is None:
            continue
        yield node
        try:
            pending.extend(node.get_child_at_index(at) for at in range(node.get_child_count()))
        except GLib.Error:
            pass


def items():
    return call("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.freedesktop.DBus.Properties", "Get", GLib.Variant("(ss)", ("org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems")))[0]


def launch(*arguments):
    driver.app = subprocess.Popen([PROGRAM, *arguments], stderr=open(ROOT + "/app.txt", "a"))


def current():
    return driver.app


def other_window():
    """Something else takes the keyboard."""
    code = "import gi; gi.require_version('Gtk','3.0'); from gi.repository import Gtk; w=Gtk.Window(title='otra'); w.add(Gtk.Entry(text='docker run -d -p 80:80 nginx')); w.show_all(); Gtk.main()"
    program = subprocess.Popen([sys.executable, "-c", code], env={**os.environ, "GDK_BACKEND": "wayland"}, stderr=subprocess.DEVNULL)
    assert soon(lambda: not is_active()), "the other window did not take the keyboard"
    return program


def result():
    print("failures:", failed)
    sys.exit(bool(failed))


def move(x, y):
    """The mouse, from the corner, since it only takes distances."""
    call(REMOTE, keyboard, REMOTE + ".Session", "NotifyPointerMotionRelative", GLib.Variant("(dd)", (-5000, -5000)))
    slide(x, y)


def slide(x, y):
    call(REMOTE, keyboard, REMOTE + ".Session", "NotifyPointerMotionRelative", GLib.Variant("(dd)", (x, y)))
    time.sleep(0.15)


def mouse(is_down):
    call(REMOTE, keyboard, REMOTE + ".Session", "NotifyPointerButton", GLib.Variant("(ib)", (0x110, is_down)))
    time.sleep(0.15)


if not IS_GNOME:
    from uinput import mouse, move, press, slide
