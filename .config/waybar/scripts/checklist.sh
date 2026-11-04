#!/usr/bin/env sh
unset LD_PRELOAD
script="${XDG_CONFIG_HOME:-$HOME/.config}/waybar/scripts/priority_task.py"
if command -v uwsm >/dev/null 2>&1 && [ -n "${WAYLAND_DISPLAY:-}" ]; then
    exec uwsm app -- /usr/bin/python3 "$script" "${1:-list}"
fi
exec /usr/bin/python3 "$script" "${1:-list}"
