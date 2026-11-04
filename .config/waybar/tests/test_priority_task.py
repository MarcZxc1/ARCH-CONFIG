#!/usr/bin/python3
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).parents[1] / "scripts/priority_task.py"
spec = importlib.util.spec_from_file_location("priority_task", SCRIPT)
task = importlib.util.module_from_spec(spec)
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

    def test_empty_list_stays_clickable(self):
        self.assertEqual(task.render()["class"], "empty")
        self.assertIn("Add tasks", task.render()["text"])

    def test_add_persists_multiple_tasks_and_sets_first_priority(self):
        task.add_task("Read chapter 2")
        task.add_task("Write notes")
        state = json.loads(task.state_file().read_text())
        self.assertEqual([t["text"] for t in state["tasks"]], ["Read chapter 2", "Write notes"])
        self.assertEqual(state["priority"], state["tasks"][0]["id"])
        self.assertIn("· 2", task.render()["text"])
        self.assertIn("Write notes", task.render()["tooltip"])
        self.assertEqual(task.state_file().stat().st_mode & 0o777, 0o600)

    def test_existing_single_task_migrates_without_loss(self):
        legacy = task.state_file().with_name("priority-task.txt")
        legacy.parent.mkdir(parents=True)
        legacy.write_text("Original task\n")
        task.add_task("Second task")
        self.assertEqual([t["text"] for t in task.read_state()["tasks"]], ["Original task", "Second task"])
        self.assertEqual(task.read_state()["priority"], "legacy")
        self.assertEqual(legacy.read_text(), "Original task\n")

    def test_choose_priority_complete_and_reopen(self):
        task.add_task("First")
        task.add_task("Second")
        first, second = task.read_state()["tasks"]
        task.change_task(second["id"], "priority")
        self.assertIn("Second", task.render()["text"])
        task.change_task(second["id"], "toggle")
        state = task.read_state()
        self.assertTrue(state["tasks"][1]["done"])
        self.assertEqual(state["priority"], first["id"])
        task.change_task(second["id"], "toggle")
        self.assertFalse(task.read_state()["tasks"][1]["done"])
        self.assertEqual(task.read_state()["priority"], first["id"])

    def test_edit_delete_and_missing_task_do_not_damage_other_tasks(self):
        task.add_task("First")
        task.add_task("Second")
        first, second = task.read_state()["tasks"]
        task.change_task(first["id"], "edit", "  Revised\n task  ")
        self.assertEqual(task.read_state()["tasks"][0]["text"], "Revised task")
        task.change_task("missing-id", "delete")
        task.change_task(first["id"], "delete")
        self.assertEqual(task.read_state()["tasks"], [second])
        self.assertEqual(task.read_state()["priority"], second["id"])

    def test_task_text_is_literal_and_markup_escaped(self):
        text = '<b>Review & plan</b> $(touch /tmp/never-run)'
        task.add_task(text)
        self.assertEqual(task.read_state()["tasks"][0]["text"], text)
        self.assertIn("&lt;b&gt;Review &amp; plan&lt;/b&gt;", task.render()["text"])
        self.run.assert_called_once_with(["pkill", "-RTMIN+8", "-x", "waybar"], check=False)

    def test_duplicates_and_long_text(self):
        task.add_task("x" * 400)
        task.add_task("x" * 400)
        self.assertEqual(len(task.read_state()["tasks"]), 1)
        self.assertEqual(len(task.read_state()["tasks"][0]["text"]), 300)

    def test_cancel_input_does_not_create_a_task(self):
        self.run.return_value = subprocess.CompletedProcess([], 1, stdout="", stderr="")
        self.assertIsNone(task.prompt_text("New task"))
        self.assertEqual(task.read_state()["tasks"], [])

    def test_task_list_allows_typed_custom_entry(self):
        with patch.object(task, "menu", side_effect=[(-1, "A typed task"), None]):
            task.open_list()
        self.assertEqual(task.read_state()["tasks"][0]["text"], "A typed task")

    def test_add_row_opens_text_input_and_returns_to_list(self):
        with patch.object(task, "menu", side_effect=[(0, "＋ Add task"), None]), \
             patch.object(task, "prompt_text", return_value="New item"):
            task.open_list()
        self.assertEqual(task.read_state()["tasks"][0]["text"], "New item")

    def test_task_selection_exposes_actions(self):
        task.add_task("Task")
        with patch.object(task, "menu", side_effect=[(1, "★ Task"), (1, "Mark done"), None]):
            task.open_list()
        self.assertTrue(task.read_state()["tasks"][0]["done"])
        self.assertIsNone(task.read_state()["priority"])

    def test_invalid_json_is_not_overwritten(self):
        target = task.state_file()
        target.parent.mkdir(parents=True)
        target.write_text("broken task data")
        with self.assertRaises(ValueError):
            task.add_task("New item")
        self.assertEqual(target.read_text(), "broken task data")


if __name__ == "__main__":
    unittest.main()
