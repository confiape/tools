"""«Ver Excel» with the real worker: sheets, parts, search, the whole text of a cell, CSV and what cannot be opened.
Usage: session.sh [WxH] sheet.py. With BIG=file.xlsx it only measures how long it takes, and the memory."""
import shutil
import zipfile

import driver
from driver import *

WORK = ROOT + "/sheet"
TYPES = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[-900:], flush=True)
    failed += not value


def soon(part, seconds=20):
    try:
        return bool(wait_text(part, seconds))
    except TimeoutError:
        return False


def workbook(name, *sheets):
    """Each sheet is a list of rows with numbers and texts."""
    path = f"{WORK}/{name}"
    relation = lambda at, kind, target: f'<Relationship Id="r{at}" Type="{TYPES}/{kind}" Target="{target}"/>'
    cell = lambda value: f"<c><v>{value}</v></c>" if isinstance(value, (int, float)) else f'<c t="inlineStr"><is><t>{value}</t></is></c>'
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as file:
        file.writestr("_rels/.rels", f'<Relationships>{relation(0, "officeDocument", "xl/workbook.xml")}</Relationships>')
        file.writestr("xl/workbook.xml", "<workbook><sheets>" + "".join(f'<sheet name="Hoja {at + 1}" id="r{at}"/>' for at in range(len(sheets))) + "</sheets></workbook>")
        file.writestr("xl/_rels/workbook.xml.rels", "<Relationships>" + "".join(relation(at, "worksheet", f"s{at}.xml") for at in range(len(sheets))) + "</Relationships>")
        for at, rows in enumerate(sheets):
            file.writestr(f"xl/s{at}.xml", "<worksheet><sheetData>" + "".join(f"<row>{''.join(map(cell, row))}</row>" for row in rows) + "</sheetData></worksheet>")
    return path


def measure(path):
    start("sheet-view")
    before = memory()
    began = time.time()
    drop(path)
    wait_text(" de ", 100)
    wait(lambda: any(name.startswith("A1: ") for name in names("button")), 100, 0.03)
    print(f"abrir: {time.time() - began:.2f} s")
    began = time.time()
    click("Filas siguientes")
    wait(lambda: any(name.startswith("A51: ") for name in names("button")), 100, 0.03)
    print(f"otra parte: {time.time() - began:.2f} s; memoria de la ventana: {before} -> {memory()}")
    shot("big")
    stop()


shutil.rmtree(WORK, ignore_errors=True)
os.makedirs(WORK)
if "BIG" in os.environ:
    measure(os.environ["BIG"])
    sys.exit()

long = "Una celda con un texto que no cabe en el ancho de su columna"
book = workbook("libro.xlsx", [["Producto", "Precio"], ["Año", 12.5], [long, 3]], [[row * 100 + column for column in range(30)] for row in range(1, 121)])
start("sheet-view")
drop(book)
check("shows the first sheet", soon("Filas 1 a 3 de 3 · Columnas A a B de 2") and find("B2: 12.5", "button"))
click("A3: " + long, "button")
check("tells the whole text of a cell", soon("Celda A3"))
shot("sheet")
fill("Buscar", "ano")
check("finds without accents", soon("1 celda.") and find("Ir a A2", "button"))
click("Guardar la hoja en CSV")
wheel(20)
check("saves a CSV", soon("Guardado: libro - Hoja 1.csv"))
check("the CSV is right", open(WORK + "/libro - Hoja 1.csv", encoding="utf-8").read() == f"Producto,Precio\nAño,12.5\n{long},3\n")
stop()

start("sheet-view")
drop(workbook("grande.xlsx", [[row * 100 + column for column in range(30)] for row in range(1, 121)]))
check("shows a part of a big one", soon("Filas 1 a 50 de 120 · Columnas A a T de 30"))
shot("sheet-part")
click("Filas siguientes")
check("goes down", soon("Filas 51 a 100 de 120"))
click("Columnas siguientes")
check("goes to the side", soon("Columnas U a AD de 30") and find("U51: 5120", "button"))
fill("Ir a la celda", "c120")
check("goes to a cell", soon("Celda C120") and bring("C120: 12002", "button"))
shot("sheet-cell")
wheel(60)
check("the wheel goes out of the sheet at its end", soon("Guardar la hoja en CSV"))
stop()

start("sheet-view")
with open(WORK + "/malo.xlsx", "wb") as file:
    file.write(b"PK\3\4 roto")
drop(WORK + "/malo.xlsx")
check("explains a broken file", soon("está dañado"))
check("the window goes on", driver.app.poll() is None)
stop()
sys.exit(failed > 0)
