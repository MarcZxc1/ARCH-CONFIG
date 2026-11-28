use std::env;
use std::path::Path;
use std::process::{Command, ExitCode};

use laptop_common::lock::FileLock;
use laptop_common::osd::{send_osd, OsdKind};

fn wpctl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("wpctl")
        .args(args)
        .output()
        .map_err(|e| format!("failed to run wpctl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "wpctl {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn parse_wpctl_volume(output: &str) -> Result<(u32, bool), String> {
    let muted = output.contains("[MUTED]");
    let num_str = output
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| format!("unexpected wpctl output: {}", output.trim()))?;
    let val: f64 = num_str
        .parse()
        .map_err(|e| format!("invalid volume float '{num_str}': {e}"))?;
    let percent = ((val * 100.0) + 0.5).floor().max(0.0) as u32;
    Ok((percent.min(100), muted))
}

fn run(action: Option<&str>) -> Result<(), String> {
    let _lock = FileLock::acquire_exclusive(Path::new("/tmp/volume_osd.lock"))
        .map_err(|e| format!("failed to lock volume_osd: {e}"))?;

    match action {
        Some("up") => {
            wpctl(&["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "2%+"])?;
            wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", "0"])?;
        }
        Some("down") => {
            wpctl(&["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "2%-"])?;
            wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", "0"])?;
        }
        Some("mute") => {
            wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])?;
        }
        Some(other) => return Err(format!("Unknown action '{other}'; use up, down, or mute")),
        None => {}
    }

    let info = wpctl(&["get-volume", "@DEFAULT_AUDIO_SINK@"])?;
    let (percent, muted) = parse_wpctl_volume(&info)?;
    let label = if muted {
        "MUTE".to_string()
    } else {
        format!("{percent}%")
    };
    send_osd(OsdKind::Volume, percent, muted, &label)?;
    Ok(())
}

fn main() -> ExitCode {
    let action = env::args().nth(1);
    match run(action.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("volume-osd: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_normal_muted_and_over_hundred_volumes() {
        assert_eq!(parse_wpctl_volume("Volume: 0.42\n").unwrap(), (42, false));
        assert_eq!(
            parse_wpctl_volume("Volume: 0.65 [MUTED]\n").unwrap(),
            (65, true)
        );
        assert_eq!(parse_wpctl_volume("Volume: 1.20\n").unwrap(), (100, false));
    }
}
