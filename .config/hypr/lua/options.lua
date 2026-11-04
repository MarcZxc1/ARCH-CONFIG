-- Display fallback: prefer the monitor's native mode and let Hyprland place it.
hl.monitor({
    output = "",
    mode = "preferred",
    position = "auto",
    scale = "auto",
})

hl.config({
    general = {
        -- Subtle separation makes tiled panes readable on the laptop screen.
        gaps_in = 4,
        gaps_out = 6,
        border_size = 0,
        layout = "dwindle",
    },

    dwindle = {
        -- Keep a pane's orientation stable as other windows open and close.
        preserve_split = true,
        -- Put newly opened panes to the right or below the active pane.
        force_split = 2,
    },

    decoration = {
        rounding = 0,
        shadow = {
            enabled = false,
        },
        blur = {
            enabled = false,
        },
    },

    animations = {
        enabled = true,
    },

    input = {
        kb_layout = "us",
        -- Clicking chooses focus; the pointer must not undo keyboard switching.
        follow_mouse = 0,
        float_switch_override_focus = 0,
        touchpad = {
            natural_scroll = true,
            tap_to_click = true,
            middle_button_emulation = false,
            disable_while_typing = true,
            drag_lock = false,
            clickfinger_behavior = false,
            scroll_factor = 1.0,
            tap_and_drag = true,
        },
    },

    cursor = {
        no_warps = true,
        warp_on_change_workspace = 0,
        warp_on_toggle_special = 0,
    },

    group = {
        auto_group = true,
        col = {
            border_active = "rgba(00000000)",
            border_inactive = "rgba(00000000)",
            border_locked_active = "rgba(00000000)",
            border_locked_inactive = "rgba(00000000)",
        },
        groupbar = {
            enabled = true,
            render_titles = true,
            height = 20,
            font_size = 10,
            stacked = false,
            -- Titles show lock state without a colored line or background.
            indicator_height = 0,
            indicator_gap = 0,
            gradients = false,
            font_weight_active = "bold",
            text_color = "rgba(e6e6e6ff)",
            text_color_inactive = "rgba(999999ff)",
            text_color_locked_active = "rgba(8ab4f8ff)",
            text_color_locked_inactive = "rgba(748aabff)",
        },
    },

    misc = {
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        force_default_wallpaper = 0,
        background_color = "0x1a1b26",
        focus_on_activate = true,
        -- Transfer the large view to the next app instead of shrinking it.
        on_focus_under_fullscreen = 1,
        -- Closing the large window keeps its replacement maximized/fullscreen.
        exit_window_retains_fullscreen = true,
        allow_session_lock_restore = false,
    },

})

-- Keep normal windows/workspaces instant while retaining lightweight OSD and
-- notification layer animations.
hl.curve("lightning", {
    type = "bezier",
    points = {
        { 0.1, 2.0 },
        { 0.1, -0.5 },
    },
})

hl.animation({ leaf = "windows", enabled = false })
hl.animation({ leaf = "border", enabled = false })
hl.animation({ leaf = "fade", enabled = false })
hl.animation({ leaf = "workspaces", enabled = false })
hl.animation({ leaf = "specialWorkspace", enabled = false })
hl.animation({
    leaf = "layersIn",
    enabled = true,
    speed = 2,
    bezier = "lightning",
    style = "popin 80%",
})
hl.animation({
    leaf = "layersOut",
    enabled = true,
    speed = 3,
    bezier = "default",
    style = "slide",
})

-- Touchpad gestures.
hl.gesture({ fingers = 3, direction = "horizontal", action = "workspace" })
hl.gesture({ fingers = 3, direction = "up", action = "fullscreen" })
hl.gesture({ fingers = 3, direction = "down", action = "special" })
hl.gesture({ fingers = 4, direction = "horizontal", action = "workspace" })
