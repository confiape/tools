"""A mouse and a keyboard made with /dev/uinput, which any desktop takes as real ones. For
shell.py, only inside a virtual machine: here they would move the ones of the user."""
import fcntl
import os
import struct
import subprocess
import time

assert subprocess.run(["systemd-detect-virt", "--vm", "--quiet"]).returncode == 0, "only inside a virtual machine"
KEY, ABS, SIZE = 1, 3, 32767
# The names of shell.py, which are those of X11, as the keys of an American keyboard.
KEYS = {0xFFE3: 29, 0xFFE1: 42, 0xFFE9: 56, 0xFFEB: 125, 0x20: 57, 0xFF1B: 1, 0xFF09: 15, 0xFF51: 105, 0xFFC1: 62, 0x61: 30, 0x63: 46, 0x71: 16, 0x76: 47}
place = [0, 0]


def device(name, keys, axes=()):
    out = os.open("/dev/uinput", os.O_WRONLY)
    for kind, codes, request in ((KEY, keys, 0x40045565), (ABS, axes, 0x40045567)):
        if codes:
            fcntl.ioctl(out, 0x40045564, kind)
        for code in codes:
            fcntl.ioctl(out, request, code)
    for axis in axes:
        fcntl.ioctl(out, 0x401C5504, struct.pack("=Hxx6i", axis, 0, 0, SIZE, 0, 0, 0))
    fcntl.ioctl(out, 0x405C5503, struct.pack("=4H80sI", 3, 1, 1, 1, name.encode(), 0))
    fcntl.ioctl(out, 0x5501)
    return out


def send(out, *events):
    for kind, code, value in (*events, (0, 0, 0)):
        os.write(out, struct.pack("=qqHHi", 0, 0, kind, code, value))


keyboard = device("test keyboard", KEYS.values())
pointer = device("test mouse", [0x110, 0x111], [0, 1])
time.sleep(2)  # The desktop notices them.


def press(*symbols):
    for down, each in ((1, symbols), (0, symbols[::-1])):
        for symbol in each:
            send(keyboard, (KEY, KEYS[symbol], down))
            time.sleep(0.03)
    time.sleep(0.3)


def move(x, y):
    place[:] = x, y
    width, height = int(os.environ["UI_WIDTH"]), int(os.environ["UI_HEIGHT"])
    # As a hand arrives. Sway loses the button after a single jump into a window of X11.
    for left in (3, 0):
        send(pointer, (ABS, 0, round((x - left) * SIZE / width)), (ABS, 1, round(y * SIZE / height)))
        time.sleep(0.08)


def slide(x, y):
    move(place[0] + x, place[1] + y)


def mouse(is_down, button=0x110):
    send(pointer, (KEY, button, int(is_down)))
    time.sleep(0.15)
