#!/usr/bin/python3
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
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
spec = importlib.util.spec_from_file_location("priority_task", SCRIPT)
task = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = task
spec.loader.exec_module(task)


class PriorityTaskTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        environment = patch.dict(os.environ, {"XDG_STATE_HOME": self.temp.name})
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
        self.assertEqual(task.read_state(), {"priority": "second", "tasks": original["tasks"]})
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
            connection.execute("PRAGMA user_version = 2")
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
        app.entry.emit("activate")
        self.assertEqual(task.read_state()["tasks"][0]["text"], "A typed checklist item")
        self.assertEqual(app.entry.get_text(), "")
        checkbox = app.rows.get_children()[0].get_children()[0]
        checkbox.set_active(True)
        self.assertTrue(task.read_state()["tasks"][0]["done"])
        checkbox = app.rows.get_children()[0].get_children()[0]
        checkbox.set_active(False)
        self.assertFalse(task.read_state()["tasks"][0]["done"])


if __name__ == "__main__":
    unittest.main()
