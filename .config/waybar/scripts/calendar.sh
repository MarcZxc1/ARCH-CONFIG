#!/usr/bin/env sh
# Keep Waybar's compatibility preload out of the browser and launch it in its
# own application scope so a bar restart cannot terminate a new browser session.
unset LD_PRELOAD
if command -v uwsm >/dev/null 2>&1 && [ -n "${WAYLAND_DISPLAY:-}" ]; then
    exec uwsm app -- xdg-open 'https://calendar.google.com/calendar/u/0/r'
fi
exec xdg-open 'https://calendar.google.com/calendar/u/0/r'
