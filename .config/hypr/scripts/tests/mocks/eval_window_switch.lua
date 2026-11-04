-- Execute the actual Alt-Tab Lua payload against a simulated focus transition.
local source = {
    fullscreen = tonumber(os.getenv("MOCK_SOURCE_MODE")),
    workspace = { id = tonumber(os.getenv("MOCK_SOURCE_WORKSPACE")) },
}
local calls = {}
hl = {
    get_active_window = function() return source end,
    dsp = {
        focus = function(options) return { kind = "focus", options = options } end,
        window = {
            fullscreen = function(options) return { kind = "fullscreen", options = options } end,
        },
    },
    dispatch = function(action)
        calls[#calls + 1] = action
        -- Native focus policy can clear the old window's fullscreen flag.
        if action.kind == "focus" then source.fullscreen = 0 end
    end,
}
assert(load(arg[1]))()
local address = os.getenv("MOCK_TARGET_ADDRESS")
local workspace = tonumber(os.getenv("MOCK_TARGET_WORKSPACE"))
local expected = os.getenv("MOCK_EXPECTED_MODE")
assert(calls[1].kind == "focus" and calls[1].options.workspace == workspace)
assert(calls[2].kind == "focus" and calls[2].options.window == "address:" .. address)
if expected == "none" then
    assert(#calls == 2, "switch should not inherit another workspace's large view")
else
    assert(#calls == 3, "large view was lost on focus change")
    assert(calls[3].kind == "fullscreen" and calls[3].options.mode == expected)
    assert(calls[3].options.action == "set" and calls[3].options.window == "address:" .. address)
end
