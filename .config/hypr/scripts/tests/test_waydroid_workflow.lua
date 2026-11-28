-- Resolve workflow modules relative to this test, independent of the cwd.
local test_dir = debug.getinfo(1, "S").source:match("^@(.*)/[^/]+$") or "."
package.path = test_dir .. "/../../?.lua;" .. package.path
local active_win = nil
local dispatched_actions = {}
local exec_cmds = {}
local event_listeners = {}

hl = {
    get_active_window = function()
        return active_win
    end,
    get_cursor_pos = function()
        return { x = 0, y = 0 }
    end,
    dispatch = function(action)
        table.insert(dispatched_actions, action)
    end,
    dsp = {
        window = {
            close = function(opts)
                return { type = "close", opts = opts }
            end,
            drag = function()
                return "drag"
            end,
            move = function(opts)
                return { type = "move", opts = opts }
            end,
        },
        focus = function(opts)
            return { type = "focus", opts = opts }
        end,
    },
    exec_cmd = function(cmd)
        table.insert(exec_cmds, cmd)
    end,
    on = function(event, callback)
        event_listeners[event] = event_listeners[event] or {}
        table.insert(event_listeners[event], callback)
    end,
}

local workflow = require("lua.workflow")

local function trigger_event(event, arg)
    if event_listeners[event] then
        for _, cb in ipairs(event_listeners[event]) do
            cb(arg)
        end
    end
end

local function reset_tracking()
    dispatched_actions = {}
    exec_cmds = {}
end

-- Test 1: close_active with nil window
reset_tracking()
active_win = nil
workflow.close_active()
assert(#dispatched_actions == 0, "Test 1 failed: close_active on nil dispatched something")
assert(#exec_cmds == 0, "Test 1 failed: close_active on nil ran exec_cmd")

-- Test 2: close_active with regular window
reset_tracking()
active_win = {
    address = "0x123",
    class = "kitty",
    initialClass = "kitty",
}
workflow.close_active()
assert(#dispatched_actions == 1, "Test 2 failed: expected 1 dispatched action for regular window")
assert(dispatched_actions[1].type == "close", "Test 2 failed: expected close action")
assert(dispatched_actions[1].opts == nil, "Test 2 failed: regular close should not specify window selector")
assert(#exec_cmds == 0, "Test 2 failed: regular window close should not trigger waydroid stop")

-- Closing a Waydroid window must leave the Android session running.
reset_tracking()
active_win = {
    address = "0xway1",
    class = "Waydroid",
    initialClass = "Waydroid",
}
workflow.close_active()
assert(#exec_cmds == 0, "Test 3 failed: closing Waydroid must not stop the Android session")
assert(#dispatched_actions == 1, "Test 3 failed: Waydroid close should dispatch window close")
assert(dispatched_actions[1].opts == nil, "Test 3 failed: close should target the active window")

-- Test 4: close_active with Waydroid sub-app window
reset_tracking()
active_win = {
    address = "0xway2",
    class = "waydroid.com.android.settings",
    initialClass = "waydroid.com.android.settings",
}
workflow.close_active()
assert(#exec_cmds == 0, "Test 4 failed: closing a sub-app must not stop other Android apps")
assert(#dispatched_actions == 1, "Test 4 failed: sub-app close must dispatch window close")

-- Test 5: window.destroy on regular window
reset_tracking()
trigger_event("window.destroy", { address = "0xregular", class = "firefox" })
assert(#exec_cmds == 0, "Test 5 failed: regular window destroy should not trigger waydroid session stop")

-- Test 6: window.destroy on Waydroid window (exited by other means)
reset_tracking()
local way_win = { address = "0xway3", class = "Waydroid" }
trigger_event("window.open", way_win)
trigger_event("window.destroy", way_win)
assert(#exec_cmds == 0, "Test 6 failed: window destruction must not stop the background session")
-- A replacement surface may arrive after the old last surface is destroyed.
trigger_event("window.open", { address = "0xreplacement", class = "Waydroid" })
assert(#exec_cmds == 0, "Test 6 failed: replacing a surface must preserve the session")

-- Test 7: multiple Waydroid windows
reset_tracking()
local w1 = { address = "0xmulti1", class = "Waydroid" }
local w2 = { address = "0xmulti2", class = "waydroid.org.lineageos.calculator" }
trigger_event("window.open", w1)
trigger_event("window.open", w2)
trigger_event("window.destroy", w1)
assert(#exec_cmds == 0, "Test 7 failed: session should not stop while another Waydroid window is still open")
trigger_event("window.destroy", w2)
assert(#exec_cmds == 0, "Test 7 failed: session must survive destruction of the last window")

print("PASS: Waydroid windows close without stopping the background session")
