#!/usr/bin/env python3
"""Writes the notices of everything built into the Linux programs, from the sources that Cargo used."""
import json
import pathlib
import subprocess
import sys

target = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].split()[0]
data = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", target]
    )
)
packages = {package["id"]: package for package in data["packages"]}
nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
waiting = [
    package["id"]
    for package in data["packages"]
    if package["name"] in ("beacon-remote-linux", "beacon-remote-session")
]
used = set()
while waiting:
    package = waiting.pop()
    if package in used:
        continue
    used.add(package)
    waiting += [
        dependency["pkg"]
        for dependency in nodes[package]["deps"]
        if any(kind["kind"] is None for kind in dependency["dep_kinds"])
    ]

print("Beacon Remote for Linux\n\nBeacon Remote itself is not licensed for reuse. It contains the works below.\n")
texts = {}
for package in sorted((packages[one] for one in used), key=lambda one: (one["name"], one["version"])):
    if package["source"] is None:
        continue
    if not package["license"] and not package["license_file"]:
        sys.exit(f"{package['name']} names no licence")
    name = f"{package['name']} {package['version']}"
    print(f"{name}: {package['license'] or package['license_file']}, {package['repository'] or 'crates.io'}")
    folder = pathlib.Path(package["manifest_path"]).parent
    for file in sorted(folder.rglob("*")):
        if file.is_file() and file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")):
            if file.suffix.lower() in ("", ".txt", ".md") or "-" in file.name:
                text = file.read_text("utf8", "replace").strip()
                if len(text) > 100:
                    texts.setdefault(text, []).append(name)
for text, names in texts.items():
    print("\n" + "=" * 78 + "\n" + ", ".join(dict.fromkeys(names)) + "\n\n" + text)
