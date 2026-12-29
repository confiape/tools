"""«Traducir lo que suena» with the real program and models, and a recording as the sound of the computer. It has
its own sound server, so it neither hears nor changes the one of the user.
Usage: session.sh [WxH] listener.py SPEECH.wav [WORDS], where WORDS are some of the translation.
The program and the models have to be in HOME/.cache/tools-slint/listener, or NET=1 downloads them. CPU=1 does not use the card."""
import signal

import driver
from driver import *

SPEECH, WORDS = os.path.abspath(sys.argv[1]), sys.argv[2:]
CACHE = HOME + "/.cache/tools-slint/listener"
ENGINE = CACHE + "/engine"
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


def engines():
    return subprocess.run(["pgrep", "-f", "^" + ENGINE], capture_output=True, text=True).stdout.split()


def captures():
    found = subprocess.run(["pactl", "list", "short", "source-outputs"], capture_output=True, text=True).stdout
    return [line for line in found.splitlines() if line]


def memory(pid):
    status = open(f"/proc/{pid}/status").read()
    return int(status.split("VmRSS:")[1].split()[0]) // 1024


here = os.path.dirname(os.path.abspath(__file__))
sound = subprocess.Popen([here + "/sound.sh", "bash", "-c", "echo $PULSE_SERVER; exec sleep infinity"], stdout=subprocess.PIPE, text=True)
os.environ["PULSE_SERVER"] = sound.stdout.readline().strip()
try:
    start("listener")
    if os.environ.get("NET") == "1":
        check("explains the download", "huggingface.co" in text())
        shot("listener-download")
        click("Descargar el traductor")
        check("it downloads", soon(lambda: find("Escuchar", "button"), 3000))
    check("it is ready, and does not listen", soon(lambda: find("Escuchar", "button")) and not engines() and not captures())
    if os.environ.get("CPU") == "1" and find("Usar solo el procesador"):
        click("Usar solo el procesador")
    shot("listener-ready")
    began = time.time()
    click("Escuchar", "button")
    check("it listens", soon(lambda: "Escuchando el sonido" in text(), 60) and soon(captures, 5))
    print(f"     ready in {time.time() - began:.1f} s")
    player = subprocess.Popen(["paplay", SPEECH])
    check("shows what is being said", soon(lambda: "Historial" in text() or any(word in text() for word in WORDS), 30))
    shot("listener-listening")
    player.wait()
    check("the translation comes", soon(lambda: "Historial" in text() and all(word in text() for word in WORDS), 60))
    print("     engine:", memory(engines()[0]), "MB, window:", memory(driver.app.pid), "MB")
    click("Mostrar el inglés")
    time.sleep(0.5)
    shot("listener-history")
    click("Detener", "button")
    check("stops listening", soon(lambda: not engines() and not captures(), 5))
    check("what was said stays", all(word in text() for word in WORDS))

    click("Escuchar", "button")
    check("listens again", soon(captures, 60))
    close()
    driver.app.wait(15)
    check("ends with the window", soon(lambda: not engines() and not captures(), 5))

    start("listener")
    click("Escuchar", "button")
    soon(captures, 60)
    driver.app.send_signal(signal.SIGKILL)
    check("ends if the app is killed", soon(lambda: not engines() and not captures(), 5))
    driver.app.wait(15)

    start("listener")
    click("Escuchar", "button")
    soon(captures, 60)
    # As when the system has no memory left. With SIGSEGV, some systems first write a dump, which takes a while.
    os.kill(int(engines()[0]), signal.SIGKILL)
    check("a crash is explained, and the window stays", soon(lambda: "se cerró de forma inesperada" in text(), 5) and driver.app.poll() is None)
    shot("listener-crash")
    stop()
finally:
    sound.terminate()
sys.exit(failed > 0)
