"""Run it with transfer.sh."""
import hashlib
import importlib.util
import os
import re
import subprocess
import sys
import time

import driver as linux

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("android_driver", HERE + "/android/driver.py")
android = importlib.util.module_from_spec(spec)
spec.loader.exec_module(android)
RELAYS = os.environ["RELAYS"]
CUT = bool(os.environ.get("CUT"))
CLOSE = os.environ.get("CLOSE")
TOOL = "Enviar entre dispositivos"

ends = [("listen", "48999", "inspect"), ("listen", "50001", "to-android"), ("connect", "48650", "to-linux")]
relays = [subprocess.Popen([sys.executable, HERE + "/relay.py", mode, port, f"{RELAYS}/{name}"]) for mode, port, name in ends]


def code(app):
    app.wait_text("Escríbelo en el otro")
    return re.search(r"\d{3} \d{3}", app.text())[0]


def make(name, size):
    path = f"{RELAYS}/{name}"
    with open(path, "wb") as file:
        file.write(os.urandom(size))
    return path


def receive_on_android():
    # It would ask for it over the question of the transfer. The one of the local network is answered below.
    android.shell(f"pm grant {android.PACKAGE} android.permission.POST_NOTIFICATIONS")
    android.start()
    android.open_tool(TOOL)
    android.tap("Recibir", "radiobutton")
    android.tap("Recibir", "button")
    time.sleep(1.5)
    if "pide permiso" in android.text():
        android.system_tap("Allow", "ALLOW", "Permitir")


def received():
    """Files in the cache of the Linux app, and what it saved."""
    found = [os.path.join(at, name) for folder in ("/.cache/tools-slint/received", "/Descargas") for at, _, names in os.walk(linux.HOME + folder) for name in names]
    return [path for path in found if "prueba-" in path or "/received/" in path]


def close_halfway():
    """Closes one of the two in the middle of a large file."""
    big = make("prueba-grande.bin", 600_000_000)
    settings = linux.HOME + "/.config/tools-slint/settings"
    os.makedirs(os.path.dirname(settings), exist_ok=True)
    open(settings, "w").close()
    android.shell("rm -f /sdcard/Download/prueba-*")
    if CLOSE == "sender":
        receive_on_android()
        linux.start("send-files")
        linux.drop(big)
        linux.fill("Dirección", "127.0.0.1:50001")
        linux.fill("Código", code(android))
        linux.click("Enviar", "button")
        android.wait_text("quiere enviarte")
        android.tap("Aceptar")
    else:
        android.adb("push", big, "/sdcard/Download/prueba-grande.bin")
        android.shell("content call --uri content://media --method scan_volume --arg external_primary")
        found = android.wait(lambda: re.search(r"_id=(\d+), _display_name=prueba-grande.bin\s", android.shell("content query --uri content://media/external/file --projection _id:_display_name")))
        uri = f"content://media/external/file/{found[1]}"
        linux.start("send-files")
        linux.click("Recibir", "radio button")
        time.sleep(0.4)
        linux.click("Recibir", "button")
        number = code(linux)
        android.shell(f"am force-stop {android.PACKAGE}")
        android.shell(f"am start -W -n {android.PACKAGE}/.MainActivity -a android.intent.action.SEND -t application/octet-stream -d {uri} --eu android.intent.extra.STREAM {uri} --grant-read-uri-permission")
        android.wait(lambda: TOOL in android.names("listitem") or "prueba-grande.bin" in android.text())
        if TOOL in android.names("listitem"):
            android.press(TOOL)
        android.wait_text("prueba-grande.bin")
        android.fill("Dirección", "10.0.2.2:50002")
        android.fill("Código", number)
        android.tap("Enviar", "button")
        linux.wait_text("quiere enviarte")
        linux.click("Aceptar")
    linux.wait(lambda: " MB de " in linux.text())
    time.sleep(1)
    if CLOSE == "receiver":
        assert received(), "nothing was arriving"
    linux.close()
    ended = linux.app.wait(15)
    # The one that closes says goodbye.
    android.wait_text("El otro dispositivo lo canceló")
    assert ended == 0 and not received(), received()
    if CLOSE == "sender":
        assert "prueba-" not in android.shell("ls /sdcard/Download")
    print(f"ok: the {CLOSE} closed in the middle, and nothing was left")


try:
    if CLOSE:
        close_halfway()
        sys.exit()
    files = [make("prueba-a.bin", 20_000_000), make("prueba-b.txt", 0)]
    android.shell("rm -f /sdcard/Download/prueba-*")
    receive_on_android()
    os.makedirs(linux.HOME + "/.config/tools-slint", exist_ok=True)
    with open(linux.HOME + "/.config/tools-slint/settings", "w") as settings:
        settings.write("tray=on\nshortcut=off\n")
    linux.fake("tray", True)
    linux.start("send-files")
    linux.drop(*files)
    linux.fill("Dirección", "127.0.0.1:50001")
    linux.fill("Código", code(android))
    linux.click("Enviar", "button")
    android.wait_text("quiere enviarte 2 archivos")
    android.tap("Aceptar")
    if CUT:
        for app in (android, linux):
            app.wait_text("Se perdió la conexión")
        assert "prueba-" not in android.shell("ls /sdcard/Download")
        print("ok: cut, and nothing was left")
        sys.exit()
    linux.wait_text("Enviado. Ya")
    android.wait_text("Guardado en Descargas")
    received = android.shell("sha256sum /sdcard/Download/prueba-*")
    assert all(hashlib.file_digest(open(path, "rb"), "sha256").hexdigest() in received for path in files), received
    android.shell("input swipe 500 1500 500 700 300")
    android.wait(lambda: android.find("Abrir prueba-b.txt") and android.find("Compartir todos"), 10)
    print("ok: files to Android, which can be opened there")

    linux.click("Recibir", "radio button")
    time.sleep(0.4)
    linux.click("Recibir", "button")
    number = code(linux)
    # The question shows the window if it is hidden.
    linux.close()
    linux.wait(lambda: not linux.windows())
    android.start()
    android.open_tool(TOOL)
    android.tap("Texto", "radiobutton")
    android.fill("Texto", "desde el móvil")
    android.fill("Dirección", "10.0.2.2:50002")
    android.fill("Código", number)
    android.tap("Enviar", "button")
    linux.wait(linux.windows)
    linux.focus()
    linux.wait_text("quiere enviarte un texto")
    linux.click("Aceptar")
    linux.wait_text("Texto recibido")
    android.wait_text("Enviado. Ya")
    print("ok: text to Linux")
except Exception:
    # The error only has the screen of one of the two.
    print("Linux:", linux.text() if linux.app and linux.app.poll() is None else "closed", "\nAndroid:", android.text() or "closed")
    linux.shot("linux")
    raise
finally:
    android.shell("rm -f /sdcard/Download/prueba-*")
    if linux.app and linux.app.poll() is None:
        linux.stop()
    for relay in relays:
        relay.kill()
