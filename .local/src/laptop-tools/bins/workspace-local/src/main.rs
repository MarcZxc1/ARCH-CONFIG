use std::env;
use std::process::ExitCode;

use laptop_common::hypr::HyprClient;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct CursorPos {
    x: i64,
    y: i64,
}

#[derive(Debug, Deserialize)]
struct Monitor {
    name: String,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
}

fn find_monitor_at<'a>(monitors: &'a [Monitor], cursor: &CursorPos) -> Option<&'a str> {
    monitors
        .iter()
        .find(|m| {
            cursor.x >= m.x
                && cursor.x < m.x + m.width
                && cursor.y >= m.y
                && cursor.y < m.y + m.height
        })
        .map(|m| m.name.as_str())
}

fn is_valid_monitor_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn workspace_lua(monitor: &str, local_workspace: u32, action: &str) -> Result<String, u8> {
    let offset = if monitor.starts_with("eDP-") { 0 } else { 10 };
    let workspace = offset + local_workspace;
    let second = match action {
        "focus" => format!(
            "hl.dispatch(hl.dsp.focus({{ workspace = {workspace}, on_current_monitor = true }}))"
        ),
        "move" => format!(
            "hl.dispatch(hl.dsp.window.move({{ workspace = {workspace}, follow = false }}))"
        ),
        "follow" => format!(
            "hl.dispatch(hl.dsp.window.move({{ workspace = {workspace}, follow = true }}))"
        ),
        "previous" => {
            r#"hl.dispatch(hl.dsp.focus({ workspace = "-1", on_current_monitor = true }))"#
                .to_string()
        }
        "next" => {
            r#"hl.dispatch(hl.dsp.focus({ workspace = "+1", on_current_monitor = true }))"#
                .to_string()
        }
        "empty" => {
            r#"hl.dispatch(hl.dsp.focus({ workspace = "empty", on_current_monitor = true }))"#
                .to_string()
        }
        "move-empty" => {
            r#"hl.dispatch(hl.dsp.window.move({ workspace = "empty", follow = true }))"#.to_string()
        }
        _ => {
            eprintln!("Unknown workspace action: {action}");
            return Err(2);
        }
    };
    Ok(format!(
        "hl.dispatch(hl.dsp.focus({{ monitor = \"{monitor}\" }})); return {second}"
    ))
}

fn run(local_ws_str: &str, action: &str) -> Result<(), u8> {
    let local_workspace: u32 = local_ws_str.parse().map_err(|_| 2_u8)?;
    if !(1..=10).contains(&local_workspace) {
        return Err(2);
    }

    let hypr = HyprClient::from_env();
    let cursor_raw = hypr.query_json("cursorpos").map_err(|e| {
        eprintln!("workspace-local: {e}");
        1_u8
    })?;
    let cursor: CursorPos = serde_json::from_str(&cursor_raw).map_err(|e| {
        eprintln!("workspace-local: invalid cursorpos JSON: {e}");
        1_u8
    })?;

    let monitors_raw = hypr.query_json("monitors").map_err(|e| {
        eprintln!("workspace-local: {e}");
        1_u8
    })?;
    let monitors: Vec<Monitor> = serde_json::from_str(&monitors_raw).map_err(|e| {
        eprintln!("workspace-local: invalid monitors JSON: {e}");
        1_u8
    })?;

    let monitor = find_monitor_at(&monitors, &cursor).ok_or(1_u8)?;
    if !is_valid_monitor_name(monitor) {
        return Err(1);
    }

    let lua = workspace_lua(monitor, local_workspace, action)?;
    hypr.eval(&lua).map_err(|e| {
        eprintln!("workspace-local: {e}");
        1_u8
    })?;
    Ok(())
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let local_ws = args.next().unwrap_or_default();
    let action = args.next().unwrap_or_else(|| "focus".to_string());
    match run(&local_ws, &action) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_internal_and_external_monitor_offsets() {
        let monitors = vec![
            Monitor {
                name: "eDP-1".into(),
                x: 0,
                y: 0,
                width: 1366,
                height: 768,
            },
            Monitor {
                name: "HDMI-A-1".into(),
                x: 1366,
                y: 0,
                width: 1920,
                height: 1080,
            },
        ];
        assert_eq!(
            find_monitor_at(&monitors, &CursorPos { x: 500, y: 200 }),
            Some("eDP-1")
        );
        assert_eq!(
            find_monitor_at(&monitors, &CursorPos { x: 1500, y: 500 }),
            Some("HDMI-A-1")
        );
        assert!(workspace_lua("eDP-1", 3, "focus")
            .unwrap()
            .contains("workspace = 3"));
        assert!(workspace_lua("HDMI-A-1", 3, "focus")
            .unwrap()
            .contains("workspace = 13"));
    }
}
