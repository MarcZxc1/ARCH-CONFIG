use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use laptop_common::hypr::write_atomic;
use laptop_common::sqlite::{SqliteDb, SQLITE_ROW};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const FIVE_HOURS_SECS: i64 = 5 * 3600;
pub const SEVEN_DAYS_SECS: i64 = 7 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentId {
    Codex,
    Copilot,
    Agy,
    Opencode,
    Kiro,
}

impl AgentId {
    pub fn key(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Copilot => "copilot",
            Self::Agy => "agy",
            Self::Opencode => "opencode",
            Self::Kiro => "kiro",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI",
            Self::Copilot => "Copilot CLI",
            Self::Agy => "Agy CLI",
            Self::Opencode => "OpenCode",
            Self::Kiro => "Kiro CLI",
        }
    }

    pub fn default_unit(self) -> &'static str {
        match self {
            Self::Codex => "%",
            Self::Copilot => "AIC",
            Self::Agy => "tok",
            Self::Opencode => "tok",
            Self::Kiro => "cr",
        }
    }

    /// Default (5h_limit, 7d_limit) for rolling window percentage calculation.
    pub fn default_window_limits(self) -> (f64, f64) {
        match self {
            Self::Codex => (100.0, 100.0),
            // Copilot CLI: minimum session cap is 30 AIC (`copilot help limits`), weekly 150 AIC
            Self::Copilot => (30.0, 150.0),
            // Agy CLI: rolling 5h active token window (5M input+output) and 7d window (50M)
            Self::Agy => (5_000_000.0, 50_000_000.0),
            // OpenCode: rolling 5h token window (1M) and 7d window (5M)
            Self::Opencode => (1_000_000.0, 5_000_000.0),
            // Kiro CLI: rolling 5h credits (10 cr) and 7d credits (50 cr)
            Self::Kiro => (10.0, 50.0),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "codex" | "codex-cli" => Some(Self::Codex),
            "copilot" | "copilot-cli" | "gh-copilot" => Some(Self::Copilot),
            "agy" | "agy-cli" | "antigravity" => Some(Self::Agy),
            "opencode" | "open-code" => Some(Self::Opencode),
            "kiro" | "kiro-cli" => Some(Self::Kiro),
            _ => None,
        }
    }
}

/// Rolling 5h and 7d window usage and reset timestamps (Unix epoch seconds).
#[derive(Debug, Clone, Default, Serialize)]
pub struct WindowUsage {
    pub used_5h: f64,
    pub resets_at_5h: Option<i64>,
    pub used_7d: f64,
    pub resets_at_7d: Option<i64>,
    pub total_all_time: f64,
    pub extra_label: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CodexQuota {
    pub plan_type: Option<String>,
    pub primary_left_pct: Option<f64>,
    pub primary_resets_at: Option<i64>,
    pub secondary_left_pct: Option<f64>,
    pub secondary_resets_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CollectedAll {
    pub now_epoch: i64,
    pub codex: CodexQuota,
    pub copilot: WindowUsage,
    pub agy: WindowUsage,
    pub opencode: WindowUsage,
    pub kiro: WindowUsage,
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn collect_jsonl_files(dir: &Path, out: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_jsonl_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((mtime, path));
        }
    }
}

pub fn parse_codex_rate_limits(line: &str) -> Option<CodexQuota> {
    let val: Value = serde_json::from_str(line).ok()?;
    let payload = val.get("payload")?;
    if payload.get("type")?.as_str()? != "token_count" {
        return None;
    }
    let rl = payload.get("rate_limits")?;
    let primary = rl.get("primary");
    let secondary = rl.get("secondary");
    Some(CodexQuota {
        plan_type: rl
            .get("plan_type")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        primary_left_pct: primary
            .and_then(|p| p.get("used_percent"))
            .and_then(|v| v.as_f64())
            .map(|u| (100.0 - u).clamp(0.0, 100.0)),
        primary_resets_at: primary
            .and_then(|p| p.get("resets_at"))
            .and_then(|v| v.as_i64()),
        secondary_left_pct: secondary
            .and_then(|s| s.get("used_percent"))
            .and_then(|v| v.as_f64())
            .map(|u| (100.0 - u).clamp(0.0, 100.0)),
        secondary_resets_at: secondary
            .and_then(|s| s.get("resets_at"))
            .and_then(|v| v.as_i64()),
    })
}

pub fn collect_codex(home: &Path) -> CodexQuota {
    let sessions_dir = home.join(".codex/sessions");
    let mut files = Vec::new();
    collect_jsonl_files(&sessions_dir, &mut files);
    files.sort_by(|a, b| b.0.cmp(&a.0));

    for (_, path) in files.iter().take(15) {
        let Ok(file) = File::open(path) else {
            continue;
        };
        let reader = BufReader::new(file);
        let mut file_latest: Option<CodexQuota> = None;
        for line in reader.lines().map_while(Result::ok) {
            if line.contains("rate_limits") {
                if let Some(q) = parse_codex_rate_limits(&line) {
                    file_latest = Some(q);
                }
            }
        }
        if let Some(found) = file_latest {
            return found;
        }
    }
    CodexQuota::default()
}

fn parse_iso_utc_epoch(raw: &str) -> Option<i64> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.timestamp());
    }
    // Fallback for SQLite `YYYY-MM-DD HH:MM:SS` or `YYYY-MM-DDTHH:MM:SS.sssZ`
    let normalized = if raw.contains('T') {
        raw.to_string()
    } else {
        raw.replacen(' ', "T", 1)
    };
    DateTime::parse_from_rfc3339(&normalized)
        .ok()
        .map(|dt| dt.timestamp())
}

pub fn collect_copilot(home: &Path, now_epoch: i64) -> WindowUsage {
    let db_path = home.join(".copilot/session-store.db");
    let Ok(db) = SqliteDb::open_readonly(&db_path) else {
        return WindowUsage::default();
    };
    let since_5h = DateTime::<Utc>::from_timestamp(now_epoch - FIVE_HOURS_SECS, 0)
        .unwrap_or_default()
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    let since_7d = DateTime::<Utc>::from_timestamp(now_epoch - SEVEN_DAYS_SECS, 0)
        .unwrap_or_default()
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();

    let sql = format!(
        "SELECT
            coalesce(sum(CASE WHEN created_at >= '{since_5h}' THEN coalesce(total_nano_aiu, 0) ELSE 0 END), 0) / 1e9,
            min(CASE WHEN created_at >= '{since_5h}' THEN created_at ELSE NULL END),
            coalesce(sum(CASE WHEN created_at >= '{since_7d}' THEN coalesce(total_nano_aiu, 0) ELSE 0 END), 0) / 1e9,
            min(CASE WHEN created_at >= '{since_7d}' THEN created_at ELSE NULL END),
            coalesce(sum(coalesce(total_nano_aiu, 0)), 0) / 1e9,
            coalesce(sum(CASE WHEN created_at >= '{since_7d}' THEN coalesce(request_multiplier, 0) ELSE 0 END), 0)
         FROM assistant_usage_events"
    );
    let Ok(stmt) = db.prepare(&sql) else {
        return WindowUsage::default();
    };
    if stmt.step() != SQLITE_ROW {
        return WindowUsage::default();
    }
    let used_5h = stmt.col_f64(0);
    let min_5h = stmt.col_text(1).and_then(|s| parse_iso_utc_epoch(&s));
    let used_7d = stmt.col_f64(2);
    let min_7d = stmt.col_text(3).and_then(|s| parse_iso_utc_epoch(&s));
    let total_all_time = stmt.col_f64(4);
    let reqs_7d = stmt.col_f64(5);

    WindowUsage {
        used_5h,
        resets_at_5h: min_5h.map(|ts| ts + FIVE_HOURS_SECS),
        used_7d,
        resets_at_7d: min_7d.map(|ts| ts + SEVEN_DAYS_SECS),
        total_all_time,
        extra_label: format!("{reqs_7d:.0} reqs (7d)"),
    }
}

pub fn collect_opencode(home: &Path, now_epoch: i64) -> WindowUsage {
    let db_path = home.join(".local/share/opencode/opencode.db");
    let Ok(db) = SqliteDb::open_readonly(&db_path) else {
        return WindowUsage::default();
    };
    let since_5h_ms = (now_epoch - FIVE_HOURS_SECS) * 1000;
    let since_7d_ms = (now_epoch - SEVEN_DAYS_SECS) * 1000;

    let sql = format!(
        "SELECT
            coalesce(sum(CASE WHEN time_created >= {since_5h_ms} THEN coalesce(json_extract(data,'$.tokens.input'),0) + coalesce(json_extract(data,'$.tokens.output'),0) + coalesce(json_extract(data,'$.tokens.reasoning'),0) ELSE 0 END), 0),
            min(CASE WHEN time_created >= {since_5h_ms} THEN time_created ELSE NULL END),
            coalesce(sum(CASE WHEN time_created >= {since_7d_ms} THEN coalesce(json_extract(data,'$.tokens.input'),0) + coalesce(json_extract(data,'$.tokens.output'),0) + coalesce(json_extract(data,'$.tokens.reasoning'),0) ELSE 0 END), 0),
            min(CASE WHEN time_created >= {since_7d_ms} THEN time_created ELSE NULL END),
            coalesce(sum(coalesce(json_extract(data,'$.tokens.input'),0) + coalesce(json_extract(data,'$.tokens.output'),0) + coalesce(json_extract(data,'$.tokens.reasoning'),0)), 0),
            coalesce(sum(CASE WHEN time_created >= {since_7d_ms} THEN coalesce(json_extract(data,'$.cost'),0) ELSE 0 END), 0)
         FROM message
         WHERE json_extract(data, '$.role') = 'assistant'"
    );
    let Ok(stmt) = db.prepare(&sql) else {
        return WindowUsage::default();
    };
    if stmt.step() != SQLITE_ROW {
        return WindowUsage::default();
    }
    let used_5h = stmt.col_f64(0);
    let min_5h_ms = stmt.col_i64(1);
    let used_7d = stmt.col_f64(2);
    let min_7d_ms = stmt.col_i64(3);
    let total_all_time = stmt.col_f64(4);
    let cost_7d = stmt.col_f64(5);

    WindowUsage {
        used_5h,
        resets_at_5h: (min_5h_ms > 0).then(|| (min_5h_ms / 1000) + FIVE_HOURS_SECS),
        used_7d,
        resets_at_7d: (min_7d_ms > 0).then(|| (min_7d_ms / 1000) + SEVEN_DAYS_SECS),
        total_all_time,
        extra_label: format!("${cost_7d:.2} (7d)"),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AgyStepCacheEntry {
    mtime_sec: u64,
    size: u64,
    last_model: Option<String>,
    /// Pairs of (epoch_seconds, input_plus_output_tokens)
    steps: Vec<(i64, u64)>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct AgyStepCache {
    files: BTreeMap<String, AgyStepCacheEntry>,
}

fn agy_cache_path(home: &Path) -> PathBuf {
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache"));
    base.join("ai-usage/agy-steps-v2.json")
}

pub fn parse_agy_step_line(line: &str) -> Option<(i64, u64, Option<String>)> {
    if !line.contains("\"input_tokens\"") {
        return None;
    }
    let val: Value = serde_json::from_str(line).ok()?;
    let inp = val.get("input_tokens")?.as_u64()?;
    let out = val.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
    let created = val.get("created_at").and_then(|v| v.as_str())?;
    let epoch = parse_iso_utc_epoch(created)?;
    let model = val
        .get("model")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((epoch, inp.saturating_add(out), model))
}

pub fn collect_agy(home: &Path, now_epoch: i64) -> WindowUsage {
    let since_5h = now_epoch - FIVE_HOURS_SECS;
    let since_7d = now_epoch - SEVEN_DAYS_SECS;

    let cache_file = agy_cache_path(home);
    let mut cache: AgyStepCache = fs::read_to_string(&cache_file)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let mut cache_dirty = false;

    let brain_dir = home.join(".gemini/antigravity-cli/brain");
    let Ok(entries) = fs::read_dir(&brain_dir) else {
        return WindowUsage::default();
    };

    let mut used_5h: u64 = 0;
    let mut min_5h: Option<i64> = None;
    let mut used_7d: u64 = 0;
    let mut min_7d: Option<i64> = None;
    let mut total_7d_files_tokens: u64 = 0;
    let mut latest_mtime = 0_u64;
    let mut last_model: Option<String> = None;

    for entry in entries.flatten() {
        let transcript = entry
            .path()
            .join(".system_generated/logs/transcript.jsonl");
        let Ok(meta) = fs::metadata(&transcript) else {
            continue;
        };
        let mtime_sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if (mtime_sec as i64) < since_7d {
            continue;
        }
        let size = meta.len();
        let key = entry.file_name().to_string_lossy().into_owned();

        let entry_data = match cache.files.get(&key) {
            Some(cached) if cached.mtime_sec == mtime_sec && cached.size == size => cached.clone(),
            _ => {
                let mut rebuilt = AgyStepCacheEntry {
                    mtime_sec,
                    size,
                    last_model: None,
                    steps: Vec::new(),
                };
                if let Ok(file) = File::open(&transcript) {
                    let reader = BufReader::new(file);
                    for line in reader.lines().map_while(Result::ok) {
                        if let Some((epoch, tok, model)) = parse_agy_step_line(&line) {
                            rebuilt.steps.push((epoch, tok));
                            if model.is_some() {
                                rebuilt.last_model = model;
                            }
                        }
                    }
                }
                cache.files.insert(key, rebuilt.clone());
                cache_dirty = true;
                rebuilt
            }
        };

        for &(epoch, tok) in &entry_data.steps {
            total_7d_files_tokens = total_7d_files_tokens.saturating_add(tok);
            if epoch >= since_7d {
                used_7d = used_7d.saturating_add(tok);
                min_7d = Some(min_7d.map_or(epoch, | cur| cur.min(epoch)));
            }
            if epoch >= since_5h {
                used_5h = used_5h.saturating_add(tok);
                min_5h = Some(min_5h.map_or(epoch, |cur| cur.min(epoch)));
            }
        }
        if mtime_sec >= latest_mtime && entry_data.last_model.is_some() {
            latest_mtime = mtime_sec;
            last_model = entry_data.last_model;
        }
    }

    if cache_dirty {
        if let Ok(bytes) = serde_json::to_vec(&cache) {
            let _ = write_atomic(&cache_file, &bytes);
        }
    }

    WindowUsage {
        used_5h: used_5h as f64,
        resets_at_5h: min_5h.map(|ts| ts + FIVE_HOURS_SECS),
        used_7d: used_7d as f64,
        resets_at_7d: min_7d.map(|ts| ts + SEVEN_DAYS_SECS),
        total_all_time: total_7d_files_tokens as f64,
        extra_label: last_model.unwrap_or_else(|| "gemini".to_string()),
    }
}

pub fn parse_kiro_conversation_credits(raw_json: &str) -> (u64, f64) {
    let Ok(val) = serde_json::from_str::<Value>(raw_json) else {
        return (0, 0.0);
    };
    let turns = val
        .get("history")
        .and_then(|h| h.as_array())
        .map(|a| a.len() as u64)
        .unwrap_or(0);
    let credits = val
        .get("user_turn_metadata")
        .and_then(|m| m.get("usage_info"))
        .and_then(|u| u.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("value").and_then(|v| v.as_f64()))
                .sum::<f64>()
        })
        .unwrap_or(0.0);
    (turns, credits)
}

pub fn collect_kiro(home: &Path, now_epoch: i64) -> WindowUsage {
    let db_path = home.join(".local/share/kiro-cli/data.sqlite3");
    let Ok(db) = SqliteDb::open_readonly(&db_path) else {
        return WindowUsage::default();
    };
    let since_5h_ms = (now_epoch - FIVE_HOURS_SECS) * 1000;
    let since_7d_ms = (now_epoch - SEVEN_DAYS_SECS) * 1000;

    let mut used_5h = 0.0;
    let mut min_5h_ms: Option<i64> = None;
    let mut used_7d = 0.0;
    let mut min_7d_ms: Option<i64> = None;
    let mut total_credits = 0.0;
    let mut total_turns = 0_u64;

    if let Ok(stmt) = db.prepare("SELECT updated_at, value FROM conversations_v2") {
        while stmt.step() == SQLITE_ROW {
            let updated_ms = stmt.col_i64(0);
            if let Some(raw) = stmt.col_text(1) {
                let (turns, credits) = parse_kiro_conversation_credits(&raw);
                total_turns += turns;
                total_credits += credits;
                if updated_ms >= since_7d_ms && credits > 0.0 {
                    used_7d += credits;
                    min_7d_ms = Some(min_7d_ms.map_or(updated_ms, |c| c.min(updated_ms)));
                }
                if updated_ms >= since_5h_ms && credits > 0.0 {
                    used_5h += credits;
                    min_5h_ms = Some(min_5h_ms.map_or(updated_ms, |c| c.min(updated_ms)));
                }
            }
        }
    }

    WindowUsage {
        used_5h,
        resets_at_5h: min_5h_ms.map(|ms| (ms / 1000) + FIVE_HOURS_SECS),
        used_7d,
        resets_at_7d: min_7d_ms.map(|ms| (ms / 1000) + SEVEN_DAYS_SECS),
        total_all_time: total_credits,
        extra_label: format!("{total_turns} turns"),
    }
}

pub fn collect_all() -> CollectedAll {
    let home = home_dir();
    let now_epoch = Utc::now().timestamp();
    CollectedAll {
        now_epoch,
        codex: collect_codex(&home),
        copilot: collect_copilot(&home, now_epoch),
        agy: collect_agy(&home, now_epoch),
        opencode: collect_opencode(&home, now_epoch),
        kiro: collect_kiro(&home, now_epoch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codex_rate_limits_json_line() {
        let line = r#"{"timestamp":"2026-11-19T00:55:31.186Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":32254}},"rate_limits":{"plan_type":"plus","primary":{"used_percent":82.0,"resets_at":1795065545},"secondary":{"used_percent":33.0,"resets_at":1795580204}}}}"#;
        let quota = parse_codex_rate_limits(line).unwrap();
        assert_eq!(quota.plan_type.as_deref(), Some("plus"));
        assert!((quota.primary_left_pct.unwrap() - 18.0).abs() < 0.01);
        assert!((quota.secondary_left_pct.unwrap() - 67.0).abs() < 0.01);
    }

    #[test]
    fn parses_agy_step_and_kiro_credits() {
        let agy_line = r#"{"created_at":"2026-11-19T03:55:05Z","model":"gemini-4-argon-high","input_tokens":3400,"output_tokens":490,"cache_read_tokens":293769}"#;
        let (epoch, tok, model) = parse_agy_step_line(agy_line).unwrap();
        assert!(epoch > 1_700_000_000);
        assert_eq!(tok, 3890);
        assert_eq!(model.as_deref(), Some("gemini-4-argon-high"));

        let kiro_json = r#"{"history":[{},{}],"user_turn_metadata":{"usage_info":[{"value":0.25},{"value":0.50}]}}"#;
        let (turns, credits) = parse_kiro_conversation_credits(kiro_json);
        assert_eq!(turns, 2);
        assert!((credits - 0.75).abs() < 1e-6);
    }
}
