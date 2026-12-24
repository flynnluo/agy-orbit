//! Text formatters for model-visible MCP tool outputs.

use crate::types::{ChatItem, RunResult, SessionStatusSnapshot, SessionSummary};

fn short_model(model: Option<&str>) -> Option<&str> {
    let m = model?;
    Some(m.find('/').map_or(m, |idx| &m[idx + 1..]))
}

pub fn format_run_text(res: &RunResult) -> String {
    let mut lines = Vec::new();
    if res.status != "settled" {
        lines.push(format!(
            "Status: {}{}",
            res.status,
            res.error_message
                .as_deref()
                .map_or_else(String::new, |e| format!(" — {e}"))
        ));
    }
    if !res.interventions.is_empty() {
        lines.push("Interventions during this run:".to_owned());
        for iv in &res.interventions {
            lines.push(format!("- {}: {}", iv.kind, iv.detail));
        }
    }
    if res.auto_cancelled_dialogs > 0
        && !res
            .interventions
            .iter()
            .any(|iv| iv.kind == "dialog_auto_cancelled")
    {
        lines.push(format!(
            "Auto-cancelled UI dialogs (no active sidebar): {}",
            res.auto_cancelled_dialogs
        ));
    }
    if let Some(warnings) = &res.warnings {
        if !warnings.is_empty() {
            lines.push("Warnings:".to_owned());
            for w in warnings {
                lines.push(format!("- {w}"));
            }
        }
    }
    if !res.text.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(res.text.clone());
    } else if res.status == "settled" {
        lines.push("(No final text response emitted.)".to_owned());
    }
    if !res.touched_files.is_empty() {
        lines.push(String::new());
        let list: Vec<String> = res
            .touched_files
            .iter()
            .map(|f| format!("{} [{}]", f.path, f.action))
            .collect();
        lines.push(format!("Touched files ({}): {}", res.touched_files.len(), list.join(", ")));
    }
    if let Some(gs) = &res.git_summary {
        if gs.is_git_repo && (!gs.changed_files.is_empty() || gs.diff_stat.is_some()) {
            lines.push(String::new());
            let branch = gs
                .branch
                .as_deref()
                .map_or_else(String::new, |b| format!(" on {b}"));
            lines.push(format!(
                "Git changes ({}{}): {}",
                gs.changed_files.len(),
                branch,
                gs.changed_files.join(", ")
            ));
            if let Some(stat) = &gs.diff_stat {
                lines.push(stat.clone());
            }
        }
    }

    let mut meta = Vec::new();
    if let Some(m) = res.mode {
        meta.push(m.as_str().to_owned());
    }
    if let Some(m) = short_model(res.model.as_deref()) {
        meta.push(m.to_owned());
    }
    if let Some(t) = &res.thinking_level {
        meta.push(t.clone());
    }
    meta.push(format!("{:.1}s", res.duration_ms as f64 / 1000.0));
    if res.tool_count > 0 {
        let errs = if res.tool_errors > 0 {
            format!(" ({} err)", res.tool_errors)
        } else {
            String::new()
        };
        meta.push(format!("{} tools{errs}", res.tool_count));
    }
    if res.usage.total_tokens > 0.0 {
        meta.push(format!("{} tok", res.usage.total_tokens.round() as u64));
    }
    meta.push(format!("cwd={}", res.cwd));
    if !meta.is_empty() {
        lines.push(String::new());
        lines.push(format!("— pi · {}", meta.join(" · ")));
    }
    lines.join("\n")
}

pub fn format_status_snapshot(s: &SessionStatusSnapshot) -> String {
    let mut parts = vec![
        format!(
            "{} | key={} | status={}",
            s.title,
            s.session_key,
            s.status.as_str()
        ),
    ];
    if let Some(mode) = s.mode {
        parts.push(format!("mode={}", mode.as_str()));
    }
    parts.push(format!("cwd={}", s.cwd));
    parts.push(format!(
        "model={} ({})",
        s.model.as_deref().unwrap_or("default"),
        s.thinking_level.as_deref().unwrap_or("default")
    ));
    if let Some(ms) = s.elapsed_ms {
        parts.push(format!("elapsed={:.1}s", ms as f64 / 1000.0));
    }
    let errs = if s.tool_errors > 0 {
        format!("({} err)", s.tool_errors)
    } else {
        String::new()
    };
    parts.push(format!("tools={}{errs}", s.tool_count));
    if s.pending_ui_count > 0 {
        parts.push(format!("pendingUi={}", s.pending_ui_count));
    }
    if s.auto_cancelled_dialogs > 0 {
        parts.push(format!("autoCancelledUi={}", s.auto_cancelled_dialogs));
    }
    if !s.touched_files.is_empty() {
        parts.push(format!("touched={}", s.touched_files.len()));
    }
    if let Some(gs) = &s.git_summary {
        if gs.is_git_repo && !gs.changed_files.is_empty() {
            parts.push(format!("gitChanged={}", gs.changed_files.len()));
        }
    }
    let mut lines = vec![format!("- {}", parts.join(" | "))];
    if let Some(prev) = &s.latest_text_preview {
        lines.push(format!("  latest: {prev}"));
    }
    if let Some(warnings) = &s.warnings {
        if !warnings.is_empty() {
            lines.push(format!("  warnings: {}", warnings.join(" ; ")));
        }
    }
    if let Some(err) = &s.last_error {
        lines.push(format!("  lastError: {err}"));
    }
    lines.join("\n")
}

pub fn format_session_brief(s: &SessionSummary) -> String {
    let mode_part = s
        .mode
        .map_or_else(String::new, |m| format!(" | mode={}", m.as_str()));
    format!(
        "{} | key={} | id={} | status={}{} | cwd={} | model={} ({}) | msgs={}",
        s.title,
        s.session_key,
        s.session_id,
        s.status.as_str(),
        mode_part,
        s.cwd,
        s.model.as_deref().unwrap_or("default"),
        s.thinking_level.as_deref().unwrap_or("default"),
        s.message_count
    )
}

pub fn format_chat_items_transcript(items: &[ChatItem], include_origin: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for it in items {
        match it.kind.as_str() {
            "user" => {
                let text = it.text.as_deref().unwrap_or("");
                if include_origin {
                    let origin = match it.origin {
                        Some(crate::types::MessageOrigin::Agent) => "agent",
                        Some(crate::types::MessageOrigin::Sidebar) => "sidebar",
                        Some(crate::types::MessageOrigin::System) => "system",
                        None => "?",
                    };
                    lines.push(format!("[user/{origin}] {text}"));
                } else {
                    lines.push(format!("[user] {text}"));
                }
            }
            "assistant" => {
                if let Some(blocks) = &it.blocks {
                    let txt: Vec<&str> = blocks
                        .iter()
                        .filter(|b| b.block_type == "text")
                        .filter_map(|b| b.text.as_deref())
                        .collect();
                    if !txt.is_empty() {
                        lines.push(format!("[assistant] {}", txt.join("\n")));
                    }
                }
            }
            "tool" => {
                if let Some(tool) = &it.tool {
                    let preview: String = tool.output_text.chars().take(400).collect();
                    lines.push(format!("[tool:{}:{}] {preview}", tool.tool_name, tool.status));
                }
            }
            other => {
                if let Some(text) = &it.text {
                    lines.push(format!("[{other}] {text}"));
                }
            }
        }
    }
    lines
}
