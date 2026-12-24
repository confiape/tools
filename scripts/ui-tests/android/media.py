"""The tools for video, audio and the text of images, from «Compartir», with the decoders of
the phone. Install before an APK built with INSPECT=1.
Usage: media.py [FILE...]   More videos to try, which can be H.264, HEVC, AV1 or VP9. NET=1 also downloads a list."""
import pathlib
import sys

from driver import *

DATA = pathlib.Path(__file__).resolve().parents[3] / "core/data"
SEND = f"am start -W -n {PACKAGE}/.MainActivity -a android.intent.action.SEND"
OUT = pathlib.Path(os.environ.get("OUT", "/tmp/tools-slint-android-media"))
failed = 0


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[-700:], flush=True)
    failed += not value


def soon(condition, seconds=20):
    try:
        return bool(wait(condition, seconds))
    except TimeoutError:
        return False


def files():
    return set(shell("ls /sdcard/Download").split())


def address(name):
    """In the media library."""
    shell("content call --uri content://media --method scan_volume --arg external_primary")
    for _ in range(20):
        found = re.search(rf"_id=(\d+), _display_name={re.escape(name)}\s", shell("content query --uri content://media/external/file --projection _id:_display_name"))
        if found:
            return f"content://media/external/file/{found[1]}"
        time.sleep(0.5)
    raise TimeoutError(name)


def share(name, kind, tool):
    uri = address(name)
    shell(f"am force-stop {PACKAGE}")
    shell(f"{SEND} -t {kind} -d {uri} --eu android.intent.extra.STREAM {uri} --grant-read-uri-permission")
    adb("forward", f"tcp:{PORT}", "localabstract:tools-slint-inspect")
    wait(lambda: tool in names("listitem"), 40)
    press(tool)


def ends(what, before, extension, seconds=60):
    """Waits for a new file, copies it to the computer and returns whether there is one."""
    made = lambda: [name for name in files() - before if name.endswith(extension)]
    good = soon(lambda: "Guardado" in text() and made(), seconds)
    check(what, good)
    for name in made():
        adb("pull", f"/sdcard/Download/{name}", str(OUT / f"{what.split(':')[0]}{extension}"))


def process(name):
    return shell(f"pidof {name}").strip() or shell(f"ps -A -o NAME | grep {name}").strip()


OUT.mkdir(parents=True, exist_ok=True)
shell("rm -rf /sdcard/Download/*")
shell("logcat -c")
videos = [DATA / "test/clip.mp4", *map(pathlib.Path, sys.argv[1:])]
adb("push", *map(str, videos), str(DATA / "ocr/sample.png"), "/sdcard/Download/")

for video in videos:
    kind = "video/webm" if video.suffix == ".webm" else "video/mp4"
    share(video.name, kind, "Video a GIF")
    soon(lambda: "Pesará entre" in text())
    fill("Final", "0:02")
    before = files()
    press("Crear GIF")
    ends(f"{video.stem}: GIF", before, ".gif", 120)
    share(video.name, kind, "Extraer audio")
    soon(lambda: " · " in text())
    before = files()
    press("Guardar audio")
    ends(f"{video.stem}: MP3", before, ".mp3", 120)

share("clip.mp4", "video/mp4", "Recortar video y audio")
soon(lambda: "H.264" in text())
fill("Inicio", "2.5")
before = files()
press("Recortar")
ends("clip-cut: MP4", before, ".mp4")

share("sample.png", "image/png", "Texto de una imagen")
check("the text of an image", soon(lambda: "El niño comió piña en Málaga." in text()))

if len(videos) > 1:
    # In the middle, and with the application out of sight.
    share(videos[1].name, "video/mp4", "Video a GIF")
    soon(lambda: "Pesará entre" in text())
    fill("Ancho en píxeles", "1280")
    before = files()
    press("Crear GIF")
    time.sleep(0.5)
    press("Cancelar")
    time.sleep(2)
    check("cancelling leaves nothing", files() == before and not process("libtools_worker.so"))
    fill("Ancho en píxeles", "640")
    press("Crear GIF")
    shell("input keyevent 3")
    ends_at = time.time() + 90
    while time.time() < ends_at and not files() - before:
        time.sleep(1)
    check("a GIF goes on in the background", bool(files() - before))

if os.environ.get("NET"):
    start()
    open_tool("Descargar video")
    fill("Enlace del video o de la lista", "https://www.youtube.com/playlist?list=PL6B3937A5D230E335")
    press("Buscar")
    check("a list", soon(lambda: "Official Blender Open Movies" in text(), 90))
    press("Desmarcar todos")
    time.sleep(0.5)
    for name in names("checkbox")[-2:]:
        press(name)
    press("Solo audio")
    press("MP3")
    press("Descargar 2 videos")
    check("it starts", soon(lambda: "Descargando 1 de 2" in text(), 60))
    shell("input keyevent 3")
    time.sleep(5)
    check("with its notification", "DownloadService" in shell(f"dumpsys activity services {PACKAGE}"))
    done = lambda: len(shell("ls '/sdcard/Download/Official Blender Open Movies'").strip().splitlines()) == 2
    end = time.time() + 240
    while time.time() < end and not (done() and "No such" not in shell("ls '/sdcard/Download/Official Blender Open Movies'")):
        time.sleep(3)
    check("it ends in the background", done())
    print(shell("ls -l '/sdcard/Download/Official Blender Open Movies'"))

crashes = [line for line in shell("logcat -d").splitlines() if "FATAL" in line or "panicked" in line]
check(f"no crashes {crashes[:3]}", not crashes)
sys.exit(failed > 0)
