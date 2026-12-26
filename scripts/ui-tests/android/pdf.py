"""«Ver PDF» with a file shared by another app: turn pages, move them with the finger and change their size.
Install before an APK built with INSPECT=1."""
import os
import sys

from driver import *

HERE = os.path.dirname(os.path.abspath(__file__))
share = {}
# Only its functions: the rest of that file are its own tests.
exec(open(HERE + "/share.py").read().split('\nadb("forward"')[0], share)
source = open(HERE + "/../linux/pdf.py").read()
exec("def sample" + source.split("def sample")[1].split("def write_file")[0])
soon, media, share_file = share["soon"], share["media"], share["share_file"]
SHOTS = os.environ.get("SHOTS")
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[:900], flush=True)
    failed += not value


def frame():
    return next((node for node in nodes() if node["label"].startswith("Página ") and " de " in node["label"]), None)


def label():
    return (frame() or {"label": ""})["label"]


def picture(name):
    """What the screen shows, which is kept in the folder SHOTS if there is one."""
    from io import BytesIO

    from PIL import Image

    image = Image.open(BytesIO(adb("exec-out", "screencap", "-p", raw=True))).convert("RGB")
    if SHOTS:
        image.save(f"{SHOTS}/{name}.png")
    return image


def has(image, colour):
    """Whether the colour of a corner of the page is on the screen."""
    data = image.resize((image.width // 8, image.height // 8), 0).tobytes()
    return sum(all(abs(data[at + part] - colour[part]) < 30 for part in range(3)) for at in range(0, len(data), 3)) > 20


RED, BLUE = (255, 0, 0), (0, 0, 255)


def swipe(x, y, to_x, to_y):
    shell(f"input swipe {int(x)} {int(y)} {int(to_x)} {int(to_y)} 400")
    time.sleep(1)


adb("forward", f"tcp:{PORT}", "localabstract:tools-slint-inspect")
shell("logcat -c")
share_file(media("prueba.pdf", sample(12)), "application/pdf", cold=True)
check("it is offered for a PDF", soon(lambda: any("Ver PDF" in name for name in names()), 40))
time.sleep(1)  # It is still appearing.
press(next(name for name in share["choices"]() if "Ver PDF" in name))
check("the first page", soon(lambda: label() == "Página 1 de 12", 40))
time.sleep(1)
width, height = size()
swipe(width / 2, height * 0.35, width / 2, height * 0.1)
image = picture("page")
check("its image", has(image, RED))
press("Siguiente")
check("the next one", soon(lambda: label() == "Página 2 de 12"))
for _ in range(3):
    press("Acercar")
check("bigger", soon(lambda: "200 %" in text()))
time.sleep(2)
for _ in range(6):
    swipe(width * 0.85, height * 0.6, width * 0.15, height * 0.6)
    swipe(width / 2, height * 0.8, width / 2, height * 0.3)
image = picture("end")
check("the finger moves it to its opposite corner", has(image, BLUE) and not has(image, RED))
tap("Página siguiente")
check("the button at its end", soon(lambda: label() == "Página 3 de 12"))
for _ in range(3):
    swipe(width * 0.15, height * 0.6, width * 0.85, height * 0.6)
image = picture("start")
check("another page starts at its top, with the controls", has(image, RED) and find("Siguiente"))
press("Ajustar al ancho")
fill("Página", "12")
check("a far page", soon(lambda: label() == "Página 12 de 12"))
press("Anterior")
check("back", soon(lambda: label() == "Página 11 de 12"))
print("memory:", memory())
left = shell(f"run-as {PACKAGE} find cache/files -type f 2>/dev/null").strip()
check("no copy is left", not left or "not debuggable" in left)
check("nothing failed", "panicked" not in shell("logcat -d"))
shell("rm -f /sdcard/Download/prueba.pdf")
sys.exit(failed > 0)
