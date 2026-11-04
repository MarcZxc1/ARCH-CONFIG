#!/usr/bin/env sh
# The popup reuses the existing Brave profile and its Google sign-in.
unset LD_PRELOAD
exec /usr/bin/python3 "${XDG_CONFIG_HOME:-$HOME/.config}/waybar/scripts/calendar_popup.py"
