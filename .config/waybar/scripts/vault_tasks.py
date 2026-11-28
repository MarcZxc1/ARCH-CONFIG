#!/usr/bin/python3
"""Read one personal Markdown board and a credential-free Jira snapshot."""
from contextlib import contextmanager
from datetime import date, datetime, timezone
import json
import os
from pathlib import Path
import re
import tempfile
from urllib.parse import quote, urlencode
import uuid

START = "<!-- waybar-tasks:start -->"
END = "<!-- waybar-tasks:end -->"
TASK = re.compile(r"^- \[([ xX-])\] (.+?) \^(wb-[a-z0-9-]+)$")
DUE = re.compile(r" 📅 (\d{4}-\d{2}-\d{2})(?: ⏰ (\d{2}:\d{2}))?")
FOCUS = re.compile(r"^waybar_focus:.*$", re.MULTILINE)


def config_path():
    default = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "waybar/vault-tasks.json"
    return Path(os.environ.get("WAYBAR_VAULT_CONFIG", default))


def config():
    path = config_path()
    if not path.exists():
        return None
    data = json.loads(path.read_text())
    root = Path(data["vault_root"]).resolve(strict=True)
    # An exact allowlist prevents a directory crawl or access through symlinks.
    for key in ("board", "jira_snapshot"):
        value = Path(data[key])
        if value.is_absolute() or value.parts[:2] != ("01 Thesis HQ", "Planning") or ".." in value.parts:
            raise ValueError("Vault integration accepts only exact Planning files.")
        path = root / value
        if path.is_symlink() or path.resolve().parent != (root / "01 Thesis HQ/Planning").resolve():
            raise ValueError("Vault integration cannot follow a redirected source file.")
        data[key] = path
    data["vault_root"] = root
    return data


def note_uri(settings, relative, block=None):
    name, separator, fragment = str(relative).partition("#")
    file = str(Path(name).with_suffix(""))
    if block:
        file += "#^" + block
    elif separator:
        file += "#" + fragment
    return "obsidian://open?" + urlencode({"vault": settings["vault_root"].name, "file": file}, quote_via=quote)


def parse_board(text, settings):
    if text.count(START) != 1 or text.count(END) != 1 or text.index(START) >= text.index(END):
        raise ValueError("Personal focus note is missing its task section markers.")
    front = text.split("---", 2)
    if len(front) != 3 or front[0].strip():
        raise ValueError("Personal focus note needs YAML frontmatter.")
    focus_lines = FOCUS.findall(front[1])
    if len(focus_lines) != 1:
        raise ValueError("Personal focus note needs exactly one waybar_focus property.")
    focus = focus_lines[0].split(":", 1)[1].strip().strip('"\'') or None
    body = text.split(START, 1)[1].split(END, 1)[0]
    rows = []
    for line in body.splitlines():
        match = TASK.fullmatch(line)
        if match:
            check, title, block = match.groups()
            if any(row["id"] == "vault:" + block for row in rows):
                raise ValueError("Duplicate personal task ID; repair the focus note before editing.")
            due = DUE.search(title)
            day, clock = due.groups() if due else (None, None)
            if day:
                date.fromisoformat(day)
            if clock:
                datetime.strptime(clock, "%H:%M")
            rows.append({"id": "vault:" + block, "text": DUE.sub("", title),
                         "done": check.lower() == "x", "archived": check == "-",
                         "due_date": day, "due_time": clock, "description": "",
                         "origin": "vault", "source_url": note_uri(settings, settings["board"].relative_to(settings["vault_root"]), block),
                         "_line": line})
        elif line.startswith("- ["):
            raise ValueError("Personal tasks need a title and a unique ^wb-... block ID.")
        elif rows and line.startswith("  "):
            rows[-1]["description"] += line[2:] + "\n"
    for row in rows:
        row["description"] = row["description"].strip()
        link = re.search(r"\[\[([^\]|]+)(?:\|[^\]]+)?\]\]", row["description"])
        if link:
            reference = link.group(1)
            note = reference.split("#", 1)[0]
            candidate = (settings["vault_root"] / note).resolve()
            if candidate != settings["vault_root"] and candidate.is_relative_to(settings["vault_root"]) and candidate.parts[len(settings["vault_root"].parts)] not in ("00 Inbox", "08 Meetings", "10 Compliance and Budget", "12 Defense", "Archive"):
                row["reference_url"] = note_uri(settings, reference)
    return focus, rows


def read_state():
    settings = config()
    if settings is None:
        return None
    focus, tasks = parse_board(settings["board"].read_text(), settings)
    snapshot = json.loads(settings["jira_snapshot"].read_text())
    ids = set()
    for issue in snapshot["issues"]:
        key = issue["key"]
        if not re.fullmatch(r"[A-Z][A-Z0-9_]*-\d+", key) or key in ids:
            raise ValueError("Invalid or duplicate Jira snapshot key.")
        ids.add(key)
        url = issue["url"]
        if not url.startswith("https://") or "/browse/" + key not in url:
            raise ValueError("Invalid Jira source link.")
        tasks.append({"id": "jira:" + key, "text": key + ": " + issue["summary"],
                      "done": issue["status_category"] == "Done", "origin": "jira", "readonly": True,
                      "due_date": issue.get("due_date"), "due_time": None, "source_url": url,
                      "description": "Jira: " + issue["status"] + " · Priority: " + issue["priority"]
                      + "\nUpdated: " + issue["updated"] + "\nSnapshot fetched: " + snapshot["fetched_at"]
                      + "\nOpen Jira to change ticket status. Personal focus does not change Jira."})
    tasks = [row for row in tasks if not row.get("archived")]
    if not any(row["id"] == focus and not row["done"] for row in tasks):
        focus = None
    return {"priority": focus, "tasks": tasks, "jira_fetched_at": snapshot["fetched_at"],
            "board_url": note_uri(settings, settings["board"].relative_to(settings["vault_root"]))}


@contextmanager
def writer(settings):
    root = settings["vault_root"]
    lock = root / ".agents/runtime/write.lock"
    session = "waybar-" + uuid.uuid4().hex
    stamp = datetime.now(timezone.utc).isoformat()
    meta = {"session_id": session, "model_id": "local-waybar", "role": "project_tracker",
            "target_paths": [str(settings["board"].relative_to(root))], "acquired_at": stamp}
    try:
        fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    except FileExistsError:
        raise ValueError("The vault has another writer. Try again after that session releases its lock.") from None
    try:
        with os.fdopen(fd, "w") as handle:
            json.dump(meta, handle)
        yield session
    finally:
        # Remove only the lock owned by this operation, never a stale/foreign lock.
        if json.loads(lock.read_text()).get("session_id") == session:
            lock.unlink()


def update(transform):
    settings = config()
    if settings is None:
        raise ValueError("Vault integration is disabled.")
    with writer(settings) as session:
        target = settings["board"]
        original = target.read_text()
        parse_board(original, settings)
        changed = transform(original, settings)
        parse_board(changed, settings)
        if changed == original:
            return
        # Preserve a private recovery copy before replacing the one allowed note.
        recovery = Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "waybar/vault-recovery"
        recovery.mkdir(parents=True, exist_ok=True, mode=0o700)
        backup = recovery / (datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%f") + ".md")
        fd = os.open(backup, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        with os.fdopen(fd, "w") as handle:
            handle.write(original)
        descriptor, temporary = tempfile.mkstemp(prefix=".waybar-", dir=target.parent)
        try:
            with os.fdopen(descriptor, "w") as handle:
                handle.write(changed)
                handle.flush()
                os.fsync(handle.fileno())
            os.chmod(temporary, target.stat().st_mode & 0o777)
            if target.read_text() != original:
                raise ValueError("The note changed while saving. Refresh and retry; your edit was not applied.")
            os.replace(temporary, target)
        finally:
            if os.path.exists(temporary):
                os.unlink(temporary)
        event = {"timestamp": datetime.now(timezone.utc).isoformat(), "session_id": session,
                 "model_id": "local-waybar", "role": "project_tracker", "action": "update_personal_focus",
                 "paths": [str(target.relative_to(settings["vault_root"]))], "outcome": "completed"}
        with (settings["vault_root"] / ".agents/runtime/audit.jsonl").open("a") as handle:
            handle.write(json.dumps(event) + "\n")


def set_priority(task_id=None):
    if task_id and not any(t["id"] == task_id and not t["done"] for t in read_state()["tasks"]):
        raise ValueError("Select an open task for your priority.")
    update(lambda text, settings: FOCUS.sub("waybar_focus: " + (task_id or ""), text, count=1))


def task_line(task_id, title, done=False, due_date=None, due_time=None):
    title = " ".join(title.split())[:300]
    if not title or " 📅 " in title or " ^wb-" in title:
        raise ValueError("Use a task title without reserved date or block-ID markers.")
    due = (" 📅 " + due_date if due_date else "") + (" ⏰ " + due_time if due_time else "")
    return "- [" + ("x" if done else " ") + "] " + title + due + " ^" + task_id.removeprefix("vault:")


def add_task(title, due_date=None, due_time=None, description=""):
    task_id = "vault:wb-" + uuid.uuid4().hex[:12]
    line = task_line(task_id, title, due_date=due_date, due_time=due_time)
    details = "".join("  " + part + "\n" for part in description.splitlines())
    update(lambda text, settings: text.replace(END, line + "\n" + details + "\n" + END, 1))


def change_task(task_id, action, **changes):
    if task_id.startswith("jira:"):
        if action != "priority":
            raise ValueError("Jira status is read-only here. Open the ticket to update it.")
        set_priority(task_id)
        return
    if action == "priority":
        set_priority(task_id)
        return

    def transform(text, settings):
        focus, rows = parse_board(text, settings)
        item = next((row for row in rows if row["id"] == task_id), None)
        if item is None:
            raise ValueError("This task moved or was removed. Refresh the checklist.")
        old = item["_line"]
        if action in ("toggle", "complete", "reopen", "delete"):
            done = not item["done"] if action == "toggle" else action == "complete"
            check = "-" if action == "delete" else "x" if done else " "
            new = old[:3] + check + old[4:]
            text = text.replace(old, new, 1)
            if focus == task_id and (done or action == "delete"):
                text = FOCUS.sub("waybar_focus: ", text, count=1)
        elif action == "edit":
            new = task_line(task_id, changes["text"], item["done"], changes.get("due_date", item["due_date"]),
                            changes.get("due_time", item["due_time"]))
            lines = text.splitlines(keepends=True)
            index = next(i for i, line in enumerate(lines) if line.rstrip("\r\n") == old)
            end = index + 1
            while end < len(lines) and lines[end].startswith("  "):
                end += 1
            description = changes.get("description", item["description"])
            lines[index:end] = [new + "\n"] + ["  " + part + "\n" for part in description.splitlines()]
            text = "".join(lines)
        else:
            raise ValueError("Unsupported personal task action.")
        return text
    update(transform)
