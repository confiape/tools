"""The app among the rest of the desktop, on X11: a single window, the tray, the global
shortcut, the clipboard and the settings. The tray is the one of fakes.py."""
import shutil

from driver import *

SETTINGS, AUTOSTART = HOME + "/.config/tools-slint/settings", HOME + "/.config/autostart/tools-slint.desktop"
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[:900], flush=True)
    failed += not value


def soon(condition, seconds=6):
    try:
        return bool(wait(condition, seconds))
    except TimeoutError:
        return False


def settings(text=""):
    os.makedirs(os.path.dirname(SETTINGS), exist_ok=True)
    open(SETTINGS, "w").write(text)


def saved():
    return dict(line.split("=", 1) for line in open(SETTINGS).read().splitlines())


def again(*arguments):
    """Starts the app once more. Returns how it ended."""
    return subprocess.run([PROGRAM, *arguments], timeout=15).returncode


def cpu(seconds=5):
    ticks = lambda: sum(map(int, open(f"/proc/{app.pid}/stat").read().rsplit(")", 1)[1].split()[11:13]))
    before = ticks()
    time.sleep(seconds)
    return ticks() - before


def is_over():
    return app.poll() is not None


def launch(*arguments, env={}):
    """Opens the app without waiting for its window."""
    global_app = subprocess.Popen([PROGRAM, *arguments], env={**os.environ, **env}, stderr=open(ROOT + "/app.txt", "w"))
    sys.modules["driver"].app = globals()["app"] = global_app


def begin(*arguments):
    start(*arguments)
    globals()["app"] = sys.modules["driver"].app


def content(name):
    """The text of a control, which AT-SPI does not always have."""
    click("Copiar " + name)
    return clipboard() or ""


def shared_state():
    """Settings, single window and closing, as they come."""
    settings()
    shutil.rmtree(os.path.dirname(AUTOSTART), ignore_errors=True)
    begin()
    check("a second start ends at once", again() == 0 and not is_over() and len(windows()) == 1)
    check("a tool in the second start opens it", again("slug") == 0 and soon(lambda: "Slug" in texts() and "Separador" in text()))
    fill("Títulos, uno por línea", "Hola Mundo")
    check("it works", soon(lambda: "hola-mundo" in content("Slug")))
    check("another one keeps the work of the first", again("base64") == 0 and soon(lambda: "Base64" in texts()))
    click("Inicio")
    check("a name that is not a tool only shows the window", again("../x") == 0 and "Slug" not in texts()[:1])
    check("hidden does nothing if it is open", again("--hidden") == 0 and len(windows()) == 1)
    click("Ajustes")
    page = ["Tema", "Sugerir según el portapapeles", "Atajo global", "Seguir en la bandeja al cerrar", "Iniciar con el sistema"]
    check("the settings are all there", all(name in names() for name in page))
    on = lambda name: has_state(find(name), "CHECKED")
    check("only the harmless ones are on", [on(name) for name in page[1:]] == [True, False, False, False])
    check("the shortcut is not active", "Activo" not in text())
    click("Iniciar con el sistema")
    check("starting with the system writes one entry", soon(lambda: os.path.exists(AUTOSTART)) and "--hidden" in open(AUTOSTART).read() and on("Iniciar con el sistema"))
    click("Iniciar con el sistema")
    check("and turning it off leaves nothing", soon(lambda: not os.path.exists(AUTOSTART)) and not os.path.exists(os.path.dirname(AUTOSTART)))
    click("Seguir en la bandeja al cerrar")
    check("without a tray it says so", soon(lambda: "no tiene bandeja" in text(), 9))
    shot("ajustes")
    close()
    check("and closing ends the app", soon(is_over))


def tray():
    settings("tray=on\n")
    fake("tray", True)
    begin("slug")
    check("the icon registers", soon(lambda: fake("state")["items"]))
    properties = fake("properties")
    check("with its picture", properties["Id"] == "tools-slint" and [icon[:2] for icon in properties["IconPixmap"]] == [[32, 32], [128, 128]])
    check("and its menu", [row[1]["label"] for row in fake("menu")[1][2]] == ["Abrir", "Miniventana", "Salir"])
    fill("Títulos, uno por línea", "Hola Mundo")
    before = memory()
    close()
    check("closing hides the window", soon(lambda: not windows()) and not is_over())
    time.sleep(1.5)
    print("     memory with a tool open:", before, "hidden:", memory(), "processor in 5 s:", cpu(), "ticks")
    fake("activate")
    check("the icon brings it back, with its work", soon(windows) and focus() is None and "hola-mundo" in content("Slug"))
    close()
    soon(lambda: not windows())
    check("a second start brings it back", again("cidr") == 0 and soon(windows) and soon(lambda: "CIDR" in text()))
    close()
    soon(lambda: not windows())
    fake("choose", 1)
    check("Abrir brings it back", soon(windows))
    close()
    soon(lambda: not windows())
    fake("locked", True)
    fake("tray", False)
    time.sleep(12)
    check("without a tray while the screen is locked it waits", not windows() and not is_over())
    count = len(fake("state")["items"])
    fake("tray", True)
    fake("locked", False)
    check("and registers again", soon(lambda: len(fake("state")["items"]) > count) and not windows())
    fake("tray", False)
    check("if the tray goes away the window comes back", soon(windows, 14))
    close()
    check("and then closing ends the app", soon(is_over))

    fake("tray", True)
    launch("--hidden")
    count = len(fake("state")["items"])
    check("it starts hidden", soon(lambda: len(fake("state")["items"]) > count) and not windows())
    time.sleep(1)
    print("     memory when it starts hidden:", memory(), "processor in 5 s:", cpu(), "ticks")
    fake("choose", 1)
    check("and opens", soon(windows) and soon(lambda: find("Buscar herramienta")))
    fake("choose", 2)
    check("Salir ends the app", soon(is_over) and app.returncode == 0)
    fake("tray", False)
    launch("--hidden")
    time.sleep(6)
    check("hidden without a tray, it waits for it", not windows())
    check("and then shows the window", soon(windows, 30))
    app.terminate()
    app.wait()


def jobs():
    """Closing and starting again while something is working."""
    settings("tray=on\nshortcut=off\n")
    fake("tray", True)
    big = HOME + "/grande.bin"
    subprocess.run(["head", "-c", "700000000", "/dev/urandom"], stdout=open(big, "wb"))
    begin("archive")
    soon(lambda: fake("state")["items"])
    click("Crear")
    drop(big)
    click("Crear archivo.zip") if find("Crear archivo.zip") else click("Crear grande.zip")
    check("a job starts", soon(lambda: find("Cancelar")))
    close()
    soon(lambda: not windows())
    check("hidden during a job", not windows() and again("slug") == 0 and soon(windows) and soon(lambda: "Separador" in text()))
    key("Escape")
    subprocess.run(["sync"])
    check("the job ended by itself", soon(lambda: any(name.endswith(".zip") for name in os.listdir(HOME) + os.listdir(DOWNLOADS)), 60))
    app.terminate()
    app.wait()
    for folder in (HOME, DOWNLOADS):
        for name in os.listdir(folder):
            if name.endswith((".zip", ".bin")):
                os.remove(f"{folder}/{name}")

    # The switch, on and off quickly, ends as the last one says.
    settings("shortcut=off\n")
    count = len(fake("state")["items"])
    begin()
    click("Ajustes")
    for _ in range(5):
        click("Seguir en la bandeja al cerrar")
    check("quick changes of the tray end well", soon(lambda: len(fake("state")["items"]) > count) and "no tiene bandeja" not in text())
    time.sleep(1)
    close()
    check("and it hides", soon(lambda: not windows()) and not is_over())
    fake("choose", 2)
    check("until Salir", soon(is_over))

    # The alarm of the timer.
    settings("tray=on\nshortcut=off\n")
    count = len(fake("state")["items"])
    begin("timer")
    soon(lambda: len(fake("state")["items"]) > count)
    click("Temporizador")
    fill("Minutos", "0")
    fill("Segundos", "6")
    click("Iniciar")
    close()
    check("the window hides with a timer", soon(lambda: not windows()))
    check("and its alarm shows it", soon(windows, 12) and soon(lambda: find("Detener")))
    app.terminate()
    app.wait()


def shortcut():
    is_open = lambda: find("Buscar herramienta", "panel") or find("Buscar herramienta", "grouping")
    settings()
    begin("slug")
    press = lambda: key("space", "Control_L", "Shift_L")
    press()
    time.sleep(1)
    check("a new user has no shortcut", not is_open())
    click("Ajustes")
    click("Atajo global")
    check("turned on, it says its keys", soon(lambda: "Activo: Ctrl+Mayús+Espacio" in text()) and saved()["shortcut"] == "0")
    app.terminate()
    app.wait()
    begin("slug")
    press()
    check("the shortcut is kept, and opens the search", soon(is_open))
    app.terminate()
    app.wait()
    # Something else has the key.
    code = X.XKeysymToKeycode(DISPLAY, ctypes.c_ulong(0x20))
    X.XGrabKey(DISPLAY, code, 5, ctypes.c_ulong(X.XDefaultRootWindow(DISPLAY)), 1, 1, 1)
    X.XSync(DISPLAY, 0)
    settings("shortcut=0\n")
    begin()
    check("a taken key is told at the start", soon(lambda: "ya usa Ctrl+Mayús+Espacio" in text()))
    shot("aviso")
    click("Ajustes", "button")
    check("and in the settings", "ya usa Ctrl+Mayús+Espacio" in text())
    x, y, width, height = box(find("Teclas"))
    click_at(x + width - 20, y + height // 2)
    x, y, width, height = box(wait(lambda: find("Ctrl+Alt+Espacio", "list item")))
    click_at(x + 20, y + height // 2)
    check("another one works", soon(lambda: "Activo: Ctrl+Alt+Espacio" in text()) and saved()["shortcut"] == "1")
    click("Inicio")
    click("Slug") if find("Slug") else again("slug")
    key("space", "Control_L", "Alt_L")
    check("and opens the search", soon(is_open))
    key("Escape")
    click("Ajustes")
    click("Atajo global")
    check("it can be turned off", soon(lambda: "Activo" not in text()) and saved()["shortcut"] == "off")
    app.terminate()
    app.wait()
    X.XUngrabKey(DISPLAY, code, 5, ctypes.c_ulong(X.XDefaultRootWindow(DISPLAY)))
    X.XSync(DISPLAY, 0)


def offers():
    settings("shortcut=off\n")
    clipboard('{"nombre": "secreto"}')
    begin()
    check("the clipboard is suggested", soon(lambda: "Copiaste un JSON" in text()) and "secreto" not in text())
    shot("sugerencia")
    click("Abrir en JSON Pretty")
    check("and opens in its tool", soon(lambda: "JSON válido" in text()) and "secreto" in content("Entrada"))
    click("Inicio")
    time.sleep(1)
    check("only once", "Copiaste" not in text())

    def refocus():
        X.XSetInputFocus(DISPLAY, ctypes.c_ulong(X.XDefaultRootWindow(DISPLAY)), 1, 0)
        X.XSync(DISPLAY, 0)
        time.sleep(0.3)
        focus()

    clipboard("SELECT * FROM t WHERE id = 1")
    refocus()
    check("a new one, when the window has the keyboard again", soon(lambda: "Copiaste" in text() and "SQL" in text()))
    click("Descartar sugerencia")
    refocus()
    time.sleep(0.8)
    check("dismissed, it does not come back", "Copiaste" not in text())
    clipboard("Hola, ¿qué tal?")
    refocus()
    time.sleep(0.8)
    check("a normal text gives nothing", "Copiaste" not in text())
    clipboard("[" + '{"a": 1},' * 300_000 + "{}]")
    refocus()
    check("a long one is suggested too", soon(lambda: "Copiaste un JSON" in text()))
    click("Ajustes")
    click("Sugerir según el portapapeles")
    click("Inicio")
    refocus()
    time.sleep(0.8)
    check("it can be turned off", "Copiaste" not in text() and saved()["clipboard"] == "off")
    check("nothing of it is written", "secreto" not in open(SETTINGS).read() + open(ROOT + "/app.txt").read())
    print("     memory at the start page:", memory(), "processor in 5 s:", cpu(), "ticks")
    app.terminate()
    app.wait()


parts = {"window": shared_state, "tray": tray, "jobs": jobs, "shortcut": shortcut, "offers": offers}
for name in sys.argv[1:] or parts:
    print(name)
    try:
        parts[name]()
    except Exception as error:
        check(f"{name}: {type(error).__name__} {error}"[:600], False)
        if app and app.poll() is None:
            app.kill()
            app.wait()
sys.exit(failed > 0)
