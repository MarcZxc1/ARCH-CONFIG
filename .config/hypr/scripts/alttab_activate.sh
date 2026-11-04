#!/usr/bin/env bash
# Activate a window, preserving the large view when cycling on one workspace.

set -u

ADDRESS="${1:-${ROFI_INFO:-}}"
[[ "$ADDRESS" == 0x* ]] || exit 1

# One fresh snapshot protects against selecting a window that closed while the
# menu was open. Workspace and focus changes are one compositor round trip.
CLIENTS_JSON="$(hyprctl clients -j 2>/dev/null)" || exit 1
TARGET_WORKSPACE="$(
    jq -er --arg address "$ADDRESS" \
        '.[] | select(.address == $address) | .workspace.id' <<< "$CLIENTS_JSON" \
        | head -n 1
)" || exit 1
[[ "$TARGET_WORKSPACE" =~ ^[0-9]+$ ]] || exit 1
(( TARGET_WORKSPACE > 0 )) || exit 1

hyprctl eval "
    local source = hl.get_active_window()
    local mode = 0
    if source ~= nil and source.workspace ~= nil
        and source.workspace.id == ${TARGET_WORKSPACE} then
        mode = source.fullscreen
    end
    hl.dispatch(hl.dsp.focus({ workspace = ${TARGET_WORKSPACE} }))
    hl.dispatch(hl.dsp.focus({ window = \"address:${ADDRESS}\" }))
    if mode == 1 or mode == 2 then
        hl.dispatch(hl.dsp.window.fullscreen({
            window = \"address:${ADDRESS}\",
            mode = mode == 1 and \"maximized\" or \"fullscreen\",
            action = \"set\",
        }))
    end
" >/dev/null 2>&1
