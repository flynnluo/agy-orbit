//! State, hook payload, event record, and lightweight serde types for agy-nudge v3.

use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::fmt;

pub const SCHEMA_VERSION: u8 = 3;
pub(crate) const MARKER_PREFIX: &str = "[agy-nudge] ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionRole {
    #[default]
    Unknown,
    Main,
    Subagent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorKind {
    #[default]
    Turn,
    Content,
    ResetTool,
    QueuedInput,
    Nudge,
}

impl AnchorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Turn => "turn",
            Self::Content => "content",
            Self::ResetTool => "reset_tool",
            Self::QueuedInput => "queued_input",
            Self::Nudge => "nudge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RebuildReason {
    ColdStart,
    InodeChanged,
    FileTruncated,
    StepRegression,
}

impl RebuildReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ColdStart => "cold_start",
            Self::InodeChanged => "inode_changed",
            Self::FileTruncated => "file_truncated",
            Self::StepRegression => "step_regression",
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
    pub role: SessionRole,
    pub ino: u64,
    pub offset: u64,
    pub last_step: i64,
    pub last_inv: u64,
    pub last_inv_ts: f64,
    pub silent_calls: u64,
    pub anchor_kind: AnchorKind,
    pub active_sec: f64,
    pub llm_nudges: u32,
    pub consec_ignored: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_nudge_inv: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_model: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_counts: Vec<(String, u32)>,
}

impl State {
    pub(crate) fn new_turn(
        role: SessionRole,
        ino: u64,
        offset: u64,
        last_step: i64,
        inv: u64,
        now: f64,
    ) -> Self {
        Self {
            v: SCHEMA_VERSION,
            role,
            ino,
            offset,
            last_step,
            last_inv: inv,
            last_inv_ts: now,
            silent_calls: 0,
            anchor_kind: AnchorKind::Turn,
            active_sec: 0.0,
            llm_nudges: 0,
            consec_ignored: 0,
            pending_nudge_inv: None,
            last_model: String::new(),
            tool_counts: Vec::new(),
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
    pub model: String,
    pub calls: u64,
    pub sec: f64,
    pub n: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebuild: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent_streak_calls: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent_streak_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hollow: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta_skip: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<bool>,
}

fn deserialize_lenient_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    struct LenientU64;
    impl<'de> Visitor<'de> for LenientU64 {
        type Value = Option<u64>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("non-negative integer")
        }
        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> { Ok(Some(v)) }
        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> { Ok(u64::try_from(v).ok()) }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> { Ok(None) }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> { Ok(None) }
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> { Ok(None) }
        fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    d.deserialize_any(LenientU64)
}

fn lenient_opt_str<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Cow<'de, str>>, D::Error> {
    struct OptStrVisitor;
    impl<'de> Visitor<'de> for OptStrVisitor {
        type Value = Option<Cow<'de, str>>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("optional string")
        }
        fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
            Ok(Some(Cow::Borrowed(v)))
        }
        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(Some(Cow::Owned(v.to_owned())))
        }
        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(Some(Cow::Owned(v)))
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> { Ok(None) }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> { Ok(None) }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> { Ok(None) }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> { Ok(None) }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    d.deserialize_any(OptStrVisitor)
}

fn lenient_tool_calls<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawToolCall<'de>>, D::Error> {
    struct CallsVisitor;
    impl<'de> Visitor<'de> for CallsVisitor {
        type Value = Vec<RawToolCall<'de>>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("tool_calls array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(item) = seq.next_element::<RawToolCall<'de>>()? {
                out.push(item);
            }
            Ok(out)
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(Vec::new()) }
        fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(Vec::new()) }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> { Ok(Vec::new()) }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> { Ok(Vec::new()) }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> { Ok(Vec::new()) }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> { Ok(Vec::new()) }
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> { Ok(Vec::new()) }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(Vec::new())
        }
    }
    d.deserialize_any(CallsVisitor)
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
    #[serde(default, rename = "invocationNum", deserialize_with = "deserialize_lenient_u64")]
    pub invocation_num: Option<u64>,
    #[serde(default, rename = "initialNumSteps", deserialize_with = "deserialize_lenient_u64")]
    pub initial_num_steps: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RawToolCall<'a> {
    #[serde(default, borrow, deserialize_with = "lenient_opt_str")]
    pub(crate) name: Option<Cow<'a, str>>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RawTranscriptLine<'a> {
    #[serde(default)]
    pub(crate) step_index: Option<i64>,
    #[serde(default, borrow, deserialize_with = "lenient_opt_str")]
    pub(crate) source: Option<Cow<'a, str>>,
    #[serde(default, rename = "type", borrow, deserialize_with = "lenient_opt_str")]
    pub(crate) kind: Option<Cow<'a, str>>,
    #[serde(default, borrow, deserialize_with = "lenient_opt_str")]
    pub(crate) content: Option<Cow<'a, str>>,
    #[serde(default, borrow, deserialize_with = "lenient_tool_calls")]
    pub(crate) tool_calls: Vec<RawToolCall<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EventKind {
    UserInput { explicit: bool },
    SubagentInit,
    Checkpoint,
    Nudge,
    Planner {
        has_content: bool,
        is_hollow: bool,
        has_reset_tool: bool,
        meta_only: bool,
        work_tools: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedEvent {
    pub(crate) step: Option<i64>,
    pub(crate) kind: EventKind,
}
