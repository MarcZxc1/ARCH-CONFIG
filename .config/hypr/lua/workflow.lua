-- Fast Windows-like workflow implemented inside Hyprland's Lua runtime.
-- No sleeps, jq processes, state files, or IPC round trips are needed.
local M = {}
local minimized = {}
local desktop_windows = nil

local function selector(address)
    return "address:" .. address
end

function M.close_active()
    local window = hl.get_active_window()
    if window == nil then
        return
    end

    -- Android owns its app/window lifetimes. Keep its session and network alive;
    -- use the dedicated Exit Waydroid launcher for an intentional session stop.
    if hl.dsp and hl.dsp.window and hl.dsp.window.close then
        hl.dispatch(hl.dsp.window.close())
    end
end

local function move_window(address, workspace)
    hl.dispatch(hl.dsp.window.move({
        workspace = workspace,
        follow = false,
        window = selector(address),
    }))
end

local function focus_window(address, workspace)
    hl.dispatch(hl.dsp.focus({ workspace = workspace }))
    hl.dispatch(hl.dsp.focus({ window = selector(address) }))
end

function M.drag_floating()
    local window = hl.get_active_window()
    -- Keep tiled windows out of the buggy 0.56.2 dwindle drag path (#15833).
    -- Also preserve the size of maximized/fullscreen windows.
    if window == nil or not window.floating or not window.mapped
        or window.hidden or not window.visible or not window.accepts_input
        or window.workspace == nil or window.fullscreen ~= 0 then
        return
    end

    -- follow_mouse=0: focus alone does not identify the window under the mouse.
    -- Restrict starting a drag to the focused floating window's body.
    local cursor = hl.get_cursor_pos()
    local position, size = window.at, window.size
    if cursor == nil or position == nil or size == nil
        or cursor.x < position.x or cursor.y < position.y
        or cursor.x >= position.x + size.x or cursor.y >= position.y + size.y then
        return
    end

    hl.dispatch(hl.dsp.window.drag())
end

function M.toggle_group_lock()
    local window = hl.get_active_window()
    if window == nil or window.group == nil then
        return
    end

    hl.dispatch(hl.dsp.group.lock_active({ action = "toggle" }))
    local locked = window.group.locked
    hl.notification.create({
        text = locked and "🔒 Tabs locked" or "🔓 Tabs unlocked",
        timeout = 1500,
        color = locked and "rgba(8ab4f8ff)" or "rgba(e6e6e6ff)",
        font_size = 12,
    })
end

local function focus_or_cycle_group(direction)
    local window = hl.get_active_window()
    if window ~= nil and window.group ~= nil then
        if direction == "l" then
            hl.dispatch(hl.dsp.group.prev())
        else
            hl.dispatch(hl.dsp.group.next())
        end
        return
    end

    hl.dispatch(hl.dsp.focus({ direction = direction }))
end

function M.focus_left_or_previous_tab()
    focus_or_cycle_group("l")
end

function M.focus_right_or_next_tab()
    focus_or_cycle_group("r")
end

function M.minimize_active()
    local window = hl.get_active_window()
    if window == nil or window.workspace == nil or window.pinned then
        return
    end

    minimized[#minimized + 1] = {
        address = window.address,
        workspace = window.workspace.id,
    }
    move_window(window.address, "special:minimized")
end

function M.restore_last()
    while #minimized > 0 do
        local entry = table.remove(minimized)
        if hl.get_window(selector(entry.address)) ~= nil then
            move_window(entry.address, entry.workspace)
            focus_window(entry.address, entry.workspace)
            return
        end
    end

    -- Recovery path after a config reload while a window was minimized.
    local active = hl.get_active_workspace()
    local parked = hl.get_workspace_windows("special:minimized")
    if active ~= nil and #parked > 0 then
        local window = parked[#parked]
        move_window(window.address, active.id)
        focus_window(window.address, active.id)
    end
end

local function restore_desktop(active)
    local entries = desktop_windows or {}

    -- Recovery path after reloading the config while the desktop is shown.
    if #entries == 0 then
        for _, window in ipairs(hl.get_workspace_windows("special:showdesktop")) do
            entries[#entries + 1] = {
                address = window.address,
                workspace = active.id,
            }
        end
    end

    local last = nil
    for _, entry in ipairs(entries) do
        if hl.get_window(selector(entry.address)) ~= nil then
            move_window(entry.address, entry.workspace)
            last = entry
        end
    end

    desktop_windows = nil
    if last ~= nil then
        focus_window(last.address, last.workspace)
    end
end

function M.toggle_show_desktop()
    local active = hl.get_active_workspace()
    if active == nil or active.special then
        return
    end

    local parked = hl.get_workspace_windows("special:showdesktop")
    if desktop_windows ~= nil or #parked > 0 then
        restore_desktop(active)
        return
    end

    local entries = {}
    for _, window in ipairs(active:get_windows()) do
        if window.mapped and not window.pinned then
            entries[#entries + 1] = {
                address = window.address,
                workspace = active.id,
            }
        end
    end

    if #entries == 0 then
        return
    end

    desktop_windows = entries
    for _, entry in ipairs(entries) do
        move_window(entry.address, "special:showdesktop")
    end
end

hl.on("window.destroy", function(window)
    if window == nil then
        return
    end

    for index = #minimized, 1, -1 do
        if minimized[index].address == window.address then
            table.remove(minimized, index)
        end
    end

    if desktop_windows ~= nil then
        for index = #desktop_windows, 1, -1 do
            if desktop_windows[index].address == window.address then
                table.remove(desktop_windows, index)
            end
        end
    end
end)

return M
