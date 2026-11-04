-- Restore software dimming across config reloads and logins.
local home = assert(os.getenv("HOME"))
local state_home = os.getenv("XDG_STATE_HOME") or (home .. "/.local/state")
local file = io.open(state_home .. "/hypr/brightness/shader-path", "r")
if file then
    local shader = file:read("*l") or ""
    file:close()
    if shader ~= "" then
        local source = io.open(shader, "r")
        if source then
            source:close()
            hl.config({ decoration = { screen_shader = shader } })
        end
    end
end
