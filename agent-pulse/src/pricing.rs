//! Model pricing catalog (embedded `schema/pricing.json` + cc-switch runtime overrides).

use crate::types::APP_VERSION;
use crate::util::{atomic_write, format_iso_utc, now_epoch};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EMBEDDED_PRICING_JSON: &str = include_str!("../schema/pricing.json");
const CC_SWITCH_SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/farion1231/cc-switch/main/src-tauri/src/database/schema.rs";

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
    strip_prefixes: Vec<String>,
    strip_effort_suffixes: Vec<String>,
    models: HashMap<String, RawPriceEntry>,
    aliases: HashMap<String, String>,
}

impl PricingEngine {
    pub fn from_files(base: PricingFile, overrides: Option<PricingFile>) -> Self {
        let version = match overrides.as_ref().map(|o| o.version.as_str()).filter(|v| !v.is_empty()) {
            Some(ov) if ov.starts_with("ccswitch-") => ov.to_owned(),
            Some(ov) => format!("{}+{ov}", base.version),
            None => base.version,
        };
        let mut strip_prefixes: Vec<String> = base.strip_prefixes.into_iter().map(|s| s.to_ascii_lowercase()).collect();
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

        Self {
            version,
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
        let exact = self.models.get(&clean_raw.to_ascii_lowercase()).or_else(|| self.models.get(&canonical));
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
        let p_in = i128::from(if use_tier { price.tier_in_pm.unwrap_or(price.in_pm) } else { price.in_pm });
        let p_out = i128::from(if use_tier { price.tier_out_pm.unwrap_or(price.out_pm) } else { price.out_pm });
        let p_cw = i128::from(if use_tier { price.tier_cw_pm.unwrap_or(price.cw_pm) } else { price.cw_pm });
        let p_ch = i128::from(if use_tier { price.tier_ch_pm.unwrap_or(price.ch_pm) } else { price.ch_pm });

        let out_total = i128::from(out_visible.max(0) + out_thought.max(0));
        let num = i128::from(fresh_in.max(0)) * p_in
            + out_total * p_out
            + i128::from(cache_write.max(0)) * p_cw
            + i128::from(cache_hit.max(0)) * p_ch;
        ((num + 500_000) / 1_000_000) as i64
    }
}

fn parse_rate(raw: &str) -> f64 {
    raw.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0)
}

fn next_quoted(s: &str, start: usize) -> Option<(String, usize)> {
    let rel_open = s[start..].find('"')?;
    let i = start + rel_open + 1;
    let rel_close = s[i..].find('"')?;
    Some((s[i..i + rel_close].to_owned(), i + rel_close + 1))
}

/// Pure-Rust parser for `seed_model_pricing()` tuples in `farion1231/cc-switch` `schema.rs`.
pub fn parse_ccswitch_seed_pricing(rust_source: &str) -> Result<BTreeMap<String, RawPriceEntry>, String> {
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
            "Unexpected cc-switch pricing count ({}); upstream format may have changed",
            out.len()
        ));
    }
    Ok(out)
}

pub fn fetch_ccswitch_pricing(timeout_secs: u64) -> Result<(String, BTreeMap<String, RawPriceEntry>), String> {
    let curl_bin = if Path::new("/usr/bin/curl").is_file() {
        "/usr/bin/curl"
    } else {
        "curl"
    };
    let out = Command::new(curl_bin)
        .args([
            "-fsSL",
            "--max-time",
            &timeout_secs.to_string(),
            "-A",
            &format!("agent-pulse/{APP_VERSION}"),
            CC_SWITCH_SCHEMA_URL,
        ])
        .output()
        .map_err(|e| format!("failed to run curl: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("curl failed ({}): {}", out.status, stderr.trim()));
    }
    let source = String::from_utf8(out.stdout).map_err(|e| format!("invalid UTF-8 from cc-switch: {e}"))?;
    let models = parse_ccswitch_seed_pricing(&source)?;
    let date = format_iso_utc(now_epoch());
    let day = date[..10].replace('-', ".");
    Ok((format!("ccswitch-{day}"), models))
}

pub fn write_pricing_override(
    data_dir: &Path,
    version: &str,
    models: &BTreeMap<String, RawPriceEntry>,
) -> Result<PathBuf, String> {
    let out_path = data_dir.join("pricing-overrides.json");
    let payload = serde_json::json!({
        "version": version,
        "models": models,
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
        };
        let eng = PricingEngine::from_files(base, None);
        let p = eng.resolve("anthropic/claude-sonnet-4-6-20261201-xhigh");
        assert!(p.is_priced);
        assert_eq!(p.canonical_name, "claude-sonnet-4-6-20261201-xhigh");

        // Under tier threshold: 1000 * 3 + 0 = 3000 micro-USD.
        assert_eq!(eng.compute_cost_micro_usd(&p, 1000, 0, 0, 0, 0, None), 3000);
        // Over tier threshold: 1200 * 6 = 7200 micro-USD.
        assert_eq!(eng.compute_cost_micro_usd(&p, 1200, 0, 0, 0, 0, None), 7200);
        // Explicit cost always wins.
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
        assert_eq!(eng.resolve("gpt-5-codex-high").in_pm, eng.resolve("gpt-5-codex").in_pm);
    }
}
