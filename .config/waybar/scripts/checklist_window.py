#!/usr/bin/python3
"""Small GTK checklist window for the Waybar task module."""
import html
import sqlite3
import sys
import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gio, Gtk, Pango
import priority_task as store


class Checklist(Gtk.Application):
    def __init__(self, application_id="local.marc.Checklist"):
        super().__init__(application_id=application_id, flags=Gio.ApplicationFlags.FLAGS_NONE)
        self.window = None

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
        add_row = Gtk.Box(spacing=8)
        self.entry = Gtk.Entry(placeholder_text="Type a task and press Enter…", hexpand=True)
        self.entry.set_max_length(300)
        self.entry.connect("activate", self.add_task)
        add_button = Gtk.Button(label="Add")
        add_button.connect("clicked", self.add_task)
        add_row.pack_start(self.entry, True, True, 0)
        add_row.pack_start(add_button, False, False, 0)
        box.pack_start(add_row, False, False, 0)
        self.error = Gtk.Label(xalign=0, wrap=True)
        self.error.set_no_show_all(True)
        box.pack_start(self.error, False, False, 0)
        scroll = Gtk.ScrolledWindow(hexpand=True, vexpand=True)
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.rows = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        scroll.add(self.rows)
        box.pack_start(scroll, True, True, 0)
        hint = Gtk.Label(label="Tick a box to complete a task. ★ marks your priority.", xalign=0)
        hint.get_style_context().add_class("dim-label")
        box.pack_start(hint, False, False, 0)

    def save(self, callback, *args):
        try:
            callback(*args)
        except (OSError, ValueError, sqlite3.Error) as error:
            print(f"Checklist: {error}", file=sys.stderr)
            self.error.set_text("The change could not be saved. Please try again.")
            self.error.show()
            return False
        self.error.hide()
        self.refresh()
        return True

    def add_task(self, widget):
        text = store.clean_text(self.entry.get_text())
        if text and self.save(store.add_task, text):
            self.entry.set_text("")
        self.entry.grab_focus()

    def refresh(self):
        state = store.read_state()
        done = sum(item["done"] for item in state["tasks"])
        self.header.set_subtitle(f"{done} of {len(state['tasks'])} complete")
        for child in self.rows.get_children():
            child.destroy()
        if not state["tasks"]:
            empty = Gtk.Label(label="Your checklist is empty. Add your first task above.", wrap=True)
            empty.get_style_context().add_class("dim-label")
            self.rows.pack_start(empty, False, False, 12)
        for item in store.ordered_tasks(state):
            self.add_task_row(item, state["priority"])
        self.rows.show_all()

    def add_task_row(self, item, priority):
        row = Gtk.Box(spacing=6)
        check = Gtk.CheckButton(hexpand=True)
        check.set_active(item["done"])
        label = Gtk.Label(xalign=0, wrap=True, max_width_chars=36)
        label.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        if item["done"]:
            label.set_markup("<s>" + html.escape(item["text"]) + "</s>")
            label.get_style_context().add_class("dim-label")
        else:
            label.set_text(item["text"])
        check.add(label)
        check.connect("toggled", lambda button: self.save(store.change_task, item["id"],
                                                          "complete" if button.get_active() else "reopen"))
        row.pack_start(check, True, True, 0)
        star = Gtk.Button(label="★" if item["id"] == priority else "☆")
        star.set_tooltip_text("Clear priority" if item["id"] == priority else "Make priority")
        star.set_sensitive(not item["done"])
        star.connect("clicked", lambda button: self.save(store.clear_priority) if item["id"] == priority
                     else self.save(store.change_task, item["id"], "priority"))
        row.pack_start(star, False, False, 0)
        edit = Gtk.Button.new_from_icon_name("document-edit-symbolic", Gtk.IconSize.BUTTON)
        edit.set_tooltip_text("Edit task")
        edit.connect("clicked", lambda button: self.edit_task(item))
        row.pack_start(edit, False, False, 0)
        delete = Gtk.Button.new_from_icon_name("user-trash-symbolic", Gtk.IconSize.BUTTON)
        delete.set_tooltip_text("Delete task")
        delete.connect("clicked", lambda button: self.save(store.change_task, item["id"], "delete"))
        row.pack_start(delete, False, False, 0)
        self.rows.pack_start(row, False, False, 0)

    def edit_task(self, item):
        dialog = Gtk.Dialog(title="Edit task", transient_for=self.window, modal=True)
        dialog.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Save", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        entry = Gtk.Entry(text=item["text"], activates_default=True, max_length=300, width_chars=40)
        entry.set_margin_top(12)
        entry.set_margin_bottom(12)
        entry.set_margin_start(12)
        entry.set_margin_end(12)
        entry.connect("changed", lambda widget: dialog.set_response_sensitive(Gtk.ResponseType.OK, bool(store.clean_text(widget.get_text()))))
        dialog.get_content_area().add(entry)
        dialog.show_all()
        entry.grab_focus()
        if dialog.run() == Gtk.ResponseType.OK:
            self.save(store.change_task, item["id"], "edit", entry.get_text())
        dialog.destroy()


def open_checklist():
    Checklist().run([])


if __name__ == "__main__":
    open_checklist()
