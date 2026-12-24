"""Owns the X clipboard for driver.py. Each JSON line of stdin replaces it, and null reads it. An object
such as {"image": FILE} puts an image."""
import json
import sys
import threading

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GdkPixbuf, GLib, Gtk

clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)


def answer(value):
    if value is None:
        print(json.dumps(clipboard.wait_for_text()), flush=True)
    elif isinstance(value, dict):
        clipboard.set_image(GdkPixbuf.Pixbuf.new_from_file(value["image"]))
        print("ok", flush=True)
    else:
        clipboard.set_text(value, -1)
        print("ok", flush=True)


def read():
    for line in sys.stdin:
        GLib.idle_add(answer, json.loads(line))
    GLib.idle_add(Gtk.main_quit)


threading.Thread(target=read, daemon=True).start()
Gtk.main()
