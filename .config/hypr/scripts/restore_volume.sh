#!/usr/bin/env bash
set -euo pipefail

# Restore the desktop playback chain to 100% after restarts or profile changes.
wpctl set-volume -l 1.0 @DEFAULT_AUDIO_SINK@ 100%
wpctl set-mute @DEFAULT_AUDIO_SINK@ 0

for sink_input in $(pactl list short sink-inputs 2>/dev/null | awk '{print $1}'); do
	pactl set-sink-input-volume "$sink_input" 100% >/dev/null 2>&1 || true
	pactl set-sink-input-mute "$sink_input" 0 >/dev/null 2>&1 || true
done

amixer -q set Master 100% unmute 2>/dev/null || true
amixer -q set Speaker 100% unmute 2>/dev/null || true
