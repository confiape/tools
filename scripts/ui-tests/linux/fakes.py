"""A tray and a portal of global shortcuts that only pretend, for desktop.py. Each JSON
line of stdin is a list with a command and its arguments, and it answers with another."""
import json
import sys
import threading

import gi

from gi.repository import Gio, GLib

WATCHER = "org.kde.StatusNotifierWatcher"
PORTAL = "org.freedesktop.portal.Desktop"
SHORTCUTS = "org.freedesktop.portal.GlobalShortcuts"
XML = """<node>
<interface name="org.kde.StatusNotifierWatcher">
  <method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method>
  <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
</interface>
<interface name="org.gnome.ScreenSaver"><method name="GetActive"><arg type="b" direction="out"/></method></interface>
<interface name="org.freedesktop.host.portal.Registry">
  <method name="Register"><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/></method>
</interface>
<interface name="org.freedesktop.portal.GlobalShortcuts">
  <method name="CreateSession"><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="BindShortcuts"><arg type="o" direction="in"/><arg type="a(sa{sv})" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
</interface>
<interface name="org.freedesktop.portal.Session"><method name="Close"/></interface>
</node>"""

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
interfaces = {interface.name: interface for interface in Gio.DBusNodeInfo.new_for_xml(XML).interfaces}
state = {"items": [], "locked": False, "answer": 0, "calls": [], "session": None, "closed": 0}
owned = {}


def emit(path, interface, name, value, to=None):
    bus.emit_signal(to, path, interface, name, value)


def called(_bus, sender, path, interface, method, arguments, invocation):
    values = arguments.unpack()
    reply = None
    if method == "RegisterStatusNotifierItem":
        state["items"].append(values[0])
    elif method == "GetActive":
        reply = GLib.Variant("(b)", (state["locked"],))
    elif method in ("CreateSession", "BindShortcuts"):
        state["calls"].append([method, json.loads(json.dumps(values))])
        options = values[-1]
        caller = sender[1:].replace(".", "_")
        request = f"/org/freedesktop/portal/desktop/request/{caller}/{options['handle_token']}"
        reply = GLib.Variant("(o)", (request,))
        if method == "CreateSession":
            state["session"] = [f"/org/freedesktop/portal/desktop/session/{caller}/{options['session_handle_token']}", sender]
            register(state["session"][0], "org.freedesktop.portal.Session")
            code, results = 0, {"session_handle": GLib.Variant("s", state["session"][0])}
        else:
            keys = {"trigger_description": GLib.Variant("s", "Ctrl+Shift+Space")} if state["answer"] != 3 else {}
            code, results = state["answer"] % 3, {"shortcuts": GLib.Variant("a(sa{sv})", [("open", keys)])}
        GLib.timeout_add(150, lambda: emit(request, "org.freedesktop.portal.Request", "Response", GLib.Variant("(ua{sv})", (code, results)), sender))
    elif method == "Close":
        state["closed"] += 1
    else:
        state["calls"].append([method, json.loads(json.dumps(values))])
    invocation.return_value(reply)


def register(path, *names):
    return [bus.register_object(path, interfaces[name], called, lambda *_: GLib.Variant("b", True), None) for name in names]


register("/StatusNotifierWatcher", WATCHER)
register("/org/gnome/ScreenSaver", "org.gnome.ScreenSaver")
register("/org/freedesktop/portal/desktop", SHORTCUTS, "org.freedesktop.host.portal.Registry")


def own(name, on):
    if on and name not in owned:
        owned[name] = Gio.bus_own_name_on_connection(bus, name, Gio.BusNameOwnerFlags.REPLACE, None, None)
    elif not on and name in owned:
        Gio.bus_unown_name(owned.pop(name))


def item(path, interface, method, arguments):
    """Calls the icon as the desktop does."""
    return bus.call_sync(state["items"][-1], path, interface, method, arguments, None, 0, 5000, None).unpack()


def obey(line):
    command, *values = json.loads(line)
    answer = None
    try:
        if command == "tray":
            own(WATCHER, values[0])
        elif command == "portal":
            state["answer"] = values[1] if len(values) > 1 else 0
            own(PORTAL, values[0])
        elif command == "locked":
            state["locked"] = values[0]
            own("org.gnome.ScreenSaver", True)
            emit("/org/gnome/ScreenSaver", "org.gnome.ScreenSaver", "ActiveChanged", GLib.Variant("(b)", (values[0],)))
        elif command == "press":
            path, to = state["session"]
            emit("/org/freedesktop/portal/desktop", SHORTCUTS, "Activated", GLib.Variant("(osta{sv})", (path, "open", 1, {"activation_token": GLib.Variant("s", "x")})), to)
        elif command == "menu":
            answer = item("/StatusNotifierItem/Menu", "com.canonical.dbusmenu", "GetLayout", GLib.Variant("(iias)", (0, -1, [])))
        elif command == "choose":
            item("/StatusNotifierItem/Menu", "com.canonical.dbusmenu", "Event", GLib.Variant("(isvu)", (values[0], "clicked", GLib.Variant("i", 0), 0)))
        elif command == "activate":
            item("/StatusNotifierItem", "org.kde.StatusNotifierItem", "Activate", GLib.Variant("(ii)", (0, 0)))
        elif command == "properties":
            answer = item("/StatusNotifierItem", "org.freedesktop.DBus.Properties", "GetAll", GLib.Variant("(s)", ("org.kde.StatusNotifierItem",)))[0]
        elif command == "state":
            answer = state
    except GLib.Error as error:
        answer = {"error": error.message}
    print(json.dumps(answer, default=str), flush=True)


def read():
    for line in sys.stdin:
        GLib.idle_add(obey, line)
    GLib.idle_add(loop.quit)


loop = GLib.MainLoop()
threading.Thread(target=read, daemon=True).start()
loop.run()
