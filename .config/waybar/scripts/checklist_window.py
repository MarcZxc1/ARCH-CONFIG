#!/usr/bin/python3
"""Small GTK checklist window for the Waybar task module."""
import html
import sqlite3
import sys
import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gio, GLib, Gtk, Pango
import priority_task as store
import vault_tasks


class DescriptionEditor(Gtk.ScrolledWindow):
    def __init__(self, text="", editable=True):
        super().__init__()
        self.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.set_min_content_height(76 if editable else 48)
        self.set_max_content_height(120)
        self.set_propagate_natural_height(True)
        self.view = Gtk.TextView(wrap_mode=Pango.WrapMode.WORD_CHAR, editable=editable,
                                 cursor_visible=editable, accepts_tab=False)
        self.view.set_left_margin(6)
        self.view.set_right_margin(6)
        self.view.set_top_margin(6)
        self.view.set_bottom_margin(6)
        self.buffer = self.view.get_buffer()
        self.buffer.set_text(text)
        self.add(self.view)

    def get_text(self):
        return self.buffer.get_text(self.buffer.get_start_iter(), self.buffer.get_end_iter(), True)

    def clear(self):
        self.buffer.set_text("")


class DueFields(Gtk.Box):
    def __init__(self, due_date=None, due_time=None):
        super().__init__(spacing=8)
        self.pack_start(Gtk.Label(label="Due:", xalign=0), False, False, 0)
        self.day = Gtk.Entry(placeholder_text="YYYY-MM-DD", width_chars=11, max_length=10)
        self.day.set_size_request(145, -1)
        self.day.set_text(due_date or "")
        self.day.set_icon_from_icon_name(Gtk.EntryIconPosition.SECONDARY, "x-office-calendar-symbolic")
        self.day.set_tooltip_text("Optional due date. Type it or click the calendar icon.")
        self.day.connect("icon-press", self.pick_date)
        self.pack_start(self.day, False, False, 0)
        self.clock = Gtk.Entry(placeholder_text="HH:MM", width_chars=6, max_length=5)
        self.clock.set_text(due_time or "")
        self.clock.set_tooltip_text("Optional 24-hour time, in Manila time.")
        self.pack_start(self.clock, False, False, 0)
        clear = Gtk.Button.new_from_icon_name("edit-clear-symbolic", Gtk.IconSize.BUTTON)
        clear.set_tooltip_text("Remove date and time")
        clear.connect("clicked", lambda button: self.clear())
        self.pack_start(clear, False, False, 0)

    def clear(self):
        self.day.set_text("")
        self.clock.set_text("")

    def get_due(self):
        return store.normalize_due(self.day.get_text(), self.clock.get_text())

    def pick_date(self, entry, position, event):
        popover = Gtk.Popover.new(self.day)
        popover.connect("closed", lambda widget: widget.destroy())
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        calendar = Gtk.Calendar()
        try:
            day, unused = store.normalize_due(self.day.get_text())
            day = store.date.fromisoformat(day) if day else store.local_now().date()
        except ValueError:
            day = store.local_now().date()
        calendar.select_month(day.month - 1, day.year)
        calendar.select_day(day.day)
        box.pack_start(calendar, True, True, 0)
        use_date = Gtk.Button(label="Use selected date")
        def selected(widget):
            year, month, day = calendar.get_date()
            self.day.set_text(store.date(year, month + 1, day).isoformat())
            popover.popdown()
        use_date.connect("clicked", selected)
        calendar.connect("day-selected-double-click", selected)
        box.pack_start(use_date, False, False, 0)
        popover.add(box)
        popover.show_all()
        popover.popup()


class Checklist(Gtk.Application):
    def __init__(self, application_id="local.marc.Checklist"):
        super().__init__(application_id=application_id, flags=Gio.ApplicationFlags.FLAGS_NONE)
        self.window = None
        self.expanded_details = set()
        self.vault_enabled = vault_tasks.config_path().exists()

    def do_activate(self):
        if self.window is None:
            self.build_window()
        self.refresh()
        self.window.show_all()
        self.window.present()
        self.entry.grab_focus()

    def build_window(self):
        self.window = Gtk.ApplicationWindow(application=self, title="Checklist")
        self.window.set_default_size(520, 460)
        self.window.set_position(Gtk.WindowPosition.CENTER)
        header = Gtk.HeaderBar(title="Checklist", show_close_button=True)
        self.window.set_titlebar(header)
        self.header = header
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        for side in ("top", "bottom", "start", "end"):
            getattr(box, "set_margin_" + side)(12)
        self.window.add(box)
        if self.vault_enabled:
            controls = Gtk.Box(spacing=8)
            self.scope = Gtk.ComboBoxText()
            for key, label in (("all", "All tasks"), ("vault", "Vault + Jira"), ("jira", "Jira tickets"), ("local", "Local checklist")):
                self.scope.append(key, label)
            self.scope.set_active_id("vault")
            self.scope.connect("changed", lambda widget: self.refresh())
            controls.pack_start(self.scope, False, False, 0)
            self.show_done = Gtk.CheckButton(label="Show completed")
            self.show_done.connect("toggled", lambda widget: self.refresh())
            controls.pack_start(self.show_done, False, False, 0)
            open_note = Gtk.Button(label="Open focus note")
            open_note.connect("clicked", lambda widget: self.open_board())
            controls.pack_end(open_note, False, False, 0)
            box.pack_start(controls, False, False, 0)
            self.snapshot_label = Gtk.Label(xalign=0, wrap=True)
            self.snapshot_label.get_style_context().add_class("dim-label")
            box.pack_start(self.snapshot_label, False, False, 0)
        add_row = Gtk.Box(spacing=8)
        add_row.pack_start(Gtk.Label(label="Title:"), False, False, 0)
        self.entry = Gtk.Entry(placeholder_text="Short task title…", hexpand=True)
        self.entry.set_max_length(300)
        self.entry.connect("activate", self.add_task)
        add_button = Gtk.Button(label="Add")
        add_button.connect("clicked", self.add_task)
        add_row.pack_start(self.entry, True, True, 0)
        add_row.pack_start(add_button, False, False, 0)
        box.pack_start(add_row, False, False, 0)
        if self.vault_enabled:
            self.add_target = Gtk.ComboBoxText()
            self.add_target.append("vault", "Save new tasks to vault")
            self.add_target.append("local", "Save new tasks to local checklist")
            self.add_target.set_active_id("vault")
            box.pack_start(self.add_target, False, False, 0)
        self.description = DescriptionEditor()
        self.description_toggle = Gtk.Expander(label="Description (optional)")
        self.description_toggle.add(self.description)
        box.pack_start(self.description_toggle, False, False, 0)
        self.due_fields = DueFields()
        self.due_fields.day.connect("activate", self.add_task)
        self.due_fields.clock.connect("activate", self.add_task)
        box.pack_start(self.due_fields, False, False, 0)
        self.error = Gtk.Label(xalign=0, wrap=True)
        self.error.set_no_show_all(True)
        box.pack_start(self.error, False, False, 0)
        scroll = Gtk.ScrolledWindow(hexpand=True, vexpand=True)
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.rows = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        scroll.add(self.rows)
        box.pack_start(scroll, True, True, 0)
        hint = Gtk.Label(label="★ marks your focus. Jira status opens in Jira; vault checkboxes track personal work." if self.vault_enabled else "★ marks priority. Dates and times use Manila time.", xalign=0, wrap=True)
        hint.get_style_context().add_class("dim-label")
        box.pack_start(hint, False, False, 0)
        self.refresh_timer = GLib.timeout_add_seconds(10 if self.vault_enabled else 60, self.refresh_due)
        self.window.connect("destroy", lambda window: GLib.source_remove(self.refresh_timer))

    def refresh_due(self):
        if self.window.is_visible():
            self.refresh()
        return True

    def save(self, callback, *args, **kwargs):
        try:
            callback(*args, **kwargs)
        except (OSError, ValueError, sqlite3.Error) as error:
            print(f"Checklist: {error}", file=sys.stderr)
            self.error.set_text(str(error) if isinstance(error, ValueError) else "The change could not be saved. Please try again.")
            self.error.show()
            return False
        self.error.hide()
        self.refresh()
        return True

    def add_task(self, widget):
        text = store.clean_text(self.entry.get_text())
        try:
            due_date, due_time = self.due_fields.get_due()
        except ValueError as error:
            self.error.set_text(str(error))
            self.error.show()
            return
        callback = vault_tasks.add_task if self.vault_enabled and self.add_target.get_active_id() == "vault" else store.add_task
        if text and self.save(callback, text, due_date=due_date, due_time=due_time,
                              description=self.description.get_text()):
            self.entry.set_text("")
            self.due_fields.clear()
            self.description.clear()
            self.description_toggle.set_expanded(False)
            store.notify_bar()
        self.entry.grab_focus()

    def refresh(self):
        state = store.read_state()
        self.expanded_details.intersection_update(item["id"] for item in state["tasks"])
        done = sum(item["done"] for item in state["tasks"])
        self.header.set_subtitle(f"{len(state['tasks']) - done} open · {done} completed")
        if self.vault_enabled:
            message = "Vault unavailable: " + state["vault_error"] if "vault_error" in state else "Jira snapshot: " + state.get("vault", {}).get("jira_fetched_at", "unavailable") + " · read-only Jira status"
            self.snapshot_label.set_text(message)
        for child in self.rows.get_children():
            child.destroy()
        if not state["tasks"]:
            empty = Gtk.Label(label="Your checklist is empty. Add your first task above.", wrap=True)
            empty.get_style_context().add_class("dim-label")
            self.rows.pack_start(empty, False, False, 12)
        visible = []
        for item in store.ordered_tasks(state):
            if self.vault_enabled:
                scope = self.scope.get_active_id()
                if scope == "vault" and not item.get("origin") or scope == "local" and item.get("origin") or scope == "jira" and item.get("origin") != "jira":
                    continue
                if item["done"] and not self.show_done.get_active():
                    continue
            visible.append(item)
            self.add_task_row(item, state["priority"])
        if state["tasks"] and not visible:
            self.rows.pack_start(Gtk.Label(label="No tasks in this view. Enable Show completed or choose another view.", wrap=True), False, False, 12)
        self.rows.show_all()

    def add_task_row(self, item, priority):
        row = Gtk.Box(spacing=6)
        check = Gtk.CheckButton(hexpand=True)
        check.set_active(item["done"])
        check.set_sensitive(not item.get("readonly"))
        if item.get("readonly"):
            check.set_tooltip_text("Jira snapshot. Use Open Jira to change the ticket status.")
        label = Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END, max_width_chars=36)
        label.set_tooltip_text(item["text"])
        if item["done"]:
            label.set_markup("<s>" + html.escape(item["text"]) + "</s>")
            label.get_style_context().add_class("dim-label")
        else:
            label.set_text(item["text"])
        content = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        content.pack_start(label, False, False, 0)
        if item.get("due_date"):
            due = Gtk.Label(xalign=0, wrap=True)
            text = store.due_label(item)
            if store.is_overdue(item):
                due.set_markup('<span size="small" foreground="#e05a6a">' + html.escape(text) + '</span>')
            else:
                due.set_markup('<span size="small">' + html.escape(text) + '</span>')
                due.get_style_context().add_class("dim-label")
            content.pack_start(due, False, False, 0)
        check.add(content)
        check.connect("toggled", lambda button: self.save(store.change_task, item["id"],
                                                          "complete" if button.get_active() else "reopen"))
        row.pack_start(check, True, True, 0)
        star = Gtk.Button(label="★" if item["id"] == priority else "☆")
        star.set_tooltip_text("Clear priority" if item["id"] == priority else "Make priority")
        star.set_sensitive(not item["done"])
        star.connect("clicked", lambda button: self.save(store.clear_priority) if item["id"] == priority
                     else self.save(store.change_task, item["id"], "priority"))
        row.pack_start(star, False, False, 0)
        if item.get("source_url"):
            source = Gtk.Button(label="Jira ↗" if item.get("origin") == "jira" else "Note ↗")
            source.set_tooltip_text("Open the source ticket" if item.get("origin") == "jira" else "Open this task in Obsidian")
            source.connect("clicked", lambda button: self.open_uri(item["source_url"]))
            row.pack_start(source, False, False, 0)
        if item.get("reference_url"):
            reference = Gtk.Button(label="Brief ↗")
            reference.set_tooltip_text("Open the linked vault reference")
            reference.connect("clicked", lambda button: self.open_uri(item["reference_url"]))
            row.pack_start(reference, False, False, 0)
        edit = Gtk.Button.new_from_icon_name("document-edit-symbolic", Gtk.IconSize.BUTTON)
        edit.set_tooltip_text("Edit task")
        edit.set_sensitive(not item.get("readonly"))
        edit.connect("clicked", lambda button: self.edit_task(item))
        row.pack_start(edit, False, False, 0)
        delete = Gtk.Button.new_from_icon_name("user-trash-symbolic", Gtk.IconSize.BUTTON)
        delete.set_tooltip_text("Archive personal task" if item.get("origin") == "vault" else "Delete task")
        delete.set_sensitive(not item.get("readonly"))
        delete.connect("clicked", lambda button: self.save(store.change_task, item["id"], "delete"))
        row.pack_start(delete, False, False, 0)
        container = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        container.pack_start(row, False, False, 0)
        if item.get("description"):
            details = Gtk.Expander(label="Description")
            details.set_margin_start(24)
            details.add(DescriptionEditor(item["description"], editable=False))
            details.set_expanded(item["id"] in self.expanded_details)
            def expanded(widget, prop):
                if widget.get_expanded():
                    self.expanded_details.add(item["id"])
                else:
                    self.expanded_details.discard(item["id"])
            details.connect("notify::expanded", expanded)
            container.pack_start(details, False, False, 0)
        self.rows.pack_start(container, False, False, 0)

    def open_uri(self, uri):
        try:
            Gio.AppInfo.launch_default_for_uri(uri, None)
        except GLib.Error as error:
            self.error.set_text("Could not open the source: " + str(error))
            self.error.show()

    def open_board(self):
        try:
            self.open_uri(vault_tasks.read_state()["board_url"])
        except (OSError, ValueError, KeyError) as error:
            self.error.set_text(str(error))
            self.error.show()

    def edit_task(self, item):
        dialog = Gtk.Dialog(title="Edit task", transient_for=self.window, modal=True)
        dialog.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Save", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        entry = Gtk.Entry(text=item["text"], activates_default=True, max_length=300, width_chars=40)
        entry.set_placeholder_text("Task title")
        entry.set_margin_top(12)
        entry.set_margin_bottom(12)
        entry.set_margin_start(12)
        entry.set_margin_end(12)
        entry.connect("changed", lambda widget: dialog.set_response_sensitive(Gtk.ResponseType.OK, bool(store.clean_text(widget.get_text()))))
        dialog.get_content_area().add(entry)
        description_label = Gtk.Label(label="Description (optional)", xalign=0)
        description_label.set_margin_start(12)
        dialog.get_content_area().add(description_label)
        description = DescriptionEditor(item.get("description", ""))
        description.set_margin_start(12)
        description.set_margin_end(12)
        description.set_margin_bottom(12)
        dialog.get_content_area().add(description)
        fields = DueFields(item.get("due_date"), item.get("due_time"))
        fields.day.set_activates_default(True)
        fields.clock.set_activates_default(True)
        fields.set_margin_start(12)
        fields.set_margin_end(12)
        fields.set_margin_bottom(12)
        dialog.get_content_area().add(fields)
        error_label = Gtk.Label(xalign=0, wrap=True)
        error_label.set_margin_start(12)
        error_label.set_margin_end(12)
        dialog.get_content_area().add(error_label)
        dialog.show_all()
        entry.grab_focus()
        while dialog.run() == Gtk.ResponseType.OK:
            try:
                due_date, due_time = fields.get_due()
            except ValueError as error:
                error_label.set_text(str(error))
                continue
            if self.save(store.change_task, item["id"], "edit", entry.get_text(), due_date=due_date, due_time=due_time,
                         description=description.get_text()):
                break
            error_label.set_text("The change could not be saved. Please try again.")
        dialog.destroy()


def open_checklist():
    Checklist().run([])


if __name__ == "__main__":
    open_checklist()
