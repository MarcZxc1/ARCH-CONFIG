# Marc's desktop dotfiles

A CachyOS/Arch desktop for a Dell Latitude 3400 with Intel UHD 620 and a
1366×768 display. Hyprland uses native Lua configuration and starts through
UWSM. Fish, Kitty, Rofi, Mako, Waybar, and systemd user services form the desktop.

## Files and ownership

- `.config/hypr/hyprland.lua` loads options, bindings, window rules, workflow,
  events, and brightness restoration from `.config/hypr/lua/`.
- `.config/waybar/config` and `style.css` define the bar. `config.json` is a
  compatibility symlink to `config`.
- `.config/mako/config` is the active notification configuration.
- `.config/uwsm/env*` supplies toolkit and cursor settings before startup.
- `.config/systemd/user/` contains the active wallpaper, authentication agent,
  automount service, and Waybar override. The packaged units provide Waybar,
  Mako, Hypridle, and the PipeWire services.
- `.config/dotfiles/manifest.txt` lists the explicit desktop restore set.
  Package lists describe the desktop and shell dependencies, rather than every
  development tool installed on this machine.

UWSM owns the session. `scripts/start.sh` starts the corresponding user services
without killing processes or launching duplicate applets. NetworkManager and
Blueman use their installed XDG autostart entries. The old setup entry point
delegates to `.config/dotfiles/bootstrap.sh`.

## Restore on Arch/CachyOS

These files use a bare repository at `~/.dotfiles.git` with `$HOME` as its work
tree. The setup targets this laptop; review the hardware notes before applying
it elsewhere. Use a fresh account, or back up existing configurations first.

```sh
git clone --bare YOUR_DOTFILES_GIT_URL "$HOME/.dotfiles.git"
git --git-dir="$HOME/.dotfiles.git" --work-tree="$HOME" checkout
git --git-dir="$HOME/.dotfiles.git" config status.showUntrackedFiles no
```

If checkout reports conflicting files, move the reported files into a backup
directory and rerun checkout. Do not overwrite an existing home directory with
a forced checkout. A remote clone contains only changes already pushed there.

Install `yay` using your preferred Arch workflow, then install the recorded
dependencies and apply the desktop configuration:

```sh
~/.config/dotfiles/bootstrap.sh --install
```

This performs a full `pacman -Syu --needed` upgrade with the official package
list, installs the AUR list with `yay`, installs the CPU profile helper using
`sudo`, and enables the Bluetooth system service. It installs the Arch `rust`
package if `cargo` is missing. Both `--install` and `--apply` build the laptop
tools into `~/.local/bin`, build the Waybar compatibility library, and enable
the user services. For a machine with dependencies and Cargo already installed,
use:

```sh
~/.config/dotfiles/bootstrap.sh --apply
```

If applying without `--install` on a fresh system, install the root-owned helper:

```sh
sudo install -Dm755 ~/.config/dotfiles/system/dell-power-profile /usr/local/libexec/dell-power-profile
```

The Fish login configuration starts `uwsm start hyprland.desktop` when allowed.
Select Fish as your login shell if desired, then sign in at a local TTY.
Developer tools such as Bun, Cargo, Flutter, Docker, and optional apps such as
Steam, Discord, Waydroid, and the `agy`/Codex CLIs are separate installations.
Their existing shortcuts and shell helpers are retained.

## Waybar task and calendar

- Click the task module to open the checklist window. Enter a short **Title**
  and press Enter or **Add** to save a task.
- Expand **Description (optional)** for longer notes and multiple paragraphs.
  Saved descriptions expand beneath their task in the checklist. The Waybar
  label shows only the title, keeping the bar compact.
- Optionally enter a due date (`YYYY-MM-DD`) and time (`HH:MM`, 24-hour).
  The calendar icon picks a date; the clear button removes both fields.
  Use the pencil button to edit title, description, date, and time together.
- Tick a checkbox to complete a task; untick it to reopen the task.
- Click a task's star to select or clear the priority. Pencil and trash buttons
  edit or delete that task. Completed tasks remain in the checklist.
- The bar shows the selected priority and pending count. Hover to see the checklist.
- Due dates appear beneath tasks and in the tooltip. Overdue pending tasks are
  marked in red; a date without a time becomes overdue after that day ends.
  Tasks use `Asia/Manila`. Priority stays first, followed by the earliest due tasks.
- The center shows the weekday, date, and 24-hour time in `Asia/Manila`.
- Tray applets share one grid icon on the right. Click it to expand or collapse
  Wi-Fi, Bluetooth, and other tray applets. Their normal menus remain available
  when expanded. The native Waybar drawer adds no background process.
- Click the date/time to show or hide a floating Google Calendar popup over
  the desktop. This is the live Google Calendar interface in Brave app mode,
  using your existing browser profile and Google sign-in. On a fresh machine,
  sign in through that browser profile. Event details are not copied into dotfiles.

The popup lives in `special:calendar_popup` and reuses one window on subsequent
clicks. It has no normal browser tab strip or address bar. Super+C closes it
fully; the next clock click opens it again. Hiding the popup keeps its page
loaded for quick reopening. The launcher runs only on clicks and uses a UWSM
application scope so restarting Waybar does not close the calendar.

Tasks are stored in SQLite with mode `0600` at
`${XDG_STATE_HOME:-~/.local/state}/waybar/priority-tasks.sqlite3`. The database
uses transactions and a versioned schema. Existing JSON or single-task text
storage is imported once, preserving task IDs, completion, and priority; the
original files remain as backups. Python's built-in SQLite module handles
storage, and GTK 3/PyGObject supplies the checkbox window. No database server
or separate SQLite command-line package is needed.

An optional local `~/.config/waybar/vault-tasks.json` connects the checklist to
an Obsidian task board and a read-only Jira snapshot. Keep this file and both
data sources local. The checklist uses SQLite by default on a fresh checkout.

The window runs only while open. Task changes signal Waybar immediately; a
lightweight once-per-minute refresh keeps due/overdue labels current. There is
no separate scheduling service. Dates are stored locally in SQLite; existing
tasks keep their titles, dates, and completion status during schema upgrades;
new description fields start empty. The terminal commands can add a
task, add and select a priority, or open the checklist:

```sh
~/.config/waybar/scripts/priority_task.py add "Read the related work"
~/.config/waybar/scripts/priority_task.py add "Draft review" --description "Review methodology and references before submission."
~/.config/waybar/scripts/priority_task.py add "Submit the draft" --date 2026-11-10 --time 17:00
~/.config/waybar/scripts/priority_task.py set "Finish the next thesis section"
~/.config/waybar/scripts/priority_task.py list
```

See `.config/waybar/LOCAL_BUILD.md` for the packaged Waybar runtime and the
Hyprland workspace-click compatibility source. Generated binaries are rebuilt,
rather than committed.

## Display, theme, and brightness

Bluetooth audio policy is in
`.config/wireplumber/wireplumber.conf.d/70-bluetooth-audio.conf`. It connects
the A2DP media profile when needed, prefers quality-oriented media profiles,
and gives Bluetooth playback outputs priority over the built-in speakers when
there is no explicit output selection. Calls can still switch to headset mode
when the microphone is used. A manual output selection takes precedence.
Remembered profiles and output choices remain local WirePlumber state.

Super+P chooses a display profile. The generated `lua/monitor_profile.lua` is
ignored by Git; the configuration has a fallback when it is absent. A startup
check recovers an internal-only layout if a saved external display is missing.

The current wallpaper is `.config/hypr/new-wallpaper.jpg`, restored by a short
startup script after `awww-daemon` becomes ready. Kitty's background image is
stored beside its configuration. GTK theme and cursor values are tracked in
the GTK and UWSM configuration files.

Brightness keys, or Super+F5/F6, use smaller steps near the bottom and then
software dimming below the backlight minimum. Super+Shift+F6 restores software
brightness and sets the backlight to at least 10%. Super+N toggles the night
light while retaining dimming. Brightness state is private local data under
`${XDG_STATE_HOME:-~/.local/state}/hypr/brightness/`.

The brightness device is currently `intel_backlight`. The CPU helper uses
Intel energy preferences and Dell platform profiles, checking supported values
before writing. Check these details before using the setup on other hardware.

## Validation and backups

```sh
~/.config/dotfiles/bootstrap.sh --check
python3 ~/.config/dotfiles/check.py --tracked
python3 -m unittest discover -s ~/.config/waybar/tests
cargo test --locked --workspace --manifest-path ~/.local/src/laptop-tools/Cargo.toml
bash ~/.config/hypr/scripts/tests/test_alttab.sh
bash ~/.config/hypr/scripts/tests/test_dialog_rules.sh
lua ~/.config/hypr/scripts/tests/test_floating_drag.lua
lua ~/.config/hypr/scripts/tests/test_waydroid_workflow.lua
hyprctl configerrors
```

The manifest check detects missing files, invalid shell/Python/Lua/Fish syntax,
missing packages, and missing runtime helpers. `--tracked` also checks that all
restore files are in the bare Git index. Display behavior still needs a real
session check after a Hyprland or Waybar upgrade.

Local backups and archived experiments are excluded from Git. The cleanup
backup is under `~/.local/state/dotfiles/backups/`; older Hyprland backups are
under `.config/hypr/archive/`. Browser profiles, login credentials, task text,
generated display profiles, and brightness state are not part of the restore
set. They require their own backup or sign-in process.
