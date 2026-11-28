#!/usr/bin/env bash
# Compatibility entry point: UWSM and systemd own the graphical session.
set -euo pipefail
systemctl --user start waybar.service mako.service hypridle.service \
    awww-daemon.service polkit-gnome.service udiskie.service
"$(dirname "$0")/restore_volume.sh"
