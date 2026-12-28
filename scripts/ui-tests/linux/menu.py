"""The side menu and the start page: one open category at a time, search and keyboard."""
import time

from driver import *

CATEGORIES = ["Datos", "Texto", "Codificación", "Documentos", "Archivos", "Imágenes y video", "Web", "Red", "DevOps", "Conversores y tiempo"]
NARROW = WIDTH <= 760


def is_open(node):
    """The state itself does not reach AT-SPI."""
    return node.get_description().endswith(", desplegada")


def rows(name):
    """The rows of a category: first the one of the menu, then the one of the start page."""
    return [node for node in nodes() if name_of(node) == name and node.get_description().endswith("plegada")]


def opened():
    return [name_of(node) for node in nodes() if is_open(node)]


def check(what, value):
    print("ok  " if value else "FAIL", what, "" if value else text()[:900])
    global failed
    failed += not value


failed = 0
start()
check("everything starts collapsed", not opened() and "JSON Pretty" not in names())
check("all the categories are there", [name for name in names() if name in CATEGORIES] == CATEGORIES * (1 if NARROW else 2))
click("Archivos") if NARROW else None
if NARROW:
    time.sleep(0.3)
    click("Conversores y tiempo")
    time.sleep(0.4)
    spots = [box(find(name)) for name in ("Conversores y tiempo", "Cronómetro y temporizador")]
    check("an opened category is in sight with its tools", all(55 < y and y + height <= HEIGHT for _, y, _, height in spots))
    click("Conversores y tiempo")
    click("Buscar herramienta")
write("yaml")
time.sleep(0.3)
check("the search of the start page has the keyboard", names("list item")[:1] == ["JSON, YAML, TOML y XML"] or "Validar YAML" in names("list item"))
key("Escape")
time.sleep(0.2)
check("Escape clears it", not names("list item") and "Datos" in names())
key("Down")
key("Down")
key("Return")
time.sleep(0.3)
check("Enter opens a category", opened() == ["Texto"] and "Comparar textos" in names())
key("Down")
key("Left")
key("Down")
key("Down")
key("Left")
time.sleep(0.2)
key("Left")
time.sleep(0.3)
check("left goes to the category, and then closes it", opened() == [])
key("End")
key("Right")
key("Right")
key("Return")
time.sleep(0.6)
check("the arrows open a tool", "Decimal" in text() and "Bases numéricas" in texts())
if NARROW:
    click("Abrir menú")
    time.sleep(0.3)
check("the menu shows only the category of the open tool", opened() == ["Conversores y tiempo"])
current = [node for node in nodes() if name_of(node) == "Bases numéricas" and (node.get_description() or "") == "Abierta"]
check("and highlights the tool", len(current) == 1)
x, y, width, height = box(rows("Texto")[0])
click_at(x + 40, y + height // 2)
time.sleep(0.3)
check("opening one closes the other", opened() == ["Texto"])
check("it all fits without scrolling", box(find("Acerca de"))[1] + box(find("Acerca de"))[3] <= HEIGHT)
x, y, width, height = box(find("Slug"))
click_at(x + 40, y + height // 2)
time.sleep(0.6)
check("a click opens a tool", "Slug" in texts() and not (NARROW and find("Inicio")))
if not NARROW:
    x, y, width, height = box(find("Inicio"))
    click_at(x + 40, y + height // 2)
    time.sleep(0.4)
    check("no category stays open in the start page", opened() == ["Conversores y tiempo"] and not is_open(rows("Conversores y tiempo")[0]))
key("k", "Control_L")
clipboard("cuenta atrás")
key("v", "Control_L")
time.sleep(0.4)
check("the search ignores what is collapsed", names("list item") == ["Cronómetro y temporizador"])
key("Return")
time.sleep(0.5)
check("and opens the tool", "Cronómetro y temporizador" in texts())
stop()
sys.exit(failed > 0)
