"""The tools for video, audio and the text of images, with the real worker.
Usage: session.sh media.py [local] [text] [close] [net]. Without names, all but net, which uses the internet.
LONG is a video of an hour or more, for `close`: ffmpeg -f lavfi -i testsrc2 -f lavfi -i sine -t 7200 -c:v libx264 -c:a aac long.mp4"""
import glob
import shutil

import driver
from driver import *

DATA = os.path.abspath(HERE + "/../../../core/data")
PARTS = sys.argv[1:] or ["local", "text", "close"]
DOWNLOADS, CACHE = HOME + "/Descargas", HOME + "/.cache/tools-slint"
WORK = ROOT + "/media"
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


def workers():
    """Processes of the app apart from the window."""
    found = subprocess.run(["pgrep", "-u", str(os.getuid()), "-f", "--", "--worker"], capture_output=True, text=True).stdout.split()
    return [pid for pid in found if os.path.exists(f"/proc/{pid}/exe") and os.path.realpath(f"/proc/{pid}/exe") == os.path.realpath(PROGRAM)]


def left():
    """What is where the tools write, with the hidden files."""
    found = []
    for folder in (WORK, DOWNLOADS, CACHE + "/media", CACHE + "/files"):
        found += [os.path.join(at, name) for at, folders, files in os.walk(folder) for name in files]
    return sorted(found)


def fresh():
    for folder in (WORK, DOWNLOADS, CACHE + "/media", CACHE + "/files"):
        shutil.rmtree(folder, ignore_errors=True)
    os.makedirs(WORK)
    os.makedirs(DOWNLOADS)


def leave():
    """As the user does, with time to clean."""
    close()
    driver.app.wait(15)


def written():
    """The text of the panel, as the button copies it."""
    if not find("Copiar Texto"):
        return ""
    click("Copiar Texto")
    return clipboard() or ""


def copy(file, name=None):
    path = f"{WORK}/{name or os.path.basename(file)}"
    shutil.copy(file, path)
    return path


def open_with(tool, *files):
    start(tool)
    drop(*files)


if "local" in PARTS:
    fresh()
    clip = copy(DATA + "/test/clip.mp4")
    before = open(clip, "rb").read()
    open_with("video-gif", clip)
    check("the video is described", soon(lambda: "H.264 de 120 × 160" in text()))
    fill("Final", "3")
    check("the size is estimated", soon(lambda: "Pesará entre" in text()))
    fill("Final", "0")
    check("a wrong end is explained", soon(lambda: "El final tiene que estar después del inicio" in text()))
    fill("Final", "0:03")
    click("Crear GIF")
    check("GIF", soon(lambda: os.path.exists(WORK + "/clip.gif")) and open(WORK + "/clip.gif", "rb").read(6) == b"GIF89a")
    stop()

    open_with("video-cut", clip)
    soon(lambda: "H.264" in text())
    fill("Inicio", "2.5")
    fill("Final", "5")
    click("Recortar")
    check("cut", soon(lambda: os.path.exists(WORK + "/clip (recorte).mp4")))
    check("the original is the same", open(clip, "rb").read() == before)
    stop()

    open_with("audio-extract", clip)
    soon(lambda: "H.264" in text())
    click("Guardar audio")
    check("MP3", soon(lambda: os.path.exists(WORK + "/clip.mp3")))
    click("Original")
    check("the copy is offered", soon(lambda: "Copia el sonido tal como está, en M4A" in text()))
    click("Guardar audio")
    check("M4A", soon(lambda: os.path.exists(WORK + "/clip.m4a")))
    stop()
    check("only results are left", [os.path.basename(path) for path in left()] == ["clip (recorte).mp4", "clip.gif", "clip.m4a", "clip.mp3", "clip.mp4"])

if "text" in PARTS:
    fresh()
    open_with("image-text", copy(DATA + "/ocr/sample.png"))
    check("the text of a file", soon(lambda: "El niño comió piña en Málaga." in written()))
    stop()
    start("image-text")
    clipboard("sin imagen")
    click("Pegar una imagen")
    check("without an image", soon(lambda: "No hay una imagen copiada" in text(), 5))
    clipboard({"image": DATA + "/ocr/sample.png"})
    click("Pegar una imagen")
    check("the text of the clipboard", soon(lambda: "let total = 42;" in written()))
    leave()
    check("the copy of the image is deleted", left() == [WORK + "/sample.png"])

if "close" in PARTS and "LONG" not in os.environ:
    print("skip  close: LONG is not set")
elif "close" in PARTS:
    long = os.environ["LONG"]
    for tool, press in [("video-gif", "Crear GIF"), ("audio-extract", "Guardar audio"), ("video-cut", "Recortar")]:
        for way in ("cancel", "another tool", "close", "kill"):
            fresh()
            path = WORK + "/largo.mp4"
            os.link(long, path)
            open_with(tool, path)
            soon(lambda: "H.264" in text())
            if tool == "video-gif":
                fill("Ancho en píxeles", "1280")
                fill("Final", "1:10")
            if tool == "video-cut":
                fill("Inicio", "0:10")
            click(press, "button")
            started = soon(lambda: workers() and find("Cancelar"), 5)
            time.sleep(0.2)
            if way == "cancel" and started:
                click("Cancelar")
            elif way == "another tool":
                key("k", "Control_L")
                wait(lambda: find("Buscar herramienta", "entry") or find("Buscar herramienta", "text"))
                write("base64")
                key("Return")
            elif way == "close":
                leave()
            elif way == "kill":
                driver.app.kill()
                driver.app.wait()
            gone = soon(lambda: not workers(), 8)
            if tool == "video-cut" and way != "kill":
                # So fast that it can end before.
                check(f"{tool}, {way}: nothing is left half made", gone and soon(lambda: set(left()) <= {path, WORK + "/largo (recorte).mp4"}, 4))
            elif way == "kill":
                # Nobody is left to clean. The next work there does it.
                check(f"{tool}, {way}: no process is left", started and gone)
            else:
                check(f"{tool}, {way}: nothing is left", started and gone and soon(lambda: left() == [path], 4))
            if way in ("cancel", "another tool"):
                stop()

if "net" in PARTS:
    LIST = "https://www.youtube.com/playlist?list=PL6B3937A5D230E335"
    fresh()
    start("video-download")
    fill("Enlace del video o de la lista", "https://www.youtube.com/watch?v=SkVqJ1SGeL0&list=PL6B3937A5D230E335")
    click("Buscar", "button")
    check("a video of a list offers both", soon(lambda: find("Ver la lista completa") and find("Descargar"), 60))
    click("Ver la lista completa")
    check("the list", soon(lambda: "Official Blender Open Movies" in text() and find("Desmarcar todos"), 60))
    click("Desmarcar todos")
    boxes = [name for name in names("check box")]
    for name in [name for name in boxes if name in ("Agent 327: Operation Barbershop", "Caminandes 3: Llamigos", "Elephants Dream")][:2] or boxes[-2:]:
        click(name, "check box")
    click("Solo audio")
    click("MP3")
    click(next(name for name in names("button") if name.startswith("Descargar 2 ")))
    check("the progress of all", soon(lambda: "Descargando 1 de 2" in text(), 30))
    done = soon(lambda: "2 videos guardados en la carpeta" in text(), 170)
    check("the summary", done)
    check("two MP3 in their folder", len(glob.glob(DOWNLOADS + "/Official Blender Open Movies/*.mp3")) == 2 and len(left()) == 2)
    print(left())
    click("Marcar todos")
    click("Video", "radio button")
    click(next(name for name in names("button") if name.startswith("Descargar 1")))
    check("the rest starts", soon(lambda: "Descargando 1 de 15" in text() and glob.glob(CACHE + "/media/*/*"), 60))
    time.sleep(3)
    leave()
    check("closing in a list leaves nothing half made", len(left()) == 2 and not workers())
    start("video-download")
    fill("Enlace del video o de la lista", "https://www.youtube.com/watch?v=SkVqJ1SGeL0")
    click("Buscar", "button")
    soon(lambda: find("Descargar"), 60)
    click("Descargar")
    check("a download starts", soon(lambda: "Descargando video" in text() and glob.glob(CACHE + "/media/*/*"), 60))
    driver.app.kill()
    driver.app.wait()
    check("a crash leaves its folder", len(left()) > 2)
    start("video-download")
    check("which is deleted later", soon(lambda: len(left()) == 2, 10))
    stop()

sys.exit(failed > 0)
