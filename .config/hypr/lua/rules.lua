-- Monocle should always consume the complete work area.
hl.workspace_rule({ workspace = "w[tv1]", gaps_out = 0, gaps_in = 0 })
hl.workspace_rule({ workspace = "f[1]", gaps_out = 0, gaps_in = 0 })

hl.layer_rule({
    name = "animate-mako",
    match = { namespace = "^(mako)$" },
    animation = "popin",
})
hl.layer_rule({
    name = "no-animation-rofi",
    match = { namespace = "^(rofi)$" },
    no_anim = true,
})
hl.layer_rule({
    name = "no-animation-waybar",
    match = { namespace = "^(waybar)$" },
    no_anim = true,
})
hl.layer_rule({
    name = "no-animation-awww",
    match = { namespace = "^(awww-daemon)$" },
    no_anim = true,
})

-- Let modal dialogs activate above their parent without permanently locking
-- focus to the first dialog. A global stay_focused rule breaks nested flows:
-- the Save dialog can otherwise steal focus back from its own overwrite
-- confirmation and push that confirmation behind the parent.
hl.window_rule({
    name = "modal-dialog-front",
    match = { modal = true },
    group = "barred",
    float = true,
    center = true,
    focus_on_activate = true,
    dim_around = true,
})

-- GTK/portal overwrite prompts are not consistently exposed as modal
-- toplevels. Match their English window titles as a dynamic fallback so the
-- destructive confirmation is raised without trapping pointer focus.
hl.window_rule({
    name = "file-overwrite-confirmation-front",
    match = {
        title = "^(Confirm Save( As)?|Replace File|File Already Exists)$",
    },
    group = "barred",
    float = true,
    center = true,
    focus_on_activate = true,
    dim_around = true,
})

hl.window_rule({
    name = "polkit-agent-security",
    match = {
        class = "^(polkit-gnome-authentication-agent-1|org.kde.polkit-kde-authentication-agent-1|gcr-prompter)$",
    },
    group = "barred",
    float = true,
    center = true,
    dim_around = true,
    focus_on_activate = true,
})

hl.window_rule({
    name = "common-dialog-size",
    match = {
        class = "^(pavucontrol|blueman-manager|gnome-calculator|org.gnome.Calculator)$",
    },
    group = "barred",
    float = true,
    size = "70% 70%",
    center = true,
})

hl.window_rule({
    name = "about-dialog",
    match = { title = "^(About).*$" },
    group = "barred",
    float = true,
    size = "55% 55%",
    center = true,
})

hl.window_rule({
    name = "steam-friends",
    match = {
        class = "^(Steam)$",
        title = "^(Friends List)$",
    },
    float = true,
})

hl.window_rule({
    name = "imv-size",
    match = { class = "^(imv)$" },
    float = true,
    size = "800 600",
    center = true,
})

hl.window_rule({
    name = "mpv-aspect-ratio",
    match = { class = "^(mpv)$" },
    float = true,
    size = "80% 80%",
    center = true,
    keep_aspect_ratio = true,
})

-- VLC may open a player or video window while another task has focus.
-- Keep normal player windows in the background; modal prompts can still focus.
hl.window_rule({
    name = "vlc-background-playback",
    match = { class = "^(vlc|VLC)$", modal = false },
    no_initial_focus = true,
    focus_on_activate = false,
})

hl.window_rule({
    name = "scratchpad",
    match = { workspace = "^(special:scratchpad)$" },
    float = true,
    size = "80% 85%",
    center = true,
})

hl.window_rule({
    name = "google-calendar-popup",
    match = { class = "^(brave-calendar[.]google[.]com__calendar_u_0_r-.*|waybar-google-calendar)$" },
    workspace = "special:calendar_popup silent",
    fullscreen_state = "0 0",
    float = true,
    center = true,
    size = { "monitor_w*0.8", "monitor_h*0.82" },
    max_size = { "monitor_w*0.9", "monitor_h*0.9" },
    group = "barred",
})

hl.window_rule({
    name = "checklist-window",
    match = { class = "^(local[.]marc[.]Checklist|priority_task[.]py)$" },
    fullscreen_state = "0 0",
    float = true,
    center = true,
    size = "520 460",
    group = "barred",
})

hl.window_rule({
    name = "waydroid-phone",
    match = { class = "^(Waydroid)$" },
    fullscreen_state = "0 0",
    float = true,
    center = true,
    size = "360 700",
})
hl.workspace_rule({
    workspace = "1",
    persistent = true,
    default_name = "1",
})
hl.workspace_rule({
    workspace = "2",
    persistent = true,
    default_name = "2",
})
