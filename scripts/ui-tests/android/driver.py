"""Drives the Android app. Slint does not publish its screen to Android, so the
text comes from the app itself, which has to be built with INSPECT=1 (see
app/src/inspect.rs). The dialogs of the system are read with uiautomator."""
import json
import os
import re
import socket
import subprocess
import time
import xml.etree.ElementTree as ElementTree

PACKAGE = "com.warren.tools.slint"
SERIAL = os.environ.get("SERIAL", "emulator-5580")
ADB = os.path.join(os.environ.get("ANDROID_HOME", os.path.expanduser("~/Android/Sdk")), "platform-tools/adb")
PORT = 48999


def adb(*arguments, raw=False):
    result = subprocess.run([ADB, "-s", SERIAL, *arguments], capture_output=True)
    return result.stdout if raw else (result.stdout + result.stderr).decode(errors="replace")


def shell(command):
    return adb("shell", command)


def start():
    """Opens the app from nothing, on its start page."""
    shell(f"am force-stop {PACKAGE}")
    shell(f"am start -n {PACKAGE}/.MainActivity")
    adb("forward", f"tcp:{PORT}", "localabstract:tools-slint-inspect")
    wait(lambda: find("Buscar herramienta"), 30)


# The screen of the app.


def ask(*command):
    with socket.create_connection(("127.0.0.1", PORT), 10) as stream:
        stream.sendall("\t".join(command).encode() + b"\n")
        return b"".join(iter(lambda: stream.recv(65536), b"")).decode()


def nodes():
    try:
        return [json.loads(line) for line in ask("dump").splitlines()]
    except OSError:
        return []


def find(name=None, role=None, exact=True):
    for node in nodes():
        if (name is None or (node["label"] == name if exact else name in node["label"])) and role in (None, node["role"]):
            return node


def texts():
    out = []
    for node in nodes():
        for text in (node["label"], node["value"]):
            if text and (not out or out[-1] != text):
                out.append(text)
    return out


def text():
    return " | ".join(texts())


def names(role=None):
    return [node["label"] for node in nodes() if node["label"] and role in (None, node["role"])]


def wait(condition, seconds=30, step=0.25):
    end = time.time() + seconds
    while time.time() < end:
        result = condition()
        if result:
            return result
        time.sleep(step)
    raise TimeoutError(text()[:1500])


def wait_text(part, seconds=30):
    wait(lambda: part in text(), seconds)
    return text()


# Fingers and keyboard.


def tap_at(x, y):
    shell(f"input tap {int(x)} {int(y)}")
    time.sleep(0.4)


def size():
    return tuple(map(int, re.findall(r"(\d+)x(\d+)", shell("wm size"))[-1]))


def tap(name, role=None, seconds=10):
    """Touches a control, after scrolling the page until it can be reached."""
    width, height = size()
    end = time.time() + seconds
    before = None
    while True:
        node = find(name, role)
        if node:
            x, y, w, h = node["box"]
            middle = y + h / 2
            # What does not move is not in the page, but in the bar or in the menu.
            if height * 0.09 < middle < height * 0.95 or before == y:
                return tap_at(x + w / 2, middle)
            before = y
            away = max(-height * 0.5, min(height * 0.5, middle - height / 2))
            shell(f"input swipe {width // 2} {int(height / 2 + away / 2)} {width // 2} {int(height / 2 - away / 2)} 500")
            time.sleep(0.6)
        if time.time() > end:
            raise TimeoutError(f"no «{name}» in {text()[:1500]}")
        time.sleep(0.2)


def press(name):
    """The accessibility action of a control, without touching the screen."""
    answer = ask("press", name).strip()
    assert answer == "ok", f"{name}: {answer}"
    time.sleep(0.2)


def fill(name, text):
    """Sets the text of a field, also with letters that the shell cannot type."""
    answer = ask("set", name, text.replace("\n", "\\n")).strip()
    assert answer == "ok", f"{name}: {answer}"
    time.sleep(0.2)


def back():
    shell("input keyevent 4")
    time.sleep(0.5)


def open_tool(name):
    press("Buscar herramienta")
    wait(lambda: find("Buscar herramienta", "textinput"))
    fill("Buscar herramienta", name)
    wait(lambda: name in names("listitem"))
    press(name)
    wait(lambda: not find("Buscar herramienta", "textinput") and name in texts())


# The rest of the system.


def system_nodes():
    """Text, class and box of what a dialog of Android shows."""
    for _ in range(4):
        shell("uiautomator dump /sdcard/ui.xml")
        source = shell("cat /sdcard/ui.xml; rm /sdcard/ui.xml")
        try:
            root = ElementTree.fromstring(source[source.index("<?xml") :])
        except (ValueError, ElementTree.ParseError):
            time.sleep(0.5)
            continue
        found = []
        for node in root.iter("node"):
            found.append((node.get("text") or node.get("content-desc") or "", node.get("class").split(".")[-1], tuple(map(int, re.findall(r"\d+", node.get("bounds"))))))
        return found
    return []


def system_tap(*names, seconds=15):
    """Touches the first of these texts that a dialog of Android has."""
    end = time.time() + seconds
    while time.time() < end:
        for name, _, (left, top, right, bottom) in system_nodes():
            if name in names:
                tap_at((left + right) / 2, (top + bottom) / 2)
                return name
        time.sleep(0.3)
    raise TimeoutError(f"{names}: {[name for name, *_ in system_nodes() if name]}")


def shot(path):
    """Only for what cannot be checked as text."""
    with open(path, "wb") as file:
        file.write(adb("exec-out", "screencap", "-p", raw=True))


def memory():
    """Proportional memory, in MB."""
    return round(int(re.search(r"TOTAL(?: PSS)?:\s+(\d+)", shell(f"dumpsys meminfo {PACKAGE}"))[1]) / 1024, 1)
