//! Stream event state transitions for `pi --mode rpc`.

mod lifecycle;
mod message;
mod tool;

use super::*;

pub struct EventOutcome {
    pub events: Vec<PendingEvent>,
    pub emit_summary: bool,
    pub finalize_run: Option<(String, Option<GitSnapshot>, String, String)>,
    pub refresh_stats: bool,
}

pub(super) struct EventCtx<'a> {
    pub events: &'a mut Vec<PendingEvent>,
    pub emit_summary: &'a mut bool,
    pub finalize_run: &'a mut Option<(String, Option<GitSnapshot>, String, String)>,
    pub refresh_stats: &'a mut bool,
}

fn ensure_block(blocks: &mut Vec<AssistantBlock>, idx: i64, kind: &str) -> usize {
    if let Some(pos) = blocks.iter().position(|b| b.content_index == idx) {
        return pos;
    }
    let insert_pos = blocks
        .iter()
        .position(|b| b.content_index > idx)
        .unwrap_or(blocks.len());
    blocks.insert(
        insert_pos,
        AssistantBlock {
            block_type: kind.to_owned(),
            content_index: idx,
            text: (kind == "text").then(String::new),
            thinking: (kind == "thinking").then(String::new),
            tool_call_id: None,
            tool_name: None,
            args_text: None,
            args: None,
        },
    );
    insert_pos
}

pub fn handle_session_event(inner: &mut SessionInner, ev: &Value) -> EventOutcome {
    let mut events = Vec::new();
    let mut emit_summary = false;
    let mut finalize_run = None;
    let mut refresh_stats = false;

    let ev_type = ev.get("type").and_then(Value::as_str).unwrap_or("");
    inner.touch();

    let mut ctx = EventCtx {
        events: &mut events,
        emit_summary: &mut emit_summary,
        finalize_run: &mut finalize_run,
        refresh_stats: &mut refresh_stats,
    };

    match ev_type {
        "agent_start" => {
            inner.stream.is_streaming = true;
            inner.recompute_status();
            *ctx.emit_summary = true;
        }
        "turn_start" => {
            inner.stats.turn_count += 1;
            inner.stream.is_streaming = true;
            if inner.stream.current_turn_request_at.is_none() {
                inner.stream.current_turn_request_at = Some(now_ms());
            }
            inner.recompute_status();
            *ctx.emit_summary = true;
        }
        "message_start" => message::on_message_start(inner, ev, &mut ctx),
        "message_update" => message::on_message_update(inner, ev, &mut ctx),
        "message_end" => message::on_message_end(inner, ev, &mut ctx),
        "tool_execution_start" => tool::on_tool_start(inner, ev, &mut ctx),
        "tool_execution_update" => tool::on_tool_update(inner, ev, &mut ctx),
        "tool_execution_end" => tool::on_tool_end(inner, ev, &mut ctx),
        _ => lifecycle::handle_lifecycle_event(inner, ev_type, ev, &mut ctx),
    }

    EventOutcome { events, emit_summary, finalize_run, refresh_stats }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SessionMode, SessionSource};

    fn make_inner() -> SessionInner {
        SessionInner::new(
            "k1".to_owned(),
            "s1".to_owned(),
            None,
            "/tmp".to_owned(),
            Some(SessionMode::Readonly),
            Vec::new(),
            SessionSource::Agent,
        )
    }

    #[test]
    fn handles_message_lifecycle_and_tool_events() {
        let mut inner = make_inner();
        let out_start = handle_session_event(
            &mut inner,
            &json!({ "type": "agent_start" }),
        );
        assert!(out_start.events.iter().any(|e| e.event_type == "session_updated") || inner.is_busy());

        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "message_start",
                "message": { "role": "assistant", "content": [] }
            }),
        );
        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "text_delta", "contentIndex": 0, "delta": "hello " }
            }),
        );
        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "text_delta", "contentIndex": 0, "delta": "world" }
            }),
        );
        let last = inner.items.iter().rev().find(|it| it.kind == "assistant").unwrap();
        let txt = last.blocks.as_ref().unwrap()[0].text.as_deref().unwrap();
        assert_eq!(txt, "hello world");

        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "tool_execution_start",
                "toolCallId": "tc1",
                "toolName": "read",
                "args": { "path": "/tmp/demo.rs" }
            }),
        );
        assert!(inner.items.iter().any(|it| it.tool.as_ref().is_some_and(|t| t.tool_call_id == "tc1")));
    }
}
