#!/usr/bin/python3
import importlib.util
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
        self.environment = patch.dict(os.environ, {"XDG_STATE_HOME": self.temp.name})
        self.environment.start()
        self.addCleanup(self.environment.stop)
        self.commands = patch.object(task.subprocess, "run")
        self.run = self.commands.start()
        self.addCleanup(self.commands.stop)

    def test_empty_state_stays_clickable(self):
        self.assertEqual(task.render()["class"], "empty")
        self.assertIn("Set priority", task.render()["text"])

    def test_untrusted_text_is_literal_and_markup_is_escaped(self):
        text = '<b>Review & plan</b> $(touch /tmp/never-run)'
        task.write_task(text)
        self.assertEqual(task.read_task(), text)
        self.assertIn("&lt;b&gt;Review &amp; plan&lt;/b&gt;", task.render()["text"])
        self.run.assert_called_once_with(["pkill", "-RTMIN+8", "-x", "waybar"], check=False)
        self.assertEqual(task.state_file().stat().st_mode & 0o777, 0o600)

    def test_clear_and_long_text(self):
        task.write_task("x" * 400)
        self.assertEqual(len(task.read_task()), 300)
        task.write_task("")
        self.assertEqual(task.render()["class"], "empty")

    def test_cancel_edit_keeps_previous_task(self):
        task.write_task("Existing task")
        self.run.return_value = subprocess.CompletedProcess([], 1, stdout="", stderr="")
        task.edit()
        self.assertEqual(task.read_task(), "Existing task")

    def test_edit_save_normalizes_multiline_input(self):
        self.run.return_value = subprocess.CompletedProcess([], 0, stdout="  Read\n chapter 2  ", stderr="")
        task.edit()
        self.assertEqual(task.read_task(), "Read chapter 2")


if __name__ == "__main__":
    unittest.main()
