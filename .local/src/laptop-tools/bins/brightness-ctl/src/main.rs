use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use laptop_common::hypr::{write_atomic, HyprClient};
use laptop_common::lock::FileLock;
use laptop_common::osd::{send_osd, send_system, OsdKind};
use regex::Regex;
use serde::{Deserialize, Serialize};

const DEVICE: &str = "intel_backlight";
const NIGHT_SHADER: &str = "/usr/share/hyprshade/shaders/blue-light-filter.glsl";
const PLAIN_SHADER: &str = r#"#version 300 es
precision highp float;
in vec2 v_texcoord;
uniform sampler2D tex;
out vec4 fragColor;
void main() { fragColor = texture(tex, v_texcoord); }
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BrightnessState {
    factor: f64,
    base: String,
}

impl Default for BrightnessState {
    fn default() -> Self {
        Self {
            factor: 1.0,
            base: String::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct HyprOptionStr {
    str: String,
}

fn state_dir() -> PathBuf {
    let base = env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".local/state")
        });
    base.join("hypr/brightness")
}

fn read_u64(path: &Path) -> Result<u64, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    raw.trim()
        .parse::<u64>()
        .map_err(|e| format!("invalid integer in {}: {e}", path.display()))
}

fn build_levels(maximum: u64) -> Vec<u64> {
    let mut levels = Vec::with_capacity(55);
    levels.push(1);
    for pct in [0.1_f64, 0.2, 0.5, 1.0] {
        levels.push(((maximum as f64) * pct / 100.0).round().max(1.0) as u64);
    }
    for pct in (2..=100).step_by(2) {
        levels.push(((maximum as f64) * (pct as f64) / 100.0).round().max(1.0) as u64);
    }
    levels.sort_unstable();
    levels.dedup();
    levels
}

fn compose_dim_shader(base_source: &str, factor: f64) -> Result<String, String> {
    let mut source = base_source.to_string();
    let version_re = Regex::new(r"(?m)^#version[^\n]*\n").map_err(|e| e.to_string())?;
    if let Some(m) = version_re.find(&source) {
        let ver = m.as_str().to_string();
        let without = format!("{}{}", &source[..m.start()], &source[m.end()..]);
        source = format!("{ver}{without}");
    }

    let out_re = Regex::new(r"out\s+vec4\s+(\w+)\s*;").map_err(|e| e.to_string())?;
    let color = out_re
        .captures(&source)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "gl_FragColor".to_string());

    let main_re = Regex::new(r"void\s+main\s*\(\s*\)").map_err(|e| e.to_string())?;
    if main_re.find(&source).is_none() {
        return Err("Cannot combine the current shader with dimming".to_string());
    }
    source = main_re.replace(&source, "void original_main()").into_owned();
    source.push_str(&format!(
        "\nvoid main() {{ original_main(); {color}.rgb *= {factor:.2}; }}\n"
    ));
    Ok(source)
}

fn apply_shader(
    hypr: &HyprClient,
    state_path: &Path,
    shader_file: &Path,
    factor: f64,
    base: &str,
) -> Result<(), String> {
    let active_path = if factor < 1.0 {
        let base_source = if base.is_empty() {
            PLAIN_SHADER.to_string()
        } else {
            fs::read_to_string(base)
                .map_err(|e| format!("failed to read shader {base}: {e}"))?
        };
        let composed = compose_dim_shader(&base_source, factor)?;
        write_atomic(shader_file, composed.as_bytes())
            .map_err(|e| format!("failed to write {}: {e}", shader_file.display()))?;
        shader_file.to_string_lossy().into_owned()
    } else {
        base.to_string()
    };

    let quoted_path = serde_json::to_string(&active_path).map_err(|e| e.to_string())?;
    hypr.eval(&format!(
        "hl.config({{ decoration = {{ screen_shader = {quoted_path} }} }})"
    ))?;

    let state = BrightnessState {
        factor,
        base: base.to_string(),
    };
    let state_json = serde_json::to_vec(&state).map_err(|e| e.to_string())?;
    write_atomic(&state_path.join("state.json"), &state_json)
        .map_err(|e| format!("failed to save state.json: {e}"))?;
    write_atomic(
        &state_path.join("shader-path"),
        format!("{active_path}\n").as_bytes(),
    )
    .map_err(|e| format!("failed to save shader-path: {e}"))?;
    Ok(())
}

fn format_label(factor: f64, target: u64, maximum: u64) -> String {
    if factor < 1.0 {
        format!("Night dim: {}%", (factor * 100.0).round() as u32)
    } else {
        let percent = (target as f64) * 100.0 / (maximum as f64);
        if percent < 0.1 {
            "<0.1%".to_string()
        } else {
            format!("{percent:.1}%")
        }
    }
}

fn run(action: &str) -> Result<(), String> {
    let dir = state_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("failed to create state dir: {e}"))?;
    let _lock = FileLock::acquire_exclusive(&dir.join("lock"))
        .map_err(|e| format!("failed to acquire lock: {e}"))?;

    let shader_file = dir.join("dim.glsl");
    let mut state = fs::read_to_string(dir.join("state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<BrightnessState>(&raw).ok())
        .unwrap_or_default();

    let hypr = HyprClient::from_env();
    let option_raw = hypr.get_option_json("decoration:screen_shader")?;
    let current_shader = serde_json::from_str::<HyprOptionStr>(&option_raw)
        .map_err(|e| format!("invalid getoption JSON: {e}"))?
        .str;

    if current_shader != shader_file.to_string_lossy() {
        state.factor = 1.0;
        state.base = if current_shader.is_empty() || current_shader == "[[EMPTY]]" {
            String::new()
        } else {
            current_shader
        };
    }

    let backlight = Path::new("/sys/class/backlight").join(DEVICE);
    let maximum = read_u64(&backlight.join("max_brightness"))?;
    let current = read_u64(&backlight.join("brightness"))?;
    let mut target = current;
    let levels = build_levels(maximum);

    match action {
        "down" => {
            if current <= 1 || state.factor < 1.0 {
                state.factor = ((state.factor - 0.1) * 100.0).round() / 100.0;
                if state.factor < 0.1 {
                    state.factor = 0.1;
                }
            } else {
                target = levels
                    .iter()
                    .copied()
                    .filter(|&v| v < current)
                    .max()
                    .unwrap_or(1);
            }
        }
        "up" => {
            if state.factor < 1.0 {
                state.factor = ((state.factor + 0.1) * 100.0).round() / 100.0;
                if state.factor > 1.0 {
                    state.factor = 1.0;
                }
            } else {
                target = levels
                    .iter()
                    .copied()
                    .filter(|&v| v > current)
                    .min()
                    .unwrap_or(maximum);
            }
        }
        "reset" => {
            state.factor = 1.0;
            let floor = ((maximum as f64) * 0.1).round() as u64;
            target = current.max(floor);
        }
        "night" => {
            state.base = if state.base == NIGHT_SHADER {
                String::new()
            } else {
                NIGHT_SHADER.to_string()
            };
        }
        _ => return Err("Use up, down, reset, or night".to_string()),
    }

    // Removing dimming before raising the backlight avoids a stale dark shader.
    apply_shader(&hypr, &dir, &shader_file, state.factor, &state.base)?;

    if target != current {
        let status = Command::new("brightnessctl")
            .args(["-q", "-d", DEVICE, "set", &target.to_string()])
            .status()
            .map_err(|e| format!("failed to execute brightnessctl: {e}"))?;
        if !status.success() {
            return Err(format!("brightnessctl exited with {status}"));
        }
    }

    if action == "night" {
        let body = if state.base.is_empty() {
            "Disabled"
        } else {
            "Enabled"
        };
        let _ = send_system("Night Mode", body);
    } else {
        let percent = ((target as f64) * 100.0 / (maximum as f64)).round() as u32;
        let label = format_label(state.factor, target, maximum);
        let _ = send_osd(OsdKind::Brightness, percent, false, &label);
    }

    Ok(())
}

fn main() -> ExitCode {
    let Some(action) = env::args().nth(1) else {
        eprintln!("Brightness: Use up, down, reset, or night");
        return ExitCode::FAILURE;
    };
    match run(&action) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Brightness: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_include_fine_low_steps_and_maximum() {
        let levels = build_levels(1000);
        assert_eq!(levels[0], 1);
        assert!(levels.contains(&2));
        assert!(levels.contains(&5));
        assert!(levels.contains(&10));
        assert!(levels.contains(&20));
        assert_eq!(*levels.last().unwrap(), 1000);
    }

    #[test]
    fn compose_dim_shader_keeps_version_at_top_and_scales_output() {
        let input = "/* comment */\n#version 300 es\nprecision mediump float;\nout vec4 finalColor;\nvoid main() { finalColor = vec4(1.0); }\n";
        let out = compose_dim_shader(input, 0.6).unwrap();
        assert!(out.starts_with("#version 300 es\n"));
        assert!(out.contains("void original_main()"));
        assert!(out.contains("finalColor.rgb *= 0.60;"));
    }

    #[test]
    fn label_formats_sub_percent_and_night_dim() {
        assert_eq!(format_label(0.8, 1, 10000), "Night dim: 80%");
        assert_eq!(format_label(1.0, 1, 10000), "<0.1%");
        assert_eq!(format_label(1.0, 2000, 10000), "20.0%");
    }
}
