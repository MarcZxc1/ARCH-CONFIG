use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use laptop_common::sqlite::{SqliteDb, SQLITE_DONE, SQLITE_ROW};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};

const SCHEMA_VERSION: i32 = 3;
const START_MARKER: &str = "<!-- waybar-tasks:start -->";
const END_MARKER: &str = "<!-- waybar-tasks:end -->";

#[derive(Debug, Clone)]
struct TaskItem {
    id: String,
    text: String,
    done: bool,
    archived: bool,
    due_date: Option<String>,
    due_time: Option<String>,
    origin: Option<&'static str>,
}

#[derive(Debug, Default)]
struct TaskState {
    priority: Option<String>,
    tasks: Vec<TaskItem>,
    jira_fetched_at: Option<String>,
    vault_error: Option<String>,
}

fn manila_tz() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}

fn local_now() -> DateTime<FixedOffset> {
    Utc::now().with_timezone(&manila_tz())
}

fn state_file() -> PathBuf {
    let base = env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".local/state")
        });
    base.join("waybar/priority-tasks.sqlite3")
}

fn vault_config_path() -> PathBuf {
    if let Some(v) = env::var_os("WAYBAR_VAULT_CONFIG") {
        return PathBuf::from(v);
    }
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".config")
        });
    base.join("waybar/vault-tasks.json")
}

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

fn clean_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(300)
        .collect()
}

fn read_sqlite_state() -> Result<(Option<String>, Vec<TaskItem>), String> {
    let target = state_file();
    if !target.exists() {
        // Handle legacy fallback read-only if DB has not been created yet.
        let json_path = target.with_extension("json");
        if json_path.exists() {
            let raw = fs::read_to_string(&json_path).map_err(|e| e.to_string())?;
            let parsed: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let tasks_arr = parsed
                .get("tasks")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "Invalid legacy task file; the original has been kept".to_string())?;
            let mut tasks = Vec::new();
            for item in tasks_arr {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "Invalid legacy task file".to_string())?;
                let text = item
                    .get("text")
                    .and_then(|v| v.as_str())
                    .map(clean_text)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "Invalid legacy task file".to_string())?;
                let done = item
                    .get("done")
                    .and_then(|v| v.as_bool())
                    .ok_or_else(|| "Invalid legacy task file".to_string())?;
                tasks.push(TaskItem {
                    id: id.to_string(),
                    text,
                    done,
                    archived: false,
                    due_date: None,
                    due_time: None,
                    origin: None,
                });
            }
            let priority = parsed
                .get("priority")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            return Ok((priority, tasks));
        }
        let txt_path = target.with_file_name("priority-task.txt");
        if txt_path.exists() {
            let text = clean_text(&fs::read_to_string(&txt_path).map_err(|e| e.to_string())?);
            if !text.is_empty() {
                return Ok((
                    Some("legacy".to_string()),
                    vec![TaskItem {
                        id: "legacy".to_string(),
                        text,
                        done: false,
                        archived: false,
                        due_date: None,
                        due_time: None,
                        origin: None,
                    }],
                ));
            }
        }
        return Ok((None, Vec::new()));
    }

    let db = SqliteDb::open_readonly(&target)?;
    let ver_stmt = db.prepare("PRAGMA user_version")?;
    let rc = ver_stmt.step();
    if rc != SQLITE_ROW {
        return Err(db.last_error());
    }
    let version = ver_stmt.col_int(0);
    if version != SCHEMA_VERSION {
        return Err(format!("Unsupported checklist database version: {version}"));
    }

    let mut tasks = Vec::new();
    let stmt = db.prepare(
        "SELECT id, text, done, due_date, due_time FROM tasks ORDER BY position",
    )?;
    loop {
        let step_rc = stmt.step();
        if step_rc == SQLITE_ROW {
            let id = stmt.col_text(0).unwrap_or_default();
            let text = stmt.col_text(1).unwrap_or_default();
            let done = stmt.col_int(2) != 0;
            let due_date = stmt.col_text(3);
            let due_time = stmt.col_text(4);
            tasks.push(TaskItem {
                id,
                text,
                done,
                archived: false,
                due_date,
                due_time,
                origin: None,
            });
        } else if step_rc == SQLITE_DONE {
            break;
        } else {
            return Err(db.last_error());
        }
    }

    let pref_stmt = db.prepare("SELECT priority FROM preferences WHERE id = 1")?;
    let pref_rc = pref_stmt.step();
    let priority = if pref_rc == SQLITE_ROW {
        pref_stmt.col_text(0)
    } else {
        None
    };

    Ok((priority, tasks))
}

#[derive(Debug, Deserialize)]
struct VaultConfigRaw {
    vault_root: String,
    board: String,
    jira_snapshot: String,
}

struct VaultConfig {
    board: PathBuf,
    jira_snapshot: PathBuf,
}

fn load_vault_config() -> Result<Option<VaultConfig>, String> {
    let cfg_path = vault_config_path();
    if !cfg_path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&cfg_path).map_err(|e| e.to_string())?;
    let parsed: VaultConfigRaw = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let root = fs::canonicalize(&parsed.vault_root).map_err(|e| e.to_string())?;
    let expected_parent = fs::canonicalize(root.join("01 Thesis HQ/Planning"))
        .map_err(|e| e.to_string())?;

    let check_rel = |rel_str: &str| -> Result<PathBuf, String> {
        let rel = Path::new(rel_str);
        if rel.is_absolute() {
            return Err("Vault integration accepts only exact Planning files.".to_string());
        }
        let comps: Vec<Component<'_>> = rel.components().collect();
        if comps.len() < 2
            || comps[0] != Component::Normal("01 Thesis HQ".as_ref())
            || comps[1] != Component::Normal("Planning".as_ref())
            || comps.iter().any(|c| matches!(c, Component::ParentDir))
        {
            return Err("Vault integration accepts only exact Planning files.".to_string());
        }
        let candidate = root.join(rel);
        let meta = fs::symlink_metadata(&candidate).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            return Err("Vault integration cannot follow a redirected source file.".to_string());
        }
        let resolved = fs::canonicalize(&candidate).map_err(|e| e.to_string())?;
        if resolved.parent() != Some(expected_parent.as_path()) {
            return Err("Vault integration cannot follow a redirected source file.".to_string());
        }
        Ok(candidate)
    };

    Ok(Some(VaultConfig {
        board: check_rel(&parsed.board)?,
        jira_snapshot: check_rel(&parsed.jira_snapshot)?,
    }))
}

fn parse_board(text: &str) -> Result<(Option<String>, Vec<TaskItem>), String> {
    let start_count = text.matches(START_MARKER).count();
    let end_count = text.matches(END_MARKER).count();
    let start_idx = text.find(START_MARKER);
    let end_idx = text.find(END_MARKER);
    if start_count != 1 || end_count != 1 || start_idx >= end_idx {
        return Err("Personal focus note is missing its task section markers.".to_string());
    }

    let front_parts: Vec<&str> = text.splitn(3, "---").collect();
    if front_parts.len() != 3 || !front_parts[0].trim().is_empty() {
        return Err("Personal focus note needs YAML frontmatter.".to_string());
    }

    let focus_re = Regex::new(r"(?m)^waybar_focus:.*$").unwrap();
    let focus_matches: Vec<&str> = focus_re.find_iter(front_parts[1]).map(|m| m.as_str()).collect();
    if focus_matches.len() != 1 {
        return Err("Personal focus note needs exactly one waybar_focus property.".to_string());
    }
    let focus_val = focus_matches[0]
        .split_once(':')
        .map(|(_, v)| v.trim().trim_matches(|c| c == '"' || c == '\''))
        .unwrap_or("");
    let focus = if focus_val.is_empty() {
        None
    } else {
        Some(focus_val.to_string())
    };

    let body = &text[start_idx.unwrap() + START_MARKER.len()..end_idx.unwrap()];
    let task_re = Regex::new(r"^- \[([ xX-])\] (.+?) \^(wb-[a-z0-9-]+)$").unwrap();
    let due_re = Regex::new(r" 📅 (\d{4}-\d{2}-\d{2})(?: ⏰ (\d{2}:\d{2}))?").unwrap();

    let mut rows: Vec<TaskItem> = Vec::new();
    let mut seen_ids = HashSet::new();
    for line in body.lines() {
        if let Some(caps) = task_re.captures(line) {
            let check = caps.get(1).unwrap().as_str();
            let title = caps.get(2).unwrap().as_str();
            let block = caps.get(3).unwrap().as_str();
            let id = format!("vault:{block}");
            if !seen_ids.insert(id.clone()) {
                return Err(
                    "Duplicate personal task ID; repair the focus note before editing.".to_string(),
                );
            }
            let (due_date, due_time) = if let Some(d_caps) = due_re.captures(title) {
                let day = d_caps.get(1).unwrap().as_str();
                NaiveDate::parse_from_str(day, "%Y-%m-%d")
                    .map_err(|_| format!("Invalid due date: {day}"))?;
                let clock = if let Some(t_match) = d_caps.get(2) {
                    let t_str = t_match.as_str();
                    NaiveTime::parse_from_str(t_str, "%H:%M")
                        .map_err(|_| format!("Invalid due time: {t_str}"))?;
                    Some(t_str.to_string())
                } else {
                    None
                };
                (Some(day.to_string()), clock)
            } else {
                (None, None)
            };
            let clean_title = due_re.replace(title, "").into_owned();
            rows.push(TaskItem {
                id,
                text: clean_title,
                done: check.eq_ignore_ascii_case("x"),
                archived: check == "-",
                due_date,
                due_time,
                origin: Some("vault"),
            });
        } else if line.starts_with("- [") {
            return Err("Personal tasks need a title and a unique ^wb-... block ID.".to_string());
        }
    }

    Ok((focus, rows))
}

#[derive(Debug, Deserialize)]
struct JiraSnapshot {
    fetched_at: String,
    issues: Vec<JiraIssue>,
}

#[derive(Debug, Deserialize)]
struct JiraIssue {
    key: String,
    summary: String,
    status_category: String,
    url: String,
    #[serde(default)]
    due_date: Option<String>,
}

fn read_vault_state() -> Result<Option<(Option<String>, Vec<TaskItem>, String)>, String> {
    let Some(cfg) = load_vault_config()? else {
        return Ok(None);
    };
    let board_text = fs::read_to_string(&cfg.board).map_err(|e| e.to_string())?;
    let (mut focus, mut tasks) = parse_board(&board_text)?;

    let snap_raw = fs::read_to_string(&cfg.jira_snapshot).map_err(|e| e.to_string())?;
    let snapshot: JiraSnapshot = serde_json::from_str(&snap_raw).map_err(|e| e.to_string())?;
    let key_re = Regex::new(r"^[A-Z][A-Z0-9_]*-\d+$").unwrap();
    let mut ids = HashSet::new();
    for issue in snapshot.issues {
        if !key_re.is_match(&issue.key) || !ids.insert(issue.key.clone()) {
            return Err("Invalid or duplicate Jira snapshot key.".to_string());
        }
        let needle = format!("/browse/{}", issue.key);
        if !issue.url.starts_with("https://") || !issue.url.contains(&needle) {
            return Err("Invalid Jira source link.".to_string());
        }
        tasks.push(TaskItem {
            id: format!("jira:{}", issue.key),
            text: format!("{}: {}", issue.key, issue.summary),
            done: issue.status_category == "Done",
            archived: false,
            due_date: issue.due_date,
            due_time: None,
            origin: Some("jira"),
        });
    }

    tasks.retain(|t| !t.archived);
    if let Some(ref f) = focus {
        if !tasks.iter().any(|t| &t.id == f && !t.done) {
            focus = None;
        }
    }

    Ok(Some((focus, tasks, snapshot.fetched_at)))
}

fn is_overdue(item: &TaskItem, now: DateTime<FixedOffset>) -> bool {
    if item.done {
        return false;
    }
    let Some(ref d_str) = item.due_date else {
        return false;
    };
    let Ok(day) = NaiveDate::parse_from_str(d_str, "%Y-%m-%d") else {
        return false;
    };
    match item.due_time {
        None => day < now.date_naive(),
        Some(ref t_str) => {
            let Ok(clock) = NaiveTime::parse_from_str(t_str, "%H:%M") else {
                return false;
            };
            let due = NaiveDateTime::new(day, clock);
            due < now.naive_local()
        }
    }
}

fn due_label(item: &TaskItem, now: DateTime<FixedOffset>) -> String {
    let Some(ref d_str) = item.due_date else {
        return String::new();
    };
    let Ok(day) = NaiveDate::parse_from_str(d_str, "%Y-%m-%d") else {
        return String::new();
    };
    let today = now.date_naive();
    let day_text = if day == today {
        "today".to_string()
    } else if day == today + Duration::days(1) {
        "tomorrow".to_string()
    } else {
        day.format("%d %b %Y").to_string()
    };
    let prefix = if is_overdue(item, now) {
        "Overdue"
    } else {
        "Due"
    };
    match item.due_time {
        Some(ref t) => format!("{prefix} {day_text} · {t}"),
        None => format!("{prefix} {day_text}"),
    }
}

fn ordered_tasks(state: &TaskState) -> Vec<&TaskItem> {
    let mut items: Vec<&TaskItem> = state.tasks.iter().collect();
    items.sort_by(|a, b| {
        let a_pri = state.priority.as_deref() != Some(a.id.as_str());
        let b_pri = state.priority.as_deref() != Some(b.id.as_str());
        let a_date = a.due_date.as_deref().unwrap_or("9999-12-31");
        let b_date = b.due_date.as_deref().unwrap_or("9999-12-31");
        let a_time = a.due_time.as_deref().unwrap_or("23:59");
        let b_time = b.due_time.as_deref().unwrap_or("23:59");
        (a.done, a_pri, a_date, a_time).cmp(&(b.done, b_pri, b_date, b_time))
    });
    items
}

fn read_state() -> Result<TaskState, String> {
    let (db_priority, tasks) = read_sqlite_state()?;
    let mut state = TaskState {
        priority: db_priority.clone(),
        tasks,
        jira_fetched_at: None,
        vault_error: None,
    };

    match read_vault_state() {
        Ok(Some((vault_focus, vault_tasks, fetched_at))) => {
            state.tasks.extend(vault_tasks);
            state.priority = vault_focus.or(db_priority);
            state.jira_fetched_at = Some(fetched_at);
        }
        Ok(None) => {}
        Err(err) => {
            state.vault_error = Some(err);
        }
    }

    Ok(state)
}

fn render_with_now(now: DateTime<FixedOffset>) -> Result<Value, String> {
    let state = read_state()?;
    let ordered = ordered_tasks(&state);
    let pending: Vec<&TaskItem> = ordered.iter().copied().filter(|t| !t.done).collect();
    let priority_item = pending
        .iter()
        .copied()
        .find(|t| state.priority.as_deref() == Some(t.id.as_str()));
    let mut label = priority_item
        .map(|t| t.text.clone())
        .unwrap_or_else(|| {
            if pending.is_empty() {
                "Add tasks".to_string()
            } else {
                "Choose priority".to_string()
            }
        });
    if let Some(item) = priority_item {
        if item.origin.is_some() {
            label = format!("Vault · {label}");
        }
    }

    let done = state.tasks.len() - pending.len();
    let mut lines = vec![format!(
        "<b>Checklist</b> · {done}/{} complete",
        state.tasks.len()
    )];
    if let Some(ref fetched_at) = state.jira_fetched_at {
        lines.push(format!("Jira snapshot: {}", html_escape(fetched_at)));
    }
    if let Some(ref err) = state.vault_error {
        lines.push(format!("⚠ Vault unavailable: {}", html_escape(err)));
    }
    for item in ordered.iter().take(20) {
        let marker = if item.done { "☑" } else { "☐" };
        let star = if state.priority.as_deref() == Some(item.id.as_str()) {
            " ★"
        } else {
            ""
        };
        lines.push(format!("{marker} {}{star}", html_escape(&item.text)));
        if item.due_date.is_some() {
            lines.push(format!("    {}", html_escape(&due_label(item, now))));
        }
    }
    if state.tasks.is_empty() {
        lines.push("Type a task in the checklist to get started.".to_string());
    }
    if state.tasks.len() > 20 {
        lines.push(format!("… and {} more", state.tasks.len() - 20));
    }
    lines.push("\nClick: open checklist · Tick boxes to complete tasks".to_string());

    let classes: Value = if priority_item.is_some_and(|item| is_overdue(item, now)) {
        json!(["active", "overdue"])
    } else if !pending.is_empty() {
        json!("active")
    } else {
        json!("empty")
    };

    let count_suffix = if pending.is_empty() {
        String::new()
    } else {
        format!(" · {}", pending.len())
    };
    let text = format!("󰓾 {}{}", html_escape(&label), count_suffix);

    Ok(json!({
        "text": text,
        "tooltip": lines.join("\n"),
        "class": classes,
    }))
}

fn main() -> ExitCode {
    let action = env::args().nth(1);
    match action.as_deref() {
        None | Some("show") => match render_with_now(local_now()) {
            Ok(val) => {
                println!("{val}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Checklist: {err}");
                ExitCode::FAILURE
            }
        },
        Some(other) => {
            eprintln!("waybar-tasks: unsupported action '{other}' (use 'show')");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_board_extracts_focus_and_due_dates() {
        let md = "---\nwaybar_focus: \"vault:wb-abc123\"\n---\n<!-- waybar-tasks:start -->\n- [ ] Write thesis 📅 2026-11-20 ⏰ 09:30 ^wb-abc123\n  Note line\n- [x] Done item ^wb-def456\n- [-] Archived item ^wb-ghi789\n<!-- waybar-tasks:end -->\n";
        let (focus, items) = parse_board(md).unwrap();
        assert_eq!(focus.as_deref(), Some("vault:wb-abc123"));
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].text, "Write thesis");
        assert_eq!(items[0].due_date.as_deref(), Some("2026-11-20"));
        assert_eq!(items[0].due_time.as_deref(), Some("09:30"));
        assert!(items[1].done);
        assert!(items[2].archived);
    }

    #[test]
    fn overdue_and_due_labels_match_manila_time() {
        let now = NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 11, 19).unwrap(),
            NaiveTime::from_hms_opt(10, 0, 0).unwrap(),
        )
        .and_local_timezone(manila_tz())
        .unwrap();

        let overdue = TaskItem {
            id: "1".into(),
            text: "Late".into(),
            done: false,
            archived: false,
            due_date: Some("2026-11-19".into()),
            due_time: Some("09:00".into()),
            origin: None,
        };
        assert_eq!(due_label(&overdue, now), "Overdue today · 09:00");

        let tomorrow = TaskItem {
            id: "2".into(),
            text: "Soon".into(),
            done: false,
            archived: false,
            due_date: Some("2026-11-20".into()),
            due_time: None,
            origin: None,
        };
        assert_eq!(due_label(&tomorrow, now), "Due tomorrow");
    }

    #[test]
    fn html_escape_matches_python_quote_true() {
        assert_eq!(html_escape(r#"A & B <"x"> 'y'"#), "A &amp; B &lt;&quot;x&quot;&gt; &#x27;y&#x27;");
    }
}
