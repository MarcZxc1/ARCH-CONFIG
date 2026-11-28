#!/usr/bin/python3
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
import vault_tasks as vault
import priority_task as store

BOARD = """---
title: Personal focus
waybar_focus: vault:wb-first
---
# Personal work
Prose outside the task section must survive.
<!-- waybar-tasks:start -->

- [ ] First 📅 2026-11-06 ^wb-first
  Multi-line details
  [[Example|Source]]

- [ ] Second ^wb-second

<!-- waybar-tasks:end -->
## Source record
Keep this text intact.
"""


class VaultTasksTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        planning = self.root / "01 Thesis HQ/Planning"
        planning.mkdir(parents=True)
        (self.root / ".agents/runtime").mkdir(parents=True)
        self.board = planning / "Focus.md"
        self.board.write_text(BOARD)
        self.snapshot = planning / "Jira.json"
        self.snapshot.write_text(json.dumps({"fetched_at": "2026-11-05", "issues": [
            {"key": "TASK-1", "summary": "Current task", "status": "In Progress", "status_category": "In Progress",
             "priority": "Medium", "due_date": "2026-11-01", "updated": "2026-11-02", "url": "https://example.atlassian.net/browse/TASK-1"},
            {"key": "TASK-2", "summary": "Closed task", "status": "Done", "status_category": "Done",
             "priority": "Medium", "due_date": None, "updated": "2026-11-02", "url": "https://example.atlassian.net/browse/TASK-2"}]}))
        self.config_path = self.root / "config.json"
        self.config_path.write_text(json.dumps({"vault_root": str(self.root), "board": "01 Thesis HQ/Planning/Focus.md",
                                               "jira_snapshot": "01 Thesis HQ/Planning/Jira.json"}))
        environment = patch.dict(os.environ, {"WAYBAR_VAULT_CONFIG": str(self.config_path), "XDG_STATE_HOME": str(self.root / "state")})
        environment.start()
        self.addCleanup(environment.stop)
        notify = patch.object(store, "notify_bar")
        notify.start()
        self.addCleanup(notify.stop)

    def test_combined_state_keeps_existing_sqlite_data_and_jira_snapshot(self):
        store.add_task("Local task")
        state = store.read_state()
        self.assertEqual(len(state["tasks"]), 5)
        self.assertEqual(state["priority"], "vault:wb-first")
        self.assertEqual(next(t for t in state["tasks"] if t["id"] == "jira:TASK-1")["due_date"], "2026-11-01")
        self.assertTrue(next(t for t in state["tasks"] if t["id"] == "jira:TASK-2")["done"])
        self.assertIn("Vault · First", store.render()["text"])

    def test_checkbox_edit_and_archive_preserve_prose_and_recovery(self):
        store.change_task("vault:wb-first", "complete")
        self.assertIn("- [x] First", self.board.read_text())
        self.assertIsNone(vault.read_state()["priority"])
        store.change_task("vault:wb-first", "reopen")
        store.change_task("vault:wb-first", "edit", "Revised", description="New\nTwo paragraphs.", due_date=None, due_time=None)
        first = vault.read_state()["tasks"][0]
        self.assertEqual(first["description"], "New\nTwo paragraphs.")
        self.assertIsNone(first["due_date"])
        store.change_task("vault:wb-first", "delete")
        self.assertIn("- [-] Revised ^wb-first", self.board.read_text())
        self.assertNotIn("vault:wb-first", [t["id"] for t in vault.read_state()["tasks"]])
        self.assertIn("Prose outside the task section must survive.", self.board.read_text())
        self.assertIn("Keep this text intact.", self.board.read_text())
        backups = list((self.root / "state/waybar/vault-recovery").glob("*.md"))
        self.assertGreaterEqual(len(backups), 4)
        self.assertTrue(all(p.stat().st_mode & 0o777 == 0o600 for p in backups))
        self.assertFalse((self.root / ".agents/runtime/write.lock").exists())

    def test_external_note_edits_are_visible_without_import(self):
        self.board.write_text(BOARD.replace("First", "Changed in Obsidian"))
        self.assertEqual(vault.read_state()["tasks"][0]["text"], "Changed in Obsidian")
        vault.add_task("New task", description="A\n\nB", due_date="2026-11-09", due_time="15:00")
        last = vault.read_state()["tasks"][2]
        self.assertEqual(last["description"], "A\n\nB")
        self.assertEqual((last["due_date"], last["due_time"]), ("2026-11-09", "15:00"))

    def test_star_selects_jira_without_changing_remote_snapshot(self):
        original = self.snapshot.read_bytes()
        store.change_task("jira:TASK-1", "priority")
        self.assertEqual(store.read_state()["priority"], "jira:TASK-1")
        with self.assertRaises(ValueError):
            store.change_task("jira:TASK-1", "complete")
        self.assertEqual(self.snapshot.read_bytes(), original)
        with self.assertRaises(ValueError):
            store.change_task("jira:TASK-2", "priority")

    def test_foreign_writer_lock_blocks_save_without_override(self):
        lock = self.root / ".agents/runtime/write.lock"
        lock.write_text('{"session_id":"other"}')
        with self.assertRaisesRegex(ValueError, "another writer"):
            vault.change_task("vault:wb-first", "complete")
        self.assertEqual(lock.read_text(), '{"session_id":"other"}')
        self.assertEqual(self.board.read_text(), BOARD)

    def test_missing_or_invalid_vault_fails_visibly_and_keeps_local_tasks(self):
        store.add_task("Local survives")
        self.board.write_text(BOARD.replace("^wb-first", "^wb-second"))
        state = store.read_state()
        self.assertIn("Duplicate", state["vault_error"])
        self.assertEqual(len(state["tasks"]), 1)
        self.assertIn("Vault unavailable", store.render()["tooltip"])
        with self.assertRaises(ValueError):
            vault.add_task("Must not overwrite malformed note")

    def test_path_traversal_and_symlink_are_rejected(self):
        data = json.loads(self.config_path.read_text())
        for value in ("00 Inbox/private.md", "01 Thesis HQ/Planning/../../../secret.md"):
            self.config_path.write_text(json.dumps({**data, "board": value}))
            with self.assertRaises(ValueError):
                vault.config()
        self.config_path.write_text(json.dumps(data))
        self.board.rename(self.board.with_suffix(".original"))
        self.board.symlink_to(self.board.with_suffix(".original"))
        with self.assertRaises(ValueError):
            vault.config()

    def test_local_priority_switch_clears_vault_star_and_markup_is_escaped(self):
        store.add_task("Local <b>priority</b>")
        local = next(t for t in store.read_state()["tasks"] if not t.get("origin"))
        store.change_task(local["id"], "priority")
        self.assertIsNone(vault.read_state()["priority"])
        self.assertEqual(store.read_state()["priority"], local["id"])
        self.assertIn("&lt;b&gt;", store.render()["text"])

    def test_intervening_editor_save_is_preserved(self):
        original_chmod = vault.os.chmod
        def external_save(path, mode):
            original_chmod(path, mode)
            self.board.write_text(BOARD.replace("First", "External editor change"))
        with patch.object(vault.os, "chmod", side_effect=external_save):
            with self.assertRaisesRegex(ValueError, "changed while saving"):
                vault.change_task("vault:wb-first", "complete")
        self.assertIn("- [ ] External editor change", self.board.read_text())
        self.assertFalse((self.root / ".agents/runtime/write.lock").exists())

    def test_source_uri_keeps_unicode_spaces_and_heading(self):
        from urllib.parse import parse_qs, urlparse
        uri = vault.note_uri(vault.config(), "01 Thesis HQ/Planning/Focus.md#A heading")
        params = parse_qs(urlparse(uri).query)
        self.assertEqual(params["file"], ["01 Thesis HQ/Planning/Focus#A heading"])
        self.assertEqual(params["vault"], [self.root.name])

    def test_gtk_vault_entry_checkbox_and_readonly_jira(self):
        import gi
        gi.require_version("Gtk", "3.0")
        from gi.repository import Gtk
        if not Gtk.init_check()[0]:
            self.skipTest("GTK display unavailable")
        spec = importlib.util.spec_from_file_location("vault_checklist_test", SCRIPTS / "checklist_window.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        app = module.Checklist(application_id="local.marc.Checklist.VaultTests")
        app.register(None)
        app.build_window()
        self.addCleanup(app.window.destroy)
        self.assertEqual(app.scope.get_active_id(), "vault")
        app.entry.set_text("Task entered through GTK")
        app.entry.emit("activate")
        self.assertIn("Task entered through GTK", self.board.read_text())
        checkbox = app.rows.get_children()[0].get_children()[0].get_children()[0]
        checkbox.set_active(True)
        self.assertIn("- [x] First", self.board.read_text())
        app.scope.set_active_id("jira")
        row = app.rows.get_children()[0].get_children()[0]
        self.assertFalse(row.get_children()[0].get_sensitive())
        self.assertFalse(row.get_children()[-1].get_sensitive())
        app.show_done.set_active(True)
        self.assertEqual(len(app.rows.get_children()), 2)


if __name__ == "__main__":
    unittest.main()
