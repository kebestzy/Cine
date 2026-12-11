#!/usr/bin/env bash
#
# build.sh - assemble the portable Windows build of Cine.
#
# Runs inside an MSYS2 UCRT64 shell (local or GitHub Actions). Produces:
#   build-win/Cine/            portable application folder
#   build-win/cine.ico         icon for the installer / shortcuts
#   build-win/Cine.iss         installer script (copied, paths resolved below)
#
# Nothing is installed on the machine that runs Cine: Python, GTK, libadwaita
# and libmpv are bundled into build-win/Cine.
#
# SPDX-License-Identifier: GPL-3.0-or-later

set -euo pipefail
shopt -s nullglob

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
PREFIX="${MINGW_PREFIX:?run this inside an MSYS2 UCRT64 (or MINGW64) shell}"
OUT="$ROOT/build-win"
DIST="$OUT/Cine"

echo "==> repo:    $ROOT"
echo "==> prefix:  $PREFIX"

rm -rf "$OUT"
mkdir -p "$DIST"/{bin,lib,share/cine,share/locale,cine}

VERSION=$(sed -n "s/^ *version: *'\([^']*\)'.*/\1/p" "$ROOT/meson.build" | head -n1)
VERSION=${VERSION:-unknown}
echo "$VERSION" > "$DIST/VERSION"
echo "==> version: $VERSION"

# ---------------------------------------------------------------- UI / assets
echo "==> compiling blueprints"
blueprint-compiler batch-compile "$ROOT/src" "$ROOT/src" "$ROOT"/src/*.blp

echo "==> compiling gresource"
glib-compile-resources \
    --sourcedir="$ROOT/src" \
    --target="$DIST/share/cine/cine.gresource" \
    "$ROOT/src/cine.gresource.xml"

echo "==> compiling settings schemas"
mkdir -p "$DIST/share/glib-2.0/schemas"
cp "$PREFIX"/share/glib-2.0/schemas/*.gschema.xml "$DIST/share/glib-2.0/schemas/"
cp "$ROOT"/data/*.gschema.xml "$DIST/share/glib-2.0/schemas/"
glib-compile-schemas --targetdir="$DIST/share/glib-2.0/schemas" "$DIST/share/glib-2.0/schemas"

echo "==> compiling translations"
for po in "$ROOT"/po/*.po; do
    lang=$(basename "$po" .po)
    mkdir -p "$DIST/share/locale/$lang/LC_MESSAGES"
    msgfmt -o "$DIST/share/locale/$lang/LC_MESSAGES/cine.mo" "$po"
done
# iso-codes ships its own translations (used for language names).
for mo in "$PREFIX"/share/locale/*/LC_MESSAGES/iso_639-2.mo; do
    [ -e "$mo" ] || continue
    lang=$(basename "$(dirname "$(dirname "$mo")")")
    mkdir -p "$DIST/share/locale/$lang/LC_MESSAGES"
    cp "$mo" "$DIST/share/locale/$lang/LC_MESSAGES/"
done

echo "==> bundling iso-codes data"
mkdir -p "$DIST/share/iso-codes/json"
cp "$PREFIX/share/iso-codes/json/iso_639-2.json" "$DIST/share/iso-codes/json/"

echo "==> copying application sources"
cp "$ROOT"/src/*.py "$DIST/cine/"
cp -r "$ROOT"/src/shaders "$DIST/cine/"
cp "$ROOT/build-aux/windows/cine_win.py" "$DIST/cine_win.py"

# ------------------------------------------------------------- python runtime
PYVER=$(python -c 'import sys; print("python%d.%d" % sys.version_info[:2])')
PYSTDLIB=$(python -c 'import sysconfig; print(sysconfig.get_paths()["stdlib"])')
echo "==> bundling python runtime ($PYVER)"

cp -r "$PYSTDLIB" "$DIST/lib/$PYVER"
cp "$PREFIX/bin/python.exe" "$PREFIX/bin/pythonw.exe" "$DIST/bin/"
for dll in "$PREFIX"/bin/python3*.dll "$PREFIX"/bin/libpython3*.dll; do
    cp "$dll" "$DIST/bin/"
done

# Typelibs: Adw/Gtk4/Gdk4/Gio/... introspection data.
cp -r "$PREFIX/lib/girepository-1.0" "$DIST/lib/"
if [ -d "$PREFIX/lib/gio/modules" ]; then
    mkdir -p "$DIST/lib/gio"
    cp -r "$PREFIX/lib/gio/modules" "$DIST/lib/gio/"
fi

# Icons, GTK data, fonts config.
cp -r "$PREFIX/share/icons" "$DIST/share/"
if [ -d "$PREFIX/share/gtk-4.0" ]; then
    cp -r "$PREFIX/share/gtk-4.0" "$DIST/share/"
fi
if [ -d "$PREFIX/etc/fonts" ]; then
    mkdir -p "$DIST/etc"
    cp -r "$PREFIX/etc/fonts" "$DIST/etc/"
fi

# GdkPixbuf loaders (SVG covers our symbolic icons).
cp -r "$PREFIX/lib/gdk-pixbuf-2.0" "$DIST/lib/"
(
    cd "$DIST"
    GDK_PIXBUF_MODULEDIR="lib/gdk-pixbuf-2.0/2.10.0/loaders" \
        gdk-pixbuf-query-loaders > "lib/gdk-pixbuf-2.0/2.10.0/loaders.cache" || \
        echo "WARNING: could not generate loaders.cache"
)

# ------------------------------------------------------------------- binaries
echo "==> bundling libmpv and yt-dlp"
cp "$PREFIX/bin/libmpv-2.dll" "$DIST/bin/"
cp "$PREFIX/bin/yt-dlp.exe" "$DIST/bin/" 2>/dev/null || echo "WARNING: yt-dlp.exe not found"

# ------------------------------------------------------------------ dll closure
echo "==> collecting dependent DLLs"
declare -A HAVE=()
TODO=()

seed() { [ -e "$1" ] && TODO+=("$1") || true; }

seed "$PREFIX/bin/python.exe"
seed "$PREFIX/bin/pythonw.exe"
for f in "$PREFIX"/bin/python3*.dll "$PREFIX"/bin/libpython3*.dll; do seed "$f"; done
for f in "$PREFIX"/bin/libmpv*.dll; do seed "$f"; done
# GTK/Adw are dlopened via typelib metadata, so they are not imports of _gi.pyd.
for f in "$PREFIX"/bin/libgtk-4*.dll "$PREFIX"/bin/libadwaita-1*.dll; do seed "$f"; done
for f in "$PREFIX/lib/$PYVER"/site-packages/gi/*.pyd; do seed "$f"; done
for f in "$PREFIX"/lib/gdk-pixbuf-2.0/2.10.0/loaders/*.dll; do seed "$f"; done

# Resolve the dependency graph from PE import tables. Note: MSYS2's ldd silently
# skips .pyd files, which is why this uses objdump instead.
imports_of() {
    objdump -p "$1" 2>/dev/null | sed -n 's/^[[:space:]]*DLL Name: //p'
}

resolve_import() {
    local dir
    for dir in "$DIST/bin" "$PREFIX/bin" "$PREFIX/lib"; do
        if [ -e "$dir/$1" ]; then
            printf '%s\n' "$dir/$1"
            return 0
        fi
    done
    return 1
}

while [ "${#TODO[@]}" -gt 0 ]; do
    target="${TODO[0]}"
    TODO=("${TODO[@]:1}")
    while IFS= read -r imp; do
        [ -n "$imp" ] || continue
        case "$imp" in
            api-ms-win-*|ext-ms-win-*) continue ;;
        esac
        [ -n "${HAVE[$imp]:-}" ] && continue
        # Prefer a system DLL over bundling it (unless MSYS2 ships its own).
        if [ ! -e "$PREFIX/bin/$imp" ] && [ -e "/c/Windows/System32/$imp" ]; then
            HAVE[$imp]=1
            continue
        fi
        if src=$(resolve_import "$imp"); then
            HAVE[$imp]=1
            cp -n "$src" "$DIST/bin/" 2>/dev/null || true
            TODO+=("$src")
        fi
    done < <(imports_of "$target")
done
echo "    ${#HAVE[@]} dependencies resolved (GTK/Adw/pixbuf seeded + PE import graph)"

# ------------------------------------------------------------------ pruning
# Optional stdlib modules whose 3rd-party deps (tk, tcl, sqlite, curses, ...)
# are not worth bundling for a video player.
rm -rf "$DIST/lib/$PYVER"/test "$DIST/lib/$PYVER"/idlelib \
       "$DIST/lib/$PYVER"/tkinter "$DIST/lib/$PYVER"/turtledemo
rm -f "$DIST/lib/$PYVER"/lib-dynload/_tkinter*.pyd \
      "$DIST/lib/$PYVER"/lib-dynload/_sqlite3*.pyd \
      "$DIST/lib/$PYVER"/lib-dynload/_curses*.pyd \
      "$DIST/lib/$PYVER"/lib-dynload/vapoursynth*.pyd \
      "$DIST/lib/$PYVER"/lib-dynload/imath*.pyd
find "$DIST" -name '__pycache__' -type d -prune -exec rm -rf {} + 2>/dev/null || true

# ------------------------------------------------------------ import sanity
echo "==> verifying PE imports of shipped binaries"
NOT_BUNDLED=0
while IFS= read -r f; do
    while IFS= read -r imp; do
        [ -n "$imp" ] || continue
        case "$imp" in api-ms-win-*|ext-ms-win-*) continue ;; esac
        [ -e "$DIST/bin/$imp" ] && continue
        [ -e "/c/Windows/System32/$imp" ] && continue
        echo "    NOT BUNDLED: $(basename "$f") imports $imp"
        NOT_BUNDLED=$((NOT_BUNDLED + 1))
    done < <(imports_of "$f")
done < <(find "$DIST/bin" "$DIST/lib/$PYVER/site-packages" -maxdepth 1 -name '*.dll' -o \
              -path "$DIST/lib/$PYVER/site-packages/gi/*.pyd")
if [ "$NOT_BUNDLED" -gt 0 ]; then
    echo "    WARNING: $NOT_BUNDLED unresolved imports"
else
    echo "    all imports satisfied"
fi

# --------------------------------------------------------------------- launcher
echo "==> building launcher"
gcc -O2 -mwindows -o "$DIST/Cine.exe" "$ROOT/build-aux/windows/launcher.c" -lshell32 -luser32

# ------------------------------------------------------------------------- icon
echo "==> building icon"
SVG="$ROOT/data/icons/hicolor/scalable/apps/io.github.diegopvlk.Cine.svg"
TMPI=$(mktemp -d)
for size in 16 24 32 48 64 128 256; do
    rsvg-convert -w "$size" -h "$size" "$SVG" -o "$TMPI/$size.png"
done
icotool -c -o "$OUT/cine.ico" "$TMPI"/16.png "$TMPI"/24.png "$TMPI"/32.png \
    "$TMPI"/48.png "$TMPI"/64.png "$TMPI"/128.png "$TMPI"/256.png
rm -rf "$TMPI"

cp "$ROOT/build-aux/windows/Cine.iss" "$OUT/Cine.iss"

# ------------------------------------------------------------------- smoke test
echo "==> smoke test (clean PATH, no MSYS2 leakage)"
DIST_WIN=$(cygpath -m "$DIST")
if ! PATH="$DIST/bin:/usr/bin" \
    PYTHONPATH="$DIST" \
    GI_TYPELIB_PATH="$DIST/lib/girepository-1.0" \
    GSETTINGS_SCHEMA_DIR="$DIST/share/glib-2.0/schemas" \
    GDK_PIXBUF_MODULEDIR="$DIST/lib/gdk-pixbuf-2.0/2.10.0/loaders" \
    GDK_PIXBUF_MODULE_FILE="$DIST/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache" \
    "$DIST/bin/python.exe" -c "
import gi
gi.require_version('Gtk', '4.0')
gi.require_version('Adw', '1')
from gi.repository import Gtk, Adw, Gio, GLib
Gio.Resource.load(r'$DIST_WIN/share/cine/cine.gresource')._register()
from cine import main, window, mpris, utils
print('imports OK; Adw', Adw.MAJOR_VERSION, Adw.MINOR_VERSION)
"; then
    echo "SMOKE TEST FAILED - the bundle is missing DLLs/typelibs"
    exit 1
fi

echo "==> done: $DIST"
du -sh "$DIST" || true
