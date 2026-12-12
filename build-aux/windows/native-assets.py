#!/usr/bin/env python3
"""Rasterize Cine's existing SVG artwork for the GTK-free Win32 frontend.

Usage: python native-assets.py ROOT OUT
ROOT is the source checkout; OUT is the portable distribution root. Only the
build machine needs librsvg (rsvg-convert on PATH). Runtime assets are PNGs in
OUT/share/cine/icons: NAME-32.png, NAME-48.png, and NAME.png (32px). The original
colored application artwork is app.png (128px). No GTK runtime is needed.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

SVG = "http://www.w3.org/2000/svg"
GPA = "https://www.gtk.org/grappa"
ET.register_namespace("", SVG)

# Use the installed Adwaita shapes wherever available. These small authored
# paths cover platforms where the relevant theme artwork is not installed.
FALLBACKS = {
    "open-menu-symbolic": '<path d="M2 4h12M2 8h12M2 12h12"/>',
    "window-minimize-symbolic": '<path d="M3 12h10"/>',
    "window-maximize-symbolic": '<rect x="3" y="3" width="10" height="10" rx="1"/>',
    "window-restore-symbolic": '<path d="M6 3h7v7M3 6h7v7H3z"/>',
    "window-close-symbolic": '<path d="m4 4 8 8M12 4l-8 8"/>',
    "pan-down-symbolic": '<path d="m4 6 4 4 4-4"/>',
    "pan-end-symbolic": '<path d="m6 4 4 4-4 4"/>',
    "pan-start-symbolic": '<path d="m10 4-4 4 4 4"/>',
    "pan-up-symbolic": '<path d="m4 10 4-4 4 4"/>',
    "document-open-recent-symbolic": '<path d="M2 7a6 6 0 1 1 1 4M2 3v4h4M8 4v4l3 2"/>',
    "document-open-symbolic": '<path d="M2 13V3h4l2 2h6v3M2 13l2-5h11l-2 5z"/>',
    "list-add-symbolic": '<path d="M8 3v10M3 8h10"/>',
    "emblem-ok-symbolic": '<path d="m3 8 3 3 7-7"/>',
    "edit-find-symbolic": '<circle cx="7" cy="7" r="4"/><path d="m10 10 4 4"/>',
}
ALIASES = {
    "menu": "open-menu-symbolic",
    "minimize": "window-minimize-symbolic",
    "maximize": "window-maximize-symbolic",
    "restore": "window-restore-symbolic",
    "close": "window-close-symbolic",
    "chevron": "pan-down-symbolic",
    "chevron-down": "pan-down-symbolic",
    "chevron-right": "pan-end-symbolic",
    "history": "document-open-recent-symbolic",
    "play": "cine-playback-start-symbolic",
    "pause": "cine-playback-pause-symbolic",
    "previous": "cine-skip-backward-symbolic",
    "next": "cine-skip-forward-symbolic",
    "volume": "cine-volume-max-symbolic",
    "mute": "cine-volume-mute-symbolic",
    "fullscreen": "cine-view-fullscreen-symbolic",
    "playlist": "cine-playlist-symbolic",
    "options": "cine-options-symbolic",
}


def declarations(style: str) -> dict[str, str]:
    return dict(part.split(":", 1) for part in style.split(";") if ":" in part)


def white_svg(source: bytes) -> bytes:
    """Resolve Grappa's initial state and foreground paints without redrawing.

    librsvg does not interpret gpa:* attributes. In particular, painting every
    hidden variant would superimpose outline/filled/empty paths. Resolve the
    declared initial state before removing those extension attributes.
    """
    root = ET.fromstring(source)
    # A few original assets omit state-names but still use the standard
    # outline/filled/empty state indices (notably subtitles starts at filled).
    names = root.get(f"{{{GPA}}}state-names", "outline filled empty").split()
    try:
        state_index = int(root.get(f"{{{GPA}}}state", "0"))
        state = names[state_index] if state_index >= 0 else "outline"
    except (ValueError, IndexError):
        state = "outline"
    for element in root.iter():
        styles = {key.strip(): value.strip() for key, value in declarations(element.get("style", "")).items()}
        states = element.get(f"{{{GPA}}}states")
        if states is not None:
            visible = state in states.split()
            element.set("visibility", "visible" if visible else "hidden")
            styles.pop("visibility", None)
            # Some theme exporters encode the alternate variant with display.
            if visible and styles.get("display") == "none":
                styles.pop("display")
                element.attrib.pop("display", None)
        classes = element.get("class", "").split()
        for paint in ("fill", "stroke"):
            extension = element.get(f"{{{GPA}}}{paint}")
            value = styles.get(paint, element.get(paint))
            if extension == "none" or f"transparent-{paint}" in classes:
                value = "none"
            elif extension == "foreground" or f"foreground-{paint}" in classes:
                value = "#fff"
            elif value and value.strip().lower() not in ("none", "transparent", "inherit"):
                value = "#fff"
            if value is not None:
                element.set(paint, value)
                if paint in styles:
                    styles[paint] = value
        for attribute in list(element.attrib):
            if attribute.startswith(f"{{{GPA}}}"):
                del element.attrib[attribute]
        if styles:
            element.set("style", ";".join(f"{key}:{value}" for key, value in styles.items()))
        else:
            element.attrib.pop("style", None)
        if element.tag == f"{{{SVG}}}style" and element.text:
            element.text = re.sub(
                r"(?<![-\w])(fill|stroke)\s*:\s*([^;}]+)",
                lambda match: f"{match[1]}:" + (match[2] if match[2].strip() in ("none", "transparent") else "#fff"),
                element.text,
            )
    # Paths without a paint inherit white rather than SVG's default black.
    root.set("fill", "#fff")
    root.set("color", "#fff")
    return ET.tostring(root, encoding="utf-8", xml_declaration=True)


def theme_roots() -> list[Path]:
    roots = []
    prefix = os.environ.get("MINGW_PREFIX")
    if prefix:
        roots.append(Path(prefix) / "share/icons/Adwaita")
    # MSYS2 Python understands /ucrt64; native Windows Python needs this path
    # relative to the actual converter's installation prefix.
    converter = shutil.which("rsvg-convert")
    if converter:
        roots.append(Path(converter).resolve().parent.parent / "share/icons/Adwaita")
    roots.extend((Path("/ucrt64/share/icons/Adwaita"), Path("/usr/share/icons/Adwaita")))
    return list(dict.fromkeys(roots))


def themed_svg(name: str, roots: list[Path]) -> bytes:
    for root in roots:
        matches = sorted(root.glob(f"symbolic/**/{name}.svg"))
        if not matches:
            matches = sorted(root.glob(f"scalable/**/{name}.svg"))
        if matches:
            return matches[0].read_bytes()
    return (
        f'<svg xmlns="{SVG}" width="16" height="16" viewBox="0 0 16 16" '
        'fill="none" stroke="#fff" stroke-width="1.5" stroke-linecap="round" '
        f'stroke-linejoin="round">{FALLBACKS[name]}</svg>'
    ).encode("utf-8")


def render(converter: str, source: Path, destination: Path, size: int) -> None:
    # Write beside the destination first so a failed converter never leaves a
    # truncated PNG that a later packaging step could mistake for an asset.
    pending = destination.with_suffix(".tmp.png")
    try:
        subprocess.run(
            [converter, "--format=png", f"--width={size}", f"--height={size}",
             "--keep-aspect-ratio", "--output", str(pending), str(source)],
            check=True,
        )
        if not pending.is_file() or pending.stat().st_size < 24:
            raise RuntimeError(f"rsvg-convert produced no PNG for {source.name}")
        with pending.open("rb") as image:
            header = image.read(24)
        if header[:8] != b"\x89PNG\r\n\x1a\n" or int.from_bytes(header[16:20], "big") != size or int.from_bytes(header[20:24], "big") != size:
            raise RuntimeError(f"Unexpected PNG dimensions for {source.name}: expected {size}x{size}")
        pending.replace(destination)
    finally:
        pending.unlink(missing_ok=True)


def build(root: Path, out: Path) -> int:
    converter = shutil.which("rsvg-convert")
    if converter is None:
        raise RuntimeError("rsvg-convert is required on PATH (MSYS2: mingw-w64-ucrt-x86_64-librsvg)")
    originals = root / "data/icons/scalable/actions"
    app = root / "data/icons/hicolor/scalable/apps/io.github.diegopvlk.Cine.svg"
    if not originals.is_dir() or not app.is_file():
        raise RuntimeError(f"ROOT does not contain Cine's original SVG artwork: {root}")
    destination = out / "share/cine/icons"
    destination.mkdir(parents=True, exist_ok=True)
    artwork = {source.stem: source.read_bytes() for source in sorted(originals.glob("*.svg"))}
    roots = theme_roots()
    for name in FALLBACKS:
        artwork.setdefault(name, themed_svg(name, roots))
    with tempfile.TemporaryDirectory(prefix="cine-native-assets-") as temporary:
        staging = Path(temporary)
        for name, source in sorted(artwork.items()):
            normalized = staging / f"{name}.svg"
            normalized.write_bytes(white_svg(source))
            for size in (32, 48):
                render(converter, normalized, destination / f"{name}-{size}.png", size)
            shutil.copyfile(destination / f"{name}-32.png", destination / f"{name}.png")
        for alias, name in ALIASES.items():
            for suffix in ("", "-32", "-48"):
                shutil.copyfile(destination / f"{name}{suffix}.png", destination / f"{alias}{suffix}.png")
        # Preserve all app colors/gradients. Never run white_svg on this image.
        render(converter, app, destination / "app.png", 128)
    count = len(artwork) + len(ALIASES)
    print(f"Native assets: {count} icons at 32/48px + colored app.png -> {destination}")
    return count


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, metavar="ROOT")
    parser.add_argument("out", type=Path, metavar="OUT")
    args = parser.parse_args()
    try:
        build(args.root.resolve(), args.out.resolve())
    except (OSError, ValueError, ET.ParseError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"native-assets: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
