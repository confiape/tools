"""Opening what the tools save: one file, each one of several, their folder, and programs,
which are not opened. `xdg-open` is one that only writes down what it is asked for.
Usage: session.sh open.py"""
import shutil
import zipfile

import driver
from driver import *
from PIL import Image

WORK, OPENED = ROOT + "/open", ROOT + "/opened.txt"
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[-900:], flush=True)
    failed += not value


def soon(condition, seconds=20):
    try:
        return bool(wait(condition, seconds))
    except TimeoutError:
        return False


def opened():
    """What was asked for since the last time."""
    time.sleep(0.3)
    found = open(OPENED).read().splitlines()
    open(OPENED, "w").close()
    return [os.path.relpath(path, WORK) for path in found]


def invoke(name):
    """What a screen reader does."""
    Atspi.Action.do_action(find(name, "button") or find(name, "push button"), 0)


shutil.rmtree(WORK, ignore_errors=True)
os.makedirs(WORK + "/bin")
open(OPENED, "w").close()
with open(WORK + "/bin/xdg-open", "w") as script:
    script.write(f'#!/bin/sh\necho "$1" >> "{OPENED}"\n')
os.chmod(WORK + "/bin/xdg-open", 0o755)
os.environ["PATH"] = WORK + "/bin:" + os.environ["PATH"]
images = []
for at, name in enumerate(("uno", "dos", "año tres")):
    images.append(f"{WORK}/{name}.png")
    Image.new("RGB", (40 + at, 30), (90 * at, 40, 80)).save(images[-1])

start("image-convert")
drop(images[0])
click("Convertir")
check("a file: its buttons", soon(lambda: find("Abrir archivo") and find("Abrir carpeta")))
click("Abrir archivo")
new = opened()
check(f"it opens {new}", len(new) == 1 and new[0].startswith("uno") and new[0] != "uno.png")
click("Abrir carpeta")
check("and its folder", opened() == ["."])
os.remove(f"{WORK}/{new[0]}")
click("Abrir archivo")
check("one that is gone", soon(lambda: "se movió o se borró" in text()) and opened() == [])

drop(*images[1:])
click("Convertir 3 imágenes")
soon(lambda: find("Abrir la carpeta nueva"))
check("several files: each row opens", all(bring(f"Abrir {name}.png") for name in ("uno", "dos", "año tres")))
click("Abrir uno.png")
found = opened()
check(f"with the mouse {found}", found == ["imágenes nuevas/uno.png"])
bring("Abrir año tres.png")
invoke("Abrir año tres.png")
found = opened()
check(f"and with accessibility {found}", found == ["imágenes nuevas/año tres.png"])
click("Abrir la carpeta nueva")
check("and the folder", opened() == ["imágenes nuevas"])
stop()

package = WORK + "/paquete.zip"
with zipfile.ZipFile(package, "w") as archive:
    for name in ("leeme.txt", "instalar.sh", "sub/virus.pdf.exe", "sub/foto.jpg"):
        archive.writestr(name, name)
start("archive")
drop(package)
soon(lambda: find("Extraer todo"))
click("Extraer todo")
check("the files of a folder", soon(lambda: find("Abrir la carpeta nueva")) and bring("Abrir leeme.txt") and bring("Abrir foto.jpg"))
check("but no programs", not find("Abrir instalar.sh") and not find("Abrir virus.pdf.exe") and "virus.pdf.exe" in text())
click("Abrir foto.jpg")
check("one of a folder inside", opened() == ["paquete/sub/foto.jpg"])
stop()
print("failures:", failed)
sys.exit(failed > 0)
