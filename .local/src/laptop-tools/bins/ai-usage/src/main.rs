mod budgets;
mod collect;

use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

use budgets::{apply_window_expr, load_budgets, save_budgets, AgentWindowConfig, BudgetStore};
use collect::{
    collect_all, home_dir, AgentId, CollectedAll, WindowUsage, FIVE_HOURS_SECS, SEVEN_DAYS_SECS,
};
use serde::Serialize;

#[derive(Debug, Serialize)]
struct AgentSummary {
    id: &'static str,
    name: &'static str,
    left_5h_pct: f64,
    reset_5h: String,
    left_7d_pct: f64,
    reset_7d: String,
    headline: String,
    detail: String,
}

fn format_duration_short(secs: i64) -> String {
    if secs <= 0 {
        return "now".to_string();
    }
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = ((secs % 3_600) + 59) / 60;
    if days > 0 {
        format!("{days}d {}h", hours)
    } else if hours > 0 {
        format!("{hours}h {}m", (secs % 3_600) / 60)
    } else {
        format!("{mins}m")
    }
}

fn format_compact_num(n: f64) -> String {
    if n >= 1_000_000.0 {
        format!("{:.2}M", n / 1_000_000.0)
    } else if n >= 1_000.0 {
        format!("{:.1}K", n / 1_000.0)
    } else if (n - n.round()).abs() < 0.01 {
        format!("{:.0}", n)
    } else {
        format!("{:.2}", n)
    }
}

fn progress_bar(pct: f64) -> String {
    let filled = ((pct.clamp(0.0, 100.0) / 10.0).round() as usize).min(10);
    let empty = 10 - filled;
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

fn pango_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn status_color(pct: f64) -> &'static str {
    if pct >= 50.0 {
        "#9ece6a"
    } else if pct >= 20.0 {
        "#e0af68"
    } else {
        "#f7768e"
    }
}

fn summarize_window_agent(
    agent: AgentId,
    win: &WindowUsage,
    cfg: Option<&AgentWindowConfig>,
    now_epoch: i64,
) -> AgentSummary {
    let (def_5h, def_7d) = agent.default_window_limits();
    let limit_5h = cfg.and_then(|c| c.limit_5h).unwrap_or(def_5h).max(1e-6);
    let limit_7d = cfg.and_then(|c| c.limit_7d).unwrap_or(def_7d).max(1e-6);
    let unit = agent.default_unit();

    let (left_5h_pct, reset_5h) = match cfg.and_then(|c| c.override_5h_pct) {
        Some((pct, r)) if r > now_epoch => (pct, format_duration_short(r - now_epoch)),
        _ => {
            let pct = ((1.0 - (win.used_5h / limit_5h)) * 100.0).clamp(0.0, 100.0);
            let rst = match win.resets_at_5h {
                Some(r) if r > now_epoch && win.used_5h > 0.0 => {
                    format_duration_short(r - now_epoch)
                }
                _ => format_duration_short(FIVE_HOURS_SECS),
            };
            (pct, rst)
        }
    };

    let (left_7d_pct, reset_7d) = match cfg.and_then(|c| c.override_7d_pct) {
        Some((pct, r)) if r > now_epoch => (pct, format_duration_short(r - now_epoch)),
        _ => {
            let pct = ((1.0 - (win.used_7d / limit_7d)) * 100.0).clamp(0.0, 100.0);
            let rst = match win.resets_at_7d {
                Some(r) if r > now_epoch && win.used_7d > 0.0 => {
                    format_duration_short(r - now_epoch)
                }
                _ => format_duration_short(SEVEN_DAYS_SECS),
            };
            (pct, rst)
        }
    };

    let headline = format!("{left_5h_pct:.0}% left (5h)");
    let usage_5h_str = format!(
        "{}/{} {unit}",
        format_compact_num(win.used_5h),
        format_compact_num(limit_5h)
    );
    let detail = format!(
        "5h reset {reset_5h} ({usage_5h_str}) · 7d {left_7d_pct:.0}% left (reset {reset_7d}) · {}",
        win.extra_label
    );

    AgentSummary {
        id: agent.key(),
        name: agent.label(),
        left_5h_pct,
        reset_5h,
        left_7d_pct,
        reset_7d,
        headline,
        detail,
    }
}

fn summarize_all(data: &CollectedAll, budgets: &BudgetStore) -> Vec<AgentSummary> {
    let mut out = Vec::with_capacity(5);
    let now = data.now_epoch;

    // 1. Codex CLI
    let codex_cfg = budgets.windows.get("codex");
    let p_elapsed = data.codex.primary_resets_at.is_some_and(|r| now >= r);
    let s_elapsed = data.codex.secondary_resets_at.is_some_and(|r| now >= r);

    let (codex_5h, codex_rst_5h) = match codex_cfg.and_then(|c| c.override_5h_pct) {
        Some((pct, r)) if r > now => (pct, format_duration_short(r - now)),
        _ => {
            let pct = data
                .codex
                .primary_left_pct
                .map(|p| if p_elapsed { 100.0 } else { p })
                .unwrap_or(100.0);
            let rst = match data.codex.primary_resets_at {
                Some(r) if r > now => format_duration_short(r - now),
                _ => format_duration_short(FIVE_HOURS_SECS),
            };
            (pct, rst)
        }
    };

    let (codex_7d, codex_rst_7d) = match codex_cfg.and_then(|c| c.override_7d_pct) {
        Some((pct, r)) if r > now => (pct, format_duration_short(r - now)),
        _ => {
            let pct = data
                .codex
                .secondary_left_pct
                .map(|s| if s_elapsed { 100.0 } else { s })
                .unwrap_or(100.0);
            let rst = match data.codex.secondary_resets_at {
                Some(r) if r > now => format_duration_short(r - now),
                _ => format_duration_short(SEVEN_DAYS_SECS),
            };
            (pct, rst)
        }
    };
    let plan = data.codex.plan_type.as_deref().unwrap_or("plus");
    out.push(AgentSummary {
        id: "codex",
        name: AgentId::Codex.label(),
        left_5h_pct: codex_5h,
        reset_5h: codex_rst_5h.clone(),
        left_7d_pct: codex_7d,
        reset_7d: codex_rst_7d.clone(),
        headline: format!("{codex_5h:.0}% left (5h)"),
        detail: format!(
            "{plan} · 5h reset {codex_rst_5h} · 7d {codex_7d:.0}% left (reset {codex_rst_7d})"
        ),
    });

    // 2. Copilot CLI
    out.push(summarize_window_agent(
        AgentId::Copilot,
        &data.copilot,
        budgets.windows.get("copilot"),
        now,
    ));

    // 3. Agy CLI
    out.push(summarize_window_agent(
        AgentId::Agy,
        &data.agy,
        budgets.windows.get("agy"),
        now,
    ));

    // 4. OpenCode
    out.push(summarize_window_agent(
        AgentId::Opencode,
        &data.opencode,
        budgets.windows.get("opencode"),
        now,
    ));

    // 5. Kiro CLI
    out.push(summarize_window_agent(
        AgentId::Kiro,
        &data.kiro,
        budgets.windows.get("kiro"),
        now,
    ));

    out
}

fn rofi_theme_path() -> PathBuf {
    let cfg = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    cfg.join("rofi/ai-usage.rasi")
}

fn calibration_presets(agent: AgentId) -> &'static [(&'static str, &'static str)] {
    match agent {
        AgentId::Copilot => &[
            ("30/150", "Default limits: 5h = 30 AIC, 7d = 150 AIC"),
            ("50/300", "Higher limits: 5h = 50 AIC, 7d = 300 AIC"),
            ("5h 80%", "Sync 5h session remaining to 80%"),
            ("7d 75%", "Sync 7d weekly remaining to 75%"),
            ("clear", "Reset to automatic local 5h/7d window calculation"),
        ],
        AgentId::Agy => &[
            ("5M/50M", "Default limits: 5h = 5M tok, 7d = 50M tok"),
            ("10M/100M", "High limits: 5h = 10M tok, 7d = 100M tok"),
            ("5h 85%", "Sync 5h remaining to 85%"),
            ("7d 75%", "Sync 7d weekly remaining to 75%"),
            ("clear", "Reset to automatic local 5h/7d window calculation"),
        ],
        AgentId::Opencode => &[
            ("1M/5M", "Default limits: 5h = 1M tok, 7d = 5M tok"),
            ("5M/25M", "Higher limits: 5h = 5M tok, 7d = 25M tok"),
            ("5h 85%", "Sync 5h remaining to 85%"),
            ("7d 75%", "Sync 7d weekly remaining to 75%"),
            ("clear", "Reset to automatic local 5h/7d window calculation"),
        ],
        AgentId::Kiro => &[
            ("10/50", "Default limits: 5h = 10 cr, 7d = 50 cr"),
            ("50/500", "Pro limits: 5h = 50 cr, 7d = 500 cr"),
            ("5h 90%", "Sync 5h remaining to 90%"),
            ("7d 80%", "Sync 7d weekly remaining to 80%"),
            ("clear", "Reset to automatic local 5h/7d window calculation"),
        ],
        AgentId::Codex => &[
            ("clear", "Use automatic Codex session rate_limits (5h & 7d)"),
            ("5h 80%", "Override 5h remaining to 80%"),
            ("7d 70%", "Override 7d remaining to 70%"),
        ],
    }
}

fn prompt_calibration(agent: AgentId, summary: &AgentSummary) -> Result<(), String> {
    let hint = format!(
        "Current: <b>{}</b> · {}. Pick a preset or type custom: <b>5h 80%</b>, <b>7d 65%</b>, <b>30/150</b> (5h/7d limits), or <b>clear</b>",
        pango_escape(&summary.headline),
        pango_escape(&summary.detail)
    );

    let mut menu_input = Vec::new();
    for (expr, desc) in calibration_presets(agent) {
        let _ = write!(
            menu_input,
            "{expr}\0display\x1f<b>{expr:<12}</b> <span foreground='#787c99'>· {}</span>\n",
            pango_escape(desc)
        );
    }

    let theme = rofi_theme_path();
    let prompt = format!("Sync {}", agent.label());
    let mut child = Command::new("rofi")
        .args([
            "-dmenu",
            "-i",
            "-markup-rows",
            "-theme",
            &theme.to_string_lossy(),
            "-theme-str",
            "mainbox { children: [ \"inputbar\", \"message\", \"listview\", \"textbox-footer\" ]; } entry { placeholder: \"Type e.g. '5h 80%', '7d 65%', '5M/50M', or pick preset...\"; }",
            "-p",
            &prompt,
            "-mesg",
            &hint,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to launch rofi prompt: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&menu_input);
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed to wait on rofi prompt: {e}"))?;

    if !output.status.success() {
        return Ok(());
    }
    let expr = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if expr.is_empty() {
        return Ok(());
    }

    let mut budgets = load_budgets();
    let existing = budgets.windows.get(agent.key()).cloned().unwrap_or_default();
    match apply_window_expr(agent, &existing, &expr)? {
        Some(cfg) => {
            budgets.windows.insert(agent.key().to_string(), cfg);
        }
        None => {
            budgets.windows.remove(agent.key());
        }
    }
    save_budgets(&budgets)
}

fn format_rofi_input(summaries: &[AgentSummary]) -> Vec<u8> {
    let mut rofi_input = Vec::with_capacity(2048);
    for item in summaries {
        let color = status_color(item.left_5h_pct);
        let bar = progress_bar(item.left_5h_pct);
        let name = pango_escape(item.name);
        let headline = pango_escape(&item.headline);
        let detail = pango_escape(&item.detail);
        let _ = write!(
            rofi_input,
            "{}\0display\x1f<b>{name:<12}</b> <span foreground='{color}'>{bar}</span>  <b>{headline:<14}</b> <span size='small' foreground='#787c99'>· {detail}</span>\n",
            item.id
        );
    }
    rofi_input
}

fn cmd_popup() -> ExitCode {
    let theme = rofi_theme_path();

    loop {
        let data = collect_all();
        let budgets = load_budgets();
        let summaries = summarize_all(&data, &budgets);
        let rofi_input = format_rofi_input(&summaries);

        let mut child = match Command::new("rofi")
            .args([
                "-dmenu",
                "-i",
                "-markup-rows",
                "-theme",
                &theme.to_string_lossy(),
                "-p",
                "AI Usage",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ai-usage: failed to run rofi: {e}");
                return ExitCode::FAILURE;
            }
        };

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&rofi_input);
        }

        let Ok(out) = child.wait_with_output() else {
            return ExitCode::FAILURE;
        };
        if !out.status.success() {
            break;
        }
        let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let Some(agent) = AgentId::parse(&selected) else {
            break;
        };
        if let Some(summary) = summaries.iter().find(|s| s.id == agent.key()) {
            if let Err(err) = prompt_calibration(agent, summary) {
                eprintln!("ai-usage: {err}");
            }
        }
    }

    ExitCode::SUCCESS
}

fn cmd_show() {
    let data = collect_all();
    let budgets = load_budgets();
    let summaries = summarize_all(&data, &budgets);
    for item in summaries {
        let bar = progress_bar(item.left_5h_pct);
        println!(
            "{:<12} [{}] {:<14} · {}",
            item.name, bar, item.headline, item.detail
        );
    }
}

fn cmd_json() -> ExitCode {
    let data = collect_all();
    let budgets = load_budgets();
    let summaries = summarize_all(&data, &budgets);
    match serde_json::to_string_pretty(&summaries) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("ai-usage: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_sync(args: &[String]) -> ExitCode {
    let Some(agent_str) = args.first() else {
        eprintln!("Usage: ai-usage sync <codex|copilot|agy|opencode|kiro> <expr>");
        return ExitCode::from(2);
    };
    let Some(agent) = AgentId::parse(agent_str) else {
        eprintln!("Unknown agent '{agent_str}'");
        return ExitCode::from(2);
    };
    let expr = args[1..].join(" ");
    if expr.trim().is_empty() {
        eprintln!("Provide e.g. '5h 80%', '7d 65%', '30/150', or 'clear'");
        return ExitCode::from(2);
    }
    let mut budgets = load_budgets();
    let existing = budgets.windows.get(agent.key()).cloned().unwrap_or_default();
    match apply_window_expr(agent, &existing, &expr) {
        Ok(Some(cfg)) => {
            budgets.windows.insert(agent.key().to_string(), cfg);
        }
        Ok(None) => {
            budgets.windows.remove(agent.key());
        }
        Err(err) => {
            eprintln!("ai-usage: {err}");
            return ExitCode::from(2);
        }
    }
    if let Err(err) = save_budgets(&budgets) {
        eprintln!("ai-usage: {err}");
        return ExitCode::FAILURE;
    }
    cmd_show();
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("popup") => cmd_popup(),
        Some("show") => {
            cmd_show();
            ExitCode::SUCCESS
        }
        Some("json") => cmd_json(),
        Some("sync") => cmd_sync(&args[1..]),
        Some("clear") => {
            let Some(agent_str) = args.get(1) else {
                eprintln!("Usage: ai-usage clear <agent>");
                return ExitCode::from(2);
            };
            cmd_sync(&[agent_str.clone(), "clear".to_string()])
        }
        Some(other) => {
            eprintln!("ai-usage: unknown subcommand '{other}' (use popup, show, json, sync, clear)");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_bar_renders_ten_cells() {
        assert_eq!(progress_bar(100.0).chars().count(), 10);
        assert_eq!(progress_bar(0.0), "░░░░░░░░░░");
        assert_eq!(progress_bar(50.0), "█████░░░░░");
    }

    #[test]
    fn every_agent_row_displays_5h_and_7d_and_reset() {
        let data = CollectedAll {
            now_epoch: 1_795_000_000,
            codex: Default::default(),
            copilot: WindowUsage {
                used_5h: 3.0,
                resets_at_5h: Some(1_795_007_200),
                used_7d: 15.0,
                resets_at_7d: Some(1_795_200_000),
                total_all_time: 50.0,
                extra_label: "20 reqs (7d)".into(),
            },
            agy: Default::default(),
            opencode: Default::default(),
            kiro: Default::default(),
        };
        let summaries = summarize_all(&data, &BudgetStore::default());
        assert_eq!(summaries.len(), 5);
        for s in &summaries {
            assert!(s.headline.contains("left (5h)"));
            assert!(s.detail.contains("5h reset"));
            assert!(s.detail.contains("7d "));
            assert!(s.detail.contains("left (reset "));
        }
    }
}
