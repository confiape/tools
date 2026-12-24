"""The small status window in a real GNOME on Wayland: its place, that it stays over the
others, moving it, copying from it, and opening Tools. For gnome.sh, with a program that
has the feature `inspect`."""
from shell import *


def settings(text):
    os.makedirs(os.path.dirname(SETTINGS), exist_ok=True)
    open(SETTINGS, "w").write(text)


def middle(label):
    """Where a control of the small window is on the screen."""
    x, y, *_ = mini("place")
    left, top, width, height = next(node["box"] for node in mini() if node["label"] == label)
    return x + left + width / 2, y + top + height / 2


def push(label):
    move(*middle(label))
    mouse(True)
    mouse(False)
    time.sleep(0.4)


def ended():
    current().terminate()
    current().wait()


ticks = lambda: sum(map(int, open(f"/proc/{current().pid}/stat").read().rsplit(")", 1)[1].split()[11:13]))
press(ESCAPE)
settings("mini=on\nmini-hidden=public\n")
launch("--hidden")
check("it starts alone", soon(lambda: mini("place"), 15) and not is_shown())
time.sleep(1)
print("     ", mini_texts())
place = mini("place")
print("      place", place, "work area", subprocess.run(["xprop", "-root", "_NET_WORKAREA"], capture_output=True, text=True).stdout.strip())
check("in the corner of the bottom", place[0] + place[2] in range(1170, 1200) and place[1] + place[3] in range(770, 800))
window = subprocess.run("xprop -name 'Tools: miniventana' _NET_WM_STATE _NET_WM_DESKTOP _NET_FRAME_EXTENTS", shell=True, capture_output=True, text=True).stdout
print("      " + window.replace("\n", "\n      "))
check("over the others and out of the lists", "ABOVE" in window and "SKIP_TASKBAR" in window)
time.sleep(2)
start = ticks()
time.sleep(10)
print("      only the small window: memory", memory(), "processor in 10 s:", ticks() - start, "ticks")

other = subprocess.Popen(
    [sys.executable, "-c", "import gi; gi.require_version('Gtk','3.0'); from gi.repository import Gtk; w=Gtk.Window(title='otra'); w.add(Gtk.Entry()); w.maximize(); w.show_all(); Gtk.main()"],
    env={**os.environ, "GDK_BACKEND": "wayland"}, stderr=subprocess.DEVNULL)
time.sleep(3)
move(600, 100)  # The first movement only makes the mouse appear.
push("Ocultar las IP")
check("it gets the mouse over a maximized window", soon(lambda: "Mostrar las IP" in mini_texts()))

before = mini("place")
x, y = before[0] + 40, before[1] + 12
move(x, y)
mouse(True)
# As a hand does it: the first steps are short, and then the window follows.
for _ in range(5):
    slide(-4, -2)
for _ in range(9):
    slide(-50, -30)
mouse(False)
after = mini("place")
check("it can be dragged", soon(lambda: abs(mini("place")[0] - before[0] + 470) < 40 and abs(mini("place")[1] - before[1] + 280) < 40))
print("      from", before, "to", mini("place"))
time.sleep(2.5)
print("      saved", open(SETTINGS).read().split())

push("Abrir Tools")
check("it opens Tools", soon(is_shown))
check("with the keyboard", soon(is_active))
print("      both: memory", memory())
press(ALT, F4)
check("closing Tools leaves it", soon(lambda: not is_shown()) and mini("place"))
time.sleep(2)
print("      hidden again: memory", memory())
moved = mini("place")
ended()
launch("--hidden")
soon(lambda: mini("place"), 15)
time.sleep(1.5)
check("it comes back to its place", all(abs(a - b) <= 2 for a, b in zip(mini("place"), moved)))
print("      ", mini("place"), moved)

push("Copiar test0")
move(400, 300)
mouse(True)
mouse(False)
press(CONTROL, 0x76)
entry = lambda: [Atspi.Text.get_text(node, 0, -1) for node in others() if role_of(node) == "text"]
check("the copy reaches a program of Wayland", soon(lambda: "192.0.2.5" in entry()))
print("      ", entry())
push("Cerrar la miniventana")
check("closing the last thing ends the program", soon(lambda: current().poll() is not None))
check("and it stays off", "mini=off" in open(SETTINGS).read())
other.terminate()

# So the desktop tells the X programs their scale, as with a screen at 150 %.
subprocess.run(["xrdb", "-merge"], input="Xft.dpi: 144\n", text=True)
settings("mini=on\nmini-hidden=public\n")
launch("--hidden")
soon(lambda: mini("place"), 15)
time.sleep(1)
x, y, width, height = mini("place")
check(f"it follows the scale {(x, y, width, height)}", width == 369 and x + width in range(1160, 1200) and y + height in range(760, 800))
ended()

print(open(ROOT + "/app.txt").read())
result()
