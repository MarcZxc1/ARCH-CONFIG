use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use chrono::Utc;
use laptop_common::hypr::write_atomic;
use serde::{Deserialize, Serialize};

use crate::collect::{home_dir, AgentId, FIVE_HOURS_SECS, SEVEN_DAYS_SECS};

/// User-configurable 5h and 7d limits or direct percentage snapshots per agent.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentWindowConfig {
    /// Custom 5h window limit (e.g. 30 AIC, 5M tokens, 10 credits).
    #[serde(default)]
    pub limit_5h: Option<f64>,
    /// Custom 7d (weekly) window limit (e.g. 150 AIC, 50M tokens, 50 credits).
    #[serde(default)]
    pub limit_7d: Option<f64>,
    /// Direct 5h remaining percentage override + reset epoch.
    #[serde(default)]
    pub override_5h_pct: Option<(f64, i64)>,
    /// Direct 7d remaining percentage override + reset epoch.
    #[serde(default)]
    pub override_7d_pct: Option<(f64, i64)>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct BudgetStore {
    #[serde(default)]
    pub windows: BTreeMap<String, AgentWindowConfig>,
}

pub fn budgets_path() -> PathBuf {
    let cfg = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    cfg.join("ai-usage/budgets.json")
}

pub fn load_budgets() -> BudgetStore {
    let path = budgets_path();
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<BudgetStore>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_budgets(store: &BudgetStore) -> Result<(), String> {
    let path = budgets_path();
    let json = serde_json::to_vec_pretty(store).map_err(|e| e.to_string())?;
    write_atomic(&path, &json).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

fn parse_scaled_number(raw: &str) -> Result<f64, String> {
    let s = raw.trim().trim_start_matches('$');
    let lower = s.to_ascii_lowercase();
    if let Some(num) = lower.strip_suffix('k') {
        let v: f64 = num.trim().parse().map_err(|_| format!("invalid number '{raw}'"))?;
        return Ok(v * 1_000.0);
    }
    if let Some(num) = lower.strip_suffix('m') {
        let v: f64 = num.trim().parse().map_err(|_| format!("invalid number '{raw}'"))?;
        return Ok(v * 1_000_000.0);
    }
    s.parse::<f64>()
        .map_err(|_| format!("invalid number '{raw}'"))
}

/// Apply an expression to an agent's 5h / 7d config:
/// - `clear` / `reset`: reset to defaults
/// - `5h 80%` or `80%`: set 5h remaining % override (resets in 5h)
/// - `7d 65%` or `weekly 65%`: set 7d remaining % override (resets in 7d)
/// - `5h 10M` or `5h limit 30`: set custom 5h limit
/// - `7d 50M` or `7d limit 150` or `weekly 150`: set custom 7d limit
/// - `30/150`: set 5h limit = 30 and 7d limit = 150
pub fn apply_window_expr(
    _agent: AgentId,
    current: &AgentWindowConfig,
    expr: &str,
) -> Result<Option<AgentWindowConfig>, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err("empty input".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "clear" | "reset" | "default" | "auto") {
        return Ok(None);
    }

    let now = Utc::now().timestamp();
    let mut cfg = current.clone();

    let (target_window, rest) = if let Some(r) = lower.strip_prefix("5h ") {
        ("5h", r.trim())
    } else if let Some(r) = lower.strip_prefix("7d ") {
        ("7d", r.trim())
    } else if let Some(r) = lower.strip_prefix("weekly ") {
        ("7d", r.trim())
    } else {
        ("5h", lower.as_str())
    };

    let rest = rest.strip_prefix("limit ").unwrap_or(rest).trim();
    let first_tok = rest.split_whitespace().next().unwrap_or("");

    if let Some(pct_str) = first_tok.strip_suffix('%') {
        let pct = pct_str
            .parse::<f64>()
            .map_err(|_| format!("invalid percentage '{first_tok}'"))?
            .clamp(0.0, 100.0);
        if target_window == "7d" {
            cfg.override_7d_pct = Some((pct, now + SEVEN_DAYS_SECS));
        } else {
            cfg.override_5h_pct = Some((pct, now + FIVE_HOURS_SECS));
        }
        return Ok(Some(cfg));
    }

    if let Some((l5, l7)) = first_tok.split_once('/') {
        let v5 = parse_scaled_number(l5)?;
        let v7 = parse_scaled_number(l7)?;
        if v5 <= 0.0 || v7 <= 0.0 {
            return Err("limits must be > 0".to_string());
        }
        cfg.limit_5h = Some(v5);
        cfg.limit_7d = Some(v7);
        cfg.override_5h_pct = None;
        cfg.override_7d_pct = None;
        return Ok(Some(cfg));
    }

    let limit_val = parse_scaled_number(first_tok)?;
    if limit_val <= 0.0 {
        return Err("limit must be > 0".to_string());
    }
    if target_window == "7d" {
        cfg.limit_7d = Some(limit_val);
        cfg.override_7d_pct = None;
    } else {
        cfg.limit_5h = Some(limit_val);
        cfg.override_5h_pct = None;
    }
    Ok(Some(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_5h_and_7d_limits_and_percentages() {
        let base = AgentWindowConfig::default();
        let c1 = apply_window_expr(AgentId::Agy, &base, "5h 80%").unwrap().unwrap();
        assert_eq!(c1.override_5h_pct.unwrap().0, 80.0);

        let c2 = apply_window_expr(AgentId::Agy, &c1, "7d 65%").unwrap().unwrap();
        assert_eq!(c2.override_5h_pct.unwrap().0, 80.0);
        assert_eq!(c2.override_7d_pct.unwrap().0, 65.0);

        let c3 = apply_window_expr(AgentId::Copilot, &base, "30/150").unwrap().unwrap();
        assert_eq!(c3.limit_5h, Some(30.0));
        assert_eq!(c3.limit_7d, Some(150.0));
    }
}
