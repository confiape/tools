"""Small window whose content is some files, to drop them on the app. Usage: drag.py X Y FILE...
Says "ready" when it is on the screen."""
import pathlib
import sys

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk

window = Gtk.Window(type=Gtk.WindowType.POPUP)
window.set_default_size(60, 40)
box = Gtk.EventBox()
box.add(Gtk.Label(label="drag"))
window.add(box)
box.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [], Gdk.DragAction.COPY)
box.drag_source_add_uri_targets()
uris = [pathlib.Path(file).absolute().as_uri() for file in sys.argv[3:]]
box.connect("drag-data-get", lambda _box, _context, data, _info, _time: data.set_uris(uris))
window.move(int(sys.argv[1]), int(sys.argv[2]))
window.connect("map-event", lambda *_: print("ready", flush=True))
window.show_all()
Gtk.main()
