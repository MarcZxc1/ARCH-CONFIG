#!/usr/bin/python3
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from datetime import datetime
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).parents[1] / "scripts/priority_task.py"
sys.path.insert(0, str(SCRIPT.parent))
spec = importlib.util.spec_from_file_location("priority_task", SCRIPT)
task = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = task
spec.loader.exec_module(task)


class PriorityTaskTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        environment = patch.dict(os.environ, {"XDG_STATE_HOME": self.temp.name,
                                             "WAYBAR_VAULT_CONFIG": str(Path(self.temp.name) / "disabled.json")})
        environment.start()
        self.addCleanup(environment.stop)
        commands = patch.object(task.subprocess, "run")
        self.run = commands.start()
        self.addCleanup(commands.stop)

    def legacy_json(self, state):
        target = task.state_file().with_suffix(".json")
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(json.dumps(state))
        return target

    def test_empty_checklist_stays_clickable(self):
        self.assertEqual(task.render()["class"], "empty")
        self.assertIn("Add tasks", task.render()["text"])
        self.assertIn("Checklist", task.render()["tooltip"])

    def test_tasks_are_persisted_in_sqlite_with_private_permissions(self):
        task.add_task("Read chapter 2")
        task.add_task("Write notes")
        with closing(sqlite3.connect(task.state_file())) as connection:
            self.assertEqual(connection.execute("SELECT text, done FROM tasks ORDER BY position").fetchall(),
                             [("Read chapter 2", 0), ("Write notes", 0)])
            self.assertEqual(connection.execute("PRAGMA integrity_check").fetchone()[0], "ok")
        self.assertIn("· 2", task.render()["text"])
        self.assertEqual(task.state_file().stat().st_mode & 0o777, 0o600)

    def test_single_task_migration_preserves_original_file(self):
        legacy = task.state_file().with_name("priority-task.txt")
        legacy.parent.mkdir(parents=True)
        legacy.write_text("Original task\n")
        task.add_task("Second task")
        self.assertEqual([t["text"] for t in task.read_state()["tasks"]], ["Original task", "Second task"])
        self.assertEqual(task.read_state()["priority"], "legacy")
        self.assertEqual(legacy.read_text(), "Original task\n")

    def test_json_migration_preserves_completion_priority_and_ids_once(self):
        original = {"version": 1, "priority": "second", "tasks": [
            {"id": "first", "text": "Finished", "done": True},
            {"id": "second", "text": "Pending", "done": False}]}
        legacy = self.legacy_json(original)
        self.assertEqual(task.read_state(), {"priority": "second", "tasks": [
            {**item, "due_date": None, "due_time": None, "description": ""} for item in original["tasks"]]})
        task.add_task("New task")
        task.change_task("first", "delete")
        self.assertEqual(len(task.read_state()["tasks"]), 2)
        self.assertEqual(json.loads(legacy.read_text()), original)
        self.assertNotIn("first", [item["id"] for item in task.read_state()["tasks"]])

    def test_priority_and_checkbox_completion_reopen(self):
        task.add_task("First")
        task.add_task("Second")
        first, second = task.read_state()["tasks"]
        task.change_task(second["id"], "priority")
        task.change_task(second["id"], "complete")
        task.change_task(second["id"], "complete")
        state = task.read_state()
        self.assertTrue(state["tasks"][1]["done"])
        self.assertEqual(state["priority"], first["id"])
        self.assertIn("☑ Second", task.render()["tooltip"])
        task.change_task(second["id"], "reopen")
        self.assertFalse(task.read_state()["tasks"][1]["done"])
        task.clear_priority()
        self.assertIsNone(task.read_state()["priority"])

    def test_edit_delete_and_missing_task_preserve_other_tasks(self):
        task.add_task("First")
        task.add_task("Second")
        first, second = task.read_state()["tasks"]
        task.change_task(first["id"], "edit", "  Revised\n task  ")
        self.assertEqual(task.read_state()["tasks"][0]["text"], "Revised task")
        task.change_task("missing-id", "delete")
        task.change_task(first["id"], "delete")
        self.assertEqual(task.read_state()["tasks"], [second])
        self.assertEqual(task.read_state()["priority"], second["id"])

    def test_sql_and_markup_in_task_text_remain_literal(self):
        text = '<b>Review & plan</b> "); DROP TABLE tasks; -- $(touch /tmp/never-run)'
        task.add_task(text)
        self.assertEqual(task.read_state()["tasks"][0]["text"], text)
        self.assertIn("&lt;b&gt;Review &amp; plan&lt;/b&gt;", task.render()["text"])
        self.run.assert_called_once_with(["pkill", "-RTMIN+8", "-x", "waybar"], check=False)

    def test_duplicates_and_long_text(self):
        task.add_task("x" * 400)
        task.add_task("x" * 400)
        self.assertEqual(len(task.read_state()["tasks"]), 1)
        self.assertEqual(len(task.read_state()["tasks"][0]["text"]), 300)

    def test_invalid_json_migration_rolls_back_without_overwriting_source(self):
        legacy = self.legacy_json({"tasks": "invalid"})
        before = legacy.read_bytes()
        with self.assertRaises(ValueError):
            task.add_task("New item")
        self.assertEqual(legacy.read_bytes(), before)
        with closing(sqlite3.connect(task.state_file())) as connection:
            self.assertEqual(connection.execute("PRAGMA user_version").fetchone()[0], 0)
            self.assertEqual(connection.execute("SELECT count(*) FROM sqlite_master WHERE type = 'table'").fetchone()[0], 0)

    def test_concurrent_writers_do_not_lose_tasks(self):
        with ThreadPoolExecutor(max_workers=6) as workers:
            list(workers.map(task.add_task, [f"Task {n}" for n in range(18)]))
        state = task.read_state()
        self.assertEqual(len(state["tasks"]), 18)
        self.assertEqual(len({item["id"] for item in state["tasks"]}), 18)
        with closing(sqlite3.connect(task.state_file())) as connection:
            self.assertEqual(connection.execute("PRAGMA integrity_check").fetchone()[0], "ok")

    def test_failed_transaction_rolls_back(self):
        task.add_task("Original")
        with self.assertRaises(RuntimeError):
            with task.database(write=True) as connection:
                connection.execute("DELETE FROM tasks")
                raise RuntimeError("simulated interrupted save")
        self.assertEqual(task.read_state()["tasks"][0]["text"], "Original")

    def test_future_schema_is_preserved_and_rejected(self):
        task.add_task("Original")
        with closing(sqlite3.connect(task.state_file())) as connection:
            connection.execute("PRAGMA user_version = 4")
        with self.assertRaises(ValueError):
            task.add_task("Another task")
        with closing(sqlite3.connect(task.state_file())) as connection:
            self.assertEqual(connection.execute("SELECT text FROM tasks").fetchall(), [("Original",)])

    def test_actual_gtk_entry_and_checkbox_callbacks(self):
        import gi
        gi.require_version("Gtk", "3.0")
        from gi.repository import Gtk
        if not Gtk.init_check()[0]:
            self.skipTest("GTK display unavailable")
        spec = importlib.util.spec_from_file_location("checklist_window", SCRIPT.with_name("checklist_window.py"))
        window_module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(window_module)
        app = window_module.Checklist(application_id="local.marc.Checklist.Tests")
        app.register(None)
        app.build_window()  # Construct widgets without mapping a window on the desktop.
        self.addCleanup(app.window.destroy)
        app.entry.set_text("A typed checklist item")
        app.description.buffer.set_text("Longer details\nwith a second paragraph.")
        app.due_fields.day.set_text("2026-12-01")
        app.due_fields.clock.set_text("14:30")
        app.entry.emit("activate")
        self.assertEqual(task.read_state()["tasks"][0]["text"], "A typed checklist item")
        self.assertEqual(task.read_state()["tasks"][0]["due_date"], "2026-12-01")
        self.assertEqual(task.read_state()["tasks"][0]["due_time"], "14:30")
        self.assertEqual(task.read_state()["tasks"][0]["description"], "Longer details\nwith a second paragraph.")
        self.assertEqual(app.entry.get_text(), "")
        self.assertEqual(app.due_fields.get_due(), (None, None))
        self.assertEqual(app.description.get_text(), "")
        details = app.rows.get_children()[0].get_children()[1]
        details.set_expanded(True)
        self.assertFalse(task.read_state()["tasks"][0]["done"])
        app.refresh()
        self.assertTrue(app.rows.get_children()[0].get_children()[1].get_expanded())
        checkbox = app.rows.get_children()[0].get_children()[0].get_children()[0]
        checkbox.set_active(True)
        self.assertTrue(task.read_state()["tasks"][0]["done"])
        checkbox = app.rows.get_children()[0].get_children()[0].get_children()[0]
        checkbox.set_active(False)
        self.assertFalse(task.read_state()["tasks"][0]["done"])

    def test_v1_database_upgrade_preserves_existing_tasks_and_priority(self):
        path = task.state_file()
        path.parent.mkdir(parents=True)
        with closing(sqlite3.connect(path)) as connection:
            connection.executescript("""
                CREATE TABLE tasks(id TEXT PRIMARY KEY, text TEXT NOT NULL, done INTEGER NOT NULL, position INTEGER UNIQUE);
                CREATE TABLE preferences(id INTEGER PRIMARY KEY, priority TEXT REFERENCES tasks(id) ON DELETE SET NULL);
                INSERT INTO tasks VALUES ('old', 'Existing task', 1, 5);
                INSERT INTO tasks VALUES ('pending', 'Pending task', 0, 8);
                INSERT INTO preferences VALUES (1, 'pending');
                PRAGMA user_version = 1;
            """)
        state = task.read_state()
        self.assertEqual(state["priority"], "pending")
        self.assertEqual([item["id"] for item in state["tasks"]], ["old", "pending"])
        self.assertTrue(state["tasks"][0]["done"])
        self.assertTrue(all(item["due_date"] is None and item["due_time"] is None for item in state["tasks"]))
        with task.database() as connection:
            self.assertEqual(connection.execute("PRAGMA user_version").fetchone()[0], 3)
            self.assertEqual([row[0] for row in connection.execute("SELECT position FROM tasks ORDER BY position")], [5, 8])

    def test_due_date_validation_and_time_requires_date(self):
        self.assertEqual(task.normalize_due("2028-02-29", "00:00"), ("2028-02-29", "00:00"))
        for day, clock in [("2026-02-29", None), ("2026-11-04", "24:00"), (None, "09:00"), ("20261104", None)]:
            with self.subTest(day=day, clock=clock), self.assertRaises(ValueError):
                task.normalize_due(day, clock)

    def test_date_only_becomes_overdue_after_the_due_day(self):
        now = datetime(2026, 11, 4, 23, 59, tzinfo=task.TIMEZONE)
        item = {"done": False, "due_date": "2026-11-04", "due_time": None}
        self.assertFalse(task.is_overdue(item, now))
        self.assertIn("today", task.due_label(item, now))
        item["due_date"] = "2026-11-03"
        self.assertTrue(task.is_overdue(item, now))
        item["done"] = True
        self.assertFalse(task.is_overdue(item, now))

    def test_timed_tasks_use_manila_time_and_waybar_marks_overdue_priority(self):
        now = datetime(2026, 11, 4, 14, 31, tzinfo=task.TIMEZONE)
        task.add_task("Timed task", due_date="2026-11-04", due_time="14:30")
        item = task.read_state()["tasks"][0]
        self.assertTrue(task.is_overdue(item, now))
        with patch.object(task, "local_now", return_value=now):
            summary = task.render()
        self.assertIn("overdue", summary["class"])
        self.assertIn("14:30", summary["tooltip"])
        self.assertIn("Overdue", summary["tooltip"])

    def test_editing_preserves_or_explicitly_removes_due_fields(self):
        task.add_task("Task", due_date="2026-12-01", due_time="10:15")
        task_id = task.read_state()["tasks"][0]["id"]
        task.change_task(task_id, "edit", "Revised task")
        self.assertEqual(task.read_state()["tasks"][0]["due_time"], "10:15")
        with self.assertRaises(ValueError):
            task.change_task(task_id, "edit", "Invalid edit", due_date=None)
        self.assertEqual(task.read_state()["tasks"][0]["text"], "Revised task")
        task.change_task(task_id, "edit", "Undated task", due_date=None, due_time=None)
        self.assertIsNone(task.read_state()["tasks"][0]["due_date"])
        self.assertIsNone(task.read_state()["tasks"][0]["due_time"])

    def test_identical_titles_on_different_dates_are_separate_tasks(self):
        task.add_task("Study", due_date="2026-12-01")
        task.add_task("Study", due_date="2026-12-02")
        task.add_task("Study", due_date="2026-12-01")
        self.assertEqual(len(task.read_state()["tasks"]), 2)

    def test_due_order_keeps_priority_first_then_earliest_due(self):
        task.add_task("Priority")
        task.add_task("Later", due_date="2026-12-02")
        task.add_task("Earlier", due_date="2026-12-01", due_time="09:00")
        task.add_task("No date")
        self.assertEqual([item["text"] for item in task.ordered_tasks(task.read_state())],
                         ["Priority", "Earlier", "Later", "No date"])

    def test_description_preserves_paragraphs_and_stays_out_of_waybar_title(self):
        description = "Prepare the draft.\n\nInclude methodology and references.\n" + "Extra detail. " * 100
        task.add_task("Review draft", description=description, due_date="2026-12-01", due_time="15:30")
        item = task.read_state()["tasks"][0]
        self.assertEqual(item["description"], description.strip())
        summary = task.render()
        self.assertIn("Review draft", summary["text"])
        self.assertNotIn("methodology", summary["text"])
        self.assertNotIn("methodology", summary["tooltip"])
        self.assertEqual(item["due_time"], "15:30")

    def test_description_edit_preserve_clear_and_completion(self):
        task.add_task("Title", description="Original notes", due_date="2026-12-01", due_time="12:00")
        task_id = task.read_state()["tasks"][0]["id"]
        task.change_task(task_id, "edit", "Shorter title")
        self.assertEqual(task.read_state()["tasks"][0]["description"], "Original notes")
        task.change_task(task_id, "edit", "Shorter title", description="New notes\r\nSecond line")
        item = task.read_state()["tasks"][0]
        self.assertEqual(item["description"], "New notes\nSecond line")
        self.assertEqual((item["due_date"], item["due_time"]), ("2026-12-01", "12:00"))
        task.change_task(task_id, "complete")
        self.assertEqual(task.read_state()["tasks"][0]["description"], "New notes\nSecond line")
        task.change_task(task_id, "edit", "Shorter title", description="")
        self.assertEqual(task.read_state()["tasks"][0]["description"], "")

    def test_distinct_descriptions_are_not_silently_discarded(self):
        task.add_task("Meeting", description="Discuss project A")
        task.add_task("Meeting", description="Discuss project B")
        task.add_task("Meeting", description="Discuss project A")
        self.assertEqual(len(task.read_state()["tasks"]), 2)

    def test_long_description_error_preserves_previous_task(self):
        task.add_task("Title", description="Saved notes")
        task_id = task.read_state()["tasks"][0]["id"]
        with self.assertRaises(ValueError):
            task.change_task(task_id, "edit", "Unsaved title", description="x" * 10001)
        item = task.read_state()["tasks"][0]
        self.assertEqual((item["text"], item["description"]), ("Title", "Saved notes"))

    def test_v2_upgrade_preserves_titles_deadlines_completion_and_priority(self):
        path = task.state_file()
        path.parent.mkdir(parents=True)
        with closing(sqlite3.connect(path)) as connection:
            connection.executescript("""
                CREATE TABLE tasks(id TEXT PRIMARY KEY, text TEXT NOT NULL, done INTEGER NOT NULL,
                                   position INTEGER UNIQUE, due_date TEXT, due_time TEXT);
                CREATE TABLE preferences(id INTEGER PRIMARY KEY, priority TEXT REFERENCES tasks(id) ON DELETE SET NULL);
                INSERT INTO tasks VALUES ('old', 'Existing long task title', 0, 7, '2026-12-01', '14:30');
                INSERT INTO preferences VALUES (1, 'old');
                PRAGMA user_version = 2;
            """)
        item = task.read_state()["tasks"][0]
        self.assertEqual(item, {"id": "old", "text": "Existing long task title", "done": False,
                                "due_date": "2026-12-01", "due_time": "14:30", "description": ""})
        self.assertEqual(task.read_state()["priority"], "old")
        with task.database() as connection:
            self.assertEqual(connection.execute("PRAGMA user_version").fetchone()[0], 3)


if __name__ == "__main__":
    unittest.main()
