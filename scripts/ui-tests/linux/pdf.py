"""«Ver PDF» with the real worker: turn pages, change the size, move the page and what cannot be opened.
Usage: session.sh [WxH] pdf.py. With BIG=file.pdf it only measures how long its pages take, and the memory."""
import shutil

import driver
from driver import *

WORK = ROOT + "/pdf"
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[-900:], flush=True)
    failed += not value


def soon(condition, seconds=20):
    try:
        return bool(wait(condition, seconds, 0.03))
    except TimeoutError:
        return False


def sample(pages):
    """Pages of A4 with a red corner at the top left and a blue one at the bottom right, and their number."""
    objects = ["<</Type/Catalog/Pages 2 0 R>>", f"<</Type/Pages/Count {pages}/Kids[{' '.join(f'{4 + at * 2} 0 R' for at in range(pages))}]/MediaBox[0 0 595 842]/Resources<</Font<</F 3 0 R>>>>>>", "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"]
    for at in range(pages):
        content = f"1 0 0 rg 0 742 100 100 re f 0 0 1 rg 495 0 100 100 re f 0 g BT /F 200 Tf 150 350 Td ({at + 1}) Tj ET"
        objects += [f"<</Type/Page/Parent 2 0 R/Contents {5 + at * 2} 0 R>>", f"<</Length {len(content)}>>\nstream\n{content}\nendstream"]
    out, places = b"%PDF-1.4\n", []
    for at, body in enumerate(objects):
        places.append(len(out))
        out += f"{at + 1} 0 obj\n{body}\nendobj\n".encode()
    table = "".join(f"{place:010} 00000 n \n" for place in places)
    return out + f"xref\n0 {len(places) + 1}\n0000000000 65535 f \n{table}trailer\n<</Size {len(places) + 1}/Root 1 0 R>>\nstartxref\n{len(out)}\n%%EOF".encode()


def write_file(name, data):
    with open(f"{WORK}/{name}", "wb") as file:
        file.write(data)
    return f"{WORK}/{name}"


def frame():
    return next((node for node in nodes() if role_of(node) in ("image", "icon") and name_of(node).startswith("Página")), None)


def label():
    node = frame()
    return name_of(node) if node else ""


def colour(x, y):
    """Of a point of the frame, from its corner, or from the opposite one when negative."""
    from PIL import ImageGrab

    left, top, width, height = box(frame())
    at = (left + (x if x >= 0 else width + x), top + (y if y >= 0 else height + y))
    return ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).convert("RGB").getpixel(at)


RED, BLUE = (255, 0, 0), (0, 0, 255)


def at_end():
    """The whole page can be shorter than the frame."""
    left, top, width, height = box(frame())
    return colour(-20, min(height, int(width * 842 / 595)) - 20) == BLUE


def show_frame():
    """The whole frame on the screen, with the controls."""
    move(WIDTH - 40, 65)
    for _ in range(20):
        button(1, 5)
        button(0, 5)
    time.sleep(0.3)


def workers():
    found = subprocess.run(["pgrep", "-u", str(os.getuid()), "-f", "--", "--worker"], capture_output=True, text=True).stdout.split()
    return [pid for pid in found if os.path.exists(f"/proc/{pid}/exe") and os.path.realpath(f"/proc/{pid}/exe") == os.path.realpath(PROGRAM)]


shutil.rmtree(WORK, ignore_errors=True)
os.makedirs(WORK)

if big := os.environ.get("BIG"):
    start("pdf-view")
    print("memory of the empty tool (private, proportional):", memory())
    began = time.time()
    drop(big)
    wait(lambda: " de " in label(), 60, 0.02)
    print(f"first page, with {time.time() - began - 0.7:.2f} s since it was dropped: {label()}")
    show_frame()
    time.sleep(1.5)
    pages = int(label().split(" de ")[1].split(".")[0])
    for what, pause in (("with a pause", 1.5), ("in a row", 0)):
        times = []
        for page in range(6):
            before = label()
            x, y, width, height = box(find("Siguiente", "button"))
            began = time.time()
            click_at(x + width / 2, y + height / 2)
            wait(lambda: label().split(".")[0] != before.split(".")[0], 60, 0.005)
            times.append(round(time.time() - began, 2))
            time.sleep(pause)
        print("next page,", what, times)
    print("memory:", memory())
    fill("Página", str(pages // 2))
    began = time.time()
    wait(lambda: label() == f"Página {pages // 2} de {pages}", 60, 0.005)
    print(f"far page: {time.time() - began:.2f} s, plus up to 0.25")
    for _ in range(6):
        click("Acercar")
    time.sleep(4)
    print("memory with 400 %:", memory())
    stop()
    sys.exit()

document = write_file("a.pdf", sample(12))
start("pdf-view")
drop(document)
check("the first page", soon(lambda: label() == "Página 1 de 12"))
show_frame()
x, y, width, height = box(frame())
shot("pdf")
check("the frame and its controls are on the screen", y + height <= HEIGHT and box(find("Siguiente", "button"))[1] > 55)
check("it takes the whole width", colour(20, 20) == RED and colour(-20, 20) == (255, 255, 255))
click("Siguiente")
check("the next one", soon(lambda: label() == "Página 2 de 12"))

move(x + width / 2, y + height / 2)
for _ in range(60):
    button(1, 5)
    button(0, 5)
time.sleep(0.3)
check("the wheel goes to its end", at_end())
click("Siguiente")
check("another page starts at its top", soon(lambda: label() == "Página 3 de 12") and soon(lambda: colour(20, 20) == RED, 2))

click_at(x + width / 2, y + height / 2)
key("Right")
check("the keyboard turns the page", soon(lambda: label() == "Página 4 de 12"))
key("End")
check("and goes to its end", soon(at_end, 2))
key("Left")
check("and back", soon(lambda: label() == "Página 3 de 12"))

for _ in range(3):
    click("Acercar")
check("bigger", soon(lambda: "200 %" in text()))
time.sleep(1)
key_point = (x + width / 2, y + height / 2)
move(*key_point)
button(1)
for step in range(20):
    move(key_point[0] + step * width / 45, key_point[1] + step * height / 45)
time.sleep(0.2)
button(0)
time.sleep(0.6)
shot("pdf-bigger")
click_at(*key_point)
key("Home")
time.sleep(0.3)
for _ in range(3):
    move(*key_point)
    button(1)
    for step in range(20):
        move(key_point[0] + step * width / 45, key_point[1])
    time.sleep(0.2)
    button(0)
    time.sleep(0.5)
check("dragging moves it to the sides", colour(20, 20) == RED)
click("Ajustar al ancho")
check("fits again", soon(lambda: "100 %" in text()))
click("Alejar")
click("Alejar")
time.sleep(1)
check("smaller, in the middle", colour(20, 20) != RED and colour(int(width / 4) + 20, 20) == RED)
shot("pdf-smaller")
click("Ajustar al ancho")

fill("Página", "99")
check("a page that is not there", soon(lambda: "escribe un número de 1 a 12" in text()) and label() == "Página 3 de 12")
fill("Página", "11")
check("a far page", soon(lambda: label() == "Página 11 de 12"))
click_at(*key_point)
for _ in range(12):
    key("Left")
for _ in range(5):
    key("Right")
check("many at once end in the last one", soon(lambda: label() == "Página 6 de 12"))
check("no process stays", soon(lambda: not workers()))

time.sleep(0.5)
wheel(-60)
check("the wheel goes out of the frame at its limit", find("Elige un PDF", exact=False))
drop(write_file("malo.pdf", b"%PDF-1.4\nbasura"))
check("a broken file", soon(lambda: "está dañado: no se puede leer" in text()) and frame() is None)
check("the original is the same", open(document, "rb").read() == sample(12))
close()
driver.app.wait(15)
left = [os.path.join(at, name) for at, _, files in os.walk(HOME + "/.cache/tools-slint") for name in files]
check("nothing is left", sorted(os.listdir(WORK)) == ["a.pdf", "malo.pdf"] and not left and not workers())
sys.exit(failed > 0)
