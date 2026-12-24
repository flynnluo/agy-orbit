//! Event replay, planner anchor selection, tail rebuild, and incremental delta scan.

use super::parser::parse_events;
use super::types::{EventKind, ParsedEvent, ReplaySummary};
use super::{acc_gap, round_to, AnchorKind, State, MAX_DELTA_BYTES, TAIL_READ_BYTES};
use crate::config::Config;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[allow(clippy::too_many_arguments)]
pub(crate) fn replay_events(
    events: &[ParsedEvent],
    init_max_step: i64,
    init_nudges: u32,
    init_streak: u32,
    init_seen_content: bool,
    init_ever_seen_content: bool,
    init_post_nudge: bool,
    track_nudges: bool,
) -> ReplaySummary {
    let mut sum = ReplaySummary {
        max_step: init_max_step,
        nudges: init_nudges,
        streak: init_streak,
        seen_content: init_seen_content,
        ever_seen_content: init_ever_seen_content,
        post_nudge_content: init_post_nudge,
        ..Default::default()
    };

    for (idx, ev) in events.iter().enumerate() {
        if let Some(step) = ev.step {
            if matches!(ev.kind, EventKind::Boundary) && step < sum.max_step {
                sum.max_step = step;
                sum.boundary_step_reset = true;
            } else if step > sum.max_step {
                sum.max_step = step;
            }
        }
        match ev.kind {
            EventKind::Boundary => {
                sum.boundary_seen = true;
                sum.responses = 0;
                sum.last_nudge = None;
                sum.last_vis = None;
                sum.last_interactive = None;
                sum.planner_ts.clear();
                sum.nudges = 0;
                sum.streak = 0;
                sum.seen_content = false;
                sum.post_nudge_content = false;
                if let Some(ts) = ev.ts {
                    sum.turn_start = Some(ts);
                }
            }
            EventKind::Nudge if track_nudges => {
                sum.nudges += 1;
                sum.streak += 1;
                sum.last_nudge = Some((idx, sum.responses, ev.ts));
            }
            EventKind::Planner { has_content, has_interactive } => {
                sum.planner_ts.push((idx, ev.ts));
                if has_content {
                    sum.seen_content = true;
                    sum.ever_seen_content = true;
                    sum.streak = 0;
                    sum.last_vis = Some((idx, sum.responses, ev.step, ev.ts));
                    if sum.nudges > 0 {
                        sum.post_nudge_content = true;
                    }
                }
                if has_interactive {
                    sum.streak = 0;
                    sum.last_interactive = Some((idx, sum.responses, ev.step, ev.ts));
                }
                sum.responses += 1;
            }
            EventKind::Nudge => {}
        }
    }
    sum
}

fn accumulate_completed_calls(
    planner_ts: &[(usize, Option<f64>)],
    after_idx: Option<usize>,
    anchor_is_planner: bool,
    rebase_first_ts: bool,
    start_ts: f64,
    gap_cap: f64,
) -> (f64, f64) {
    let mut active = 0.0;
    let mut prev = start_ts;
    let mut seen_first = anchor_is_planner;
    for &(idx, ts_opt) in planner_ts {
        if after_idx.is_some_and(|cutoff| idx <= cutoff) {
            continue;
        }
        if !seen_first {
            seen_first = true;
            if rebase_first_ts {
                if let Some(ts) = ts_opt {
                    prev = ts;
                }
            }
            continue;
        }
        if let Some(ts) = ts_opt {
            active += acc_gap(prev, ts, gap_cap);
            if ts > prev {
                prev = ts;
            }
        }
    }
    (active, prev)
}

fn choose_planner_anchor(
    vis: Option<(usize, u64, Option<i64>, Option<f64>)>,
    inter: Option<(usize, u64, Option<i64>, Option<f64>)>,
) -> Option<(bool, usize, u64, Option<f64>)> {
    match (vis, inter) {
        (Some(v), Some(it)) if it.0 >= v.0 => Some((true, it.0, it.1, it.3)),
        (Some(v), _) => Some((false, v.0, v.1, v.3)),
        (None, Some(it)) => Some((true, it.0, it.1, it.3)),
        (None, None) => None,
    }
}

struct AppliedAnchor {
    anchor_inv: u64,
    anchor_kind: AnchorKind,
    anchor_idx: usize,
    anchor_is_planner: bool,
    rebase_first_ts: bool,
    anchor_ts: f64,
}

fn resolve_planner_anchor(
    chosen: (bool, usize, u64, Option<f64>),
    inv: u64,
    responses: u64,
    now: f64,
) -> AppliedAnchor {
    let (is_int, pidx, presp, pts) = chosen;
    if is_int {
        let at_tail = presp + 1 == responses;
        AppliedAnchor {
            anchor_inv: if at_tail {
                inv
            } else {
                inv.saturating_sub(responses.saturating_sub(presp + 1))
            },
            anchor_kind: AnchorKind::Interactive,
            anchor_idx: pidx,
            anchor_is_planner: false,
            rebase_first_ts: true,
            anchor_ts: if at_tail { now } else { pts.unwrap_or(now) },
        }
    } else {
        AppliedAnchor {
            anchor_inv: inv.saturating_sub(responses.saturating_sub(presp)),
            anchor_kind: AnchorKind::Content,
            anchor_idx: pidx,
            anchor_is_planner: true,
            rebase_first_ts: false,
            anchor_ts: pts.unwrap_or(now),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn rebuild_from_tail(
    tpath: Option<&Path>,
    ino: u64,
    size: u64,
    inv: u64,
    now: f64,
    uhash: String,
    has_ui: bool,
    ever_had_ui: bool,
    model: String,
    ever_seen_content: bool,
    cfg: &Config,
) -> State {
    let gap_cap = cfg.step_gap_cap_seconds as f64;
    let mut events = Vec::new();
    if let (Some(p), true) = (tpath, size > 0) {
        if let Ok(mut f) = File::open(p) {
            let seek_pos = size.saturating_sub(TAIL_READ_BYTES);
            if f.seek(SeekFrom::Start(seek_pos)).is_ok() {
                let mut buf = Vec::with_capacity((size - seek_pos) as usize);
                if f.read_to_end(&mut buf).is_ok() {
                    let slice = if seek_pos > 0 {
                        buf.iter().position(|&b| b == b'\n').map_or(&[][..], |pos| &buf[pos + 1..])
                    } else {
                        &buf[..]
                    };
                    events = parse_events(slice, cfg);
                }
            }
        }
    }

    let start = events
        .iter()
        .rposition(|ev| matches!(ev.kind, EventKind::Boundary))
        .unwrap_or(0);
    let sum = replay_events(&events[start..], -1, 0, 0, false, ever_seen_content, false, true);
    let turn_start = sum.turn_start.unwrap_or(now);

    let mut anchor_inv = 0u64;
    let mut anchor_kind = AnchorKind::Turn;
    let mut anchor_idx: Option<usize> = None;
    let mut anchor_ts = turn_start;
    let mut anchor_is_planner = false;
    let mut rebase_first_ts = false;

    if let Some((nidx, nresp, nts)) = sum.last_nudge {
        anchor_inv = inv.saturating_sub(sum.responses.saturating_sub(nresp));
        anchor_kind = AnchorKind::Nudge;
        anchor_idx = Some(nidx);
        if let Some(ts) = nts {
            anchor_ts = ts;
        }
    }
    if let Some(chosen) = choose_planner_anchor(sum.last_vis, sum.last_interactive) {
        if anchor_idx.is_none_or(|aidx| chosen.1 > aidx) {
            let applied = resolve_planner_anchor(chosen, inv, sum.responses, now);
            anchor_inv = applied.anchor_inv;
            anchor_kind = applied.anchor_kind;
            anchor_idx = Some(applied.anchor_idx);
            anchor_is_planner = applied.anchor_is_planner;
            rebase_first_ts = applied.rebase_first_ts;
            anchor_ts = applied.anchor_ts;
        }
    }

    let (active_sec, last_call_ts) = accumulate_completed_calls(
        &sum.planner_ts,
        anchor_idx,
        anchor_is_planner,
        rebase_first_ts,
        anchor_ts,
        gap_cap,
    );

    let mut st = State::new(uhash, has_ui, ever_had_ui, model, turn_start, size, ino, sum.ever_seen_content);
    st.anchor_inv = anchor_inv;
    st.anchor_kind = anchor_kind;
    st.active_sec = round_to(active_sec, 3);
    st.last_call_ts = last_call_ts;
    st.last_step = sum.max_step;
    st.seen_content = sum.seen_content;
    st.nudges = sum.nudges;
    st.streak = sum.streak;
    st.post_nudge_content = sum.post_nudge_content;
    st
}

pub(crate) fn scan_delta(
    tpath: &Path,
    file_size: u64,
    st: &mut State,
    inv: u64,
    now: f64,
    cfg: &Config,
) -> (bool, bool, bool) {
    let gap_cap = cfg.step_gap_cap_seconds as f64;
    if file_size <= st.offset {
        return (false, false, false);
    }
    let Ok(mut f) = File::open(tpath) else {
        return (false, false, false);
    };
    let delta = file_size - st.offset;
    let capped = delta > MAX_DELTA_BYTES;
    let start_pos = if capped {
        file_size - MAX_DELTA_BYTES
    } else {
        st.offset
    };
    if f.seek(SeekFrom::Start(start_pos)).is_err() {
        return (false, false, false);
    }
    let mut chunk = Vec::with_capacity((file_size - start_pos) as usize);
    if f.read_to_end(&mut chunk).is_err() {
        return (false, false, false);
    }
    let Some(last_nl) = chunk.iter().rposition(|&b| b == b'\n') else {
        if capped {
            st.offset = file_size;
            return (true, false, false);
        }
        return (false, false, false);
    };
    let slice = if capped {
        let Some(first_nl) = chunk[..=last_nl].iter().position(|&b| b == b'\n') else {
            st.offset = start_pos + last_nl as u64 + 1;
            return (true, false, false);
        };
        if first_nl >= last_nl {
            st.offset = start_pos + last_nl as u64 + 1;
            return (true, false, false);
        }
        &chunk[first_nl + 1..=last_nl]
    } else {
        &chunk[..=last_nl]
    };
    st.offset = start_pos + last_nl as u64 + 1;

    let events = parse_events(slice, cfg);
    let old_last_step = st.last_step;
    let old_post_nudge = st.post_nudge_content;

    let sum = replay_events(
        &events,
        old_last_step,
        st.nudges,
        st.streak,
        st.seen_content,
        st.ever_seen_content || st.seen_content,
        old_post_nudge,
        false,
    );

    let mut active_sec = st.active_sec;
    let mut last_call_ts = st.last_call_ts;
    let mut anchor_inv = st.anchor_inv;
    let mut anchor_idx: Option<usize> = None;
    let mut anchor_is_planner = false;
    let mut rebase_first_ts = false;
    let mut reset_anchor = false;
    let mut post_nudge = if sum.boundary_seen { false } else { old_post_nudge };

    if sum.boundary_seen {
        anchor_inv = inv.saturating_sub(sum.responses);
        st.anchor_inv = anchor_inv;
        st.anchor_kind = AnchorKind::Turn;
        st.nudges = 0;
        active_sec = 0.0;
        last_call_ts = sum.turn_start.unwrap_or(now);
        reset_anchor = true;
    }

    let step_is_new = |s: Option<i64>| sum.boundary_seen || sum.boundary_step_reset || s.is_none_or(|v| v > old_last_step);
    let valid_vis = sum.last_vis.filter(|v| step_is_new(v.2));
    let valid_int = sum.last_interactive.filter(|it| step_is_new(it.2));

    if let Some(chosen) = choose_planner_anchor(valid_vis, valid_int) {
        let applied = resolve_planner_anchor(chosen, inv, sum.responses, now);
        if applied.anchor_inv >= anchor_inv {
            st.anchor_inv = applied.anchor_inv;
            st.anchor_kind = applied.anchor_kind;
            anchor_idx = Some(applied.anchor_idx);
            anchor_is_planner = applied.anchor_is_planner;
            rebase_first_ts = applied.rebase_first_ts;
            active_sec = 0.0;
            last_call_ts = applied.anchor_ts;
            reset_anchor = true;
            if valid_vis.is_some() && st.nudges > 0 {
                post_nudge = true;
            }
        }
    }

    let (delta_active, new_last_ts) = accumulate_completed_calls(
        &sum.planner_ts,
        anchor_idx,
        anchor_is_planner,
        rebase_first_ts,
        last_call_ts,
        gap_cap,
    );
    active_sec = if reset_anchor { delta_active } else { active_sec + delta_active };

    let newly_post_nudge = !old_post_nudge && post_nudge;
    st.active_sec = round_to(active_sec, 3);
    st.last_call_ts = new_last_ts;
    st.last_step = sum.max_step;
    st.seen_content = sum.seen_content;
    st.ever_seen_content = sum.ever_seen_content;
    st.streak = sum.streak;
    st.post_nudge_content = post_nudge;
    (true, newly_post_nudge, sum.responses > 0)
}

