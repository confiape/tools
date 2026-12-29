"""The window as a panel at one side, in a real GNOME on Wayland: that the others leave it its
space, writing in it, its settings, and going back. For gnome.sh."""
from shell import *

OTHER = """import gi, sys; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk
w = Gtk.Window(title=sys.argv[1]); w.add(Gtk.Entry()); w.maximize(); w.show_all(); Gtk.main()"""


def settings(text):
    os.makedirs(os.path.dirname(SETTINGS), exist_ok=True)
    open(SETTINGS, "w").write(text)


def other(title):
    """Maximized, and of X11, which can ask where it is."""
    return subprocess.Popen([sys.executable, "-c", OTHER, title], env={**os.environ, "GDK_BACKEND": "x11"}, stderr=subprocess.DEVNULL)


def place(*window):
    """Left, top, width and height."""
    out = subprocess.run(["xwininfo", *window], capture_output=True, text=True).stdout
    found = {key.strip(): number for key, _, number in (line.partition(":") for line in out.splitlines())}
    names = ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height")
    return tuple(int(found[name]) for name in names) if names[0] in found else None


def panel():
    return place("-name", "Tools Slint")


def around():
    return place("-name", "otra")


def has(title):
    """Whether the window with this title has the keyboard."""
    out = subprocess.run(["xprop", "-root", "_NET_ACTIVE_WINDOW"], capture_output=True, text=True).stdout
    active = out.split()[-1]
    return title in subprocess.run(["xprop", "-id", active, "_NET_WM_NAME"], capture_output=True, text=True).stdout


def reach(name, role=None):
    """What is out of sight is not published, and little of the page fits in the panel."""
    x, y, width, height = panel()
    move(x + width / 2, y + height / 3)
    for steps in [1] * 15 + [-1] * 30:
        if find(name, role):
            return find(name, role)
        call(REMOTE, keyboard, REMOTE + ".Session", "NotifyPointerAxisDiscrete", GLib.Variant("(ui)", (0, steps)))
        time.sleep(0.2)
    raise TimeoutError(f"no «{name}» in {text()[:1500]}")


def choose(name, role="radio button"):
    Atspi.Action.do_action(reach(name, role), 0)
    time.sleep(0.4)


def is_beside(width, right=True):
    mine, others = panel(), around()
    if not mine or not others:
        return False
    # The border that GTK keeps around its own windows is not there when they are maximized.
    if right:
        return mine == (1200 - width, 32, width, 768) and others[0] == 0 and others[0] + others[2] == 1200 - width
    return mine == (0, 32, width, 768) and others[0] == width and others[0] + others[2] == 1200


press(ESCAPE)
background = other("otra")
soon(around)
move(600, 100)  # The first movement only makes the mouse appear.
settings("mini-hidden=public\n")
launch("settings")
check("it starts as a normal window of Wayland", soon(is_shown, 20) and panel() is None)
first = current().pid
act("Panel fijo")
check("it starts again as a panel, at the right", soon(lambda: is_beside(400), 20))
print("     ", panel(), around())
check("in the same process and page", current().poll() is None and current().pid == first and soon(lambda: "Ajustes" in names()))
check("and it is remembered", "panel=on" in open(SETTINGS).read())
time.sleep(1.5)
check("without complaints", "no le reserva" not in text() and "no deja" not in text())
check("the state of the computer is below", soon(lambda: all(name in text() for name in ("CPU", "RAM", "Disco", "sin medir", "192.0.2.5")), 10))
act("Ocultar las IP")
check("the addresses can be covered", soon(lambda: "192.0.2.5" not in text() and "Mostrar las IP" in text()))
act("Mostrar las IP")
choose("Panel: Disco", None)
check("each thing can be left out", soon(lambda: "mini-hidden=public,disk" in open(SETTINGS).read()))
choose("Panel: Disco", None)
choose("Estado del equipo en el panel", None)
check("and all of it", soon(lambda: "sin medir" not in text()) and "panel-status=off" in open(SETTINGS).read())
choose("Estado del equipo en el panel", None)
check("and it comes back", soon(lambda: "sin medir" in text()))
choose("Izquierda")
check("it goes to the left", soon(lambda: is_beside(400, right=False)))
print("     ", panel(), around())
choose("480")
check("it can be wider", soon(lambda: is_beside(480, right=False)))
choose("Derecha")
choose("400")
check("and it comes back to the right", soon(lambda: is_beside(400)))

subprocess.run([PROGRAM, "base64"], timeout=15)
check("a second start opens its tool there", soon(lambda: "Apto para URL" in text()) and is_beside(400))
move(500, 300)
mouse(True)
mouse(False)
time.sleep(0.5)
check("a click gives the keyboard to the other one", has("otra"))
node = wait(lambda: find("Texto", "entry") or find("Texto", "text"))
x, y, width, height = box(node)
move(x + width / 2, y + height / 2)
mouse(True)
mouse(False)
time.sleep(0.5)
for letter in "hola":
    press(ord(letter))
act("Copiar Base64")
time.sleep(0.5)
copied = subprocess.run([sys.executable, "-c", "import gi; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk, Gdk; print(Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).wait_for_text())"], env={**os.environ, "GDK_BACKEND": "x11"}, capture_output=True, text=True, timeout=10).stdout.strip()
check(f"and another, in the panel, takes it back: {copied}", copied == "aG9sYQ==")

current().terminate()
current().wait()
check("the end of the program gives the space back", soon(lambda: around()[2] == 1200))
launch("--hidden")
check("it appears by itself with the session", soon(lambda: is_beside(400), 20))
act("Volver a la ventana normal")
check("it goes back to a normal window", soon(lambda: is_shown() and panel() is None, 20) and soon(lambda: around()[2] == 1200))
check("and it is remembered", "panel=off" in open(SETTINGS).read())
current().terminate()
current().wait()

settings("panel=on\ntray=on\nmini-hidden=public\n")
launch()
soon(lambda: is_beside(400), 20)
soon(items)
time.sleep(0.5)
act("Cerrar")
check("closing it with the tray gives the space back", soon(lambda: panel() is None and around()[2] == 1200) and current().poll() is None)
subprocess.run([PROGRAM], timeout=15)
check("and it comes back to its place", soon(lambda: is_beside(400)))
current().terminate()
current().wait()

# As in a session of X11, where the same program can have both kinds of window.
settings("mini-hidden=public\n")
only_x11 = {name: value for name, value in os.environ.items() if name != "WAYLAND_DISPLAY"}
driver.app = subprocess.Popen([PROGRAM, "settings"], env=only_x11, stderr=open(ROOT + "/app.txt", "a"))
soon(is_shown, 20)
act("Panel fijo")
check("on X11 it becomes a panel", soon(lambda: is_beside(400)))
act("Volver a la ventana normal")
check("and a normal window again, with its size", soon(lambda: around()[2] == 1200 and panel() and panel()[2] > 1000))
print("     ", panel())
current().terminate()
current().wait()

settings("panel=on\nmini-hidden=public\n")
launch_env = {name: value for name, value in os.environ.items() if name != "DISPLAY"}
driver.app = subprocess.Popen([PROGRAM, "settings"], env=launch_env, stderr=open(ROOT + "/app.txt", "a"))
check("without an X server it is a normal window, and it says so", soon(lambda: "no deja poner paneles" in text(), 20))
current().terminate()
print(open(ROOT + "/app.txt").read())
result()
