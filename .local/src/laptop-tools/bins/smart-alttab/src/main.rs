use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use laptop_common::hypr::{write_atomic, HyprClient};
use laptop_common::lock::FileLock;
use serde::Deserialize;

const MINIMIZED_WS: &str = "special:minimized";

#[derive(Debug, Deserialize, Clone)]
struct WorkspaceRef {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct ActiveWindow {
    #[serde(default)]
    address: String,
    workspace: Option<WorkspaceRef>,
}

#[derive(Debug, Deserialize, Clone)]
struct Client {
    #[serde(default)]
    address: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    mapped: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    grouped: Vec<serde_json::Value>,
    workspace: Option<WorkspaceRef>,
    #[serde(rename = "focusHistoryID", default = "default_focus_history")]
    focus_history_id: i64,
}

fn default_focus_history() -> i64 {
    -1
}

impl Client {
    fn rank(&self) -> i64 {
        if self.focus_history_id >= 0 {
            self.focus_history_id
        } else {
            i64::MAX
        }
    }

    fn workspace_id(&self) -> i64 {
        self.workspace.as_ref().map(|w| w.id).unwrap_or(0)
    }

    fn workspace_name(&self) -> &str {
        self.workspace.as_ref().map(|w| w.name.as_str()).unwrap_or("")
    }

    fn is_eligible(&self) -> bool {
        self.mapped
            && (!self.hidden || !self.grouped.is_empty())
            && self.workspace_id() > 0
            && self.workspace_name() != MINIMIZED_WS
    }
}

struct SessionPaths {
    runtime_dir: PathBuf,
    uid: u32,
    lock_file: PathBuf,
    active_file: PathBuf,
}

impl SessionPaths {
    fn from_env() -> Self {
        let runtime_dir = env::var_os("ALTTAB_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .or_else(|| env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let uid = unsafe { libc::getuid() };
        let base = runtime_dir.join(format!("hypr-alttab-{uid}"));
        let lock_file = PathBuf::from(format!("{}.lock", base.display()));
        let active_file = PathBuf::from(format!("{}.active", base.display()));
        Self {
            runtime_dir,
            uid,
            lock_file,
            active_file,
        }
    }

    fn is_valid_session_dir(&self, dir: &Path) -> bool {
        let prefix = format!(
            "{}/hypr-alttab-session-{}.",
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
                "hypr-alttab-session-{}.{}-{}-{}",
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
        Err("exhausted session dir attempts".to_string())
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
    if let Some(v) = env::var_os("ALTTAB_THEME").filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".config")
        });
    config_home.join("rofi/alttab.rasi")
}

struct BuiltMenu {
    rofi_input: Vec<u8>,
    window_count: usize,
    initial_row: usize,
    initial_address: String,
}

struct MenuBuilder<'a> {
    active_ws: i64,
    initial_target: &'a str,
    rofi_input: Vec<u8>,
    rofi_row: usize,
    initial_row: usize,
    initial_address: String,
    first_address: String,
    window_count: usize,
}

impl<'a> MenuBuilder<'a> {
    fn push_clients(&mut self, list: &[&Client]) {
        for client in list {
            if !client.address.starts_with("0x") {
                continue;
            }
            let icon = sanitize_label(&client.class);
            let title = sanitize_label(&client.title);
            if self.first_address.is_empty() {
                self.first_address = client.address.clone();
            }
            self.window_count += 1;

            let ws_id = client.workspace_id();
            let display_text = if ws_id == self.active_ws {
                format!("  {icon}  ·  {}", truncate_chars(&title, 60))
            } else {
                format!("  [{ws_id}]  {icon}  ·  {}", truncate_chars(&title, 45))
            };

            let _ = write!(
                self.rofi_input,
                "{}\0display\x1f{}\x1finfo\x1f{}\x1ficon\x1f{}\n",
                client.address, display_text, client.address, icon
            );

            if !self.initial_target.is_empty() && client.address == self.initial_target {
                self.initial_row = self.rofi_row;
                self.initial_address = client.address.clone();
            }
            self.rofi_row += 1;
        }
    }
}

fn build_menu(clients: &[Client], original_address: &str, active_ws: i64, reverse: bool) -> BuiltMenu {
    let mut eligible: Vec<&Client> = clients.iter().filter(|c| c.is_eligible()).collect();
    eligible.sort_by_key(|c| c.rank());

    let choices: Vec<&Client> = eligible
        .iter()
        .copied()
        .filter(|c| c.address != original_address)
        .collect();
    let initial_target = if choices.is_empty() {
        ""
    } else if reverse {
        choices.last().unwrap().address.as_str()
    } else {
        choices[0].address.as_str()
    };

    let current: Vec<&Client> = eligible
        .iter()
        .copied()
        .filter(|c| c.workspace_id() == active_ws)
        .collect();
    let other: Vec<&Client> = eligible
        .iter()
        .copied()
        .filter(|c| c.workspace_id() != active_ws)
        .collect();

    let mut builder = MenuBuilder {
        active_ws,
        initial_target,
        rofi_input: Vec::with_capacity(2048),
        rofi_row: 0,
        initial_row: 0,
        initial_address: String::new(),
        first_address: String::new(),
        window_count: 0,
    };

    builder.push_clients(&current);
    if !other.is_empty() {
        let _ = write!(
            builder.rofi_input,
            "SEP\0display\x1f─── other workspaces ───\x1fnonselectable\x1ftrue\n"
        );
        builder.rofi_row += 1;
        builder.push_clients(&other);
    }

    if builder.initial_address.is_empty() {
        builder.initial_address = builder.first_address;
        builder.initial_row = 0;
    }

    BuiltMenu {
        rofi_input: builder.rofi_input,
        window_count: builder.window_count,
        initial_row: builder.initial_row,
        initial_address: builder.initial_address,
    }
}

fn cmd_activate(address: &str) -> Result<(), String> {
    if !address.starts_with("0x") {
        return Err("invalid address".to_string());
    }
    let hypr = HyprClient::from_env();
    let clients_raw = hypr.query_json("clients")?;
    let clients: Vec<Client> =
        serde_json::from_str(&clients_raw).map_err(|e| format!("invalid clients JSON: {e}"))?;
    let target_ws = clients
        .iter()
        .find(|c| c.address == address)
        .map(|c| c.workspace_id())
        .filter(|&id| id > 0)
        .ok_or_else(|| format!("window {address} not found on active workspace"))?;

    let lua = format!(
        r#"
    local source = hl.get_active_window()
    local mode = 0
    if source ~= nil and source.workspace ~= nil
        and source.workspace.id == {target_ws} then
        mode = source.fullscreen
    end
    hl.dispatch(hl.dsp.focus({{ workspace = {target_ws} }}))
    hl.dispatch(hl.dsp.focus({{ window = "address:{address}" }}))
    if mode == 1 or mode == 2 then
        hl.dispatch(hl.dsp.window.fullscreen({{
            window = "address:{address}",
            mode = mode == 1 and "maximized" or "fullscreen",
            action = "set",
        }}))
    end
"#
    );
    hypr.eval(&lua)?;
    Ok(())
}

fn cmd_hover(session_dir: &Path, raw_selection: &str) {
    let paths = SessionPaths::from_env();
    if !paths.is_valid_session_dir(session_dir) {
        return;
    }
    let selection = if raw_selection.starts_with("0x") {
        raw_selection.to_string()
    } else if let Some(info) = env::var("ROFI_INFO").ok().filter(|s| s.starts_with("0x")) {
        info
    } else {
        return;
    };

    let Ok(_hover_lock) = FileLock::acquire_exclusive(&session_dir.join("hover.lock")) else {
        return;
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let line = format!("{}-{}\t{}\n", std::process::id(), nanos, selection);
    let _ = write_atomic(&session_dir.join("selection"), line.as_bytes());
    drop(_hover_lock);

    if !session_dir.join("held").exists() {
        cmd_commit(Some(session_dir));
    }
}

fn cmd_commit(session_arg: Option<&Path>) {
    let paths = SessionPaths::from_env();
    // A live controller owns this lock; if try_exclusive succeeds, no controller is running.
    if let Ok(Some(_)) = FileLock::try_exclusive(&paths.lock_file) {
        return;
    }

    let session_dir = match session_arg {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => match fs::read_to_string(&paths.active_file) {
            Ok(s) => PathBuf::from(s.trim()),
            Err(_) => return,
        },
    };
    if !paths.is_valid_session_dir(&session_dir) {
        return;
    }

    let Ok(sel_raw) = fs::read_to_string(session_dir.join("selection")) else {
        return;
    };
    let Some((_, address)) = sel_raw.trim_end_matches('\n').split_once('\t') else {
        return;
    };
    if !address.starts_with("0x") {
        return;
    }

    let Ok(pid_raw) = fs::read_to_string(session_dir.join("rofi.pid")) else {
        return;
    };
    let Ok(rofi_pid) = pid_raw.trim().parse::<i32>() else {
        return;
    };
    if rofi_pid <= 1 || unsafe { libc::kill(rofi_pid, 0) } != 0 {
        return;
    }

    if fs::create_dir(session_dir.join("commit.claim")).is_err() {
        return;
    }
    let _ = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(session_dir.join("committed"));

    if let Ok(active) = fs::read_to_string(&paths.active_file) {
        if active.trim() == session_dir.to_string_lossy() {
            let _ = fs::remove_file(&paths.active_file);
        }
    }

    let original = fs::read_to_string(session_dir.join("original"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    unsafe {
        libc::kill(rofi_pid, libc::SIGTERM);
    }
    for _ in 0..100 {
        if unsafe { libc::kill(rofi_pid, 0) } != 0 {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    if cmd_activate(address).is_err() && original.starts_with("0x") && original != address {
        let _ = cmd_activate(&original);
    }

    let _ = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(session_dir.join("finished"));
}

fn cmd_release() {
    let paths = SessionPaths::from_env();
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
    cmd_commit(Some(&dir));
}

fn cmd_controller(reverse: bool) -> ExitCode {
    let paths = SessionPaths::from_env();
    let Ok(Some(_controller_lock)) = FileLock::try_exclusive(&paths.lock_file) else {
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

    if OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(session_dir.join("held"))
        .is_err()
    {
        return ExitCode::FAILURE;
    }

    if write_atomic(
        &paths.active_file,
        format!("{}\n", session_dir.display()).as_bytes(),
    )
    .is_err()
    {
        return ExitCode::FAILURE;
    }

    let hypr = HyprClient::from_env();
    let Ok(active_raw) = hypr.query_json("activewindow") else {
        return ExitCode::FAILURE;
    };
    let Ok(clients_raw) = hypr.query_json("clients") else {
        return ExitCode::FAILURE;
    };
    let Ok(active_win) = serde_json::from_str::<ActiveWindow>(&active_raw) else {
        return ExitCode::FAILURE;
    };
    let Ok(clients) = serde_json::from_str::<Vec<Client>>(&clients_raw) else {
        return ExitCode::FAILURE;
    };

    let original_address = active_win.address;
    let active_ws = active_win.workspace.map(|w| w.id).unwrap_or(0);
    let _ = fs::write(
        session_dir.join("original"),
        format!("{original_address}\n"),
    );

    let menu = build_menu(&clients, &original_address, active_ws, reverse);
    if menu.window_count < 2 && original_address.starts_with("0x") {
        return ExitCode::SUCCESS;
    }
    if menu.initial_address.is_empty() {
        return ExitCode::SUCCESS;
    }

    let initial_sel = format!("initial-{}\t{}\n", std::process::id(), menu.initial_address);
    if write_atomic(&session_dir.join("selection"), initial_sel.as_bytes()).is_err() {
        return ExitCode::FAILURE;
    }
    cmd_hover(&session_dir, &menu.initial_address);

    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("smart-alttab"));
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
            "-kb-row-down",
            "Alt+Tab,Tab,Down,Control+n",
            "-kb-row-up",
            "Alt+ISO_Left_Tab,ISO_Left_Tab,Up,Control+p",
            "-kb-element-next",
            "",
            "-kb-element-prev",
            "",
            "-no-custom",
            "-p",
            "",
            "-selected-row",
            &menu.initial_row.to_string(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("smart-alttab: failed to start rofi: {e}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&menu.rofi_input);
    }

    let rofi_pid = child.id() as i32;
    cleanup.rofi_pid = Some(rofi_pid);
    let _ = fs::write(session_dir.join("rofi.pid"), format!("{rofi_pid}\n"));

    if !session_dir.join("held").exists() {
        cmd_commit(Some(&session_dir));
    }

    let output = match child.wait_with_output() {
        Ok(o) => o,
        Err(_) => return ExitCode::FAILURE,
    };

    if session_dir.join("committed").exists() {
        for _ in 0..200 {
            if session_dir.join("finished").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        return ExitCode::SUCCESS;
    }

    let selected = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() && selected.starts_with("0x") {
        if cmd_activate(&selected).is_err() && original_address.starts_with("0x") {
            let _ = cmd_activate(&original_address);
        }
    } else if original_address.starts_with("0x") {
        let _ = cmd_activate(&original_address);
    }

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => cmd_controller(false),
        Some("--reverse") => cmd_controller(true),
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
        Some("commit") => {
            cmd_commit(args.get(1).map(Path::new));
            ExitCode::SUCCESS
        }
        Some("activate") => {
            let addr = args
                .get(1)
                .cloned()
                .or_else(|| env::var("ROFI_INFO").ok())
                .unwrap_or_default();
            if cmd_activate(&addr).is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some(other) => {
            eprintln!("smart-alttab: unknown argument '{other}'");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_clients() -> Vec<Client> {
        serde_json::from_str(
            r#"[
              {"address":"0xa","class":"Current","title":"Current window","mapped":true,"hidden":false,"workspace":{"id":1,"name":"1"},"focusHistoryID":0},
              {"address":"0xb","class":"Browser","title":"Duplicate title","mapped":true,"hidden":false,"workspace":{"id":1,"name":"1"},"focusHistoryID":1},
              {"address":"0xc","class":"Browser","title":"Duplicate title","mapped":true,"hidden":false,"workspace":{"id":2,"name":"2"},"focusHistoryID":2},
              {"address":"0xd","class":"Hidden","title":"Minimized","mapped":true,"hidden":false,"workspace":{"id":-99,"name":"special:minimized"},"focusHistoryID":3},
              {"address":"0xe","class":"Hidden","title":"Hidden group member","mapped":true,"hidden":true,"workspace":{"id":1,"name":"1"},"focusHistoryID":4}
            ]"#,
        )
        .unwrap()
    }

    #[test]
    fn filters_minimized_and_hidden_and_picks_previous_mru() {
        let menu = build_menu(&sample_clients(), "0xa", 1, false);
        let text = String::from_utf8_lossy(&menu.rofi_input);
        assert_eq!(menu.window_count, 3);
        assert_eq!(menu.initial_address, "0xb");
        assert_eq!(menu.initial_row, 1);
        assert!(!text.contains("0xd"));
        assert!(!text.contains("0xe"));
        assert!(text.contains("─── other workspaces ───"));
    }

    #[test]
    fn reverse_picks_oldest_eligible_choice() {
        let menu = build_menu(&sample_clients(), "0xa", 1, true);
        assert_eq!(menu.initial_address, "0xc");
    }

    #[test]
    fn grouped_hidden_tab_remains_eligible() {
        let mut clients = sample_clients();
        clients[4].grouped = vec![serde_json::json!("0xa"), serde_json::json!("0xe")];
        let menu = build_menu(&clients, "0xa", 1, false);
        let text = String::from_utf8_lossy(&menu.rofi_input);
        assert!(text.contains("0xe"));
    }
}
