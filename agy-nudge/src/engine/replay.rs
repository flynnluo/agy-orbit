//! Event replay, adaptive tail rebuild, incremental delta scan, and lazy turn-end check.

use super::parser::parse_events;
use super::types::{AnchorKind, EventKind, SessionRole, State};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub(crate) const TAIL_WINDOWS: &[u64] = &[131_072, 524_288, 2_097_152];
pub(crate) const MAX_DELTA_BYTES: u64 = 2_097_152;
const HEAD_PROBE_BYTES: usize = 8_192;
const TURN_END_SCAN_CAP: u64 = 524_288;
const MAX_TRACKED_TOOLS: usize = 12;

#[derive(Debug, Default)]
pub(crate) struct DeltaOutcome {
    pub(crate) scanned: bool,
    pub(crate) anchor_reset: bool,
    pub(crate) comply: Option<&'static str>,
    pub(crate) streak_calls: Option<u64>,
    pub(crate) streak_sec: Option<f64>,
    pub(crate) hollow_hits: u32,
    pub(crate) meta_skips: u32,
}

#[derive(Debug, Default)]
pub(crate) struct TurnEndOutcome {
    pub(crate) comply: Option<&'static str>,
    pub(crate) is_hollow: bool,
    pub(crate) streak_calls: Option<u64>,
    pub(crate) streak_sec: Option<f64>,
}

fn record_tool_counts(counts: &mut Vec<(String, u32)>, tools: &[String]) {
    for t in tools {
        if let Some((_, c)) = counts.iter_mut().find(|(name, _)| name == t) {
            *c = c.saturating_add(1);
        } else if counts.len() < MAX_TRACKED_TOOLS {
            counts.push((t.clone(), 1));
        }
    }
}

pub(crate) fn probe_first_line_role(tpath: &Path) -> SessionRole {
    let Ok(mut f) = File::open(tpath) else {
        return SessionRole::Unknown;
    };
    let mut buf = vec![0u8; HEAD_PROBE_BYTES];
    let Ok(n) = f.read(&mut buf) else {
        return SessionRole::Unknown;
    };
    if n == 0 {
        return SessionRole::Unknown;
    }
    let slice = match buf[..n].iter().position(|&b| b == b'\n') {
        Some(pos) => &buf[..pos],
        None => &buf[..n],
    };
    for ev in parse_events(slice) {
        match ev.kind {
            EventKind::SubagentInit => return SessionRole::Subagent,
            EventKind::UserInput { .. } => return SessionRole::Main,
            _ => {}
        }
    }
    SessionRole::Unknown
}

fn read_tail_slice(tpath: &Path, size: u64, window: u64) -> Option<(Vec<u8>, usize)> {
    let mut f = File::open(tpath).ok()?;
    let seek_pos = size.saturating_sub(window);
    f.seek(SeekFrom::Start(seek_pos)).ok()?;
    let mut buf = Vec::with_capacity((size - seek_pos) as usize);
    f.read_to_end(&mut buf).ok()?;
    let start = if seek_pos > 0 {
        buf.iter().position(|&b| b == b'\n').map_or(buf.len(), |p| p + 1)
    } else {
        0
    };
    Some((buf, start))
}

pub(crate) fn rebuild_from_tail(
    tpath: Option<&Path>,
    ino: u64,
    size: u64,
    inv: u64,
    now: f64,
    known_role: SessionRole,
) -> State {
    let mut role = known_role;
    let mut events = Vec::new();

    if let (Some(p), true) = (tpath, size > 0) {
        if role == SessionRole::Unknown {
            role = probe_first_line_role(p);
        }
        if role != SessionRole::Subagent {
            for &win in TAIL_WINDOWS {
                let Some((buf, start)) = read_tail_slice(p, size, win) else {
                    break;
                };
                events = parse_events(&buf[start..]);
                let found_explicit = events
                    .iter()
                    .any(|ev| matches!(ev.kind, EventKind::UserInput { explicit: true }));
                if found_explicit || win >= size {
                    break;
                }
            }
        }
    }

    let start_idx = events
        .iter()
        .rposition(|ev| matches!(ev.kind, EventKind::UserInput { explicit: true }))
        .unwrap_or(0);

    let mut st = State::new_turn(role, ino, size, -1, inv, now);
    for ev in &events[start_idx..] {
        if let Some(step) = ev.step {
            if step > st.last_step {
                st.last_step = step;
            }
        }
        match &ev.kind {
            EventKind::SubagentInit => {
                st.role = SessionRole::Subagent;
            }
            EventKind::UserInput { explicit } => {
                if *explicit {
                    st.role = SessionRole::Main;
                    st.silent_calls = 0;
                    st.llm_nudges = 0;
                    st.consec_ignored = 0;
                    st.anchor_kind = AnchorKind::Turn;
                    st.pending_nudge_inv = None;
                    st.tool_counts.clear();
                }
            }
            EventKind::Checkpoint => {
                // CHECKPOINT compacts context; never reset turn nudge/fallback budgets.
            }
            EventKind::Nudge => {
                st.llm_nudges += 1;
                st.consec_ignored += 1;
                st.silent_calls = 0;
                st.anchor_kind = AnchorKind::Nudge;
                st.tool_counts.clear();
            }
            EventKind::Planner {
                has_content,
                has_reset_tool,
                meta_only,
                work_tools,
                ..
            } => {
                if *has_content {
                    st.silent_calls = 0;
                    st.consec_ignored = 0;
                    st.anchor_kind = AnchorKind::Content;
                    st.tool_counts.clear();
                } else if *has_reset_tool {
                    st.silent_calls = 0;
                    st.consec_ignored = 0;
                    st.anchor_kind = AnchorKind::ResetTool;
                    st.tool_counts.clear();
                } else if *meta_only {
                    // Pure meta tool call does not advance silent_calls.
                } else {
                    st.silent_calls += 1;
                    record_tool_counts(&mut st.tool_counts, work_tools);
                }
            }
        }
    }
    st
}

pub(crate) fn scan_delta(
    tpath: &Path,
    file_size: u64,
    st: &mut State,
    inv: u64,
) -> DeltaOutcome {
    let mut out = DeltaOutcome::default();
    if file_size <= st.offset {
        return out;
    }
    let Ok(mut f) = File::open(tpath) else {
        return out;
    };
    let delta = file_size - st.offset;
    let capped = delta > MAX_DELTA_BYTES;
    let start_pos = if capped {
        file_size - MAX_DELTA_BYTES
    } else {
        st.offset
    };
    if f.seek(SeekFrom::Start(start_pos)).is_err() {
        return out;
    }
    let mut chunk = Vec::with_capacity((file_size - start_pos) as usize);
    if f.read_to_end(&mut chunk).is_err() {
        return out;
    }
    let Some(last_nl) = chunk.iter().rposition(|&b| b == b'\n') else {
        if capped {
            st.offset = file_size;
            out.scanned = true;
        }
        return out;
    };
    let slice = if capped {
        let Some(first_nl) = chunk[..=last_nl].iter().position(|&b| b == b'\n') else {
            st.offset = start_pos + last_nl as u64 + 1;
            out.scanned = true;
            return out;
        };
        if first_nl >= last_nl {
            st.offset = start_pos + last_nl as u64 + 1;
            out.scanned = true;
            return out;
        }
        &chunk[first_nl + 1..=last_nl]
    } else {
        &chunk[..=last_nl]
    };
    st.offset = start_pos + last_nl as u64 + 1;
    out.scanned = true;

    let old_last_step = st.last_step;
    let mut seen_boundary = false;

    for ev in parse_events(slice) {
        if matches!(ev.kind, EventKind::SubagentInit) && st.role == SessionRole::Unknown {
            st.role = SessionRole::Subagent;
        }
        let is_new = seen_boundary || ev.step.is_none_or(|s| s > old_last_step);
        if let Some(step) = ev.step {
            if step > st.last_step {
                st.last_step = step;
            }
        }
        if !is_new {
            continue;
        }
        match ev.kind {
            EventKind::SubagentInit => {
                st.role = SessionRole::Subagent;
            }
            EventKind::UserInput { explicit } => {
                if explicit {
                    seen_boundary = true;
                    st.role = SessionRole::Main;
                    st.silent_calls = 0;
                    st.active_sec = 0.0;
                    st.consec_ignored = 0;
                    st.anchor_kind = AnchorKind::QueuedInput;
                    st.pending_nudge_inv = None;
                    st.tool_counts.clear();
                    out.anchor_reset = true;
                    // Keep st.llm_nudges intact for mid-turn queued inputs.
                }
            }
            EventKind::Checkpoint | EventKind::Nudge => {
                // CHECKPOINT never resets budgets; live Nudge counts are updated on emit.
            }
            EventKind::Planner {
                has_content,
                is_hollow,
                has_reset_tool,
                meta_only,
                work_tools,
            } => {
                if has_content {
                    if st.silent_calls > 0 {
                        out.streak_calls = Some(st.silent_calls);
                        out.streak_sec = Some(st.active_sec);
                    }
                    if is_hollow {
                        out.hollow_hits += 1;
                    }
                    if let Some(n_inv) = st.pending_nudge_inv.take() {
                        out.comply = Some(if inv == n_inv.saturating_add(1) {
                            "immediate"
                        } else {
                            "delayed"
                        });
                    }
                    st.silent_calls = 0;
                    st.active_sec = 0.0;
                    st.consec_ignored = 0;
                    st.anchor_kind = AnchorKind::Content;
                    st.tool_counts.clear();
                    out.anchor_reset = true;
                } else if has_reset_tool {
                    st.silent_calls = 0;
                    st.active_sec = 0.0;
                    st.consec_ignored = 0;
                    st.anchor_kind = AnchorKind::ResetTool;
                    st.tool_counts.clear();
                    out.anchor_reset = true;
                } else if meta_only {
                    out.meta_skips += 1;
                } else {
                    st.silent_calls += 1;
                    record_tool_counts(&mut st.tool_counts, &work_tools);
                }
            }
        }
    }
    out
}

/// Lazily scans the previous turn's tail on next turn's `inv == 0` for compliance and trailing silence.
pub(crate) fn scan_turn_end_tail(
    tpath: &Path,
    file_size: u64,
    prev_offset: u64,
    prev_last_step: i64,
    prev_silent_calls: u64,
    prev_active_sec: f64,
    had_pending_nudge: bool,
) -> TurnEndOutcome {
    let mut out = TurnEndOutcome {
        comply: had_pending_nudge.then_some("ignored"),
        streak_calls: (prev_silent_calls > 0).then_some(prev_silent_calls),
        streak_sec: (prev_silent_calls > 0).then_some(prev_active_sec),
        ..Default::default()
    };
    if file_size <= prev_offset {
        return out;
    }
    let Ok(mut f) = File::open(tpath) else {
        return out;
    };
    let delta = file_size - prev_offset;
    let capped = delta > TURN_END_SCAN_CAP;
    let start_pos = if capped {
        file_size - TURN_END_SCAN_CAP
    } else {
        prev_offset
    };
    if f.seek(SeekFrom::Start(start_pos)).is_err() {
        return out;
    }
    let mut chunk = Vec::with_capacity((file_size - start_pos) as usize);
    if f.read_to_end(&mut chunk).is_err() {
        return out;
    }
    let slice = if capped {
        match chunk.iter().position(|&b| b == b'\n') {
            Some(pos) => &chunk[pos + 1..],
            None => return out,
        }
    } else {
        &chunk[..]
    };

    let mut extra_calls = 0u64;
    for ev in parse_events(slice) {
        if ev.step.is_some_and(|s| s <= prev_last_step) {
            continue;
        }
        match ev.kind {
            EventKind::UserInput { explicit: true } => break,
            EventKind::Planner {
                has_content: true,
                is_hollow,
                ..
            } => {
                if had_pending_nudge {
                    out.comply = Some("turn_end");
                    out.is_hollow = is_hollow;
                }
                break;
            }
            EventKind::Planner {
                has_content: false,
                has_reset_tool: false,
                meta_only: false,
                ..
            } => {
                extra_calls += 1;
            }
            EventKind::Planner {
                has_reset_tool: true,
                ..
            } => {
                extra_calls = 0;
                break;
            }
            _ => {}
        }
    }

    let total_calls = prev_silent_calls + extra_calls;
    if total_calls > 0 {
        out.streak_calls = Some(total_calls);
        out.streak_sec = Some(prev_active_sec);
    }
    out
}
