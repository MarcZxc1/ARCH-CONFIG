#!/usr/bin/python3
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).parents[1] / "scripts/calendar_popup.py"
spec = importlib.util.spec_from_file_location("calendar_popup", SCRIPT)
popup = importlib.util.module_from_spec(spec)
spec.loader.exec_module(popup)
WINDOW = {"class": popup.APP_CLASS_PREFIX + "Default", "address": "0x1234",
          "workspace": {"name": "special:calendar_popup"}}


class CalendarPopupTests(unittest.TestCase):
    def test_only_calendar_app_windows_match(self):
        self.assertTrue(popup.is_calendar(WINDOW))
        self.assertFalse(popup.is_calendar({"class": "brave-origin-nightly", "title": "Google Calendar"}))
        self.assertTrue(popup.is_calendar({"initialClass": WINDOW["class"]}))

    def test_visible_popup_hides_without_launching_browser(self):
        with patch.object(popup, "visible", return_value=True), \
             patch.object(popup, "dispatch") as dispatch, \
             patch.object(popup.subprocess, "Popen") as launch:
            popup.toggle()
        dispatch.assert_called_once_with('hl.dsp.workspace.toggle_special("calendar_popup")')
        launch.assert_not_called()

    def test_hidden_existing_window_is_reused(self):
        with patch.object(popup, "visible", return_value=False), \
             patch.object(popup, "find_calendar", return_value=WINDOW), \
             patch.object(popup, "show") as show, \
             patch.object(popup.subprocess, "Popen") as launch:
            popup.toggle()
        show.assert_called_once_with(WINDOW)
        launch.assert_not_called()

    def test_first_launch_opens_app_mode_and_waits_for_window(self):
        with patch.object(popup, "visible", return_value=False), \
             patch.object(popup, "find_calendar", side_effect=[None, WINDOW]), \
             patch.object(popup, "show") as show, \
             patch.object(popup.subprocess, "Popen") as launch:
            popup.toggle()
        self.assertIn("--app=" + popup.URL, launch.call_args.args[0])
        self.assertNotIn("LD_PRELOAD", launch.call_args.kwargs["env"])
        show.assert_called_once_with(WINDOW)

    def test_existing_calendar_is_moved_without_switching_normal_workspace(self):
        window = {**WINDOW, "workspace": {"name": "2"}}
        with patch.object(popup, "visible", return_value=False), patch.object(popup, "dispatch") as dispatch:
            popup.show(window)
        self.assertIn('follow = false', dispatch.call_args_list[0].args[0])
        self.assertIn('special:calendar_popup', dispatch.call_args_list[0].args[0])
        self.assertIn('toggle_special', dispatch.call_args_list[1].args[0])


if __name__ == "__main__":
    unittest.main()
