-- Resolve workflow modules relative to this test, independent of the cwd.
local test_dir = debug.getinfo(1, "S").source:match("^@(.*)/[^/]+$") or "."
package.path = test_dir .. "/../../?.lua;" .. package.path
local active, cursor, dispatched
hl = {
    get_active_window = function() return active end,
    get_cursor_pos = function() return cursor end,
    dispatch = function(action)
        assert(action == "drag")
        dispatched = dispatched + 1
    end,
    dsp = { window = { drag = function() return "drag" end } },
    on = function() end,
}
local workflow = require("lua.workflow")
local count = 0
local function check(name, change, expected)
    active = {
        floating = true, mapped = true, hidden = false, visible = true,
        accepts_input = true, workspace = { id = 1 }, fullscreen = 0,
        at = { x = 100, y = 100 }, size = { x = 400, y = 300 },
    }
    cursor = { x = 200, y = 200 }
    dispatched = 0
    change()
    workflow.drag_floating()
    assert(dispatched == expected, name)
    count = count + 1
end
check("focused floating window", function() end, 1)
check("no active window", function() active = nil end, 0)
check("tiled window", function() active.floating = false end, 0)
check("maximized window", function() active.fullscreen = 1 end, 0)
check("fullscreen window", function() active.fullscreen = 2 end, 0)
check("unmapped window", function() active.mapped = false end, 0)
check("hidden group member", function() active.hidden = true end, 0)
check("invisible window", function() active.visible = false end, 0)
check("input blocked", function() active.accepts_input = false end, 0)
check("missing workspace", function() active.workspace = nil end, 0)
check("missing pointer", function() cursor = nil end, 0)
check("pointer over another window", function() cursor.x = 50 end, 0)
check("pointer on right edge", function() cursor.x = 500 end, 0)
check("pointer on bottom edge", function() cursor.y = 400 end, 0)
check("pointer on top left", function() cursor = { x = 100, y = 100 } end, 1)
print(string.format("PASS: %d floating drag guard checks", count))
