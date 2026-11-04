#!/usr/bin/python3
"""SQLite-backed checklist and Waybar summary; task data stays outside Git."""
import argparse
from contextlib import contextmanager
import html
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import uuid


def state_file():
    return Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "waybar/priority-tasks.sqlite3"


def clean_text(text):
    return " ".join(text.split())[:300]


def legacy_state():
    target = state_file().with_suffix(".json")
    try:
        state = json.loads(target.read_text())
    except FileNotFoundError:
        single = target.with_name("priority-task.txt")
        text = clean_text(single.read_text()) if single.exists() else ""
        return {"priority": "legacy" if text else None,
                "tasks": [{"id": "legacy", "text": text, "done": False}] if text else []}
    tasks = state.get("tasks") if isinstance(state, dict) else None
    if not isinstance(tasks, list) or any(
        not isinstance(item, dict) or not isinstance(item.get("id"), str) or not item["id"]
        or not isinstance(item.get("text"), str) or not clean_text(item["text"])
        or not isinstance(item.get("done"), bool) for item in tasks
    ):
        raise ValueError("Invalid legacy task file; the original has been kept")
    if len({item["id"] for item in tasks}) != len(tasks):
        raise ValueError("Duplicate task IDs in legacy task file")
    return state


def initialize(connection):
    connection.execute("BEGIN IMMEDIATE")
    try:
        # Recheck under the write lock if another process initialized first.
        if connection.execute("PRAGMA user_version").fetchone()[0] == 0:
            state = legacy_state()
            connection.execute("""CREATE TABLE tasks (
                id TEXT PRIMARY KEY NOT NULL,
                text TEXT NOT NULL CHECK(length(trim(text)) BETWEEN 1 AND 300),
                done INTEGER NOT NULL DEFAULT 0 CHECK(done IN (0, 1)),
                position INTEGER NOT NULL UNIQUE
            )""")
            connection.execute("""CREATE TABLE preferences (
                id INTEGER PRIMARY KEY CHECK(id = 1),
                priority TEXT REFERENCES tasks(id) ON DELETE SET NULL
            )""")
            connection.executemany("INSERT INTO tasks(id, text, done, position) VALUES (?, ?, ?, ?)",
                                   [(item["id"], clean_text(item["text"]), int(item["done"]), index)
                                    for index, item in enumerate(state["tasks"])])
            priority = state.get("priority")
            if not any(item["id"] == priority and not item["done"] for item in state["tasks"]):
                priority = None
            connection.execute("INSERT INTO preferences(id, priority) VALUES (1, ?)", (priority,))
            connection.execute("PRAGMA user_version = 1")
        connection.commit()
    except Exception:
        connection.rollback()
        raise


@contextmanager
def database(write=False):
    target = state_file()
    target.parent.mkdir(parents=True, exist_ok=True)
    try:
        descriptor = os.open(target, os.O_CREAT | os.O_EXCL | os.O_RDWR, 0o600)
    except FileExistsError:
        pass
    else:
        os.close(descriptor)
    target.chmod(0o600)
    connection = sqlite3.connect(target, timeout=10, isolation_level=None)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("PRAGMA foreign_keys = ON")
        version = connection.execute("PRAGMA user_version").fetchone()[0]
        if version == 0:
            initialize(connection)
        elif version != 1:
            raise ValueError(f"Unsupported checklist database version: {version}")
        connection.execute("BEGIN IMMEDIATE" if write else "BEGIN")
        yield connection
        connection.commit()
    except Exception:
        connection.rollback()
        raise
    finally:
        connection.close()


def notify_bar():
    subprocess.run(["pkill", "-RTMIN+8", "-x", "waybar"], check=False)


def read_state():
    with database() as connection:
        tasks = [{"id": row["id"], "text": row["text"], "done": bool(row["done"])}
                 for row in connection.execute("SELECT id, text, done FROM tasks ORDER BY position")]
        priority = connection.execute("SELECT priority FROM preferences WHERE id = 1").fetchone()[0]
    return {"priority": priority, "tasks": tasks}


def add_task(text, priority=False):
    text = clean_text(text)
    if not text:
        return
    with database(write=True) as connection:
        existing = connection.execute("SELECT id FROM tasks WHERE text = ? AND done = 0 ORDER BY position LIMIT 1", (text,)).fetchone()
        task_id = existing[0] if existing else uuid.uuid4().hex
        if existing is None:
            position = connection.execute("SELECT coalesce(max(position), -1) + 1 FROM tasks").fetchone()[0]
            connection.execute("INSERT INTO tasks(id, text, position) VALUES (?, ?, ?)", (task_id, text, position))
        current = connection.execute("SELECT priority FROM preferences WHERE id = 1").fetchone()[0]
        if priority or current is None:
            connection.execute("UPDATE preferences SET priority = ? WHERE id = 1", (task_id,))
    notify_bar()


def clear_priority():
    with database(write=True) as connection:
        connection.execute("UPDATE preferences SET priority = NULL WHERE id = 1")
    notify_bar()


def change_task(task_id, action, text=None):
    with database(write=True) as connection:
        item = connection.execute("SELECT done FROM tasks WHERE id = ?", (task_id,)).fetchone()
        if item is None:
            return
        if action == "priority" and not item["done"]:
            connection.execute("UPDATE preferences SET priority = ? WHERE id = 1", (task_id,))
        elif action == "edit" and clean_text(text or ""):
            connection.execute("UPDATE tasks SET text = ? WHERE id = ?", (clean_text(text), task_id))
        elif action in ("toggle", "complete", "reopen"):
            done = not item["done"] if action == "toggle" else action == "complete"
            connection.execute("UPDATE tasks SET done = ? WHERE id = ?", (int(done), task_id))
        elif action == "delete":
            connection.execute("DELETE FROM tasks WHERE id = ?", (task_id,))
        valid = connection.execute("""SELECT t.id FROM tasks t JOIN preferences p ON t.id = p.priority
                                      WHERE p.id = 1 AND t.done = 0""").fetchone()
        if valid is None:
            next_task = connection.execute("SELECT id FROM tasks WHERE done = 0 ORDER BY position LIMIT 1").fetchone()
            connection.execute("UPDATE preferences SET priority = ? WHERE id = 1", (next_task[0] if next_task else None,))
    notify_bar()


def ordered_tasks(state):
    return sorted(state["tasks"], key=lambda item: (item["done"], item["id"] != state["priority"]))


def render():
    state = read_state()
    pending = [item for item in ordered_tasks(state) if not item["done"]]
    priority = next((item["text"] for item in pending if item["id"] == state["priority"]), "")
    label = priority or ("Choose priority" if pending else "Add tasks")
    done = len(state["tasks"]) - len(pending)
    lines = [f"<b>Checklist</b> · {done}/{len(state['tasks'])} complete"]
    for item in ordered_tasks(state)[:20]:
        marker = "☑" if item["done"] else "☐"
        star = " ★" if item["id"] == state["priority"] else ""
        lines.append(marker + " " + html.escape(item["text"]) + star)
    if not state["tasks"]:
        lines.append("Type a task in the checklist to get started.")
    if len(state["tasks"]) > 20:
        lines.append(f"… and {len(state['tasks']) - 20} more")
    lines.append("\nClick: open checklist · Tick boxes to complete tasks")
    return {"text": "󰓾 " + html.escape(label) + (f" · {len(pending)}" if pending else ""),
            "tooltip": "\n".join(lines), "class": "active" if pending else "empty"}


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
    elif args.action == "clear":
        clear_priority()
    elif args.action in ("set", "add") and args.text:
        add_task(" ".join(args.text), priority=args.action == "set")
    else:
        from checklist_window import open_checklist
        open_checklist()


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, sqlite3.Error) as error:
        raise SystemExit(f"Checklist: {error}")
