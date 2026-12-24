"""The app in a real GNOME on Wayland: its tray, its portal for the global shortcut, who
has the keyboard, and the clipboard. For gnome.sh."""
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
    pending = [child for child in programs() if process_of(child) != app.pid and name_of(child) not in ("gnome-shell", "mutter-x11-frames")]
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
    import driver
    driver.app = subprocess.Popen([PROGRAM, *arguments], stderr=open(ROOT + "/app.txt", "a"))
    globals()["app"] = driver.app


def other_window():
    """Something else takes the keyboard."""
    code = "import gi; gi.require_version('Gtk','3.0'); from gi.repository import Gtk; w=Gtk.Window(title='otra'); w.add(Gtk.Entry(text='docker run -d -p 80:80 nginx')); w.show_all(); Gtk.main()"
    program = subprocess.Popen([sys.executable, "-c", code], env={**os.environ, "GDK_BACKEND": "wayland"}, stderr=subprocess.DEVNULL)
    assert soon(lambda: not is_active()), "the other window did not take the keyboard"
    return program


# The session starts with the list of windows open, which keeps the keyboard.
press(ESCAPE)
clipboard('{"nombre": "secreto"}')
time.sleep(0.5)
launch()
check("it opens on Wayland, with the keyboard", soon(is_shown, 20) and soon(is_active))
check("the clipboard is suggested", soon(lambda: "Copiaste un JSON" in text()) and "secreto" not in text())
if "Copiaste" in text():
    act("Abrir en JSON Pretty")
    check("and opens in its tool", soon(lambda: "JSON válido" in text()))
act("Limpiar Entrada")
act("Pegar en Entrada")
check("pasting works", soon(lambda: "JSON válido" in text()))
act("Ajustes")
check("the shortcut is off at first", not has_state(find("Atajo global"), "CHECKED"))
act("Atajo global")
check("the system asks", soon(lambda: any("Tools" in name_of(node) or "Abrir Tools" in name_of(node) for node in others()), 15))
print("     ", sorted({name_of(node) for node in others() if name_of(node)})[:20])
for node in others():
    if role_of(node) in ("button", "push button") and name_of(node) in ("Add", "Añadir", "Agregar"):
        Atspi.Action.do_action(node, 0)
        break
check("and the shortcut is active", soon(lambda: "Activo. Según el sistema" in text()))
print("     ", next((line for line in texts() if "Según el sistema" in line), ""))
act("Inicio")
again = lambda *arguments: subprocess.run([PROGRAM, *arguments], timeout=15).returncode
again("slug")
soon(lambda: "Separador" in text())
other = other_window()
press(CONTROL, SHIFT, SPACE)
check("the shortcut brings the window to the front", soon(is_active))
check("ready to search", soon(lambda: find("Buscar herramienta", "panel") or find("Buscar herramienta", "grouping")))
press(ESCAPE)

act("Ajustes")
act("Seguir en la bandeja al cerrar")
check("the icon is in the tray", soon(items) and "no tiene bandeja" not in text())
print("     ", items())
time.sleep(1)
before = memory()
press(ALT, F4)
check("closing hides it", soon(lambda: not is_shown()) and app.poll() is None)
time.sleep(1.5)
ticks = lambda: sum(map(int, open(f"/proc/{app.pid}/stat").read().rsplit(")", 1)[1].split()[11:13]))
start_ticks = ticks()
time.sleep(5)
print("     memory (private, proportional):", before, "hidden:", memory(), "processor in 5 s:", ticks() - start_ticks, "ticks")
press(CONTROL, SHIFT, SPACE)
check("the shortcut shows it, with the keyboard", soon(is_shown) and soon(is_active))
press(ESCAPE)
press(ALT, F4)
soon(lambda: not is_shown())
check("a second start shows it with its tool", again("cidr") == 0 and soon(is_shown) and soon(lambda: "CIDR" in text()))
check("and with the keyboard", soon(is_active))
press(ALT, F4)
soon(lambda: not is_shown())
subprocess.run(["gnome-extensions", "disable", "ubuntu-appindicators@ubuntu.com"])
check("without the tray, the window comes back", soon(is_shown, 15))
subprocess.run(["gnome-extensions", "enable", "ubuntu-appindicators@ubuntu.com"])
check("and the icon returns with it", soon(items, 12))
press(ALT, F4)
soon(lambda: not is_shown())
again()
soon(is_shown)
act("Ajustes")
act("Atajo global")
check("the shortcut can be turned off", "shortcut=off" in open(SETTINGS).read() and "Activo" not in text())
act("Inicio")
soon(is_active) or press(ALT, 0xFF09)
time.sleep(0.5)
clipboard("SELECT * FROM t WHERE id = 1")
other.terminate()
other.wait()
other = other_window()
other.terminate()
other.wait()
check("a new copy is suggested when the keyboard is back", soon(is_active) and soon(lambda: "Copiaste" in text() and "SQL" in text()))
# Copied in a program that is also of Wayland.
other = other_window()
press(CONTROL, ord("a"))
press(CONTROL, ord("c"))
time.sleep(0.3)
press(ALT, 0xFF09)
check("what a Wayland program copies is suggested too", soon(is_active) and soon(lambda: "Copiaste" in text() and "docker" in text().split("Copiaste")[1][:60]))
other.terminate()
other.wait()
app.terminate()
app.wait()
time.sleep(1)
launch("--hidden")
time.sleep(3)
check("it starts hidden in the tray", items() and not is_shown())
print("     memory when it starts hidden:", memory())
app.terminate()
app.wait()
print(open(ROOT + "/app.txt").read())
sys.exit(failed > 0)
