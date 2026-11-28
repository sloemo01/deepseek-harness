#!/usr/bin/env python3
"""Check the More/Settings registration inventory and export source evidence."""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import re
import subprocess


ROOT = Path(__file__).resolve().parents[3]
INVENTORY = ROOT / "rust/migration/fusion/more-settings-parity.json"
REGISTRATION = re.compile(
    r"""\.slots\.register(?:Factory)?\(\s*\{\s*name:\s*['"]([^'"]+)['"]"""
)
MORE_SLOTS = {
    "conversation.session.header.views.actions",
    "sidebar.right.tab.guide.actions",
}
COPY = re.compile(r"""(?<![\w.])t\(['"]([^'"]+)['"]""")
ICON = re.compile(r"<(Icon[A-Z]\w*)\b")
CONTROL = re.compile(
    r"<([A-Z]\w*(?:Field|Button|Menu|Select|Dialog|Modal|Toggle|Input|Link)"
    r"|Button|Dropdown|Menu|Switch|Modal|button|input|select|textarea|a)\b"
)
ART = {".svg", ".png", ".webp", ".jpg", ".jpeg"}


def tracked_packages():
    paths = subprocess.check_output(
        ["git", "ls-files", "-z", "--", "packages"], cwd=ROOT, text=True
    )
    for entry in paths.split("\0"):
        path = Path(entry)
        if len(path.parts) >= 4:
            yield path.parts[2], path


def evidence(owners):
    registrations = defaultdict(list)
    artifacts = {owner: {"artwork": [], "dictionaries": [], "components": {}} for owner in owners}
    for owner, path in tracked_packages():
        name = path.as_posix()
        client_source = path.parts[3:5] == ("src", "client")
        if owner in owners:
            item = artifacts[owner]
            if path.suffix in ART and client_source:
                item["artwork"].append(name)
            if (client_source and "locales" in path.stem) or path.parts[3] == "locale":
                item["dictionaries"].append(name)
        if path.suffix not in {".ts", ".tsx"} or path.parts[3] != "src":
            continue
        if path.name == "slot-catalog.ts":
            continue
        source = (ROOT / path).read_text(encoding="utf-8")
        for m in REGISTRATION.finditer(source):
            slot = m[1]
            if slot.startswith(("settings.", "plugins.", "sidebar.panellist")) or slot in MORE_SLOTS:
                registrations[(owner, slot)].append(f"{name}:{source.count(chr(10), 0, m.start()) + 1}")
        if owner in owners and client_source and path.suffix == ".tsx":
            matches = {
                "copyKeys": sorted(set(COPY.findall(source))),
                "icons": sorted(set(ICON.findall(source))),
                "controls": sorted(set(CONTROL.findall(source))),
            }
            if any(matches.values()):
                artifacts[owner]["components"][name] = matches
    return registrations, artifacts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="print expanded evidence as JSON")
    args = parser.parse_args()
    inventory = json.loads(INVENTORY.read_text(encoding="utf-8"))
    owners = {owner for surface in inventory["surfaces"].values() for owner in surface["sources"]}
    expected = {
        (owner, slot)
        for surface in inventory["surfaces"].values()
        for owner, slots in surface["registrations"].items()
        for slot in slots
    }
    actual, artifacts = evidence(owners)
    errors = []
    for owner, slot in sorted(expected - actual.keys()):
        errors.append(f"Missing registration: {owner} {slot}")
    for owner, slot in sorted(actual.keys() - expected):
        errors.append(f"Unmapped registration: {owner} {slot} ({', '.join(actual[owner, slot])})")
    for path in (*inventory["sharedArtwork"], *inventory["baselineRust"]):
        if not (ROOT / path).is_file():
            errors.append(f"Missing anchor: {path}")
    for owner, item in sorted(artifacts.items()):
        if not any(item.values()):
            errors.append(f"No source evidence for inventory owner: {owner}")
    if errors:
        parser.exit(1, "\n".join(errors) + "\n")
    if args.json:
        inventory["registrationSites"] = [
            {"owner": owner, "slot": slot, "sites": sites}
            for (owner, slot), sites in sorted(actual.items())
        ]
        inventory["sourceEvidence"] = artifacts
        print(json.dumps(inventory, ensure_ascii=False, indent=2, sort_keys=True))
    else:
        print(f"More/Settings inventory OK: {len(inventory['surfaces'])} surfaces, "
              f"{len(owners)} owners, {len(expected)} owner/slot pairs, "
              f"{sum(map(len, actual.values()))} registration sites.")


if __name__ == "__main__":
    main()
