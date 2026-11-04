#!/usr/bin/env bash
# Keep dependencies and restore instructions in one place.
set -euo pipefail
exec "${XDG_CONFIG_HOME:-$HOME/.config}/dotfiles/bootstrap.sh" "$@"
