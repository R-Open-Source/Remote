"""Check references and essential build inputs without modifying the project."""
import json
import plistlib
import re
import subprocess
from pathlib import Path
from xml.etree import ElementTree

project = Path("Remote.xcodeproj")
data = json.loads(subprocess.check_output(["plutil", "-convert", "json", "-o", "-", project / "project.pbxproj"]))
objects = data["objects"]
for key in objects:
    assert re.fullmatch(r"[A-F0-9]{24}", key), key
for ref in re.findall(r'"([A-F0-9]{24})"', json.dumps(data)):
    assert ref in objects, ref

def check_group(key, base):
    item = objects[key]
    if item["sourceTree"] == "BUILT_PRODUCTS_DIR":
        return
    path = base / item.get("path", ".")
    assert path.exists(), path
    for child in item.get("children", []):
        check_group(child, path)

root = objects[data["rootObject"]]
check_group(root["mainGroup"], Path("."))
scheme = ElementTree.parse(project / "xcshareddata/xcschemes/Remote.xcscheme")
for node in scheme.findall(".//BuildableReference"):
    assert node.get("BlueprintIdentifier") == root["targets"][0]
assert len(root["targets"]) == 2
for target, folder in zip(root["targets"], ["App", "Broadcast"]):
    phases = [objects[key] for key in objects[target]["buildPhases"]]
    names = {objects[objects[file]["fileRef"]]["path"] for phase in phases for file in phase["files"]}
    assert names.issuperset({p.name for d in ("Shared", folder) for p in Path(d).glob("*.swift")})
    info = plistlib.loads((Path(folder) / "Info.plist").read_bytes())
    assert info["RemoteAppGroup"] == "group.$(REMOTE_BUNDLE_ID)"
    if folder == "App":
        assert names.issuperset({"styles.css", "index.html", "app.js", "icon.png", "Broadcast.appex", "Assets.xcassets"})
        assert "screen-capture" in info["UIBackgroundModes"]
        assert "Reign" in info["NSCameraUsageDescription"]
    else:
        assert "NSCameraUsageDescription" not in info
        assert info["NSExtension"]["NSExtensionPrincipalClass"].endswith(".SampleHandler")
print("Xcode project references and target membership passed")
