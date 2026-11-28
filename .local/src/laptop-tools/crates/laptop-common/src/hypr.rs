use std::env;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;

/// Client for Hyprland IPC via direct UNIX socket, with `hyprctl` fallback for mocked tests.
#[derive(Debug, Clone)]
pub struct HyprClient {
    socket_path: Option<PathBuf>,
}

impl HyprClient {
    /// Discover the Hyprland UNIX socket unless test mocks are active.
    pub fn from_env() -> Self {
        let mock_active = env::var_os("MOCK_HYPRCTL_LOG")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        if mock_active {
            return Self { socket_path: None };
        }
        let socket_path = Self::discover_socket();
        Self { socket_path }
    }

    fn discover_socket() -> Option<PathBuf> {
        let sig = env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        if sig.is_empty() {
            return None;
        }
        let runtime = env::var_os("XDG_RUNTIME_DIR")?;
        let mut path = PathBuf::from(runtime);
        path.push("hypr");
        path.push(sig);
        path.push(".socket.sock");
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    /// Execute a JSON query such as `activewindow`, `clients`, `monitors`, `cursorpos`.
    pub fn query_json(&self, endpoint: &str) -> Result<String, String> {
        match &self.socket_path {
            Some(path) => Self::send_socket(path, &format!("j/{endpoint}")),
            None => Self::run_hyprctl(&[endpoint, "-j"]),
        }
    }

    /// Query a single Hyprland option as JSON.
    pub fn get_option_json(&self, option: &str) -> Result<String, String> {
        match &self.socket_path {
            Some(path) => Self::send_socket(path, &format!("j/getoption {option}")),
            None => Self::run_hyprctl(&["-j", "getoption", option]),
        }
    }

    /// Evaluate Lua code inside Hyprland's Lua runtime.
    pub fn eval(&self, lua: &str) -> Result<String, String> {
        let reply = match &self.socket_path {
            Some(path) => Self::send_socket(path, &format!("eval {lua}"))?,
            None => Self::run_hyprctl(&["eval", lua])?,
        };
        let trimmed = reply.trim();
        if !trimmed.is_empty() && trimmed != "ok" {
            return Err(trimmed.to_string());
        }
        Ok(trimmed.to_string())
    }

    fn send_socket(path: &PathBuf, payload: &str) -> Result<String, String> {
        let mut stream = UnixStream::connect(path)
            .map_err(|e| format!("failed to connect to {}: {e}", path.display()))?;
        stream
            .write_all(payload.as_bytes())
            .map_err(|e| format!("failed to write to Hyprland socket: {e}"))?;
        stream
            .shutdown(Shutdown::Write)
            .map_err(|e| format!("failed to shutdown Hyprland socket write half: {e}"))?;
        let mut out = String::new();
        stream
            .read_to_string(&mut out)
            .map_err(|e| format!("failed to read Hyprland socket reply: {e}"))?;
        Ok(out)
    }

    fn run_hyprctl(args: &[&str]) -> Result<String, String> {
        let out = Command::new("hyprctl")
            .args(args)
            .output()
            .map_err(|e| format!("failed to run hyprctl: {e}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!("hyprctl {:?} failed: {}", args, stderr.trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// Write bytes atomically via a temporary sibling file and rename.
pub fn write_atomic(target: &std::path::Path, data: &[u8]) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing parent directory"))?;
    std::fs::create_dir_all(parent)?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tmp");
    let tmp = parent.join(format!(".{name}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, data)?;
    if let Err(err) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}
