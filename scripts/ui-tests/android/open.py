"""Opening and sharing what the tools save: one file, each one of several, a type that no
app opens, a plain save, and the notification of a download. Install before an APK built with
INSPECT=1. Usage: open.py. NET=1 also downloads a short video with the app out of sight."""
import pathlib
import sys
import tempfile
import zipfile

from driver import *

SEND = f"am start -W -n {PACKAGE}/.MainActivity"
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


def address(name):
    shell("content call --uri content://media --method scan_volume --arg external_primary")
    for _ in range(20):
        found = re.search(rf"_id=(\d+), _display_name={re.escape(name)}\s", shell("content query --uri content://media/external/file --projection _id:_display_name"))
        if found:
            return f"content://media/external/file/{found[1]}"
        time.sleep(0.5)
    raise TimeoutError(name)


def share(names_, kind, tool):
    uris = [address(name) for name in names_]
    shell(f"am force-stop {PACKAGE}")
    several = f"-a android.intent.action.SEND_MULTIPLE --eua android.intent.extra.STREAM {','.join(uris)}"
    shell(f"{SEND} -t {kind} -d {uris[0]} --grant-read-uri-permission " + (several if len(uris) > 1 else f"-a android.intent.action.SEND --eu android.intent.extra.STREAM {uris[0]}"))
    adb("forward", f"tcp:{PORT}", "localabstract:tools-slint-inspect")
    wait(lambda: tool in names("listitem"), 40)
    press(tool)


def front():
    return "".join(re.findall(r"topResumedActivity=.*? ([\w.]+/[\w.]+)", shell("dumpsys activity activities"))[:1])


def goes_out(what, button):
    """Another app comes to the front. Returns the last thing that was started."""
    shell("logcat -c")
    press(button)
    check(what, soon(lambda: front() and PACKAGE not in front(), 10))
    started = [line for line in shell("logcat -d -s ActivityTaskManager:I").splitlines() if "START u0" in line]
    print("     ", front(), re.sub(r".*START u0", "", started[-1])[:150] if started else "")
    for _ in range(4):
        if PACKAGE in front():
            break
        back()
    soon(lambda: PACKAGE in front(), 5)
    return " ".join(started)


work = pathlib.Path(tempfile.mkdtemp())
data = pathlib.Path(__file__).resolve().parents[3] / "core/data"
shell("rm -rf /sdcard/Download/*")
with zipfile.ZipFile(work / "varios.zip", "w") as archive:
    for name in ("nota.txt", "dato.epub", "programa.apk", "sub/foto.png"):
        archive.writestr(name, (data / "ocr/sample.png").read_bytes() if name.endswith("png") else name)
adb("push", str(work / "varios.zip"), str(data / "ocr/sample.png"), "/sdcard/Download/")

share(["sample.png"], "image/png", "Convertir imágenes")
soon(lambda: find("Convertir"))
press("Convertir")
check("a file: its buttons", soon(lambda: all(map(find, ("Abrir", "Compartir", "Ver en Descargas")))))
check("it opens as an image", "typ=image/" in goes_out("another app opens it", "Abrir"))
goes_out("it can be shared", "Compartir")
goes_out("and seen in Downloads", "Ver en Descargas")
shell("rm -f /sdcard/Download/sample*.jpg /sdcard/Download/sample*.webp")
shell("content delete --uri content://media/external/downloads --where \"_display_name like 'sample%' and _display_name <> 'sample.png'\"")
press("Abrir")
check("one that is gone", soon(lambda: "No se pudo abrir" in text()))

share(["varios.zip"], "application/zip", "Comprimir y descomprimir")
soon(lambda: find("Extraer todo"))
press("Extraer todo")
check("several files: each row opens", soon(lambda: find("Abrir nota.txt") and find("Abrir foto.png")))
check("but no programs", not find("Abrir programa.apk") and "programa.apk" in text())
goes_out("a row", "Abrir foto.png")
goes_out("all can be shared", "Compartir todos")
press("Abrir dato.epub")
time.sleep(1)
check("a type that no app opens is told", PACKAGE in front() and "ninguna aplicación abre" in text())
if PACKAGE not in front():
    back()
box = find("Abrir nota.txt")["box"]
check(f"the rows are large enough for a finger {box}", box[3] >= 100)

start()
open_tool("docker run a compose")
fill("docker run", "docker run -d -p 80:80 nginx")
soon(lambda: find("Guardar compose.yaml"))
save = "Guardar compose.yaml"
press(save)
time.sleep(1.5)
shell("input swipe 500 1500 500 700 300")  # They are after the result, out of a small screen.
check("a plain save offers to open it", soon(lambda: find("Abrir") and find("Compartir")))
goes_out("and it opens", "Abrir")

if os.environ.get("NET"):
    shell("cmd notification cancel_all 2>/dev/null")
    shell(f"pm grant {PACKAGE} android.permission.POST_NOTIFICATIONS")
    start()
    open_tool("Descargar video")
    fill("Enlace del video o de la lista", "https://www.youtube.com/watch?v=aqz-KE-bpKQ")
    press("Buscar")
    if soon(lambda: find("Solo audio"), 90):
        press("Solo audio")
        press("Descargar")
        soon(lambda: "Descargando" in text(), 30)
        shell("input keyevent 3")
        told = lambda: "Descarga terminada" in shell("dumpsys notification --noredact")
        end = time.time() + 180
        while time.time() < end and not told():
            time.sleep(2)
        check("a notification tells the end", told())
        shell("cmd statusbar expand-notifications")
        time.sleep(1.5)
        shell("uiautomator dump /sdcard/window.xml")
        found = re.search(r'text="Descarga terminada"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', shell("cat /sdcard/window.xml"))
        shell("logcat -c")
        if found:
            x1, y1, x2, y2 = map(int, found.groups())
            shell(f"input tap {(x1 + x2) // 2} {(y1 + y2) // 2}")
            time.sleep(3)
        started = shell("logcat -d -s ActivityTaskManager:I")
        check("and pressing it opens the file", "OpenActivity" in started and "typ=audio" in started)
        print("     ", front())
    else:
        print("the site did not answer:", text()[-300:])
crashes = [line for line in shell("logcat -d").splitlines() if "FATAL" in line or "panicked" in line]
check(f"no crashes {crashes[:3]}", not crashes)
print("failures:", failed)
sys.exit(failed > 0)
