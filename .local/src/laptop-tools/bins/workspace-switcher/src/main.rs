use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use laptop_common::hypr::{write_atomic, HyprClient};
use laptop_common::lock::FileLock;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct ActiveWorkspace {
    id: i64,
}

#[derive(Debug, Deserialize, Clone)]
struct Workspace {
    id: i64,
    #[serde(default)]
    windows: u32,
    #[serde(default)]
    lastwindowtitle: String,
}

struct Paths {
    runtime_dir: PathBuf,
    uid: u32,
    lock_file: PathBuf,
    active_file: PathBuf,
}

impl Paths {
    fn from_env() -> Self {
        let runtime_dir = env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let uid = unsafe { libc::getuid() };
        let lock_file = runtime_dir.join(format!("hypr-workspace-switcher-{uid}.lock"));
        let active_file = runtime_dir.join(format!("hypr-workspace-active-{uid}"));
        Self {
            runtime_dir,
            uid,
            lock_file,
            active_file,
        }
    }

    fn is_valid_session_dir(&self, dir: &Path) -> bool {
        let prefix = format!(
            "{}/hypr-workspace-session-{}.",
            self.runtime_dir.display(),
            self.uid
        );
        dir.to_string_lossy().starts_with(&prefix) && dir.is_dir()
    }

    fn create_session_dir(&self) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.runtime_dir)
            .map_err(|e| format!("failed to create runtime dir: {e}"))?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for attempt in 0..32_u32 {
            let candidate = self.runtime_dir.join(format!(
                "hypr-workspace-session-{}.{}-{}-{}",
                self.uid,
                std::process::id(),
                nanos,
                attempt
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => return Ok(candidate),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("failed to create session dir: {e}")),
            }
        }
        Err("exhausted workspace session dir attempts".to_string())
    }
}

struct SessionCleanup {
    session_dir: PathBuf,
    active_file: PathBuf,
    rofi_pid: Option<i32>,
}

impl Drop for SessionCleanup {
    fn drop(&mut self) {
        if let Some(pid) = self.rofi_pid {
            if pid > 1 && unsafe { libc::kill(pid, 0) } == 0 {
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
        }
        if let Ok(active) = fs::read_to_string(&self.active_file) {
            if active.trim() == self.session_dir.to_string_lossy() {
                let _ = fs::remove_file(&self.active_file);
            }
        }
        let _ = fs::remove_dir_all(&self.session_dir);
    }
}

fn sanitize_label(value: &str) -> String {
    value.replace('\\', "∖").replace('"', "″")
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn theme_path() -> PathBuf {
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".config")
        });
    config_home.join("rofi/alttab.rasi")
}

fn parse_workspace_selection(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if let Ok(id) = trimmed.parse::<i64>() {
        if id > 0 {
            return Some(id);
        }
    }
    let rest = trimmed.strip_prefix("Workspace")?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i64>().ok().filter(|&id| id > 0)
}

fn build_rofi_input(workspaces: &[Workspace], active_id: i64) -> Vec<u8> {
    let mut eligible: Vec<&Workspace> = workspaces.iter().filter(|w| w.id > 0).collect();
    eligible.sort_by_key(|w| (w.id != active_id, w.id));

    let mut out = Vec::with_capacity(1024);
    for ws in eligible {
        let title = truncate_chars(&sanitize_label(&ws.lastwindowtitle), 52);
        let _ = write!(
            out,
            "{}\0display\x1f  Workspace {}  ·  {} window(s)  ·  {}\x1ficon\x1fview-grid-symbolic\n",
            ws.id, ws.id, ws.windows, title
        );
    }
    out
}

fn hover_delay() -> Duration {
    let secs = env::var("WORKSPACE_HOVER_DELAY")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|&v| v >= 0.0)
        .unwrap_or(1.0);
    Duration::from_secs_f64(secs)
}

fn focus_workspace(hypr: &HyprClient, id: i64) -> Result<(), String> {
    hypr.eval(&format!("hl.dispatch(hl.dsp.focus({{ workspace = {id} }}))"))?;
    Ok(())
}

fn send_ctl(session_dir: &Path, msg: &str) {
    let sock = session_dir.join("ctl.sock");
    if let Ok(mut stream) = UnixStream::connect(sock) {
        let _ = stream.write_all(msg.as_bytes());
    }
}

fn cmd_hover(session_dir: &Path, selection: &str) {
    let paths = Paths::from_env();
    if !paths.is_valid_session_dir(session_dir) {
        return;
    }
    let Some(ws) = parse_workspace_selection(selection) else {
        return;
    };
    send_ctl(session_dir, &format!("H:{ws}\n"));
}

fn cmd_release() {
    let paths = Paths::from_env();
    let mut session_dir: Option<PathBuf> = None;

    for _ in 0..40 {
        if let Ok(raw) = fs::read_to_string(&paths.active_file) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                session_dir = Some(PathBuf::from(trimmed));
                break;
            }
        }
        if let Ok(Some(_)) = FileLock::try_exclusive(&paths.lock_file) {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }

    let Some(dir) = session_dir else {
        return;
    };
    if !paths.is_valid_session_dir(&dir) {
        return;
    }

    let _ = fs::remove_file(dir.join("held"));
    send_ctl(&dir, "R\n");
}

fn cmd_controller() -> ExitCode {
    let paths = Paths::from_env();
    let Ok(Some(_lock)) = FileLock::try_exclusive(&paths.lock_file) else {
        return ExitCode::SUCCESS;
    };

    let Ok(session_dir) = paths.create_session_dir() else {
        return ExitCode::FAILURE;
    };
    let mut cleanup = SessionCleanup {
        session_dir: session_dir.clone(),
        active_file: paths.active_file.clone(),
        rofi_pid: None,
    };

    let held_file = session_dir.join("held");
    if OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&held_file)
        .is_err()
    {
        return ExitCode::FAILURE;
    }

    let sock_path = session_dir.join("ctl.sock");
    let Ok(listener) = UnixListener::bind(&sock_path) else {
        return ExitCode::FAILURE;
    };
    let _ = listener.set_nonblocking(true);

    if write_atomic(
        &paths.active_file,
        format!("{}\n", session_dir.display()).as_bytes(),
    )
    .is_err()
    {
        return ExitCode::FAILURE;
    }

    let hypr = HyprClient::from_env();
    let Ok(active_raw) = hypr.query_json("activeworkspace") else {
        return ExitCode::FAILURE;
    };
    let Ok(workspaces_raw) = hypr.query_json("workspaces") else {
        return ExitCode::FAILURE;
    };
    let Ok(active_ws) = serde_json::from_str::<ActiveWorkspace>(&active_raw) else {
        return ExitCode::FAILURE;
    };
    let Ok(workspaces) = serde_json::from_str::<Vec<Workspace>>(&workspaces_raw) else {
        return ExitCode::FAILURE;
    };

    let rofi_input = build_rofi_input(&workspaces, active_ws.id);
    if rofi_input.is_empty() {
        return ExitCode::SUCCESS;
    }

    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("workspace-switcher"));
    let hover_cmd = format!(
        "{} hover \"{}\" \"{{entry}}\"",
        exe.display(),
        session_dir.display()
    );
    let theme = theme_path();

    let mut child = match Command::new("rofi")
        .args([
            "-dmenu",
            "-i",
            "-theme",
            &theme.to_string_lossy(),
            "-show-icons",
            "-hover-select",
            "-on-selection-changed",
            &hover_cmd,
            "-no-custom",
            "-p",
            "",
            "-selected-row",
            "0",
            "-kb-row-down",
            "Super+Tab,Tab,Down,Control+n",
            "-kb-row-up",
            "Super+ISO_Left_Tab,ISO_Left_Tab,Up,Control+p",
            "-kb-element-next",
            "",
            "-kb-element-prev",
            "",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("workspace-switcher: failed to spawn rofi: {e}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&rofi_input);
    }

    let rofi_pid = child.id() as i32;
    cleanup.rofi_pid = Some(rofi_pid);

    let stop_flag = Arc::new(AtomicBool::new(false));
    let committed_by_hover = Arc::new(AtomicBool::new(false));
    let stop_watcher = Arc::clone(&stop_flag);
    let committed_watcher = Arc::clone(&committed_by_hover);
    let held_watcher = held_file.clone();
    let delay = hover_delay();
    let hypr_watcher = hypr.clone();

    let watcher = thread::spawn(move || {
        let mut selected = active_ws.id;
        let mut changed_at = Instant::now();
        let mut held = held_watcher.exists();

        while !stop_watcher.load(Ordering::Relaxed) {
            while let Ok((mut stream, _)) = listener.accept() {
                let mut buf = String::new();
                if stream.read_to_string(&mut buf).is_ok() {
                    for line in buf.lines() {
                        if let Some(ws_str) = line.strip_prefix("H:") {
                            if let Ok(ws) = ws_str.trim().parse::<i64>() {
                                selected = ws;
                                changed_at = Instant::now();
                            }
                        } else if line == "R" {
                            held = false;
                        }
                    }
                }
            }

            if held && !held_watcher.exists() {
                held = false;
            }

            if !held && changed_at.elapsed() >= delay {
                committed_watcher.store(true, Ordering::SeqCst);
                unsafe {
                    libc::kill(rofi_pid, libc::SIGTERM);
                }
                for _ in 0..100 {
                    if unsafe { libc::kill(rofi_pid, 0) } != 0 {
                        break;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                let _ = focus_workspace(&hypr_watcher, selected);
                break;
            }

            thread::sleep(Duration::from_millis(25));
        }
    });

    let output = child.wait_with_output();
    stop_flag.store(true, Ordering::SeqCst);
    let _ = watcher.join();

    if committed_by_hover.load(Ordering::SeqCst) {
        return ExitCode::SUCCESS;
    }

    if let Ok(out) = output {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Ok(selected) = text.trim().parse::<i64>() {
                if selected > 0 {
                    let _ = focus_workspace(&hypr, selected);
                }
            }
        }
    }

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => cmd_controller(),
        Some("release") => {
            cmd_release();
            ExitCode::SUCCESS
        }
        Some("hover") => {
            if let (Some(dir), Some(sel)) = (args.get(1), args.get(2)) {
                cmd_hover(Path::new(dir), sel);
            }
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("workspace-switcher: unknown argument '{other}'");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numeric_and_formatted_workspace_selections() {
        assert_eq!(parse_workspace_selection("3"), Some(3));
        assert_eq!(
            parse_workspace_selection("  Workspace 12  ·  2 window(s)  ·  kitty"),
            Some(12)
        );
        assert_eq!(parse_workspace_selection("invalid"), None);
    }

    #[test]
    fn sorts_active_workspace_first_and_excludes_special_workspaces() {
        let list = vec![
            Workspace {
                id: -99,
                windows: 1,
                lastwindowtitle: "Minimized".into(),
            },
            Workspace {
                id: 3,
                windows: 2,
                lastwindowtitle: "Docs".into(),
            },
            Workspace {
                id: 1,
                windows: 1,
                lastwindowtitle: "Term".into(),
            },
            Workspace {
                id: 2,
                windows: 4,
                lastwindowtitle: "Code".into(),
            },
        ];
        let rendered = String::from_utf8(build_rofi_input(&list, 2)).unwrap();
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("2\0"));
        assert!(lines[1].starts_with("1\0"));
        assert!(lines[2].starts_with("3\0"));
    }
}
