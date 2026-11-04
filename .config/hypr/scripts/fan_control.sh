#!/usr/bin/env bash
set -euo pipefail
show_feedback() {
    notify-send -a 'Fan Control' "$1" "$2" || rofi -e "$2"
}
command -v rofi >/dev/null || { echo 'rofi is not installed' >&2; exit 1; }
profile=unavailable
for d in /sys/class/platform-profile/*; do
    [[ -r "$d/name" ]] || continue
    if [[ "$(<"$d/name")" == dell-pc ]]; then
        profile=$(<"$d/profile")
        break
    fi
done
rpm=unknown
for d in /sys/class/hwmon/hwmon*; do
    [[ -r "$d/name" ]] || continue
    if [[ "$(<"$d/name")" == dell_smm && -r "$d/fan1_input" ]]; then
        rpm=$(<"$d/fan1_input")
        break
    fi
done
choice=$(printf '%s\n' 'Cool (cooler operation)' 'Balanced (firmware default)' 'Quiet (less noise, reduced performance)' 'Performance (higher power)' | rofi -dmenu -i -p "Dell: $profile / $rpm RPM" -config "$HOME/.config/rofi/config.rasi") || exit 0
case "$choice" in
    'Cool (cooler operation)') target=cool ;;
    'Balanced (firmware default)') target=balanced ;;
    'Quiet (less noise, reduced performance)') target=quiet ;;
    'Performance (higher power)') target=performance ;;
    *) exit 0 ;;
esac
if result=$(pkexec /usr/local/libexec/dell-fan-profile "$target" 2>&1); then
    show_feedback 'Dell Thermal Control' "$result"
else
    show_feedback 'Thermal profile failed' "${result:-Authentication was cancelled or denied.}"
    exit 1
fi
