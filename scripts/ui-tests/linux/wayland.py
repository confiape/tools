"""The app among the rest of a desktop on Wayland that is not GNOME, such as KDE Plasma or Sway:
clipboard, a single window, tray, global shortcut and small window. Run it inside a session of
that desktop, in a virtual machine. TRAY=x,y is where the icon appears, to press it as a hand
does. Needs a program with the feature `inspect`. What a desktop does not offer has to be
explained by the app, and is printed."""
from shell import *

DESKTOP = os.environ.get("XDG_CURRENT_DESKTOP", "")
CLOSE, OTHER = ((0xFFEB, SHIFT, 0x71), (0xFFEB, 0xFF51)) if "sway" in DESKTOP else ((ALT, F4), (ALT, 0xFF09))
again = lambda *arguments: subprocess.run([PROGRAM, *arguments], timeout=15).returncode
ticks = lambda: sum(map(int, open(f"/proc/{current().pid}/stat").read().rsplit(")", 1)[1].split()[11:13]))


def settings(text):
    os.makedirs(os.path.dirname(SETTINGS), exist_ok=True)
    open(SETTINGS, "w").write(text)


def ended(program):
    program.terminate()
    program.wait()


def is_in_tray():
    try:
        return bool(items())
    except GLib.Error:  # Nothing keeps the icons.
        return False


def maximized():
    code = "import gi; gi.require_version('Gtk','3.0'); from gi.repository import Gtk; w=Gtk.Window(title='otra'); w.add(Gtk.Entry()); w.maximize(); w.show_all(); Gtk.main()"
    program = subprocess.Popen([sys.executable, "-c", code], env={**os.environ, "GDK_BACKEND": "wayland"}, stderr=subprocess.DEVNULL)
    time.sleep(3)
    return program


def middle(label):
    """Where a control of the small window is on the screen."""
    x, y, *_ = mini("place")
    left, top, width, height = next(node["box"] for node in mini() if node["label"] == label)
    return x + left + width / 2, y + top + height / 2


def push(label):
    click_at(*middle(label))
    time.sleep(0.4)


def click_at(x, y, button=0x110):
    move(x, y)
    mouse(True, button)
    mouse(False, button)



def main_window():
    settings("")
    launch()
    check("it opens on Wayland, with the keyboard", soon(is_shown, 20) and soon(is_active))
    other = other_window()
    press(CONTROL, 0x61)
    press(CONTROL, 0x63)
    time.sleep(0.5)
    again()
    print("      a second start from a program without permission takes the keyboard:", soon(is_active, 3))
    if not is_active():
        press(*OTHER)
    check("what a Wayland program copies is suggested", soon(is_active) and soon(lambda: "Copiaste" in text() and "docker" in text().split("Copiaste")[1][:60]))
    ended(other)
    check("a second start with a tool opens it", again("slug") == 0 and soon(lambda: "Separador" in text()) and current().poll() is None)

    act("Ajustes")
    act("Atajo global")
    accept = lambda: next((node for node in others() if role_of(node) in ("button", "push button") and name_of(node).replace("&", "") in ("OK", "Aceptar")), None)
    soon(lambda: accept() or "Este escritorio no ofrece" in text(), 15)
    if accept():
        Atspi.Action.do_action(accept(), 0)
    has_shortcut = soon(lambda: "Activo. Según el sistema" in text())
    print("     ", next((line for line in texts() if "Según el sistema" in line or "no ofrece atajos" in line), ""))
    check("the shortcut is active, or the app says that it cannot be", has_shortcut or "no ofrece atajos globales" in text())
    if has_shortcut:
        other = other_window()
        press(CONTROL, SHIFT, SPACE)
        check("the shortcut brings the window to the front", soon(is_active))
        check("ready to search", soon(lambda: find("Buscar herramienta", "panel") or find("Buscar herramienta", "grouping")))
        press(ESCAPE)
        ended(other)

    act("Ajustes")
    act("Seguir en la bandeja al cerrar")
    has_tray = soon(is_in_tray)
    check("the icon is in the tray, or the app says that there is none", has_tray or soon(lambda: "no tiene bandeja" in text()))
    time.sleep(1)
    if has_tray:
        before = memory()
        press(*CLOSE)
        check("closing hides it", soon(lambda: not is_shown()) and current().poll() is None)
        time.sleep(1.5)
        start = ticks()
        time.sleep(5)
        print("      memory (private, proportional):", before, "hidden:", memory(), "processor in 5 s:", ticks() - start, "ticks")
        if has_shortcut:
            press(CONTROL, SHIFT, SPACE)
            check("the shortcut shows it, with the keyboard", soon(is_shown) and soon(is_active))
            press(ESCAPE)
            press(*CLOSE)
            soon(lambda: not is_shown())
        if "TRAY" in os.environ:
            click_at(*map(int, os.environ["TRAY"].split(",")))
            check("the icon shows it, with the keyboard", soon(is_shown) and soon(is_active))
            press(*CLOSE)
            soon(lambda: not is_shown())
        check("a second start shows it with its tool", again("cidr") == 0 and soon(is_shown) and soon(lambda: "CIDR" in text()))
        check("and with the keyboard", soon(is_active))
    ended(current())


def small_window():
    settings("mini=on\nmini-hidden=public\n")
    launch("--hidden")
    check("the small window starts alone", soon(lambda: mini("place"), 15) and not is_shown())
    time.sleep(1.5)
    print("     ", mini("place"), mini_texts())
    other = maximized()
    push("Ocultar las IP")
    is_over = soon(lambda: "Mostrar las IP" in mini_texts(), 3)
    print("      it stays over a maximized window:", is_over)
    ended(other)
    before = mini("place")
    move(before[0] + 40, before[1] + 12)
    mouse(True)
    for _ in range(5):
        slide(-4, -2)
    for _ in range(9):
        slide(-50, -30)
    mouse(False)
    check("it can be dragged", soon(lambda: abs(mini("place")[0] - before[0] + 470) < 40 and abs(mini("place")[1] - before[1] + 280) < 40, 3))
    print("      from", before, "to", mini("place"))
    time.sleep(2.5)
    moved = mini("place")
    address = next(label for label in mini_texts() if label.startswith("Copiar "))
    push(address)
    other = maximized()
    click_at(700, 500)
    press(CONTROL, 0x76)
    entry = lambda: [Atspi.Text.get_text(node, 0, -1) for node in others() if role_of(node) == "text"]
    check("its copy reaches a program of Wayland", soon(lambda: any(text.count(".") == 3 for text in entry()), 3))
    print("     ", len(entry()), "fields")
    ended(other)
    push("Abrir Tools")
    check("it opens Tools, with the keyboard", soon(is_shown) and soon(is_active))
    press(*CLOSE)
    check("closing Tools leaves it", soon(lambda: not is_shown()) and mini("place"))
    ended(current())
    launch("--hidden")
    soon(lambda: mini("place"), 15)
    time.sleep(1.5)
    print("     ", mini("place"), moved)
    is_back = all(abs(a - b) <= 2 for a, b in zip(mini("place"), moved))
    push("Abrir Tools")
    soon(is_shown)
    act("Ajustes")
    check("it stays over the others, or the app says that it does not", is_over or "no la mantiene encima" in text())
    check("it comes back to its place, or the app says that the desktop chooses it", is_back or "Este escritorio elige su lugar" in text())
    press(*CLOSE)
    soon(lambda: not is_shown())
    push("Cerrar la miniventana")
    check("closing the last thing ends the program", soon(lambda: current().poll() is not None))


print("desktop:", DESKTOP)
parts = {"main": main_window, "small": small_window}
for name in sys.argv[1:] or parts:
    parts[name]()
    time.sleep(1)
settings("")
print(open(ROOT + "/app.txt").read())
result()
