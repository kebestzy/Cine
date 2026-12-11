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

gi.require_version("GdkPixbuf", "2.0")
gi.require_version("Pango", "1.0")

step("import Gtk/Gdk/Adw/Gio")
from gi.repository import Adw, Gdk, GdkPixbuf, Gio, GObject, Gtk, Pango

step(f"versions: gtk {Gtk.MAJOR_VERSION}.{Gtk.MINOR_VERSION}.{Gtk.MICRO_VERSION}, "
     f"adw {Adw.MAJOR_VERSION}.{Adw.MINOR_VERSION}.{Adw.MICRO_VERSION}")

step(f"Adw.Dialog gtype -> {GObject.type_name(Adw.Dialog.__gtype__)}")
step(f"Adw.Application gtype -> {GObject.type_name(Adw.Application.__gtype__)}")
step(f"Adw.AboutDialog gtype -> {GObject.type_name(Adw.AboutDialog.__gtype__)}")
step(f"Adw.ShortcutsDialog gtype -> {GObject.type_name(Adw.ShortcutsDialog.__gtype__)}")
step(f"landmarks: Gtk.Window {GObject.type_name(Gtk.Window.__gtype__)}, "
     f"Pango.Font {GObject.type_name(Pango.Font.__gtype__)}, "
     f"GdkPixbuf.Pixbuf {GObject.type_name(GdkPixbuf.Pixbuf.__gtype__)}")
step(f"Gtk.ApplicationWindow gtype -> {GObject.type_name(Gtk.ApplicationWindow.__gtype__)}")

step("register gresource")
resource = Gio.Resource.load(os.path.join(DIST, "share", "cine", "cine.gresource"))
resource._register()

step("inspect libadwaita on disk")
import ctypes

for root, _dirs, files in os.walk(DIST):
    for name in files:
        if "adwaita" in name.lower() and name.lower().endswith(".dll"):
            step(f"  found: {os.path.relpath(os.path.join(root, name), DIST)}")

adw_dll = os.path.join(DIST, "bin", "libadwaita-1-0.dll")
try:
    lib = ctypes.WinDLL(adw_dll)
    for sym in ("adw_dialog_get_type", "adw_application_get_type", "adw_about_dialog_get_type"):
        try:
            getattr(lib, sym)
            step(f"  {sym}: present")
        except AttributeError:
            step(f"  {sym}: MISSING")
except OSError as exc:
    step(f"  cannot load {adw_dll}: {exc}")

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
