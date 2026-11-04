# Waybar runtime and compatibility fix

The active `waybar.service` uses the packaged `/usr/bin/waybar` (currently
0.15.0). Its user service override preloads `hyprland_compat.so` to translate
legacy workspace-click dispatchers into Hyprland's Lua dispatchers.
The `~/.local/bin/waybar` wrapper applies the same fix for terminal launches.

Build the compatibility library from tracked source after restoring:

```sh
cc -shared -fPIC -O2 -o ~/.config/waybar/hyprland_compat.so \
    ~/.config/waybar/hyprland_compat.c -ldl
```

`~/.config/dotfiles/bootstrap.sh --apply` performs this build. The `.so` and
the historical `local/` build are excluded from Git. After a package upgrade,
verify workspace clicks before removing the preload workaround.

`config` is the canonical bar config; `config.json` links to it.
All tray applets are inside the native `group/tray-drawer`. The single grid
icon is always shown; clicking it opens or closes the applets to its left.
The drawer has no animation and uses no helper script or background process.

The checklist is private local SQLite storage in
`${XDG_STATE_HOME:-~/.local/state}/waybar/priority-tasks.sqlite3`.
Click the task module to open its GTK checkbox window. Add a short title and
optional multiline description, tick or untick checkboxes, and use the star,
edit, and delete buttons. Long descriptions expand within the checklist;
Waybar displays only the title. The editor includes title, description, date,
and time together.
Optional date/time fields and a calendar picker set due dates in Manila time.
Pending overdue tasks are marked red; dates and times can be edited or cleared.
The module refreshes once per minute to keep time-based labels up to date.
Previous JSON/text storage is imported once and left intact as a backup.
The launcher uses a UWSM application scope. Click the clock to toggle the live
Google Calendar app-mode popup using your existing Brave profile. Its special
workspace is `calendar_popup`; subsequent clicks reuse the same window.
