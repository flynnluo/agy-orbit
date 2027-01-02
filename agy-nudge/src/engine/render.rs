//! Minimal 1-line context-aware LLM nudge formatter and AGENTS.md dual-layer visual constants.

use serde_json::{json, Value};

pub(crate) const MARK_ROUTINE: &str =
    r"\(\color{#7d8590}{\rule[0.20em]{0.55em}{0.10em}\kern{0.21em}}\)";
pub(crate) const MARK_CHECKPOINT: &str = r"\(\color{#f5b025}{\kern{0.09em}\bullet\kern{0.17em}}\)";
pub(crate) const MARK_DONE: &str = r"\(\color{#38b874}{\kern{0.09em}\bullet\kern{0.17em}}\)";
pub(crate) const MARK_BLOCKED: &str = r"\(\color{#eb6259}{\kern{0.09em}\bullet\kern{0.17em}}\)";

fn format_tool_summary(tool_counts: &[(String, u32)]) -> String {
    if tool_counts.is_empty() {
        return String::new();
    }
    let mut sorted = tool_counts.to_vec();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    sorted
        .into_iter()
        .take(3)
        .map(|(name, count)| format!("{name}({count})"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn render_llm_nudge(
    calls: u64,
    active_sec: f64,
    tool_counts: &[(String, u32)],
    handoff: bool,
) -> Value {
    let mut detail = format!("{}s", active_sec.round() as u64);
    if handoff {
        detail.push_str("; model handoff");
    }
    let tools_summary = format_tool_summary(tool_counts);
    if !tools_summary.is_empty() {
        detail.push_str("; ");
        detail.push_str(&tools_summary);
    }
    let text = format!(
        "[agy-nudge] {calls} silent calls ({detail}) — 若下一步仍需调工具，按 Progress Reporting 规则随下批 tool call 附一句≤24字正体实质进展；若即将直接最终答复则忽略。"
    );
    json!({
        "injectSteps": [{
            "systemMessage": { "systemMessage": text }
        }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn agents_md_and_llm_nudge_match_visual_spec() {
        let agents_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin/rules/AGENTS.md");
        let agents = fs::read_to_string(agents_path).expect("read AGENTS.md");
        assert!(agents.contains(MARK_ROUTINE));
        assert!(agents.contains(MARK_CHECKPOINT));
        assert!(agents.contains(MARK_DONE));
        assert!(agents.contains(MARK_BLOCKED));
        assert!(agents.contains("<br>1."));

        let nudge = render_llm_nudge(
            7,
            112.0,
            &[
                ("read_file".to_owned(), 2),
                ("edit_file".to_owned(), 3),
                ("run_command".to_owned(), 2),
                ("write_file".to_owned(), 1),
            ],
            true,
        );
        let text = nudge["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("(112s; model handoff; edit_file(3), read_file(2), run_command(2))"));
        assert!(!text.contains("write_file"));
    }
}
