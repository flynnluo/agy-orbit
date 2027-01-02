//! Model pricing catalog (embedded `schema/pricing.json` + 3-source Magpie / models.dev / cc-switch overrides).

use crate::types::{PricingSourceDiag, APP_VERSION};
use crate::util::{atomic_write, format_iso_utc, now_epoch};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const EMBEDDED_PRICING_JSON: &str = include_str!("../schema/pricing.json");

const MAGPIE_MIRRORS: &[(&str, &str)] = &[
    (
        "jsDelivr",
        "https://cdn.jsdelivr.net/gh/yetone/magpie@main/internal/catalog/bundled/maker_prices.json",
    ),
    (
        "GitHub Raw",
        "https://raw.githubusercontent.com/yetone/magpie/main/internal/catalog/bundled/maker_prices.json",
    ),
];

const MODELS_DEV_MIRRORS: &[(&str, &str)] = &[("models.dev", "https://models.dev/api.json")];

const CC_SWITCH_MIRRORS: &[(&str, &str)] = &[
    (
        "jsDelivr",
        "https://cdn.jsdelivr.net/gh/farion1231/cc-switch@main/src-tauri/src/database/schema.rs",
    ),
    (
        "GitHub Raw",
        "https://raw.githubusercontent.com/farion1231/cc-switch/main/src-tauri/src/database/schema.rs",
    ),
];

const DIRECT_MAKERS: &[&str] = &[
    "anthropic",
    "openai",
    "google",
    "deepseek",
    "xai",
    "moonshotai",
    "zhipuai",
    "minimax",
    "alibaba",
    "mistral",
    "cohere",
    "meta",
    "stepfun",
    "xiaomi",
    "zai",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawPriceEntry {
    #[serde(rename = "in")]
    pub inp: f64,
    pub out: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cw: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ch: Option<f64>,
    #[serde(default, rename = "tierThresholdTokens", skip_serializing_if = "Option::is_none")]
    pub tier_threshold_tokens: Option<f64>,
    #[serde(default, rename = "tierIn", skip_serializing_if = "Option::is_none")]
    pub tier_in: Option<f64>,
    #[serde(default, rename = "tierOut", skip_serializing_if = "Option::is_none")]
    pub tier_out: Option<f64>,
    #[serde(default, rename = "tierCw", skip_serializing_if = "Option::is_none")]
    pub tier_cw: Option<f64>,
    #[serde(default, rename = "tierCh", skip_serializing_if = "Option::is_none")]
    pub tier_ch: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PricingFile {
    #[serde(default)]
    pub version: String,
    #[serde(default, rename = "stripPrefixes")]
    pub strip_prefixes: Vec<String>,
    #[serde(default, rename = "stripEffortSuffixes")]
    pub strip_effort_suffixes: Vec<String>,
    #[serde(default)]
    pub models: BTreeMap<String, RawPriceEntry>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub sources: Vec<PricingSourceDiag>,
}

#[derive(Debug, Clone)]
pub struct ResolvedModelPrice {
    pub raw_name: String,
    pub canonical_name: String,
    pub is_priced: bool,
    pub in_pm: i64,
    pub out_pm: i64,
    pub cw_pm: i64,
    pub ch_pm: i64,
    pub tier_threshold_tokens: Option<i64>,
    pub tier_in_pm: Option<i64>,
    pub tier_out_pm: Option<i64>,
    pub tier_cw_pm: Option<i64>,
    pub tier_ch_pm: Option<i64>,
}

fn to_micro(val: Option<f64>) -> i64 {
    match val {
        Some(v) if v.is_finite() && v >= 0.0 => (v * 1_000_000.0).round() as i64,
        _ => 0,
    }
}

fn strip_date_suffix(s: &str) -> &str {
    let b = s.as_bytes();
    if b.len() > 11 && b[b.len() - 11] == b'-' && b[b.len() - 6] == b'-' && b[b.len() - 3] == b'-' {
        let is_d = b[b.len() - 10..b.len() - 6].iter().all(u8::is_ascii_digit)
            && b[b.len() - 5..b.len() - 3].iter().all(u8::is_ascii_digit)
            && b[b.len() - 2..].iter().all(u8::is_ascii_digit);
        if is_d {
            return &s[..b.len() - 11];
        }
    }
    if b.len() > 9 && b[b.len() - 9] == b'-' && b[b.len() - 8..].iter().all(u8::is_ascii_digit) {
        return &s[..b.len() - 9];
    }
    s
}

#[derive(Debug, Clone)]
pub struct PricingEngine {
    pub version: String,
    pub content_hash: String,
    strip_prefixes: Vec<String>,
    strip_effort_suffixes: Vec<String>,
    models: HashMap<String, RawPriceEntry>,
    aliases: HashMap<String, String>,
}

fn hash_f64_opt(hash: &mut u64, v: Option<f64>) {
    match v {
        Some(n) => {
            for b in [1u8] {
                *hash ^= u64::from(b);
                *hash = hash.wrapping_mul(0x100000001b3);
            }
            for b in n.to_bits().to_le_bytes() {
                *hash ^= u64::from(b);
                *hash = hash.wrapping_mul(0x100000001b3);
            }
        }
        None => {
            *hash ^= 0u64;
            *hash = hash.wrapping_mul(0x100000001b3);
        }
    }
}

fn compute_catalog_hash(
    models: &HashMap<String, RawPriceEntry>,
    aliases: &HashMap<String, String>,
) -> String {
    let mut keys: Vec<&String> = models.keys().collect();
    keys.sort_unstable();
    let mut h: u64 = 0xcbf29ce484222325;
    for k in keys {
        for b in k.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
        let e = &models[k];
        hash_f64_opt(&mut h, Some(e.inp));
        hash_f64_opt(&mut h, Some(e.out));
        hash_f64_opt(&mut h, e.cw);
        hash_f64_opt(&mut h, e.ch);
        hash_f64_opt(&mut h, e.tier_threshold_tokens);
        hash_f64_opt(&mut h, e.tier_in);
        hash_f64_opt(&mut h, e.tier_out);
        hash_f64_opt(&mut h, e.tier_cw);
        hash_f64_opt(&mut h, e.tier_ch);
    }
    let mut akeys: Vec<&String> = aliases.keys().collect();
    akeys.sort_unstable();
    for k in akeys {
        for b in k.bytes().chain([b'='].into_iter()).chain(aliases[k].bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    format!("{h:016x}")
}

fn merge_price_entry(lower: &RawPriceEntry, upper: RawPriceEntry) -> RawPriceEntry {
    let keep_tier = upper.tier_threshold_tokens.is_some();
    RawPriceEntry {
        inp: upper.inp,
        out: upper.out,
        cw: upper.cw.or(lower.cw),
        ch: upper.ch.or(lower.ch),
        tier_threshold_tokens: if keep_tier {
            upper.tier_threshold_tokens
        } else {
            lower.tier_threshold_tokens
        },
        tier_in: if keep_tier { upper.tier_in.or(lower.tier_in) } else { lower.tier_in },
        tier_out: if keep_tier { upper.tier_out.or(lower.tier_out) } else { lower.tier_out },
        tier_cw: if keep_tier { upper.tier_cw.or(lower.tier_cw) } else { lower.tier_cw },
        tier_ch: if keep_tier { upper.tier_ch.or(lower.tier_ch) } else { lower.tier_ch },
    }
}

impl PricingEngine {
    pub fn from_files(base: PricingFile, overrides: Option<PricingFile>) -> Self {
        let version = match overrides.as_ref().map(|o| o.version.as_str()).filter(|v| !v.is_empty()) {
            Some(ov)
                if ov.starts_with("ccswitch-")
                    || ov.starts_with("magpie")
                    || ov.starts_with("models.dev")
                    || ov.starts_with("multi-") =>
            {
                ov.to_owned()
            }
            Some(ov) => format!("{}+{ov}", base.version),
            None => base.version,
        };
        let mut strip_prefixes: Vec<String> =
            base.strip_prefixes.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        let mut strip_effort_suffixes: Vec<String> =
            base.strip_effort_suffixes.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        let mut models: HashMap<String, RawPriceEntry> =
            base.models.into_iter().map(|(k, v)| (k.to_ascii_lowercase(), v)).collect();
        let mut aliases: HashMap<String, String> =
            base.aliases.into_iter().map(|(k, v)| (k.to_ascii_lowercase(), v.to_ascii_lowercase())).collect();

        if let Some(ov) = overrides {
            strip_prefixes.extend(ov.strip_prefixes.into_iter().map(|s| s.to_ascii_lowercase()));
            strip_effort_suffixes.extend(ov.strip_effort_suffixes.into_iter().map(|s| s.to_ascii_lowercase()));
            for (k, v) in ov.models {
                models.insert(k.to_ascii_lowercase(), v);
            }
            for (k, v) in ov.aliases {
                aliases.insert(k.to_ascii_lowercase(), v.to_ascii_lowercase());
            }
        }

        let content_hash = compute_catalog_hash(&models, &aliases);
        Self {
            version,
            content_hash,
            strip_prefixes,
            strip_effort_suffixes,
            models,
            aliases,
        }
    }

    pub fn load(plugin_root: Option<&Path>, data_dir: Option<&Path>) -> Self {
        let mut base: Option<PricingFile> = None;
        if let Some(root) = plugin_root {
            for candidate in [root.join("schema/pricing.json"), root.join("../schema/pricing.json")] {
                if let Ok(raw) = fs::read_to_string(&candidate) {
                    if let Ok(parsed) = serde_json::from_str::<PricingFile>(&raw) {
                        base = Some(parsed);
                        break;
                    }
                }
            }
        }
        let base = base.unwrap_or_else(|| {
            serde_json::from_str::<PricingFile>(EMBEDDED_PRICING_JSON).unwrap_or(PricingFile {
                version: "empty".to_owned(),
                ..Default::default()
            })
        });

        let overrides = data_dir.and_then(|dd| {
            let raw = fs::read_to_string(dd.join("pricing-overrides.json")).ok()?;
            serde_json::from_str::<PricingFile>(&raw).ok()
        });

        Self::from_files(base, overrides)
    }

    pub fn display_name(&self, raw_name: &str) -> String {
        let mut cur = if raw_name.trim().is_empty() {
            "unknown".to_owned()
        } else {
            raw_name.trim().to_ascii_lowercase()
        };
        for prefix in &self.strip_prefixes {
            if cur.starts_with(prefix) {
                cur = cur[prefix.len()..].to_owned();
                break;
            }
        }
        cur
    }

    fn strip_suffixes(&self, value: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stripped = value.to_owned();
        loop {
            let mut changed = false;
            for suf in &self.strip_effort_suffixes {
                if stripped.ends_with(suf) && stripped.len() > suf.len() {
                    stripped.truncate(stripped.len() - suf.len());
                    out.push(stripped.clone());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        out
    }

    fn lookup_direct(&self, key: &str) -> Option<&RawPriceEntry> {
        self.models
            .get(key)
            .or_else(|| self.aliases.get(key).and_then(|a| self.models.get(a)))
    }

    fn lookup_entry(&self, display: &str) -> Option<&RawPriceEntry> {
        if let Some(hit) = self.lookup_direct(display) {
            return Some(hit);
        }
        let no_date = strip_date_suffix(display);
        if let Some(hit) = self.lookup_direct(no_date) {
            return Some(hit);
        }
        if let Some(slash) = no_date.rfind('/') {
            if slash + 1 < no_date.len() {
                if let Some(sub) = self.lookup_entry(&no_date[slash + 1..]) {
                    return Some(sub);
                }
            }
        }
        for candidate in self.strip_suffixes(no_date) {
            if let Some(hit) = self.lookup_direct(&candidate) {
                return Some(hit);
            }
        }
        let mut best_key = "";
        for key in self.models.keys() {
            let matches_prefix = no_date.len() > key.len()
                && no_date.starts_with(key)
                && matches!(no_date.as_bytes()[key.len()], b'-' | b'.');
            if matches_prefix && key.len() > best_key.len() {
                best_key = key;
            }
        }
        if !best_key.is_empty() {
            self.models.get(best_key)
        } else {
            None
        }
    }

    pub fn resolve(&self, raw_name: &str) -> ResolvedModelPrice {
        let clean_raw = if raw_name.trim().is_empty() {
            "unknown"
        } else {
            raw_name.trim()
        };
        let canonical = self.display_name(clean_raw);
        let exact = self
            .models
            .get(&clean_raw.to_ascii_lowercase())
            .or_else(|| self.models.get(&canonical));
        let no_date = strip_date_suffix(&canonical);
        let steps = self.strip_suffixes(no_date);
        let fully_stripped = steps.last().map(String::as_str).unwrap_or(no_date);

        if exact.is_none() && fully_stripped.ends_with("-free") {
            return ResolvedModelPrice {
                raw_name: clean_raw.to_owned(),
                canonical_name: canonical,
                is_priced: true,
                in_pm: 0,
                out_pm: 0,
                cw_pm: 0,
                ch_pm: 0,
                tier_threshold_tokens: None,
                tier_in_pm: None,
                tier_out_pm: None,
                tier_cw_pm: None,
                tier_ch_pm: None,
            };
        }

        let Some(entry) = exact.or_else(|| self.lookup_entry(&canonical)) else {
            return ResolvedModelPrice {
                raw_name: clean_raw.to_owned(),
                canonical_name: canonical,
                is_priced: false,
                in_pm: 0,
                out_pm: 0,
                cw_pm: 0,
                ch_pm: 0,
                tier_threshold_tokens: None,
                tier_in_pm: None,
                tier_out_pm: None,
                tier_cw_pm: None,
                tier_ch_pm: None,
            };
        };

        ResolvedModelPrice {
            raw_name: clean_raw.to_owned(),
            canonical_name: canonical,
            is_priced: true,
            in_pm: to_micro(Some(entry.inp)),
            out_pm: to_micro(Some(entry.out)),
            cw_pm: to_micro(entry.cw),
            ch_pm: to_micro(entry.ch),
            tier_threshold_tokens: entry
                .tier_threshold_tokens
                .filter(|t| t.is_finite() && *t > 0.0)
                .map(|t| t.trunc() as i64),
            tier_in_pm: entry.tier_in.map(|v| to_micro(Some(v))),
            tier_out_pm: entry.tier_out.map(|v| to_micro(Some(v))),
            tier_cw_pm: entry.tier_cw.map(|v| to_micro(Some(v))),
            tier_ch_pm: entry.tier_ch.map(|v| to_micro(Some(v))),
        }
    }

    pub fn compute_cost_micro_usd(
        &self,
        price: &ResolvedModelPrice,
        fresh_in: i64,
        cache_hit: i64,
        cache_write: i64,
        out_visible: i64,
        out_thought: i64,
        explicit_cost_micro_usd: Option<i64>,
    ) -> i64 {
        if let Some(exp) = explicit_cost_micro_usd.filter(|v| *v >= 0) {
            return exp;
        }
        if !price.is_priced {
            return 0;
        }
        let total_in = fresh_in.max(0) + cache_hit.max(0) + cache_write.max(0);
        let use_tier = price.tier_threshold_tokens.is_some_and(|th| total_in > th);
        let p_in = i128::from(if use_tier {
            price.tier_in_pm.unwrap_or(price.in_pm)
        } else {
            price.in_pm
        });
        let p_out = i128::from(if use_tier {
            price.tier_out_pm.unwrap_or(price.out_pm)
        } else {
            price.out_pm
        });
        let p_cw = i128::from(if use_tier {
            price.tier_cw_pm.unwrap_or(price.cw_pm)
        } else {
            price.cw_pm
        });
        let p_ch = i128::from(if use_tier {
            price.tier_ch_pm.unwrap_or(price.ch_pm)
        } else {
            price.ch_pm
        });

        let out_total = i128::from(out_visible.max(0) + out_thought.max(0));
        let num = i128::from(fresh_in.max(0)) * p_in
            + out_total * p_out
            + i128::from(cache_write.max(0)) * p_cw
            + i128::from(cache_hit.max(0)) * p_ch;
        ((num + 500_000) / 1_000_000) as i64
    }
}

fn parse_rate(raw: &str) -> f64 {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0)
}

fn next_quoted(s: &str, start: usize) -> Option<(String, usize)> {
    let rel_open = s[start..].find('"')?;
    let i = start + rel_open + 1;
    let rel_close = s[i..].find('"')?;
    Some((s[i..i + rel_close].to_owned(), i + rel_close + 1))
}

fn nonneg_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n >= 0.0)
}

fn provider_priority(provider: &str, has_seen: bool, has_nonzero: bool) -> (u8, u8, u8, u8) {
    let p = provider.to_ascii_lowercase();
    let is_direct = DIRECT_MAKERS.contains(&p.as_str());
    let is_cloud_or_cn = p.ends_with("-cn")
        || p.ends_with("-vertex")
        || p.contains("bedrock")
        || p.contains("azure")
        || p.contains("cloudflare")
        || p.contains("fireworks")
        || p.contains("together")
        || p.contains("openrouter")
        || p.contains("groq")
        || p.contains("cerebras")
        || p.contains("merge-gateway");
    (
        u8::from(has_nonzero),
        u8::from(is_direct),
        u8::from(!has_seen),
        u8::from(!is_cloud_or_cn),
    )
}

/// Pure-Rust parser for `seed_model_pricing()` tuples in `farion1231/cc-switch` `schema.rs`.
pub fn parse_ccswitch_seed_pricing(
    rust_source: &str,
) -> Result<BTreeMap<String, RawPriceEntry>, String> {
    let fn_idx = rust_source
        .find("fn seed_model_pricing(")
        .ok_or_else(|| "seed_model_pricing() not found in cc-switch schema.rs".to_owned())?;
    let end_idx = rust_source[fn_idx..]
        .find("\n    }")
        .map(|off| fn_idx + off)
        .unwrap_or(rust_source.len());
    let body = &rust_source[fn_idx..end_idx];

    let mut out = BTreeMap::new();
    let mut pos = 0usize;
    while let Some(rel_paren) = body[pos..].find('(') {
        let tuple_start = pos + rel_paren + 1;
        let Some(rel_end) = body[tuple_start..].find(')') else {
            break;
        };
        let chunk = &body[tuple_start..tuple_start + rel_end];
        pos = tuple_start + rel_end + 1;

        let mut cur = 0usize;
        let mut fields = Vec::with_capacity(6);
        while fields.len() < 6 {
            let Some((val, next)) = next_quoted(chunk, cur) else {
                break;
            };
            fields.push(val);
            cur = next;
        }
        if fields.len() != 6 {
            continue;
        }
        let id = fields[0].trim().to_ascii_lowercase();
        if id.is_empty() || out.contains_key(&id) {
            continue;
        }
        let cw = parse_rate(&fields[5]);
        out.insert(
            id,
            RawPriceEntry {
                inp: parse_rate(&fields[2]),
                out: parse_rate(&fields[3]),
                ch: Some(parse_rate(&fields[4])),
                cw: (cw > 0.0).then_some(cw),
                ..Default::default()
            },
        );
    }

    if out.len() < 50 {
        return Err(format!(
            "Unexpected cc-switch count ({}); upstream format may have changed",
            out.len()
        ));
    }
    Ok(out)
}

fn parse_cost_object(cost: &serde_json::Map<String, Value>) -> Option<RawPriceEntry> {
    let inp = nonneg_f64(cost.get("input"))?;
    let out_rate = nonneg_f64(cost.get("output"))?;
    let ch = nonneg_f64(cost.get("cache_read"));
    let cw = nonneg_f64(cost.get("cache_write")).filter(|v| *v > 0.0);

    let mut tier_threshold_tokens = None;
    let mut tier_in = None;
    let mut tier_out = None;
    let mut tier_cw = None;
    let mut tier_ch = None;

    if let Some(tiers) = cost.get("tiers").and_then(Value::as_array) {
        let mut best_tier: Option<(f64, &serde_json::Map<String, Value>)> = None;
        for t in tiers {
            let Some(tobj) = t.as_object() else {
                continue;
            };
            // Magpie uses `{ above }`, models.dev uses `{ tier: { type: "context", size } }`.
            let threshold = nonneg_f64(tobj.get("above"))
                .or_else(|| {
                    tobj.get("tier")
                        .and_then(|tt| tt.as_object())
                        .and_then(|tt| nonneg_f64(tt.get("size")))
                })
                .filter(|v| *v > 0.0);
            let Some(above) = threshold else {
                continue;
            };
            if best_tier.is_none_or(|(prev, _)| above < prev) {
                best_tier = Some((above, tobj));
            }
        }
        if let Some((above, tobj)) = best_tier {
            tier_threshold_tokens = Some(above);
            tier_in = nonneg_f64(tobj.get("input")).or(Some(inp));
            tier_out = nonneg_f64(tobj.get("output")).or(Some(out_rate));
            tier_ch = nonneg_f64(tobj.get("cache_read")).or(ch);
            tier_cw = nonneg_f64(tobj.get("cache_write"))
                .filter(|v| *v > 0.0)
                .or(cw);
        }
    } else if let Some(over200) = cost.get("context_over_200k").and_then(Value::as_object) {
        tier_threshold_tokens = Some(200_000.0);
        tier_in = nonneg_f64(over200.get("input")).or(Some(inp));
        tier_out = nonneg_f64(over200.get("output")).or(Some(out_rate));
        tier_ch = nonneg_f64(over200.get("cache_read")).or(ch);
        tier_cw = nonneg_f64(over200.get("cache_write"))
            .filter(|v| *v > 0.0)
            .or(cw);
    }

    Some(RawPriceEntry {
        inp,
        out: out_rate,
        cw,
        ch,
        tier_threshold_tokens,
        tier_in,
        tier_out,
        tier_cw,
        tier_ch,
    })
}

/// Pure-Rust parser for `yetone/magpie` `internal/catalog/bundled/maker_prices.json`.
pub fn parse_magpie_maker_prices(
    json_source: &str,
) -> Result<(Option<String>, BTreeMap<String, RawPriceEntry>), String> {
    let root: Value =
        serde_json::from_str(json_source).map_err(|e| format!("invalid Magpie JSON: {e}"))?;
    let through = root
        .get("through")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let models_obj = root
        .get("models")
        .and_then(Value::as_object)
        .ok_or_else(|| "missing `models` object in Magpie maker_prices.json".to_owned())?;

    let mut out = BTreeMap::new();
    for (raw_id, providers_val) in models_obj {
        let id = raw_id.trim().to_ascii_lowercase();
        if id.is_empty() {
            continue;
        }
        let Some(providers) = providers_val.as_object() else {
            continue;
        };

        let mut best: Option<((u8, u8, u8, u8), &str, RawPriceEntry)> = None;
        for (prov, entry_val) in providers {
            let Some(cost) = entry_val.get("cost").and_then(Value::as_object) else {
                continue;
            };
            let Some(parsed) = parse_cost_object(cost) else {
                continue;
            };
            let has_seen = entry_val
                .get("seen")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            let has_nonzero = parsed.inp > 0.0 || parsed.out > 0.0;
            let rank = provider_priority(prov, has_seen, has_nonzero);
            let replace = match &best {
                None => true,
                Some((best_rank, best_prov, _)) => {
                    rank > *best_rank || (rank == *best_rank && prov.as_str() < *best_prov)
                }
            };
            if replace {
                best = Some((rank, prov.as_str(), parsed));
            }
        }

        if let Some((_, _, entry)) = best {
            out.insert(id, entry);
        }
    }

    if out.len() < 50 {
        return Err(format!(
            "Unexpected Magpie count ({}); upstream format may have changed",
            out.len()
        ));
    }
    Ok((through, out))
}

/// Pure-Rust parser for `https://models.dev/api.json` (and local `~/.cache/magpie/models.json`).
/// Prefers direct maker providers (anthropic, openai, google, deepseek, xai, ...) over relays.
pub fn parse_models_dev_catalog(
    json_source: &str,
) -> Result<BTreeMap<String, RawPriceEntry>, String> {
    let root: Value =
        serde_json::from_str(json_source).map_err(|e| format!("invalid models.dev JSON: {e}"))?;
    let providers = root
        .as_object()
        .ok_or_else(|| "models.dev root is not an object".to_owned())?;

    let mut ranked: HashMap<String, ((u8, u8, u8, u8), RawPriceEntry)> = HashMap::new();
    for (prov_id, prov_val) in providers {
        let is_direct = DIRECT_MAKERS.contains(&prov_id.to_ascii_lowercase().as_str());
        let Some(models) = prov_val.get("models").and_then(Value::as_object) else {
            continue;
        };
        for (raw_id, model_val) in models {
            // Focus on clean bare IDs from direct makers, or canonical tail for non-direct when absent.
            let id_lower = raw_id.trim().to_ascii_lowercase();
            let clean_id = if !is_direct {
                if let Some(slash) = id_lower.rfind('/') {
                    if slash + 1 < id_lower.len() {
                        id_lower[slash + 1..].to_owned()
                    } else {
                        continue;
                    }
                } else {
                    id_lower
                }
            } else {
                id_lower
            };
            if clean_id.is_empty() || clean_id.contains(':') {
                continue;
            }
            let Some(cost) = model_val.get("cost").and_then(Value::as_object) else {
                continue;
            };
            let Some(parsed) = parse_cost_object(cost) else {
                continue;
            };
            let has_nonzero = parsed.inp > 0.0 || parsed.out > 0.0;
            if !has_nonzero && !is_direct {
                continue;
            }
            let rank = provider_priority(prov_id, false, has_nonzero);
            let replace = match ranked.get(&clean_id) {
                None => true,
                Some((prev_rank, _)) => rank > *prev_rank,
            };
            if replace {
                ranked.insert(clean_id, (rank, parsed));
            }
        }
    }

    if ranked.len() < 50 {
        return Err(format!(
            "Unexpected models.dev count ({}); upstream format may have changed",
            ranked.len()
        ));
    }
    Ok(ranked.into_iter().map(|(k, (_, v))| (k, v)).collect())
}

/// Precedence: cc-switch (base exclusives) < models.dev (broad direct maker prices) < Magpie (curated overrides + tiers).
/// Merges field-by-field so higher-precedence entries omitting `cw`/`ch`/`tier_*` retain lower-source values.
pub fn merge_three_sources(
    ccswitch: Option<BTreeMap<String, RawPriceEntry>>,
    models_dev: Option<BTreeMap<String, RawPriceEntry>>,
    magpie: Option<BTreeMap<String, RawPriceEntry>>,
) -> BTreeMap<String, RawPriceEntry> {
    let mut merged = ccswitch.unwrap_or_default();
    if let Some(md) = models_dev {
        for (k, v) in md {
            let next = match merged.get(&k) {
                Some(prev) => merge_price_entry(prev, v),
                None => v,
            };
            merged.insert(k, next);
        }
    }
    if let Some(mp) = magpie {
        for (k, v) in mp {
            let next = match merged.get(&k) {
                Some(prev) => merge_price_entry(prev, v),
                None => v,
            };
            merged.insert(k, next);
        }
    }
    merged
}

fn curl_fetch_text(url: &str, timeout_secs: u64) -> Result<String, String> {
    let curl_bin = if Path::new("/usr/bin/curl").is_file() {
        "/usr/bin/curl"
    } else {
        "curl"
    };
    let out = Command::new(curl_bin)
        .args([
            "-fsSL",
            "--compressed",
            "--max-filesize",
            "26214400",
            "--connect-timeout",
            "6",
            "--max-time",
            &timeout_secs.to_string(),
            "--retry",
            "1",
            "--retry-delay",
            "1",
            "-A",
            &format!("agent-pulse/{APP_VERSION}"),
            url,
        ])
        .output()
        .map_err(|e| format!("failed to run curl: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(stderr.trim().to_owned());
    }
    String::from_utf8(out.stdout).map_err(|e| format!("invalid UTF-8: {e}"))
}

fn fetch_with_mirrors(
    mirrors: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<(String, String), String> {
    let mut errs = Vec::new();
    for (mirror_name, url) in mirrors {
        match curl_fetch_text(url, timeout_secs) {
            Ok(body) => return Ok(((*mirror_name).to_owned(), body)),
            Err(e) => errs.push(format!("{mirror_name}: {e}")),
        }
    }
    Err(errs.join(" | "))
}

fn fetch_magpie_source(
    timeout_secs: u64,
) -> (Option<BTreeMap<String, RawPriceEntry>>, Option<String>, PricingSourceDiag) {
    let started = Instant::now();
    match fetch_with_mirrors(MAGPIE_MIRRORS, timeout_secs) {
        Ok((mirror, body)) => match parse_magpie_maker_prices(&body) {
            Ok((through, models)) => (
                Some(models.clone()),
                through,
                PricingSourceDiag {
                    id: "magpie".to_owned(),
                    label: "Magpie".to_owned(),
                    ok: true,
                    count: models.len(),
                    mirror: Some(mirror),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    error: None,
                },
            ),
            Err(e) => (
                None,
                None,
                PricingSourceDiag {
                    id: "magpie".to_owned(),
                    label: "Magpie".to_owned(),
                    ok: false,
                    count: 0,
                    mirror: Some(mirror),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    error: Some(e),
                },
            ),
        },
        Err(e) => (
            None,
            None,
            PricingSourceDiag {
                id: "magpie".to_owned(),
                label: "Magpie".to_owned(),
                ok: false,
                count: 0,
                mirror: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: Some(e),
            },
        ),
    }
}

fn fetch_models_dev_source(
    timeout_secs: u64,
    home_dir: Option<&Path>,
) -> (Option<BTreeMap<String, RawPriceEntry>>, PricingSourceDiag) {
    let started = Instant::now();
    // Try fast online API first, fall back to local Magpie cache if offline.
    match fetch_with_mirrors(MODELS_DEV_MIRRORS, timeout_secs) {
        Ok((mirror, body)) => match parse_models_dev_catalog(&body) {
            Ok(models) => {
                let count = models.len();
                return (
                    Some(models),
                    PricingSourceDiag {
                        id: "models_dev".to_owned(),
                        label: "models.dev".to_owned(),
                        ok: true,
                        count,
                        mirror: Some(mirror),
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        error: None,
                    },
                );
            }
            Err(e) => {
                return (
                    None,
                    PricingSourceDiag {
                        id: "models_dev".to_owned(),
                        label: "models.dev".to_owned(),
                        ok: false,
                        count: 0,
                        mirror: Some(mirror),
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        error: Some(e),
                    },
                );
            }
        },
        Err(net_err) => {
            if let Some(home) = home_dir {
                for rel in [".cache/magpie/models.json", ".cache/opencode/models.json"] {
                    let p = home.join(rel);
                    if let Ok(raw) = fs::read_to_string(&p) {
                        if let Ok(models) = parse_models_dev_catalog(&raw) {
                            let count = models.len();
                            return (
                                Some(models),
                                PricingSourceDiag {
                                    id: "models_dev".to_owned(),
                                    label: "models.dev".to_owned(),
                                    ok: true,
                                    count,
                                    mirror: Some("local cache".to_owned()),
                                    elapsed_ms: started.elapsed().as_millis() as u64,
                                    error: None,
                                },
                            );
                        }
                    }
                }
            }
            (
                None,
                PricingSourceDiag {
                    id: "models_dev".to_owned(),
                    label: "models.dev".to_owned(),
                    ok: false,
                    count: 0,
                    mirror: None,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    error: Some(net_err),
                },
            )
        }
    }
}

fn fetch_ccswitch_source(
    timeout_secs: u64,
) -> (Option<BTreeMap<String, RawPriceEntry>>, PricingSourceDiag) {
    let started = Instant::now();
    match fetch_with_mirrors(CC_SWITCH_MIRRORS, timeout_secs) {
        Ok((mirror, body)) => match parse_ccswitch_seed_pricing(&body) {
            Ok(models) => {
                let count = models.len();
                (
                    Some(models),
                    PricingSourceDiag {
                        id: "ccswitch".to_owned(),
                        label: "cc-switch".to_owned(),
                        ok: true,
                        count,
                        mirror: Some(mirror),
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        error: None,
                    },
                )
            }
            Err(e) => (
                None,
                PricingSourceDiag {
                    id: "ccswitch".to_owned(),
                    label: "cc-switch".to_owned(),
                    ok: false,
                    count: 0,
                    mirror: Some(mirror),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    error: Some(e),
                },
            ),
        },
        Err(e) => (
            None,
            PricingSourceDiag {
                id: "ccswitch".to_owned(),
                label: "cc-switch".to_owned(),
                ok: false,
                count: 0,
                mirror: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: Some(e),
            },
        ),
    }
}

pub struct MultiFetchOutcome {
    pub version: String,
    pub models: BTreeMap<String, RawPriceEntry>,
    pub sources: Vec<PricingSourceDiag>,
}

/// Fetches pricing concurrently across Magpie (jsDelivr -> raw), models.dev API (or local cache),
/// and cc-switch (jsDelivr -> raw). Supports `target` = `"all" | "magpie" | "models_dev" | "ccswitch"`.
pub fn fetch_latest_pricing(
    timeout_secs: u64,
    home_dir: Option<&Path>,
    target: Option<&str>,
) -> Result<MultiFetchOutcome, (String, Vec<PricingSourceDiag>)> {
    let want = target.unwrap_or("all");
    let run_mp = want == "all" || want == "magpie";
    let run_md = want == "all" || want == "models_dev";
    let run_cc = want == "all" || want == "ccswitch";

    let (mp_res, md_res, cc_res) = std::thread::scope(|s| {
        let h_mp = run_mp.then(|| s.spawn(|| fetch_magpie_source(timeout_secs)));
        let h_md = run_md.then(|| s.spawn(|| fetch_models_dev_source(timeout_secs, home_dir)));
        let h_cc = run_cc.then(|| s.spawn(|| fetch_ccswitch_source(timeout_secs)));

        let mp = h_mp.and_then(|h| h.join().ok());
        let md = h_md.and_then(|h| h.join().ok());
        let cc = h_cc.and_then(|h| h.join().ok());
        (mp, md, cc)
    });

    let mut diags = Vec::new();
    let mut mp_models = None;
    let mut mp_through = None;
    if let Some((m, th, d)) = mp_res {
        mp_models = m;
        mp_through = th;
        diags.push(d);
    }
    let mut md_models = None;
    if let Some((m, d)) = md_res {
        md_models = m;
        diags.push(d);
    }
    let mut cc_models = None;
    if let Some((m, d)) = cc_res {
        cc_models = m;
        diags.push(d);
    }

    let ok_names: Vec<&str> = diags
        .iter()
        .filter(|d| d.ok)
        .map(|d| d.id.as_str())
        .collect();
    if ok_names.is_empty() {
        let summary = diags
            .iter()
            .map(|d| format!("{}: {}", d.label, d.error.as_deref().unwrap_or("failed")))
            .collect::<Vec<_>>()
            .join(" · ");
        return Err((summary, diags));
    }

    let date = format_iso_utc(now_epoch());
    let day = mp_through
        .map(|s| s.replace('-', "."))
        .unwrap_or_else(|| date[..10].replace('-', "."));

    let version = if ok_names.len() == 3 {
        format!("multi-{day}")
    } else if ok_names.len() == 1 {
        match ok_names[0] {
            "magpie" => format!("magpie-{day}"),
            "models_dev" => format!("models.dev-{day}"),
            _ => format!("ccswitch-{day}"),
        }
    } else {
        format!("{}-{day}", ok_names.join("+"))
    };

    let merged = merge_three_sources(cc_models, md_models, mp_models);
    Ok(MultiFetchOutcome {
        version,
        models: merged,
        sources: diags,
    })
}

pub fn read_pricing_diagnostics(data_dir: &Path) -> Vec<PricingSourceDiag> {
    let raw = match fs::read_to_string(data_dir.join("pricing-overrides.json")) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    serde_json::from_str::<PricingFile>(&raw)
        .map(|f| f.sources)
        .unwrap_or_default()
}

pub fn write_pricing_override(
    data_dir: &Path,
    version: &str,
    models: &BTreeMap<String, RawPriceEntry>,
    sources: &[PricingSourceDiag],
    merge_existing: bool,
) -> Result<PathBuf, String> {
    let out_path = data_dir.join("pricing-overrides.json");
    let mut final_models = BTreeMap::new();
    let mut final_sources: Vec<PricingSourceDiag> = Vec::new();
    let mut final_version = version.to_owned();
    if merge_existing {
        if let Ok(raw) = fs::read_to_string(&out_path) {
            if let Ok(prev) = serde_json::from_str::<PricingFile>(&raw) {
                final_models = prev.models;
                final_sources = prev.sources;
                if !prev.version.trim().is_empty() {
                    final_version = prev.version;
                }
            }
        }
    }
    for (k, v) in models {
        let next = match final_models.get(k) {
            Some(prev) => merge_price_entry(prev, v.clone()),
            None => v.clone(),
        };
        final_models.insert(k.clone(), next);
    }
    for s in sources {
        if let Some(pos) = final_sources.iter().position(|e| e.id == s.id) {
            final_sources[pos] = s.clone();
        } else {
            final_sources.push(s.clone());
        }
    }

    let payload = serde_json::json!({
        "version": final_version,
        "models": final_models,
        "sources": final_sources,
    });
    let bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    atomic_write(&out_path, &bytes).map_err(|e| e.to_string())?;
    Ok(out_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_effort_date_slash_free_and_tiered_cost() {
        let base = PricingFile {
            version: "v-base".to_owned(),
            strip_prefixes: vec!["anthropic/".to_owned()],
            strip_effort_suffixes: vec!["-xhigh".to_owned(), "-high".to_owned()],
            aliases: BTreeMap::from([("codex".to_owned(), "gpt-5-codex".to_owned())]),
            models: BTreeMap::from([
                (
                    "claude-sonnet-4-6".to_owned(),
                    RawPriceEntry {
                        inp: 3.0,
                        out: 15.0,
                        cw: Some(3.75),
                        ch: Some(0.3),
                        tier_threshold_tokens: Some(1000.0),
                        tier_in: Some(6.0),
                        tier_out: Some(22.5),
                        tier_cw: Some(7.5),
                        tier_ch: Some(0.6),
                    },
                ),
                (
                    "gpt-5-codex".to_owned(),
                    RawPriceEntry {
                        inp: 2.0,
                        out: 10.0,
                        ..Default::default()
                    },
                ),
            ]),
            ..Default::default()
        };
        let eng = PricingEngine::from_files(base, None);
        let p = eng.resolve("anthropic/claude-sonnet-4-6-20261201-xhigh");
        assert!(p.is_priced);
        assert_eq!(p.canonical_name, "claude-sonnet-4-6-20261201-xhigh");

        assert_eq!(eng.compute_cost_micro_usd(&p, 1000, 0, 0, 0, 0, None), 3000);
        assert_eq!(eng.compute_cost_micro_usd(&p, 1200, 0, 0, 0, 0, None), 7200);
        assert_eq!(eng.compute_cost_micro_usd(&p, 1200, 0, 0, 0, 0, Some(99)), 99);

        let free = eng.resolve("my-model-free-high");
        assert!(free.is_priced);
        assert_eq!(eng.compute_cost_micro_usd(&free, 5000, 0, 0, 500, 0, None), 0);

        let alias = eng.resolve("custom/codex");
        assert!(alias.is_priced);
        assert_eq!(alias.in_pm, 2_000_000);
    }

    #[test]
    fn parses_ccswitch_seed_pricing_tuples() {
        let mut src = String::from("fn seed_model_pricing(conn: &Connection) {\n    let rows = [\n");
        for i in 0..55 {
            src.push_str(&format!(
                "        (\"model-{i}\", \"Model {i}\", \"1.5\", \"6.0\", \"0.15\", \"1.875\"),\n"
            ));
        }
        src.push_str("    ];\n    }\n");
        let map = parse_ccswitch_seed_pricing(&src).unwrap();
        assert_eq!(map.len(), 55);
        assert_eq!(map["model-0"].inp, 1.5);
        assert_eq!(map["model-0"].cw, Some(1.875));
    }

    #[test]
    fn embedded_catalog_aliases_resolve_and_effort_suffixes_match() {
        let eng = PricingEngine::load(None, None);
        for key in [
            "claude-4-5-opus",
            "claude-4-5-sonnet",
            "claude-4-5-haiku",
            "gpt-5-codex-high",
            "gpt-5.1-low",
        ] {
            assert!(eng.resolve(key).is_priced, "expected priced: {key}");
        }
        assert_eq!(
            eng.resolve("gpt-5-codex-high").in_pm,
            eng.resolve("gpt-5-codex").in_pm
        );
    }

    #[test]
    fn parses_magpie_and_models_dev_and_merges_three_sources() {
        let mut mp_entries = Vec::new();
        mp_entries.push(
            r#""gemini-2.5-pro":{"google-vertex":{"seen":"2026-11-29","cost":{"input":1.25,"output":10,"cache_read":0.125,"cache_write":0}},"google":{"cost":{"input":1.5,"output":7.5,"cache_read":0.15,"cache_write":0,"tiers":[{"above":200000,"input":3.0,"output":15.0,"cache_read":0.3,"cache_write":0}]}}}"#
                .to_owned(),
        );
        for i in 0..55 {
            mp_entries.push(format!(
                r#""test-model-{i}":{{"anthropic":{{"cost":{{"input":2.0,"output":10.0,"cache_read":0.2,"cache_write":2.5}}}}}}"#
            ));
        }
        let mp_json = format!(r#"{{"through":"2026-12-23","models":{{{}}}}}"#, mp_entries.join(","));
        let (through, mp_map) = parse_magpie_maker_prices(&mp_json).unwrap();
        assert_eq!(through.as_deref(), Some("2026-12-23"));
        assert_eq!(mp_map.len(), 56);
        assert_eq!(mp_map["gemini-2.5-pro"].inp, 1.5);
        assert_eq!(mp_map["gemini-2.5-pro"].tier_threshold_tokens, Some(200_000.0));

        // models.dev schema with direct maker + context_over_200k + tiers.tier.size
        let mut md_models = Vec::new();
        md_models.push(
            r#""grok-4.5":{"cost":{"input":2.0,"output":6.0,"cache_read":0.3,"tiers":[{"input":4.0,"output":12.0,"cache_read":0.6,"tier":{"type":"context","size":200000}}]}}"#.to_owned(),
        );
        for i in 0..55 {
            md_models.push(format!(
                r#""md-model-{i}":{{"cost":{{"input":1.0,"output":5.0,"cache_read":0.1}}}}"#
            ));
        }
        let md_json = format!(r#"{{"xai":{{"models":{{{}}}}}}}"#, md_models.join(","));
        let md_map = parse_models_dev_catalog(&md_json).unwrap();
        assert_eq!(md_map.len(), 56);
        assert_eq!(md_map["grok-4.5"].tier_threshold_tokens, Some(200_000.0));
        assert_eq!(md_map["grok-4.5"].tier_in, Some(4.0));

        let cc = BTreeMap::from([
            ("gemini-2.5-pro".to_owned(), RawPriceEntry { inp: 0.75, out: 3.75, cw: Some(0.95), ..Default::default() }),
            ("doubao-only".to_owned(), RawPriceEntry { inp: 0.84, out: 4.2, ..Default::default() }),
        ]);
        let merged = merge_three_sources(Some(cc), Some(md_map), Some(mp_map));
        assert_eq!(merged["gemini-2.5-pro"].inp, 1.5);      // Magpie wins
        assert_eq!(merged["gemini-2.5-pro"].cw, Some(0.95)); // Lower-source non-None cw preserved!
        assert_eq!(merged["grok-4.5"].inp, 2.0);             // models.dev fills
        assert_eq!(merged["doubao-only"].inp, 0.84);         // cc-switch exclusive retained
    }

    #[test]
    fn content_hash_changes_on_same_version_rate_update_and_partial_write_keeps_version() {
        let base_a = PricingFile {
            version: "multi-2026.12.23".to_owned(),
            models: BTreeMap::from([(
                "m1".to_owned(),
                RawPriceEntry { inp: 1.0, out: 2.0, cw: Some(1.25), ..Default::default() },
            )]),
            ..Default::default()
        };
        let base_b = PricingFile {
            version: "multi-2026.12.23".to_owned(),
            models: BTreeMap::from([(
                "m1".to_owned(),
                RawPriceEntry { inp: 1.5, out: 2.0, cw: Some(1.25), ..Default::default() },
            )]),
            ..Default::default()
        };
        let eng_a = PricingEngine::from_files(base_a.clone(), None);
        let eng_b = PricingEngine::from_files(base_b, None);
        assert_eq!(eng_a.version, eng_b.version);
        assert_ne!(eng_a.content_hash, eng_b.content_hash);

        let dir = std::env::temp_dir().join(format!("pulse-price-{}", crate::util::now_nanos()));
        fs::create_dir_all(&dir).unwrap();
        write_pricing_override(&dir, "multi-2026.12.23", &base_a.models, &[], false).unwrap();
        let partial = BTreeMap::from([(
            "m1".to_owned(),
            RawPriceEntry { inp: 2.0, out: 4.0, cw: None, ..Default::default() },
        )]);
        write_pricing_override(&dir, "ccswitch-2026.12.24", &partial, &[], true).unwrap();
        let saved: PricingFile =
            serde_json::from_str(&fs::read_to_string(dir.join("pricing-overrides.json")).unwrap()).unwrap();
        assert_eq!(saved.version, "multi-2026.12.23");
        assert_eq!(saved.models["m1"].inp, 2.0);
        assert_eq!(saved.models["m1"].cw, Some(1.25));
        let _ = fs::remove_dir_all(&dir);
    }
}
