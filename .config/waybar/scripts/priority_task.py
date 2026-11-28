#!/usr/bin/python3
"""SQLite-backed checklist and Waybar summary; task data stays outside Git."""
import argparse
from contextlib import contextmanager
from datetime import date, datetime, time, timedelta
import html
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import uuid
from zoneinfo import ZoneInfo
import vault_tasks

TIMEZONE = ZoneInfo("Asia/Manila")
SCHEMA_VERSION = 3
UNSET = object()


def state_file():
    return Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "waybar/priority-tasks.sqlite3"


def clean_text(text):
    return " ".join(text.split())[:300]


def clean_description(text):
    text = (text or "").replace("\r\n", "\n").replace("\r", "\n").strip()
    if len(text) > 10000:
        raise ValueError("Keep the description within 10,000 characters.")
    return text


def local_now():
    return datetime.now(TIMEZONE)


def normalize_due(due_date=None, due_time=None):
    due_date = (due_date or "").strip() or None
    due_time = (due_time or "").strip() or None
    if due_time and not due_date:
        raise ValueError("Choose a date before adding a time.")
    if due_date:
        try:
            parsed = date.fromisoformat(due_date)
            if parsed.isoformat() != due_date:
                raise ValueError()
        except ValueError:
            raise ValueError("Use a valid date in YYYY-MM-DD format.") from None
    if due_time:
        try:
            parsed = time.fromisoformat(due_time)
            if parsed.strftime("%H:%M") != due_time:
                raise ValueError()
        except ValueError:
            raise ValueError("Use a valid 24-hour time in HH:MM format.") from None
    return due_date, due_time


def is_overdue(item, now=None):
    if item["done"] or not item.get("due_date"):
        return False
    now = now or local_now()
    if not item.get("due_time"):
        return date.fromisoformat(item["due_date"]) < now.date()
    due = datetime.combine(date.fromisoformat(item["due_date"]), time.fromisoformat(item["due_time"]), TIMEZONE)
    return due < now


def due_label(item, now=None):
    if not item.get("due_date"):
        return ""
    now = now or local_now()
    day = date.fromisoformat(item["due_date"])
    day_text = "today" if day == now.date() else "tomorrow" if day == now.date() + timedelta(days=1) else day.strftime("%d %b %Y")
    prefix = "Overdue" if is_overdue(item, now) else "Due"
    return prefix + " " + day_text + (" · " + item["due_time"] if item.get("due_time") else "")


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
        version = connection.execute("PRAGMA user_version").fetchone()[0]
        if version > SCHEMA_VERSION:
            raise ValueError(f"Unsupported checklist database version: {version}")
        if version == 0:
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
            version = 1
        if version == 1:
            connection.execute("ALTER TABLE tasks ADD COLUMN due_date TEXT")
            connection.execute("""ALTER TABLE tasks ADD COLUMN due_time TEXT
                                  CHECK(due_time IS NULL OR due_date IS NOT NULL)""")
            version = 2
        if version == 2:
            connection.execute("""ALTER TABLE tasks ADD COLUMN description TEXT NOT NULL DEFAULT ''
                                  CHECK(length(description) <= 10000)""")
            connection.execute("PRAGMA user_version = 3")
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
        if version < SCHEMA_VERSION:
            initialize(connection)
        elif version != SCHEMA_VERSION:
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
        tasks = [{"id": row["id"], "text": row["text"], "done": bool(row["done"]),
                  "due_date": row["due_date"], "due_time": row["due_time"], "description": row["description"]}
                 for row in connection.execute("SELECT id, text, done, due_date, due_time, description FROM tasks ORDER BY position")]
        priority = connection.execute("SELECT priority FROM preferences WHERE id = 1").fetchone()[0]
    state = {"priority": priority, "tasks": tasks}
    try:
        vault = vault_tasks.read_state()
        if vault is not None:
            state["tasks"].extend(vault["tasks"])
            state["priority"] = vault["priority"] or priority
            state["vault"] = {key: value for key, value in vault.items() if key != "tasks"}
    except (OSError, ValueError, KeyError, TypeError) as error:
        state["vault_error"] = str(error)
    return state


def add_task(text, priority=False, due_date=None, due_time=None, description=""):
    text = clean_text(text)
    if not text:
        return
    due_date, due_time = normalize_due(due_date, due_time)
    description = clean_description(description)
    with database(write=True) as connection:
        existing = connection.execute("""SELECT id FROM tasks WHERE text = ? AND done = 0
                                         AND due_date IS ? AND due_time IS ? AND description = ?
                                         ORDER BY position LIMIT 1""",
                                      (text, due_date, due_time, description)).fetchone()
        task_id = existing[0] if existing else uuid.uuid4().hex
        if existing is None:
            position = connection.execute("SELECT coalesce(max(position), -1) + 1 FROM tasks").fetchone()[0]
            connection.execute("INSERT INTO tasks(id, text, position, due_date, due_time, description) VALUES (?, ?, ?, ?, ?, ?)",
                               (task_id, text, position, due_date, due_time, description))
        current = connection.execute("SELECT priority FROM preferences WHERE id = 1").fetchone()[0]
        if priority or current is None:
            connection.execute("UPDATE preferences SET priority = ? WHERE id = 1", (task_id,))
    notify_bar()


def clear_priority():
    if vault_tasks.config() is not None:
        vault_tasks.set_priority()
    with database(write=True) as connection:
        connection.execute("UPDATE preferences SET priority = NULL WHERE id = 1")
    notify_bar()


def change_task(task_id, action, text=None, due_date=UNSET, due_time=UNSET, description=UNSET):
    if task_id.startswith(("vault:", "jira:")):
        changes = {}
        if text is not None:
            changes["text"] = text
        for key, value in (("due_date", due_date), ("due_time", due_time), ("description", description)):
            if value is not UNSET:
                changes[key] = value
        if "due_date" in changes or "due_time" in changes:
            item = next((row for row in read_state()["tasks"] if row["id"] == task_id), {})
            normalize_due(changes.get("due_date", item.get("due_date")), changes.get("due_time", item.get("due_time")))
        if "description" in changes:
            changes["description"] = clean_description(changes["description"])
        vault_tasks.change_task(task_id, action, **changes)
        notify_bar()
        return
    if action == "priority" and vault_tasks.config() is not None:
        vault_tasks.set_priority()
    with database(write=True) as connection:
        item = connection.execute("SELECT done, due_date, due_time, description FROM tasks WHERE id = ?", (task_id,)).fetchone()
        if item is None:
            return
        if action == "priority" and not item["done"]:
            connection.execute("UPDATE preferences SET priority = ? WHERE id = 1", (task_id,))
        elif action == "edit" and clean_text(text or ""):
            day, clock = normalize_due(item["due_date"] if due_date is UNSET else due_date,
                                       item["due_time"] if due_time is UNSET else due_time)
            details = item["description"] if description is UNSET else clean_description(description)
            connection.execute("UPDATE tasks SET text = ?, due_date = ?, due_time = ?, description = ? WHERE id = ?",
                               (clean_text(text), day, clock, details, task_id))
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
    return sorted(state["tasks"], key=lambda item: (item["done"], item["id"] != state["priority"],
                                                   item.get("due_date") or "9999-12-31", item.get("due_time") or "23:59"))


def render():
    state = read_state()
    pending = [item for item in ordered_tasks(state) if not item["done"]]
    priority = next((item["text"] for item in pending if item["id"] == state["priority"]), "")
    priority_item = next((item for item in pending if item["id"] == state["priority"]), None)
    label = priority or ("Choose priority" if pending else "Add tasks")
    if priority and priority_item.get("origin"):
        label = "Vault · " + label
    done = len(state["tasks"]) - len(pending)
    lines = [f"<b>Checklist</b> · {done}/{len(state['tasks'])} complete"]
    if "vault" in state:
        lines.append("Jira snapshot: " + html.escape(state["vault"]["jira_fetched_at"]))
    if "vault_error" in state:
        lines.append("⚠ Vault unavailable: " + html.escape(state["vault_error"]))
    for item in ordered_tasks(state)[:20]:
        marker = "☑" if item["done"] else "☐"
        star = " ★" if item["id"] == state["priority"] else ""
        lines.append(marker + " " + html.escape(item["text"]) + star)
        if item.get("due_date"):
            lines.append("    " + html.escape(due_label(item)))
    if not state["tasks"]:
        lines.append("Type a task in the checklist to get started.")
    if len(state["tasks"]) > 20:
        lines.append(f"… and {len(state['tasks']) - 20} more")
    lines.append("\nClick: open checklist · Tick boxes to complete tasks")
    classes = ["active", "overdue"] if priority_item and is_overdue(priority_item) else "active" if pending else "empty"
    return {"text": "󰓾 " + html.escape(label) + (f" · {len(pending)}" if pending else ""),
            "tooltip": "\n".join(lines), "class": classes}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="action")
    for action in ("show", "list", "edit", "clear"):
        subparsers.add_parser(action)
    for action in ("set", "add"):
        setter = subparsers.add_parser(action)
        setter.add_argument("text", nargs="*", help="Short task title")
        setter.add_argument("--description", default="", help="Optional longer task details")
        setter.add_argument("--date", help="Optional due date: YYYY-MM-DD")
        setter.add_argument("--time", help="Optional due time: HH:MM, Asia/Manila")
    args = parser.parse_args()
    if args.action in (None, "show"):
        print(json.dumps(render(), ensure_ascii=False))
    elif args.action == "clear":
        clear_priority()
    elif args.action in ("set", "add") and args.text:
        add_task(" ".join(args.text), priority=args.action == "set", due_date=args.date, due_time=args.time,
                 description=args.description)
    else:
        from checklist_window import open_checklist
        open_checklist()


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, sqlite3.Error) as error:
        raise SystemExit(f"Checklist: {error}")
