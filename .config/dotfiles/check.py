#!/usr/bin/python3
"""Check the explicit desktop manifest, syntax, and installed dependencies."""
import argparse
import ast
import json
import os
from pathlib import Path
import subprocess
import sys

HOME = Path.home()
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME", HOME / ".config"))
ROOT = CONFIG / "dotfiles"
LAPTOP_TOOLS = (
    "ai-usage", "brightness-ctl", "smart-alttab", "volume-osd", "waybar-tasks",
    "workspace-local", "workspace-switcher",
)


def entries(path):
    return [line.split("#", 1)[0].strip() for line in path.read_text().splitlines()
            if line.split("#", 1)[0].strip()]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tracked", action="store_true", help="Also require every manifest file in the bare Git index")
    args = parser.parse_args()
    errors = []
    files = entries(ROOT / "manifest.txt")
    for name in files:
        path = HOME / name
        if not path.is_file():
            errors.append(f"Missing: {name}")
            continue
        command = None
        if path.suffix == ".py":
            try:
                ast.parse(path.read_text(), filename=name)
            except SyntaxError as error:
                errors.append(str(error))
        elif path.suffix == ".lua":
            command = ["luac", "-p", str(path)]
        elif path.suffix == ".sh":
            command = ["bash", "-n", str(path)]
        elif path.suffix == ".fish":
            command = ["fish", "--no-config", "-n", str(path)]
        elif path.suffix == ".conf" and "wireplumber" in path.parts:
            command = ["spa-json-dump", str(path)]
        if command:
            result = subprocess.run(command, capture_output=True, text=True)
            if result.returncode:
                errors.append(f"{name}: {result.stderr.strip()}")
    try:
        bar = json.loads((CONFIG / "waybar/config").read_text())
        if "custom/priority-task" not in bar["modules-left"]:
            errors.append("Priority task is missing from Waybar")
    except (ValueError, KeyError, OSError) as error:
        errors.append(f"Waybar config: {error}")
    for filename in ("packages-official.txt", "packages-aur.txt"):
        result = subprocess.run(["pacman", "-Qq", *entries(ROOT / filename)], capture_output=True, text=True)
        if result.returncode:
            errors.append(result.stderr.strip())
    if not (CONFIG / "waybar/hyprland_compat.so").exists():
        errors.append("Waybar compatibility library is missing: run bootstrap.sh --apply")
    for name in LAPTOP_TOOLS:
        path = HOME / ".local/bin" / name
        if not path.is_file() or not os.access(path, os.X_OK):
            errors.append(f"Laptop tool is missing or not executable: {name}. Run bootstrap.sh --apply")
    if not Path("/usr/local/libexec/dell-power-profile").is_file():
        errors.append("CPU profile helper is missing: see README.md for the install command")
    if args.tracked:
        result = subprocess.run(["git", f"--git-dir={HOME / '.dotfiles.git'}", f"--work-tree={HOME}",
                                 "ls-files", "--error-unmatch", "--", *files], capture_output=True, text=True)
        if result.returncode:
            errors.append(result.stderr.strip())
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"OK: {len(files)} manifest files, config syntax, desktop dependencies, and runtime helpers"
          + ("; all manifest files tracked" if args.tracked else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
