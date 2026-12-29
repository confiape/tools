"""The small status window on X11: the settings, what it shows, copying, hiding the
addresses, its place and what is left when it closes. Needs a program with the feature
`inspect`. Without a window manager, so dragging and staying on top are in mini_gnome.py.
Usage: session.sh 1300x800 mini.py. STRACE=1 checks that nothing goes out without the public IP."""
import driver
from driver import *

SETTINGS = HOME + "/.config/tools-slint/settings"
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else str(mini_texts()) + text()[-500:], flush=True)
    failed += not value


def soon(condition, seconds=8):
    try:
        return bool(wait(condition, seconds))
    except TimeoutError:
        return False


def settings(text=""):
    os.makedirs(os.path.dirname(SETTINGS), exist_ok=True)
    open(SETTINGS, "w").write(text)


def saved():
    return dict(line.split("=", 1) for line in open(SETTINGS).read().splitlines())


def launch(*arguments, before=()):
    driver.app = subprocess.Popen([*before, PROGRAM, *arguments], stderr=open(ROOT + "/app.txt", "w"))


def push(label):
    """With the mouse."""
    x, y, *_ = mini("place")
    left, top, width, height = next(node["box"] for node in mini() if node["label"] == label)
    click_at(int(x + left + width / 2), int(y + top + height / 2))
    time.sleep(0.3)


settings("mini-hidden=public\n")
start("settings")
check("it is off at first", not has_state(bring("Miniventana de estado"), "CHECKED") and mini("place") is None)
click("Miniventana de estado")
check("it opens", soon(lambda: mini("place")))
soon(lambda: "…" not in mini_texts(), 6)
print("     ", mini_texts())
known = mini_texts()
check("it tells about the computer", all(name in known for name in ("CPU", "RAM", "Disco")) and "…" not in known)
check("the speed waits for its button", "sin medir" in known and "Medir la velocidad de internet" in known)
check("the battery and the time on are gone", not any(name in known for name in ("Red", "Batería", "Encendido")))
check("and not what is off", "IP pública" not in known)
place = mini("place")
check(f"in the corner {place}", place[0] + place[2] == WIDTH - 16 and place[1] + place[3] == HEIGHT - 16)
check("the public one can be shown", not has_state(bring("Miniventana: IP pública"), "CHECKED"))
click("Miniventana: Disco")
check("each thing can be left out", soon(lambda: "Disco" not in mini_texts()) and saved()["mini-hidden"] == "public,disk")
check("and it stays in its corner", soon(lambda: mini("place")[3] < place[3] and sum(mini("place")[1::2]) == HEIGHT - 16))

address = next(node["label"] for node in mini() if node["label"].startswith("Copiar "))
value = known[known.index(address) - 1]
push(address)
check("copying an address", clipboard() == value)
push("Ocultar las IP")
check("the addresses can be covered", soon(lambda: "Mostrar las IP" in mini_texts()) and value not in str(mini()))
check("and stay so", saved()["mini-covered"] == "on")
push("Mostrar las IP")

close()
check("closing the main one leaves it", soon(lambda: len(mini()) > 0) and driver.app.poll() is None)
time.sleep(1)
push("Abrir Tools")
check("it brings the main one back", soon(lambda: find("Buscar herramienta")))
focus()
click("Miniventana de estado")
check("it closes from the settings", soon(lambda: mini("place") is None) and saved()["mini"] == "off")
click("Miniventana de estado")
soon(lambda: mini("place"))
close()
time.sleep(0.5)
push("Cerrar la miniventana")
check("closing the last window ends the program", soon(lambda: driver.app.poll() is not None) and saved()["mini"] == "off")

settings("mini=on\nmini-hidden=public\nmini-place=0,0,0,0,30,40\n")
launch("--hidden")
check("it can start alone, in its place", soon(lambda: (mini("place") or [0])[:2] == (30, 40)) and len(windows()) == 1)
stop()
settings("mini=on\nmini-hidden=public\nmini-place=5000,0,1,1,30,40\n")
launch("--hidden")
soon(lambda: mini("place"))
time.sleep(0.5)
place = mini("place")
check(f"and in a visible one if its screen is gone {place}", place[0] + place[2] == WIDTH - 30 and place[1] + place[3] == HEIGHT - 40)
stop()

def mark():
    """What the menu of the tray says of the small window."""
    return next(properties["toggle-state"] for number, properties, _ in fake("menu")[1][2] if number == 3)


fake("tray", True)
settings("tray=on\nmini-hidden=public\n")
launch("--hidden")
soon(lambda: fake("state")["items"])
fake("choose", 3)
check("the tray turns it on", soon(lambda: mini("place")))
check("with its mark", soon(lambda: mark() == 1))
fake("choose", 3)
check("and off", soon(lambda: mini("place") is None) and driver.app.poll() is None and mark() == 0)
stop()

if os.environ.get("STRACE"):
    log = ROOT + "/network.txt"
    for hidden in ("public", ""):
        settings(f"mini=on\nmini-hidden={hidden}\n")
        launch("--hidden", before=("strace", "-f", "-qq", "-e", "trace=connect,sendto,sendmmsg", "-o", log))
        soon(lambda: mini("place"), 20)
        time.sleep(12)
        subprocess.run(["pkill", "-TERM", "-P", str(driver.app.pid)])
        driver.app.wait(15)
        # The main address is known with a socket to 192.0.2.1, which sends nothing.
        out = sorted({line.split("AF_INET", 1)[1][:80] for line in open(log) if "AF_INET" in line and "192.0.2.1" not in line})
        print("     ", *out[:6], sep="\n        ")
        check("no request without the public address" if hidden else "and some with it", bool(out) != bool(hidden))
print("failures:", failed)
sys.exit(failed > 0)
