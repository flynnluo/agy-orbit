//! Core PreInvocation engine: serde_json SIMD + IgnoredAny GENERIC skip, unified replay, per-call timer.

use crate::config::{load_config, Config, SkipEmptyMode};
use orbit_agy::fs::{append_rotated, atomic_write, fnv1a_hex, safe_id};
use orbit_agy::paths::resolve_transcript;
use orbit_agy::time::{now_epoch, parse_iso_epoch};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

pub const MARKER_PREFIX: &str = "[agy-nudge";
pub const SCHEMA_VERSION: u8 = 2;
pub const TAIL_READ_BYTES: u64 = 131_072;
pub const ERROR_MAX_BYTES: u64 = 524_288;
pub const PRUNE_INTERVAL_SEC: f64 = 86_400.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorKind {
    Turn,
    Nudge,
    Content,
    Interactive,
}

impl AnchorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Turn => "turn",
            Self::Nudge => "nudge",
            Self::Content => "content",
            Self::Interactive => "interactive",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataBackend {
    PluginData,
    Scratch,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub v: u8,
    pub uhash: String,
    pub has_ui: bool,
    pub ever_had_ui: bool,
    pub model: String,
    pub anchor_inv: u64,
    pub anchor_kind: AnchorKind,
    pub active_sec: f64,
    pub last_call_ts: f64,
    pub last_step: i64,
    pub offset: u64,
    pub ino: u64,
    pub seen_content: bool,
    pub ever_seen_content: bool,
    pub nudges: u32,
    #[serde(default)]
    pub streak: u32,
    pub post_nudge_content: bool,
}

impl State {
    #[allow(clippy::too_many_arguments)]
    fn new(
        uhash: String,
        has_ui: bool,
        ever_had_ui: bool,
        model: String,
        now: f64,
        offset: u64,
        ino: u64,
        ever_seen_content: bool,
    ) -> Self {
        Self {
            v: SCHEMA_VERSION,
            uhash,
            has_ui,
            ever_had_ui: has_ui || ever_had_ui,
            model,
            anchor_inv: 0,
            anchor_kind: AnchorKind::Turn,
            active_sec: 0.0,
            last_call_ts: now,
            last_step: -1,
            offset,
            ino,
            seen_content: false,
            ever_seen_content,
            nudges: 0,
            streak: 0,
            post_nudge_content: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRecord {
    pub v: u8,
    pub ts: f64,
    pub cid: String,
    pub inv: i64,
    pub ms: f64,
    pub act: String,
    pub has_ui: u8,
    pub model: String,
    pub calls: u64,
    pub sec: f64,
    pub n: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebuilt: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_nudge: Option<u8>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HookPayload {
    #[serde(rename = "conversationId")]
    pub conversation_id: Option<String>,
    #[serde(rename = "artifactDirectoryPath")]
    pub artifact_directory_path: Option<String>,
    #[serde(rename = "transcriptPath")]
    pub transcript_path: Option<String>,
    #[serde(rename = "lastUserInput")]
    pub last_user_input: Option<String>,
    #[serde(rename = "modelName")]
    pub model_name: Option<String>,
    #[serde(rename = "invocationNum")]
    pub invocation_num: Option<Value>,
}

macro_rules! ignore_other_json_types {
    ($val:expr) => {
        fn visit_none<E>(self) -> Result<Self::Value, E> { Ok($val) }
        fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok($val) }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> { Ok($val) }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> { Ok($val) }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> { Ok($val) }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> { Ok($val) }
    };
}

#[derive(Default)]
struct ContentProbe {
    has_text: bool,
    has_marker: bool,
}

impl<'de> Deserialize<'de> for ContentProbe {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ProbeVisitor;
        impl<'de> Visitor<'de> for ProbeVisitor {
            type Value = ContentProbe;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("transcript content")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ContentProbe {
                    has_text: !v.trim().is_empty(),
                    has_marker: v.contains(MARKER_PREFIX),
                })
            }
            ignore_other_json_types!(ContentProbe::default());
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(ContentProbe::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(ContentProbe::default())
            }
        }
        d.deserialize_any(ProbeVisitor)
    }
}

#[derive(Default)]
struct IsoEpoch(Option<f64>);

impl<'de> Deserialize<'de> for IsoEpoch {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct TsVisitor;
        impl<'de> Visitor<'de> for TsVisitor {
            type Value = IsoEpoch;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("ISO-8601 timestamp")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(IsoEpoch(parse_iso_epoch(v)))
            }
            ignore_other_json_types!(IsoEpoch(None));
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(IsoEpoch(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(IsoEpoch(None))
            }
        }
        d.deserialize_any(TsVisitor)
    }
}

struct InteractiveNameSeed<'a>(&'a Config);

impl<'de> DeserializeSeed<'de> for InteractiveNameSeed<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
        struct NameVisitor<'a>(&'a Config);
        impl<'de> Visitor<'de> for NameVisitor<'_> {
            type Value = bool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("tool name")
            }
            fn visit_str<E>(self, v: &str) -> Result<bool, E> {
                Ok(self.0.is_interactive_tool(v))
            }
            ignore_other_json_types!(false);
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(false)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(false)
            }
        }
        d.deserialize_any(NameVisitor(self.0))
    }
}

struct ToolCallHitSeed<'a>(&'a Config);

impl<'de> DeserializeSeed<'de> for ToolCallHitSeed<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
        struct EntryVisitor<'a>(&'a Config);
        impl<'de> Visitor<'de> for EntryVisitor<'_> {
            type Value = bool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("tool call object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
                let mut hit = false;
                while let Some(key) = map.next_key::<&str>()? {
                    if !hit && key == "name" {
                        hit = map.next_value_seed(InteractiveNameSeed(self.0))?;
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(hit)
            }
            ignore_other_json_types!(false);
            fn visit_str<E>(self, _: &str) -> Result<bool, E> { Ok(false) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(false)
            }
        }
        d.deserialize_any(EntryVisitor(self.0))
    }
}

struct InteractiveToolsSeed<'a>(&'a Config);

impl<'de> DeserializeSeed<'de> for InteractiveToolsSeed<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
        struct SeqVisitor<'a>(&'a Config);
        impl<'de> Visitor<'de> for SeqVisitor<'_> {
            type Value = bool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("tool_calls array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
                let mut hit = false;
                while let Some(found) = if hit {
                    seq.next_element::<IgnoredAny>()?.map(|_| false)
                } else {
                    seq.next_element_seed(ToolCallHitSeed(self.0))?
                } {
                    hit |= found;
                }
                Ok(hit)
            }
            ignore_other_json_types!(false);
            fn visit_str<E>(self, _: &str) -> Result<bool, E> { Ok(false) }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(false)
            }
        }
        d.deserialize_any(SeqVisitor(self.0))
    }
}

/// Custom seed skips `content` and `tool_calls` via `IgnoredAny` whenever `type` is already known irrelevant (`GENERIC`).
struct RawTranscriptLine {
    step_index: Option<i64>,
    kind_tag: u8, // 0=other/unknown, 1=boundary, 2=system_message, 3=planner
    ts: Option<f64>,
    content: ContentProbe,
    has_interactive: bool,
}

struct RawTranscriptLineSeed<'a>(&'a Config);

impl<'de> DeserializeSeed<'de> for RawTranscriptLineSeed<'_> {
    type Value = RawTranscriptLine;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<RawTranscriptLine, D::Error> {
        struct LineVisitor<'a>(&'a Config);
        impl<'de> Visitor<'de> for LineVisitor<'_> {
            type Value = RawTranscriptLine;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("transcript line object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawTranscriptLine, A::Error> {
                let mut step_index = None;
                let mut seen_type = false;
                let mut kind_tag = 0u8;
                let mut ts = None;
                let mut content = ContentProbe::default();
                let mut has_interactive = false;
                while let Some(key) = map.next_key::<&str>()? {
                    match key {
                        "step_index" => step_index = map.next_value::<Option<i64>>()?,
                        "type" => {
                            seen_type = true;
                            kind_tag = match map.next_value::<Option<&str>>()? {
                                Some("USER_INPUT" | "CHECKPOINT") => 1,
                                Some("SYSTEM_MESSAGE") => 2,
                                Some("PLANNER_RESPONSE") => 3,
                                _ => 0,
                            };
                        }
                        "created_at" => ts = map.next_value::<IsoEpoch>()?.0,
                        "content" => {
                            if !seen_type || kind_tag == 2 || kind_tag == 3 {
                                content = map.next_value::<ContentProbe>()?;
                            } else {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                        }
                        "tool_calls" => {
                            if !seen_type || kind_tag == 3 {
                                has_interactive = map.next_value_seed(InteractiveToolsSeed(self.0))?;
                            } else {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                        }
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(RawTranscriptLine { step_index, kind_tag, ts, content, has_interactive })
            }
        }
        d.deserialize_map(LineVisitor(self.0))
    }
}

enum EventKind {
    Boundary,
    Nudge,
    Planner { has_content: bool, has_interactive: bool },
}

struct ParsedEvent {
    step: Option<i64>,
    ts: Option<f64>,
    kind: EventKind,
}

#[derive(Default)]
struct ReplaySummary {
    turn_start: Option<f64>,
    boundary_seen: bool,
    boundary_step_reset: bool,
    responses: u64,
    last_nudge: Option<(usize, u64, Option<f64>)>,
    last_vis: Option<(usize, u64, i64, Option<f64>)>,
    last_interactive: Option<(usize, u64, i64, Option<f64>)>,
    planner_ts: Vec<(usize, Option<f64>)>,
    max_step: i64,
    nudges: u32,
    streak: u32,
    seen_content: bool,
    ever_seen_content: bool,
    post_nudge_content: bool,
}

fn round_to(val: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (val * scale).round() / scale
}

fn acc_gap(prev_ts: f64, ts: f64, gap_cap: f64) -> f64 {
    if prev_ts > 0.0 && ts > prev_ts {
        (ts - prev_ts).min(gap_cap)
    } else {
        0.0
    }
}

fn parse_non_neg_inv(val: Option<&Value>) -> Option<u64> {
    match val {
        Some(Value::Number(n)) => n.as_u64(),
        _ => None,
    }
}

pub fn resolve_data_dir(
    payload: &HookPayload,
    env_get: &dyn Fn(&str) -> Option<String>,
) -> (Option<PathBuf>, DataBackend) {
    if let Some(pd) = env_get("PLUGIN_DATA") {
        return (Some(PathBuf::from(pd)), DataBackend::PluginData);
    }
    if let Some(adp) = payload.artifact_directory_path.as_deref().filter(|s| !s.is_empty()) {
        if Path::new(adp).is_dir() {
            return (Some(Path::new(adp).join("scratch").join("agy-nudge")), DataBackend::Scratch);
        }
    }
    (None, DataBackend::None)
}

fn append_jsonl(path: &Path, rec: &EventRecord, max_bytes: u64) {
    if max_bytes == 0 {
        return;
    }
    if let Ok(mut line) = serde_json::to_vec(rec) {
        line.push(b'\n');
        append_rotated(path, &line, max_bytes);
    }
}

pub fn log_error(data_dir: Option<&Path>, msg: &str) {
    let Some(base) = data_dir else {
        return;
    };
    let entry = format!(
        "--- ts={:.3} pid={} v={}\n{msg}\n",
        now_epoch(),
        std::process::id(),
        env!("CARGO_PKG_VERSION")
    );
    append_rotated(&base.join("errors.log"), entry.as_bytes(), ERROR_MAX_BYTES);
}

fn load_state(path: &Path) -> Option<State> {
    let raw = fs::read(path).ok()?;
    let st: State = serde_json::from_slice(&raw).ok()?;
    (st.v == SCHEMA_VERSION).then_some(st)
}

fn save_state(path: &Path, st: &State) {
    if let Ok(bytes) = serde_json::to_vec(st) {
        let _ = atomic_write(path, &bytes);
    }
}

fn maybe_prune(data_dir: &Path, retention_days: u64, now: f64, backend: DataBackend, skip_path: &Path) {
    if backend != DataBackend::PluginData {
        return;
    }
    let marker = data_dir.join(".last_prune");
    if let Ok(meta) = fs::metadata(&marker) {
        if let Ok(elapsed) = meta.modified().and_then(|m| m.elapsed().map_err(|_| std::io::Error::other("skew"))) {
            if elapsed.as_secs_f64() < PRUNE_INTERVAL_SEC {
                return;
            }
        }
    }
    let cutoff = now - retention_days as f64 * 86_400.0;
    if let Ok(entries) = fs::read_dir(data_dir.join("state")) {
        for ent in entries.flatten() {
            let p = ent.path();
            if p == skip_path || p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(mtime) = ent.metadata().and_then(|m| m.modified()) {
                let secs = mtime.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(now);
                if secs < cutoff {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }
    let _ = fs::write(&marker, format!("{}\n", now.floor() as i64));
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn read_simple_str(b: &[u8], i: usize) -> Option<(&[u8], usize)> {
    if b.get(i) != Some(&b'"') {
        return None;
    }
    let start = i + 1;
    let mut j = start;
    while j < b.len() {
        match b[j] {
            b'\\' => return None,
            b'"' => return Some((&b[start..j], j + 1)),
            _ => j += 1,
        }
    }
    None
}

/// Fast O(1) prefix check: returns `true` only when a top-level simple `"type"` field
/// is known irrelevant (`GENERIC`, etc.) before any `"content"`, `"tool_calls"`, or nested container.
fn is_irrelevant_type_prefix(line: &[u8]) -> bool {
    let mut i = skip_ws(line, 0);
    if line.get(i) != Some(&b'{') {
        return false;
    }
    i += 1;
    loop {
        i = skip_ws(line, i);
        let Some((key, next)) = read_simple_str(line, i) else {
            return false;
        };
        i = skip_ws(line, next);
        if line.get(i) != Some(&b':') {
            return false;
        }
        i = skip_ws(line, i + 1);
        if key == b"type" {
            let Some((val, _)) = read_simple_str(line, i) else {
                return false;
            };
            return !matches!(val, b"USER_INPUT" | b"CHECKPOINT" | b"SYSTEM_MESSAGE" | b"PLANNER_RESPONSE");
        }
        if key == b"content" || key == b"tool_calls" {
            return false;
        }
        match line.get(i).copied() {
            Some(b'"') => {
                let Some((_, end)) = read_simple_str(line, i) else {
                    return false;
                };
                i = end;
            }
            Some(b'{' | b'[') | None => return false,
            Some(_) => {
                while i < line.len()
                    && matches!(line[i], b'0'..=b'9' | b'-' | b'.' | b'e' | b'E' | b'+' | b't' | b'r' | b'u' | b'f' | b'a' | b'l' | b's' | b'n')
                {
                    i += 1;
                }
            }
        }
        i = skip_ws(line, i);
        if line.get(i) == Some(&b',') {
            i += 1;
        } else {
            return false;
        }
    }
}

fn parse_events(chunk: &[u8], cfg: &Config) -> Vec<ParsedEvent> {
    let mut out = Vec::new();
    for line in chunk.split(|&b| b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if is_irrelevant_type_prefix(line) {
            continue;
        }
        let mut de = serde_json::Deserializer::from_slice(line);
        let Ok(raw) = RawTranscriptLineSeed(cfg).deserialize(&mut de) else {
            continue;
        };
        let kind = match raw.kind_tag {
            1 => EventKind::Boundary,
            2 if raw.content.has_marker => EventKind::Nudge,
            3 => EventKind::Planner {
                has_content: raw.content.has_text,
                has_interactive: raw.has_interactive,
            },
            _ => continue,
        };
        out.push(ParsedEvent { step: raw.step_index, ts: raw.ts, kind });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn replay_events(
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
                    let vis_step = ev.step.unwrap_or(sum.max_step);
                    sum.last_vis = Some((idx, sum.responses, vis_step, ev.ts));
                    if sum.nudges > 0 {
                        sum.post_nudge_content = true;
                    }
                }
                if has_interactive {
                    sum.streak = 0;
                    let int_step = ev.step.unwrap_or(sum.max_step);
                    sum.last_interactive = Some((idx, sum.responses, int_step, ev.ts));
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
    vis: Option<(usize, u64, i64, Option<f64>)>,
    inter: Option<(usize, u64, i64, Option<f64>)>,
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
fn rebuild_from_tail(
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

fn scan_delta(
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
    if f.seek(SeekFrom::Start(st.offset)).is_err() {
        return (false, false, false);
    }
    let mut chunk = Vec::with_capacity((file_size - st.offset) as usize);
    if f.read_to_end(&mut chunk).is_err() {
        return (false, false, false);
    }
    let Some(last_nl) = chunk.iter().rposition(|&b| b == b'\n') else {
        return (false, false, false);
    };
    st.offset += last_nl as u64 + 1;

    let events = parse_events(&chunk[..=last_nl], cfg);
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

    let valid_vis = sum.last_vis.filter(|v| sum.boundary_seen || sum.boundary_step_reset || v.2 > old_last_step);
    let valid_int = sum.last_interactive.filter(|it| sum.boundary_seen || sum.boundary_step_reset || it.2 > old_last_step);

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

fn render_nudge(
    cfg: &Config,
    level: u32,
    strict: bool,
    trigger: &str,
    anchor_kind: AnchorKind,
    calls: u64,
    active_sec: f64,
) -> Value {
    let status = if level >= 2 {
        "仍未汇报"
    } else if anchor_kind == AnchorKind::Content {
        "再次静默"
    } else {
        "无可见进展"
    };
    let mode = if strict { "strict" } else { "soft" };
    let mut text = format!(
        "[agy-nudge]\nlevel: {}/{}\nmode: {mode}\ntrigger: {trigger}\nanchor: {}\ncalls: {calls}\nactive_s: {}\nstatus: {status}",
        level,
        cfg.max_consecutive_nudges,
        anchor_kind.as_str(),
        active_sec.round() as u64,
    );
    let fmt_tpl = if level <= 1 { &cfg.format_line } else { &cfg.format };
    if !fmt_tpl.is_empty() {
        text.push_str("\nformat:\n");
        text.push_str(fmt_tpl);
        text.push_str("\naction: ");
        text.push_str(cfg.actions.pick(strict, level));
    } else {
        text.push_str("\naction: ");
        let raw_action = cfg.actions.pick(strict, level);
        let fallback = if level <= 1 { "按规则单行" } else { "按规则阶段短分行" };
        let replaced = raw_action.replace("按 format ", fallback);
        text.push_str(&replaced.replace("按 format", fallback));
    }
    json!({ "injectSteps": [{ "systemMessage": { "systemMessage": text } }] })
}

pub fn run(
    payload: &HookPayload,
    now: f64,
    env_get: &dyn Fn(&str) -> Option<String>,
    plugin_root: Option<&Path>,
    home: Option<&Path>,
) -> (Value, EventRecord) {
    let t0 = Instant::now();
    let cfg = load_config(plugin_root, env_get);

    let inv_opt = parse_non_neg_inv(payload.invocation_num.as_ref());
    let cid = payload.conversation_id.as_deref().unwrap_or("");
    let model = payload.model_name.as_deref().unwrap_or("").to_owned();
    let last_ui = payload.last_user_input.as_deref().unwrap_or("");
    let has_ui = !last_ui.trim().is_empty();
    let uhash = fnv1a_hex(last_ui);

    let (data_dir, backend) = resolve_data_dir(payload, env_get);
    let safe_cid = if cid.is_empty() { String::new() } else { safe_id(cid) };
    let state_path = data_dir
        .as_ref()
        .filter(|_| !safe_cid.is_empty())
        .map(|d| d.join("state").join(format!("{safe_cid}.json")));
    let events_path = data_dir.as_ref().map(|d| d.join("events.jsonl"));

    let finish = |out: Value, act: &str, calls: u64, sec: f64, nudges: u32, mode: Option<&str>, anchor: Option<&str>, rebuilt: bool, post_nudge: bool, log_event: bool| {
        let rec = EventRecord {
            v: SCHEMA_VERSION,
            ts: round_to(now, 3),
            cid: safe_cid.chars().take(12).collect(),
            inv: inv_opt.map(|i| i as i64).unwrap_or(-1),
            ms: round_to(t0.elapsed().as_secs_f64() * 1000.0, 2),
            act: act.to_owned(),
            has_ui: u8::from(has_ui),
            model: model.clone(),
            calls,
            sec: round_to(sec, 1),
            n: nudges,
            mode: mode.map(str::to_owned),
            anchor: anchor.map(str::to_owned),
            rebuilt: rebuilt.then_some(1),
            post_nudge: post_nudge.then_some(1),
        };
        if log_event {
            if let Some(ep) = &events_path {
                append_jsonl(ep, &rec, cfg.events_max_bytes);
            }
        }
        (out, rec)
    };

    let Some(inv) = inv_opt else {
        return finish(json!({}), "bad_inv", 0, 0.0, 0, None, None, false, false, false);
    };
    let max_n = cfg.max_nudges_per_turn;
    if max_n == 0 {
        return finish(json!({}), "disabled", 0, 0.0, 0, None, None, false, false, false);
    }

    let prev = state_path.as_deref().and_then(load_state);
    let ever_had_ui = has_ui || prev.as_ref().is_some_and(|s| s.ever_had_ui);

    match cfg.skip_empty {
        SkipEmptyMode::Turn if !has_ui => {
            return finish(json!({}), "skip_empty", 0, 0.0, 0, None, None, false, false, false);
        }
        SkipEmptyMode::NoUiSession if !ever_had_ui => {
            return finish(json!({}), "skip_empty", 0, 0.0, 0, None, None, false, false, false);
        }
        _ => {}
    }

    let gap_cap = cfg.step_gap_cap_seconds as f64;

    if inv == 0 {
        let tinfo = resolve_transcript(
            payload.transcript_path.as_deref(),
            payload.artifact_directory_path.as_deref(),
            payload.conversation_id.as_deref(),
            home,
        );
        let (ino, size) = tinfo.as_ref().map_or((0, 0), |(_, i, s)| (*i, *s));
        if let (Some(sp), Some(dd)) = (&state_path, &data_dir) {
            let ever_content = prev.as_ref().is_some_and(|p| p.model == model && (p.ever_seen_content || p.seen_content));
            save_state(sp, &State::new(uhash, has_ui, ever_had_ui, model.clone(), now, size, ino, ever_content));
            maybe_prune(dd, cfg.state_retention_days, now, backend, sp);
        }
        return finish(json!({}), "turn_start", 0, 0.0, 0, None, None, false, false, true);
    }

    let same_turn = prev.as_ref().is_some_and(|s| s.uhash == uhash && s.anchor_inv <= inv);

    if same_turn && has_ui {
        if let Some(st) = prev.as_ref() {
            if st.nudges >= max_n && (st.post_nudge_content || inv > st.anchor_inv + 2) {
                return finish(json!({}), "cap_fast", 0, 0.0, st.nudges, None, None, false, false, true);
            }
        }
    }

    let tinfo = resolve_transcript(
        payload.transcript_path.as_deref(),
        payload.artifact_directory_path.as_deref(),
        payload.conversation_id.as_deref(),
        home,
    );
    let (ino, size) = tinfo.as_ref().map_or((0, 0), |(_, i, s)| (*i, *s));
    let tpath = tinfo.as_ref().map(|(p, _, _)| p.as_path());

    let mut rebuilt = false;
    let mut newly_post_nudge = false;
    let mut saw_planner = false;
    let mut dirty = false;

    let mut st = match (same_turn, prev) {
        (true, Some(mut cur)) => {
            if !model.is_empty() && model != cur.model {
                cur.model = model.clone();
                cur.seen_content = false;
                cur.ever_seen_content = false;
                dirty = true;
            }
            if !cur.ever_had_ui && ever_had_ui {
                cur.ever_had_ui = true;
                dirty = true;
            }
            let needs_rebuild = tinfo.is_some()
                && if cur.ino == 0 && cur.offset == 0 {
                    cur.ino = ino;
                    dirty = true;
                    false
                } else {
                    ino != cur.ino || size < cur.offset
                };

            if needs_rebuild {
                rebuilt = true;
                dirty = true;
                let ever = cur.ever_seen_content || cur.seen_content;
                rebuild_from_tail(tpath, ino, size, inv, now, uhash, has_ui, ever_had_ui, model.clone(), ever, &cfg)
            } else {
                if let Some(tp) = tpath {
                    if size > cur.offset {
                        let (scanned, pn, sp) = scan_delta(tp, size, &mut cur, inv, now, &cfg);
                        dirty |= scanned;
                        newly_post_nudge = pn;
                        saw_planner = sp;
                    }
                }
                cur
            }
        }
        (_, old) => {
            rebuilt = true;
            dirty = true;
            let ever = old.is_some_and(|p| p.model == model && (p.ever_seen_content || p.seen_content));
            rebuild_from_tail(tpath, ino, size, inv, now, uhash, has_ui, ever_had_ui, model.clone(), ever, &cfg)
        }
    };

    let active_sec = st.active_sec + acc_gap(st.last_call_ts, now, gap_cap);
    if saw_planner || rebuilt {
        st.active_sec = round_to(active_sec, 3);
        st.last_call_ts = now;
        dirty = true;
    }

    let anchor_kind = st.anchor_kind;
    let calls = inv.saturating_sub(st.anchor_inv);
    let strict = st.ever_seen_content || st.seen_content || cfg.is_strict_model(&st.model);
    let mode_str = if strict { "strict" } else { "soft" };

    if st.nudges >= max_n {
        if dirty {
            if let Some(sp) = &state_path {
                save_state(sp, &st);
            }
        }
        return finish(json!({}), "cap", calls, active_sec, st.nudges, Some(mode_str), None, rebuilt, newly_post_nudge, true);
    }

    if st.streak >= cfg.max_consecutive_nudges {
        if dirty {
            if let Some(sp) = &state_path {
                save_state(sp, &st);
            }
        }
        return finish(json!({}), "cap_streak", calls, active_sec, st.nudges, Some(mode_str), None, rebuilt, newly_post_nudge, true);
    }

    let trigger = if calls >= cfg.calls_threshold {
        Some("calls")
    } else if calls >= cfg.min_calls_for_time && active_sec >= cfg.active_seconds_threshold as f64 {
        Some("time")
    } else {
        None
    };

    let Some(trigger) = trigger else {
        if dirty {
            if let Some(sp) = &state_path {
                save_state(sp, &st);
            }
        }
        return finish(json!({}), "below", calls, active_sec, st.nudges, Some(mode_str), None, rebuilt, newly_post_nudge, true);
    };

    st.nudges += 1;
    st.streak += 1;
    st.anchor_inv = inv;
    st.anchor_kind = AnchorKind::Nudge;
    st.active_sec = 0.0;
    st.last_call_ts = now;
    st.post_nudge_content = false;
    if let Some(sp) = &state_path {
        save_state(sp, &st);
    }

    let out = render_nudge(&cfg, st.streak, strict, trigger, anchor_kind, calls, active_sec);
    let act = if trigger == "calls" { "nudge_calls" } else { "nudge_time" };
    finish(out, act, calls, active_sec, st.nudges, Some(mode_str), Some(anchor_kind.as_str()), rebuilt, newly_post_nudge, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_agy::fs::meta_ino_len;
    use orbit_agy::paths::TRANSCRIPT_REL;
    use orbit_agy::time::{format_iso_utc, now_nanos};
    use std::fs::OpenOptions;
    use std::io::Write;

    struct Sim {
        tmp: PathBuf,
        adp: PathBuf,
        pd: PathBuf,
        log: PathBuf,
        step: i64,
    }

    impl Sim {
        fn new(tag: &str) -> Self {
            let tmp = std::env::temp_dir().join(format!("agy-nudge-eng-{tag}-{}-{}", std::process::id(), now_nanos()));
            let adp = tmp.join("adp");
            let pd = tmp.join("pd");
            let log = adp.join(TRANSCRIPT_REL);
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            fs::write(
                tmp.join("settings.json"),
                r#"{"calls_threshold":99,"active_seconds_threshold":90,"min_calls_for_time":2,"step_gap_cap_seconds":45}"#,
            )
            .unwrap();
            Self { tmp, adp, pd, log, step: 0 }
        }

        fn write(&mut self, stype: &str, content: &str, ts: f64) {
            let mut f = OpenOptions::new().create(true).append(true).open(&self.log).unwrap();
            writeln!(
                f,
                "{}",
                json!({"step_index": self.step, "type": stype, "content": content, "created_at": format_iso_utc(ts)})
            )
            .unwrap();
            self.step += 1;
        }

        fn invoke(&self, inv: u64, now: f64) -> (Value, EventRecord) {
            let pd = self.pd.display().to_string();
            let env = |k: &str| (k == "PLUGIN_DATA").then(|| pd.clone());
            let payload = HookPayload {
                conversation_id: Some("sim".to_owned()),
                artifact_directory_path: Some(self.adp.display().to_string()),
                transcript_path: Some(self.log.display().to_string()),
                last_user_input: Some("run".to_owned()),
                model_name: Some("gemini-pro".to_owned()),
                invocation_num: Some(json!(inv)),
            };
            run(&payload, now, &env, Some(&self.tmp), Some(&self.tmp))
        }
    }

    impl Drop for Sim {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.tmp);
        }
    }

    #[test]
    fn approval_pause_and_parallel_tools_cap_once_per_call() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("cap-once");
        sim.write("USER_INPUT", "run", base);
        let _ = sim.invoke(0, base);
        sim.write("PLANNER_RESPONSE", "", base + 1.0);
        sim.write("GENERIC", "g1", base + 31.0);
        sim.write("GENERIC", "g2", base + 61.0);
        sim.write("GENERIC", "g3", base + 301.0);
        let (out1, rec1) = sim.invoke(1, base + 302.0);
        assert_eq!(out1, json!({}));
        assert!((rec1.sec - 45.0).abs() < 0.2);

        sim.write("PLANNER_RESPONSE", "", base + 303.0);
        sim.write("GENERIC", "ok", base + 304.0);
        let (out2, rec2) = sim.invoke(2, base + 304.0);
        assert_eq!(out2, json!({}));
        assert!((rec2.sec - 47.0).abs() < 0.2);
        assert_eq!(rec2.act, "below");
    }

    #[test]
    fn two_consecutive_slow_calls_trigger_time_nudge() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("two-slow");
        sim.write("USER_INPUT", "run", base);
        let _ = sim.invoke(0, base);
        sim.write("PLANNER_RESPONSE", "", base + 1.0);
        sim.write("GENERIC", "build1", base + 60.0);
        let (out1, rec1) = sim.invoke(1, base + 60.0);
        assert_eq!(out1, json!({}));
        assert!((rec1.sec - 45.0).abs() < 0.2);
        sim.write("PLANNER_RESPONSE", "", base + 61.0);
        sim.write("GENERIC", "build2", base + 120.0);
        let (out2, rec2) = sim.invoke(2, base + 120.0);
        assert!(out2.get("injectSteps").is_some());
        assert_eq!(rec2.act, "nudge_time");
        assert!((rec2.sec - 90.0).abs() < 0.2);
    }

    #[test]
    fn parses_content_before_type_and_skips_generic() {
        let cfg = Config::default();
        let line = br#"{"content":"[agy-nudge]\nlevel: 1/2","type":"SYSTEM_MESSAGE","step_index":3,"created_at":"2026-12-21T12:00:00Z"}"#;
        let evs = parse_events(line, &cfg);
        assert_eq!(evs.len(), 1);
        assert!(matches!(evs[0].kind, EventKind::Nudge));

        let pr = br#"{"content":"visible reply","type":"PLANNER_RESPONSE","step_index":4}"#;
        let evs2 = parse_events(pr, &cfg);
        assert_eq!(evs2.len(), 1);
        assert!(matches!(evs2[0].kind, EventKind::Planner { has_content: true, has_interactive: false }));

        let pr_int = br#"{"tool_calls":[{"name":"ask_question","args":{"questions":"[]"}}],"type":"PLANNER_RESPONSE","step_index":5}"#;
        let evs3 = parse_events(pr_int, &cfg);
        assert_eq!(evs3.len(), 1);
        assert!(matches!(evs3[0].kind, EventKind::Planner { has_content: false, has_interactive: true }));

        let gen = br#"{"type":"GENERIC","tool_calls":[{"name":"ask_question"}],"content":"{\"type\":\"PLANNER_RESPONSE\"}","step_index":6}"#;
        assert!(parse_events(gen, &cfg).is_empty());
    }

    #[test]
    fn interactive_tool_rebuild_excludes_user_wait_gap() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("int-rebuild");
        sim.write("USER_INPUT", "run", base);
        let mut f = OpenOptions::new().create(true).append(true).open(&sim.log).unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "step_index": sim.step,
                "type": "PLANNER_RESPONSE",
                "content": "",
                "tool_calls": [{"name": "ask_question", "args": {}}],
                "created_at": format_iso_utc(base + 1.0),
            })
        )
        .unwrap();
        sim.step += 1;
        drop(f);
        sim.write("GENERIC", "A1: ok", base + 181.0);
        sim.write("PLANNER_RESPONSE", "", base + 182.0);
        sim.write("PLANNER_RESPONSE", "", base + 185.0);
        let (out, rec) = sim.invoke(3, base + 187.0);
        assert_eq!(out, json!({}));
        assert_eq!(rec.rebuilt, Some(1));
        assert_eq!(rec.calls, 2);
        assert!((rec.sec - 5.0).abs() < 0.2, "unexpected active_sec: {}", rec.sec);
    }

    #[test]
    fn rebuild_nudge_after_interactive_same_inv_keeps_nudge_anchor() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("nudge-after-int");
        sim.write("USER_INPUT", "run", base);
        let mut f = OpenOptions::new().create(true).append(true).open(&sim.log).unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "step_index": sim.step,
                "type": "PLANNER_RESPONSE",
                "content": "",
                "tool_calls": [{"name": "ask_question", "args": {}}],
                "created_at": format_iso_utc(base + 1.0),
            })
        )
        .unwrap();
        sim.step += 1;
        drop(f);
        sim.write("SYSTEM_MESSAGE", "[agy-nudge]\nlevel: 1/2", base + 2.0);
        let meta = fs::metadata(&sim.log).unwrap();
        let cfg = Config::default();
        let st = rebuild_from_tail(
            Some(&sim.log),
            meta_ino_len(&meta).0,
            meta.len(),
            1,
            base + 3.0,
            "h".to_owned(),
            true,
            true,
            "gemini-pro".to_owned(),
            false,
            &cfg,
        );
        assert_eq!(st.anchor_kind, AnchorKind::Nudge);
        assert_eq!(st.nudges, 1);
        assert_eq!(st.streak, 1);
    }

    #[test]
    fn generic_prefix_skip_handles_normal_and_adversarial_lines() {
        let big = format!(r#"{{"step_index":2,"type":"GENERIC","content":"{}"}}"#, "x\\\"".repeat(5000));
        assert!(is_irrelevant_type_prefix(big.as_bytes()));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":1,"type":"PLANNER_RESPONSE","content":""}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":0,"type":"USER_INPUT","content":"hi"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":0,"type":"CHECKPOINT","content":"x"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":0,"type":"SYSTEM_MESSAGE","content":"[agy-nudge]"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"content":"x","type":"GENERIC"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"meta":{"a":1},"type":"GENERIC"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"arr":[1,2],"type":"GENERIC"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":1,"type":"GENE"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":1,"type":"GEN\u0045RIC"}"#));
    }

    #[test]
    fn scratch_fallback_logs_errors_to_scratch_dir() {
        let sim = Sim::new("scratch-err");
        let payload = HookPayload {
            artifact_directory_path: Some(sim.adp.display().to_string()),
            ..Default::default()
        };
        let (dd, backend) = resolve_data_dir(&payload, &|_| None);
        assert_eq!(backend, DataBackend::Scratch);
        log_error(dd.as_deref(), "boom");
        assert!(fs::read_to_string(dd.unwrap().join("errors.log")).unwrap().contains("boom"));
    }
}
