#!/usr/bin/python3
"""A local task list with one selected priority, stored outside Git."""
import argparse
import fcntl
import html
import json
import os
from pathlib import Path
import subprocess
import tempfile
import uuid


def state_file():
    return Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "waybar/priority-tasks.json"


def clean_text(text):
    return " ".join(text.split())[:300]


def read_state():
    target = state_file()
    try:
        state = json.loads(target.read_text())
    except FileNotFoundError:
        # Preserve the previous single task; keep the old text file as a backup.
        legacy = target.with_name("priority-task.txt")
        text = clean_text(legacy.read_text()) if legacy.exists() else ""
        tasks = [{"id": "legacy", "text": text, "done": False}] if text else []
        return {"version": 1, "priority": "legacy" if text else None, "tasks": tasks}
    tasks = state.get("tasks") if isinstance(state, dict) else None
    if not isinstance(tasks, list) or any(
        not isinstance(item, dict) or not isinstance(item.get("id"), str)
        or not isinstance(item.get("text"), str) or not isinstance(item.get("done"), bool)
        for item in tasks
    ):
        raise ValueError("Invalid task file; restore its backup before editing")
    ids = [item["id"] for item in tasks]
    if len(ids) != len(set(ids)):
        raise ValueError("Duplicate task IDs in task file")
    if not any(item["id"] == state.get("priority") and not item["done"] for item in tasks):
        state["priority"] = None
    return state


def update(change):
    target = state_file()
    target.parent.mkdir(parents=True, exist_ok=True)
    with (target.parent / "priority-tasks.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state = read_state()
        change(state)
        with tempfile.NamedTemporaryFile(mode="w", dir=target.parent, delete=False) as temporary:
            json.dump(state, temporary, ensure_ascii=False)
            temporary.write("\n")
            pending = Path(temporary.name)
        pending.replace(target)
    subprocess.run(["pkill", "-RTMIN+8", "-x", "waybar"], check=False)


def add_task(text, priority=False):
    text = clean_text(text)
    if not text:
        return
    def change(state):
        existing = next((item for item in state["tasks"] if item["text"] == text and not item["done"]), None)
        if existing is None:
            existing = {"id": uuid.uuid4().hex, "text": text, "done": False}
            state["tasks"].append(existing)
        if priority or state["priority"] is None:
            state["priority"] = existing["id"]
    update(change)


def change_task(task_id, action, text=None):
    def change(state):
        item = next((item for item in state["tasks"] if item["id"] == task_id), None)
        if item is None:
            return
        if action == "priority" and not item["done"]:
            state["priority"] = task_id
        elif action == "edit" and clean_text(text or ""):
            item["text"] = clean_text(text)
        elif action == "toggle":
            item["done"] = not item["done"]
            if not item["done"] and state["priority"] is None:
                state["priority"] = task_id
        elif action == "delete":
            state["tasks"].remove(item)
        if not any(t["id"] == state["priority"] and not t["done"] for t in state["tasks"]):
            state["priority"] = next((t["id"] for t in state["tasks"] if not t["done"]), None)
    update(change)


def ordered_tasks(state):
    return sorted(state["tasks"], key=lambda item: (item["done"], item["id"] != state["priority"]))


def render():
    state = read_state()
    pending = [item for item in ordered_tasks(state) if not item["done"]]
    priority = next((item["text"] for item in pending if item["id"] == state["priority"]), "")
    label = priority or ("Choose priority" if pending else "Add tasks")
    lines = ["<b>Task list</b>"]
    for item in ordered_tasks(state)[:20]:
        marker = "✓" if item["done"] else ("★" if item["id"] == state["priority"] else "○")
        lines.append(marker + " " + html.escape(item["text"]))
    if not state["tasks"]:
        lines.append("Add tasks and choose your priority.")
    if len(state["tasks"]) > 20:
        lines.append(f"… and {len(state['tasks']) - 20} more")
    lines.append("\nLeft click: task list\nRight click: type a new task")
    return {"text": "󰓾 " + html.escape(label) + (f" · {len(pending)}" if pending else ""),
            "tooltip": "\n".join(lines), "class": "active" if pending else "empty"}


def prompt_text(title, initial=""):
    result = subprocess.run(
        ["rofi", "-dmenu", "-p", title, "-filter", initial,
         "-mesg", "Type your task and press Enter to save. Esc cancels.",
         "-theme-str", 'entry { placeholder: "Type a task…"; } listview { lines: 0; } textbox-footer { enabled: false; }'],
        input="", capture_output=True, text=True,
    )
    return clean_text(result.stdout) if result.returncode == 0 else None


def menu(title, rows, message, custom=False):
    command = ["rofi", "-dmenu", "-i", "-no-sort", "-p", title, "-format", "i\x1fs",
               "-mesg", message, "-theme-str",
               'entry { placeholder: "Search or type a new task…"; } listview { lines: 8; fixed-height: false; } textbox-footer { enabled: false; }']
    if not custom:
        command.append("-no-custom")
    result = subprocess.run(command, input="\n".join(rows), capture_output=True, text=True)
    if result.returncode != 0:
        return None
    index, separator, text = result.stdout.rstrip("\n").partition("\x1f")
    return (int(index), text) if separator else None


def open_list():
    while True:
        state = read_state()
        tasks = ordered_tasks(state)
        rows = ["＋ Add task"] + [
            ("✓ " if item["done"] else "★ " if item["id"] == state["priority"] else "○ ") + item["text"]
            for item in tasks
        ]
        selected = menu("Tasks", rows, "Select Add task to type a task. Select a task to manage it. Shift+Enter adds typed text.", custom=True)
        if selected is None:
            return
        index, text = selected
        if index < 0:
            add_task(text)
            continue
        if index == 0:
            text = prompt_text("New task")
            if text:
                add_task(text)
            continue
        if index > len(tasks):
            continue
        item = tasks[index - 1]
        actions = [("Reopen task", "toggle")] if item["done"] else [("Make priority", "priority"), ("Mark done", "toggle")]
        actions += [("Edit task", "edit"), ("Delete task", "delete")]
        selected = menu("Task actions", [label for label, action in actions], html.escape(item["text"]))
        if selected is None or not 0 <= selected[0] < len(actions):
            continue
        action = actions[selected[0]][1]
        text = prompt_text("Edit task", item["text"]) if action == "edit" else None
        if action != "edit" or text:
            change_task(item["id"], action, text)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="action")
    for action in ("show", "list", "edit", "clear"):
        subparsers.add_parser(action)
    for action in ("set", "add"):
        setter = subparsers.add_parser(action)
        setter.add_argument("text", nargs="*")
    args = parser.parse_args()
    if args.action in (None, "show"):
        print(json.dumps(render(), ensure_ascii=False))
    elif args.action in ("list", "edit"):
        open_list()
    elif args.action == "clear":
        update(lambda state: state.update(priority=None))
    else:
        text = " ".join(args.text) if args.text else prompt_text("New task")
        if text:
            add_task(text, priority=args.action == "set")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as error:
        raise SystemExit(f"Tasks: {error}")
