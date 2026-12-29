"""«Ver Word» and «Word y Excel a PDF» with the real converter, which it downloads from the internet (32 MB).
Usage: session.sh [WxH] office.py FOLDER, with some .docx and .xlsx inside. NET=0 skips the download, if it was done before."""
import glob
import shutil

import driver
from driver import *

FILES = sorted(glob.glob(os.path.abspath(sys.argv[1]) + "/*"))
WORK = ROOT + "/office"
CACHE = HOME + "/.cache/tools-slint"
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[-900:], flush=True)
    failed += not value


def soon(condition, seconds=20):
    try:
        return bool(wait(condition, seconds, 0.05))
    except TimeoutError:
        return False


def converters():
    return subprocess.run(["pgrep", "-f", CACHE + "/office/"], capture_output=True, text=True).stdout.split()


def left():
    return [os.path.join(at, name) for at, _, files in os.walk(CACHE + "/files") for name in files]


shutil.rmtree(WORK, ignore_errors=True)
os.makedirs(WORK)
if os.environ.get("NET") != "0":
    shutil.rmtree(CACHE + "/office", ignore_errors=True)
    start("office-pdf")
    check("explains the component", soon(lambda: "github.com/developer0hye/office2pdf" in text()))
    shot("office-component")
    click("Descargar office2pdf")
    check("the download can be cancelled", soon(lambda: find("Cancelar", "button")))
    click("Cancelar", "button")
    check("nothing is left", soon(lambda: find("Descargar office2pdf", "button")) and not os.path.exists(CACHE + "/office"))
    click("Descargar office2pdf")
    check("it is installed", soon(lambda: not find("Descargar office2pdf", "button") and not find("Cancelar", "button"), 300))
    stop()

word = [path for path in FILES if path.endswith(".docx")]
start("office-pdf")
copies = [shutil.copy(path, WORK) for path in FILES if path.endswith((".docx", ".xlsx"))]
drop(*copies)
click("Convertir a PDF")
check("converts all of them", soon(lambda: "Guardado: " in text(), 60))
wheel(10)
shot("office-converted")
# One stays next to the original, and several go to a new folder.
made = sorted(glob.glob(WORK + ("/Convertidos a PDF" if len(copies) > 1 else "") + "/*.pdf"))
print("    ", len(made), "of", len(copies), [os.path.basename(path) for path in made])
check("they are PDF", len(made) == len(copies) and all(open(path, "rb").read(5) == b"%PDF-" for path in made))
stop()

for path in word:
    start("word-view")
    began = time.time()
    drop(path)
    shown = soon(lambda: "Página 1 de" in text() or "no se pudo" in text() or "«" + os.path.basename(path) in text(), 40)
    print(f"     {os.path.basename(path)}: {time.time() - began:.2f} s", [name for name in texts() if name.startswith("de ")][:1])
    time.sleep(0.5)
    shot("word-" + os.path.basename(path)[:12])
    check("shows or explains " + os.path.basename(path), shown)
    close()
    driver.app.wait(15)
check("no process and no file stays", soon(lambda: not converters() and not left()))

start("office-pdf")
click("Componente office2pdf 0.12.1")
click("Eliminar", "button")
check("the component can be removed", soon(lambda: find("Descargar office2pdf", "button")) and not os.path.exists(CACHE + "/office"))
shot("office-removed")
stop()
sys.exit(failed > 0)
