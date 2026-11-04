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
The priority task is private local state in
`${XDG_STATE_HOME:-~/.local/state}/waybar/priority-task.txt`.
Click the task to edit it or right click to clear it. Click the clock to open
the live Google Calendar website in your default browser.
