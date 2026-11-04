#!/usr/bin/python3
"""Toggle the live Google Calendar app window in a Hyprland popup workspace."""
import fcntl
import json
import os
from pathlib import Path
import subprocess
import time

WORKSPACE = "calendar_popup"
URL = "https://calendar.google.com/calendar/u/0/r"
APP_CLASS_PREFIX = "brave-calendar.google.com__calendar_u_0_r-"


def query(name):
    return json.loads(subprocess.check_output(["hyprctl", "-j", name], text=True))


def dispatch(expression):
    result = subprocess.check_output(["hyprctl", "eval", "hl.dispatch(" + expression + ")"], text=True).strip()
    if result and result != "ok":
        raise RuntimeError(result)


def is_calendar(window):
    return any(value.startswith(APP_CLASS_PREFIX) or value == "waybar-google-calendar"
               for value in (window.get("class", ""), window.get("initialClass", "")))


def find_calendar():
    return next((window for window in query("clients") if is_calendar(window)), None)


def visible():
    return any(monitor.get("focused") and monitor.get("specialWorkspace", {}).get("name") == "special:" + WORKSPACE
               for monitor in query("monitors"))


def show(window):
    selector = json.dumps("address:" + window["address"])
    if window.get("workspace", {}).get("name") != "special:" + WORKSPACE:
        dispatch('hl.dsp.window.move({ workspace = "special:' + WORKSPACE + '", follow = false, window = ' + selector + ' })')
    if not visible():
        dispatch('hl.dsp.workspace.toggle_special("' + WORKSPACE + '")')
    dispatch("hl.dsp.focus({ window = " + selector + " })")


def toggle():
    if visible():
        dispatch('hl.dsp.workspace.toggle_special("' + WORKSPACE + '")')
        return
    window = find_calendar()
    if window is None:
        command = ["brave-origin-nightly", "--app=" + URL, "--class=waybar-google-calendar"]
        if os.environ.get("WAYLAND_DISPLAY"):
            command = ["uwsm", "app", "--", *command]
        environment = os.environ.copy()
        environment.pop("LD_PRELOAD", None)
        subprocess.Popen(command, env=environment, start_new_session=True)
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            window = find_calendar()
            if window is not None:
                break
            time.sleep(0.1)
        if window is None:
            raise RuntimeError("Google Calendar did not open; check the browser launch")
    show(window)


def main():
    directory = Path(os.environ.get("XDG_RUNTIME_DIR", "/tmp"))
    with (directory / f"waybar-calendar-{os.getuid()}.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        toggle()


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        subprocess.run(["notify-send", "-a", "Calendar", "Calendar popup", str(error)], check=False)
        raise SystemExit(str(error))
