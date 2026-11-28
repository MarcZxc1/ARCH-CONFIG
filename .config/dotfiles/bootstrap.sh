#!/usr/bin/env bash
# Restore entry point for the existing bare Git dotfiles layout.
set -euo pipefail
config_home="${XDG_CONFIG_HOME:-$HOME/.config}"
dotfiles_dir="$config_home/dotfiles"
tools_dir="$HOME/.local/src/laptop-tools"
bin_dir="$HOME/.local/bin"
mode="${1:---check}"

read_packages() {
    sed -e 's/#.*//' -e '/^[[:space:]]*$/d' "$1"
}

case "$mode" in
    --check)
        exec /usr/bin/python3 "$dotfiles_dir/check.py"
        ;;
    --install)
        # Full system upgrade avoids an unsupported partial Arch upgrade.
        mapfile -t official < <(read_packages "$dotfiles_dir/packages-official.txt")
        mapfile -t aur < <(read_packages "$dotfiles_dir/packages-aur.txt")
        command -v yay >/dev/null || {
            echo 'Install yay first, or install packages-aur.txt manually, then use --apply.' >&2
            exit 1
        }
        if ! command -v cargo >/dev/null; then
            official+=(rust)
        fi
        sudo pacman -Syu --needed "${official[@]}"
        yay -S --needed "${aur[@]}"
        sudo install -Dm755 "$dotfiles_dir/system/dell-power-profile" /usr/local/libexec/dell-power-profile
        sudo systemctl enable bluetooth.service
        ;;
    --apply) ;;
    *)
        echo 'Usage: bootstrap.sh [--check|--apply|--install]' >&2
        echo '--check: validate only; --apply: build and enable user services; --install: install dependencies then apply.' >&2
        exit 2
        ;;
esac

command -v cargo >/dev/null || {
    echo 'Install the Arch rust package or make your existing Cargo available on PATH.' >&2
    exit 1
}
cargo build --locked --release --workspace --manifest-path "$tools_dir/Cargo.toml" \
    --target-dir "$tools_dir/target"
install -d "$bin_dir"
(
    cd "$tools_dir/target/release"
    install -m755 -t "$bin_dir" ai-usage brightness-ctl smart-alttab volume-osd \
        waybar-tasks workspace-local workspace-switcher
)

# Rebuild the shared library on the target machine; do not store ELF files in Git.
pending="$(mktemp "$config_home/waybar/.hyprland-compat.XXXXXX.so")"
trap 'rm -f "$pending"' EXIT
cc -shared -fPIC -O2 -o "$pending" "$config_home/waybar/hyprland_compat.c" -ldl
chmod 755 "$pending"
mv -f "$pending" "$config_home/waybar/hyprland_compat.so"

systemctl --user daemon-reload
systemctl --user enable waybar.service mako.service hypridle.service \
    awww-daemon.service polkit-gnome.service udiskie.service
systemctl --user enable pipewire.socket pipewire-pulse.socket wireplumber.service
if [[ -n "${WAYLAND_DISPLAY:-}" ]]; then
    "$config_home/hypr/scripts/start.sh"
    "$config_home/hypr/scripts/restore_wallpaper.sh"
    systemctl --user restart waybar.service
fi
exec /usr/bin/python3 "$dotfiles_dir/check.py"
