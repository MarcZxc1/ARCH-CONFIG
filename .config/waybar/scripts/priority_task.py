#!/usr/bin/python3
"""A single local priority task, stored outside Git in XDG_STATE_HOME."""
import argparse
import html
import json
import os
from pathlib import Path
import subprocess
import tempfile


def state_file():
    return Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "waybar/priority-task.txt"


def read_task():
    try:
        return state_file().read_text().strip()
    except FileNotFoundError:
        return ""


def write_task(text):
    text = " ".join(text.split())[:300]
    target = state_file()
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=target.parent, delete=False) as temporary:
        temporary.write(text + "\n")
        pending = Path(temporary.name)
    pending.replace(target)
    subprocess.run(["pkill", "-RTMIN+8", "-x", "waybar"], check=False)


def render():
    task = read_task()
    return {
        "text": "󰓾 " + html.escape(task or "Set priority"),
        "tooltip": "<b>Priority task</b>\n" + html.escape(task or "Choose one thing to focus on.")
        + "\n\nLeft click: set or edit\nRight click: clear",
        "class": "active" if task else "empty",
    }


def edit():
    result = subprocess.run(
        ["rofi", "-dmenu", "-p", "Priority task", "-filter", read_task(),
         "-mesg", "Type one priority task. Submit an empty field to clear it. Esc cancels.",
         "-theme-str", "listview { lines: 0; } textbox-footer { enabled: false; }"],
        input="", capture_output=True, text=True,
    )
    if result.returncode == 0:
        write_task(result.stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="action")
    for action in ("show", "edit", "clear"):
        subparsers.add_parser(action)
    setter = subparsers.add_parser("set")
    setter.add_argument("text", nargs="+")
    args = parser.parse_args()
    if args.action in (None, "show"):
        print(json.dumps(render(), ensure_ascii=False))
    elif args.action == "edit":
        edit()
    else:
        write_task(" ".join(args.text) if args.action == "set" else "")


if __name__ == "__main__":
    main()
