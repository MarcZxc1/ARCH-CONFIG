#!/usr/bin/env bash
set -euo pipefail
wallpaper="${XDG_CONFIG_HOME:-$HOME/.config}/hypr/new-wallpaper.jpg"
for attempt in {1..30}; do
    if awww query >/dev/null 2>&1; then
        exec awww img --transition-type none "$wallpaper"
    fi
    sleep 0.1
done
echo 'Wallpaper daemon did not become ready' >&2
exit 1
