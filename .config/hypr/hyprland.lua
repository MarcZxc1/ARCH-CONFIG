-- Marc's Hyprland configuration.
-- The former hyprland.conf is archived under archive/20261004-config-upgrade.

require("lua.options")
require("lua.brightness")
-- A missing or invalid optional display profile must not discard every bind.
local profile_ok, profile_error = pcall(require, "lua.monitor_profile")
if not profile_ok then
    print("Display profile skipped: " .. tostring(profile_error))
end
require("lua.rules")
require("lua.workflow")
require("lua.bindings")
require("lua.events")
