//! State, hook payload, event record, and streaming serde visitors for agy-nudge.

use super::{MARKER_PREFIX, SCHEMA_VERSION};
use crate::config::Config;
use crate::util::parse_iso_epoch;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::fmt;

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
    pub(crate) fn new(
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
pub(crate) struct ContentProbe {
    pub(crate) has_text: bool,
    pub(crate) has_marker: bool,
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
pub(crate) struct IsoEpoch(Option<f64>);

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

/// Zero-copy on unescaped slices, owned fallback when JSON escapes appear.
struct StrToken<'de>(Cow<'de, str>);

impl<'de> Deserialize<'de> for StrToken<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct TokVisitor;
        impl<'de> Visitor<'de> for TokVisitor {
            type Value = StrToken<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("string")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(StrToken(Cow::Borrowed(v)))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(StrToken(Cow::Owned(v.to_owned())))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(StrToken(Cow::Owned(v)))
            }
        }
        d.deserialize_str(TokVisitor)
    }
}

struct OptStrToken<'de>(Option<Cow<'de, str>>);

impl<'de> Deserialize<'de> for OptStrToken<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct OptVisitor;
        impl<'de> Visitor<'de> for OptVisitor {
            type Value = OptStrToken<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional string")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(OptStrToken(Some(Cow::Borrowed(v))))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptStrToken(Some(Cow::Owned(v.to_owned()))))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptStrToken(Some(Cow::Owned(v))))
            }
            ignore_other_json_types!(OptStrToken(None));
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptStrToken(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(OptStrToken(None))
            }
        }
        d.deserialize_any(OptVisitor)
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
                while let Some(key) = map.next_key::<StrToken<'de>>()? {
                    if !hit && key.0.as_ref() == "name" {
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
pub(crate) struct RawTranscriptLine {
    pub(crate) step_index: Option<i64>,
    pub(crate) kind_tag: u8, // 0=other/unknown, 1=boundary, 2=system_message, 3=planner
    pub(crate) ts: Option<f64>,
    pub(crate) content: ContentProbe,
    pub(crate) has_interactive: bool,
}

pub(crate) struct RawTranscriptLineSeed<'a>(pub(crate) &'a Config);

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
                while let Some(key) = map.next_key::<StrToken<'de>>()? {
                    match key.0.as_ref() {
                        "step_index" => step_index = map.next_value::<Option<i64>>()?,
                        "type" => {
                            seen_type = true;
                            kind_tag = match map.next_value::<OptStrToken<'de>>()?.0.as_deref() {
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

pub(crate) enum EventKind {
    Boundary,
    Nudge,
    Planner { has_content: bool, has_interactive: bool },
}

pub(crate) struct ParsedEvent {
    pub(crate) step: Option<i64>,
    pub(crate) ts: Option<f64>,
    pub(crate) kind: EventKind,
}

#[derive(Default)]
pub(crate) struct ReplaySummary {
    pub(crate) turn_start: Option<f64>,
    pub(crate) boundary_seen: bool,
    pub(crate) boundary_step_reset: bool,
    pub(crate) responses: u64,
    pub(crate) last_nudge: Option<(usize, u64, Option<f64>)>,
    pub(crate) last_vis: Option<(usize, u64, Option<i64>, Option<f64>)>,
    pub(crate) last_interactive: Option<(usize, u64, Option<i64>, Option<f64>)>,
    pub(crate) planner_ts: Vec<(usize, Option<f64>)>,
    pub(crate) max_step: i64,
    pub(crate) nudges: u32,
    pub(crate) streak: u32,
    pub(crate) seen_content: bool,
    pub(crate) ever_seen_content: bool,
    pub(crate) post_nudge_content: bool,
}

