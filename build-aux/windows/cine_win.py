# cine_win.py
#
# Entry point for the Windows build. Equivalent to src/cine.in, but resolves
# everything relative to the installation folder and routes crashes/warnings
# into cine.log (pythonw.exe has no console).
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# SPDX-License-Identifier: GPL-3.0-or-later

import os
import sys

APP_DIR = os.path.dirname(os.path.abspath(__file__))
LOG_PATH = os.path.join(APP_DIR, "cine.log")


def _redirect_output():
    """Send stdout/stderr (including C-level output) to cine.log."""
    try:
        fd = os.open(LOG_PATH, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)
        os.dup2(fd, 1)
        os.dup2(fd, 2)
        stream = open(LOG_PATH, "a", encoding="utf-8", errors="replace", buffering=1)
        sys.stdout = stream
        sys.stderr = stream
    except OSError:
        pass


def _version():
    try:
        with open(os.path.join(APP_DIR, "VERSION"), encoding="utf-8") as f:
            return f.read().strip() or "unknown"
    except OSError:
        return "unknown"


def main():
    _redirect_output()

    if APP_DIR not in sys.path:
        sys.path.insert(0, APP_DIR)

    import gettext
    import locale

    localedir = os.path.join(APP_DIR, "share", "locale")

    try:
        locale.setlocale(locale.LC_ALL, "")
    except locale.Error:
        print("Cannot set locale.")

    for bind in (getattr(locale, "bindtextdomain", None), gettext.bindtextdomain):
        if bind is None:
            continue
        try:
            bind("cine", localedir)
            bind("iso_639-2", localedir)
        except Exception:
            print("Cannot load translations.")

    try:
        gettext.textdomain("cine")
    except Exception:
        pass

    import gi

    from gettext import gettext as _
    from gi.repository import GLib

    GLib.set_prgname("cine")
    GLib.set_application_name(_("Cine"))

    from gi.repository import Gio

    resource_path = os.path.join(APP_DIR, "share", "cine", "cine.gresource")
    resource = Gio.Resource.load(resource_path)
    resource._register()

    from cine import main as cine_main

    return cine_main.main(_version())


if __name__ == "__main__":
    import faulthandler

    _redirect_output()
    faulthandler.enable()

    try:
        sys.exit(main())
    except SystemExit:
        raise
    except BaseException:
        import traceback

        traceback.print_exc()
        sys.exit(1)
