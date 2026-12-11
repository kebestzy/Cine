"""Adapt the Python MenuButton template for a supported gtk-rs composite widget.

Only the generated Rust build-tree XML changes; the Blueprint and inner menu
remain shared with the original frontend. Python is a build tool only.
"""
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

path = Path(sys.argv[1])
tree = ET.parse(path)
template = tree.getroot().find("template")
if template is None or template.get("class") != "OptionsMenuButton":
    raise SystemExit("Unexpected options template")
if template.get("parent") != "GtkMenuButton":
    raise SystemExit("Unexpected options template parent")
template.set("parent", "GtkBox")
child = ET.Element("child")
button = ET.SubElement(child, "object", {"class": "GtkMenuButton", "id": "options_button"})
for node in list(template):
    template.remove(node)
    button.append(node)
template.append(child)
tree.write(path, encoding="utf-8", xml_declaration=True)
