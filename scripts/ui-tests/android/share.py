"""«Compartir» from other apps: texts, links and files, with the app closed and open.
Install before an APK built with INSPECT=1."""
import base64
import shlex
import sys
import tempfile

from driver import *

failed = 0
SEND = f"am start -W -n {PACKAGE}/.MainActivity -a android.intent.action.SEND"


def check(what, value):
    global failed
    print("ok  " if value else "FAIL", what, "" if value else text()[:700], flush=True)
    failed += not value


def soon(condition, seconds=12):
    try:
        return bool(wait(condition, seconds))
    except TimeoutError:
        return False


def share(content, *more, cold=False):
    if cold:
        shell(f"am force-stop {PACKAGE}")
    extra = f"--es android.intent.extra.TEXT {shlex.quote(content)}" if content is not None else ""
    return shell(f"{SEND} -t text/plain {extra} {' '.join(more)}")


def title():
    """Name of the open tool, which is the first text of the page."""
    return next((name for name in names("text")), "")


def choices():
    return names("listitem")


def media(name, content):
    """Puts a file in Downloads and returns its address in the media library."""
    with tempfile.NamedTemporaryFile() as file:
        file.write(content)
        file.flush()
        adb("push", file.name, f"/sdcard/Download/{name}")
    for _ in range(20):
        found = re.search(rf"_id=(\d+), _display_name={re.escape(name)}\s", shell("content query --uri content://media/external/file --projection _id:_display_name"))
        if found:
            return f"content://media/external/file/{found[1]}"
        shell(f"content call --uri content://media --method scan_volume --arg external_primary")
        time.sleep(0.5)
    raise TimeoutError(name)


def share_file(uri, kind, cold=False):
    if cold:
        shell(f"am force-stop {PACKAGE}")
    return shell(f"{SEND} -t {kind} -d {uri} --eu android.intent.extra.STREAM {uri} --grant-read-uri-permission")


def alive():
    return bool(shell(f"pidof {PACKAGE}").strip())


adb("forward", f"tcp:{PORT}", "localabstract:tools-slint-inspect")
shell("logcat -c")

share("Mira: https://www.youtube.com/watch?v=aqz-KE-bpKQ", cold=True)
check("closed: a video link opens its tool", soon(lambda: "https://www.youtube.com/watch?v=aqz-KE-bpKQ" in text(), 30) and title() == "Descargar video")
time.sleep(3)
check("and nothing starts", find("Buscar") and find("Buscar")["enabled"] and "Buscando" not in text())
back()
check("back goes to the start page", soon(lambda: "Datos" in names()))

share("{\"a\": 1}")
check("open: a JSON asks for the tool", soon(choices) and choices()[0] == "JSON Pretty" and choices()[-1] == "Enviar entre dispositivos")
press("JSON Pretty")
check("and opens there", soon(lambda: title() == "JSON Pretty" and '"a": 1' in text()))
share("SELECT * FROM t WHERE a = 1")
check("over an open tool too", soon(choices))
back()
check("back closes the list and leaves the tool", soon(lambda: not choices()) and title() == "JSON Pretty" and '"a": 1' in text())
share("https://youtu.be/aqz-KE-bpKQ")
check("another tool opens beside", soon(lambda: title() == "Descargar video"))
back()
check("and back finds the first with its work", soon(lambda: title() == "JSON Pretty") and '"a": 1' in text())

share("Hola, ¿qué tal?")
check("a normal text can be sent or used", soon(choices) and choices()[-1] == "Enviar entre dispositivos")
press("Enviar entre dispositivos")
check("the text is ready to send", soon(lambda: "Hola, ¿qué tal?" in text()))
start()

png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
image = media("prueba fase6.png".replace(" ", "_"), png)
print("    ", share_file(image, "image/png", cold=True).strip().splitlines()[-1])
check("closed: an image", soon(lambda: "Enviar entre dispositivos" in choices(), 30) and len(choices()) == 5)
shell("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
time.sleep(2)
check("turning the phone keeps the list", len(choices()) == 5)
press(choices()[0])
check("the tool has the file", soon(lambda: "prueba_fase6.png" in text()))
shell("settings put system user_rotation 0")
time.sleep(1.5)
check("turning it again keeps the tool", "prueba_fase6.png" in text())
share_file(media("prueba_fase6.json", b'{"clave": [1, 2]}'), "application/json")
check("open: the text of a file", soon(lambda: "JSON Pretty" in choices()))
press("JSON Pretty")
check("is read", soon(lambda: '"clave"' in text()))
share_file(media("prueba_fase6.pdf", b"%PDF-1.4\nroto"), "application/pdf")
check("a PDF, even if it is broken", soon(lambda: choices() and "Enviar entre dispositivos" in choices()))
press("Enviar entre dispositivos")
check("can be sent", soon(lambda: "prueba_fase6.pdf" in text()))

# What must not be taken.
start()
shell(f"{SEND} -t image/png --eu android.intent.extra.STREAM {image}")
check("a file without permission: only a message", soon(lambda: "no dio acceso" in text()) and not choices())
press("Cerrar")
for what, extra in {
    "a path": "--eu android.intent.extra.STREAM file:///data/data/com.warren.tools.slint/files/settings",
    "nothing": "",
    "a number instead of a text": "--ei android.intent.extra.TEXT 7",
    "a text instead of a file": "--es android.intent.extra.STREAM x",
}.items():
    shell(f"{SEND} -t application/octet-stream {extra}")
    check(f"{what}: only a message", soon(lambda: "No se pudo abrir" in text()) and not choices() and alive())
    press("Cerrar")
shell(f"{SEND} -t image/png --eu android.intent.extra.STREAM content://no.existe/1")
check("an address that nobody has does not end the app", soon(choices) and alive())
press(choices()[0])
time.sleep(2)
check("nor using it", alive())
start()
# As much as a command of Android takes.
with tempfile.NamedTemporaryFile("w") as file:
    file.write("palabra " * 15_000)
    file.flush()
    adb("push", file.name, "/data/local/tmp/largo.txt")
shell(f"{SEND} -t text/plain --es android.intent.extra.TEXT \"$(cat /data/local/tmp/largo.txt)\"; rm /data/local/tmp/largo.txt")
check("a very long text", soon(choices) and alive())
back()
back()
share('{"b": 2}')
check("after leaving with back, it opens again", soon(lambda: "JSON Pretty" in choices()))
back()
shell(f"am start -n {PACKAGE}/.MainActivity -a android.intent.action.SEND_MULTIPLE -t image/png")
check("several of nothing", soon(lambda: "No se pudo abrir" in text()) and alive())

start()
press("Pegar y detectar")
time.sleep(1)
check("an empty clipboard is told", "sin texto" in text() or choices())

shell("rm /sdcard/Download/prueba_fase6.*")
crashes = [line for line in shell("logcat -d").splitlines() if "FATAL" in line or "panicked" in line]
check(f"no crashes {crashes[:3]}", not crashes)
sys.exit(failed > 0)
