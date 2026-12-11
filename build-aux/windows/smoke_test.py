"""Smoke test for the assembled Windows bundle.

Runs with a PATH restricted to the bundle so any dependency that is still
resolved from the MSYS2 prefix shows up as a failure. Prints each step so a
CI log tells us exactly where the bundle breaks.

SPDX-License-Identifier: GPL-3.0-or-later
"""

import os
import sys

DIST = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(sys.executable)


def step(label):
    print(f"[smoke] {label}", flush=True)


step("import gi")
import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
gi.require_version("Gdk", "4.0")

step("import Gtk/Gdk/Adw/Gio")
from gi.repository import Adw, Gdk, Gio, GObject, Gtk

step(f"versions: gtk {Gtk.MAJOR_VERSION}.{Gtk.MINOR_VERSION}.{Gtk.MICRO_VERSION}, "
     f"adw {Adw.MAJOR_VERSION}.{Adw.MINOR_VERSION}.{Adw.MICRO_VERSION}")

step(f"Adw.Dialog gtype -> {GObject.type_name(Adw.Dialog.__gtype__)}")
step(f"Gtk.ApplicationWindow gtype -> {GObject.type_name(Gtk.ApplicationWindow.__gtype__)}")

step("register gresource")
resource = Gio.Resource.load(os.path.join(DIST, "share", "cine", "cine.gresource"))
resource._register()

step("look up template resources")
for name in ("preferences.ui", "window.ui", "options.ui", "playlist.ui", "history.ui"):
    path = f"/io/github/diegopvlk/Cine/{name}"
    exists = Gio.resources_get_info(path, Gio.ResourceLookupFlags.NONE)[0]
    step(f"  {name}: {exists}")

step("define a plain Adw.Dialog subclass")
try:
    class _Plain(Adw.Dialog):
        __gtype_name__ = "SmokePlainDialog"

    step(f"  ok: {GObject.type_name(_Plain.__gtype__)}")
except Exception as exc:
    step(f"  FAILED: {type(exc).__name__}: {exc}")

step("import cine.preferences (template class)")
from cine import preferences

step("  ok: preferences")
step("import cine.window")
from cine import window

step("  ok: window")
step("import cine.mpris / cine.utils")
from cine import mpris, utils

step("  ok: mpris/utils")
step("import cine.main")
from cine import main

step("  ok: main")

step("load libmpv")
from cine import mpv as cine_mpv

step(f"  ok: {cine_mpv.backend._name}, client API {cine_mpv.MPV._client_api_version if hasattr(cine_mpv.MPV, '_client_api_version') else 'n/a'}")

step(f"config dir: {utils.CONFIG_DIR}")
step(f"screenshot dir: {utils.SCREENSHOT_DIR}")
step(f"iso_639-2: {utils._iso639_json_path()}")

step("ALL OK")
