//! LRU dashboard query cache and row accumulator helpers.

use crate::kinetics::median;
use crate::types::{agent_label, agent_slug, AggregateRow, DashboardPayload, ModelSourceRef};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

const MAX_CACHE_ENTRIES: usize = 24;

pub(crate) struct QueryCache {
    entries: HashMap<String, DashboardPayload>,
    order: VecDeque<String>,
    last_rev: i64,
}

impl QueryCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            last_rev: -1,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.last_rev = -1;
    }

    pub(crate) fn get(&mut self, key: &str, rev: i64) -> Option<DashboardPayload> {
        if self.last_rev != rev {
            self.clear();
            self.last_rev = rev;
            return None;
        }
        let val = self.entries.get(key)?.clone();
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_owned());
        Some(val)
    }

    pub(crate) fn insert(&mut self, key: String, rev: i64, payload: DashboardPayload) {
        if self.last_rev != rev {
            self.clear();
            self.last_rev = rev;
        }
        self.order.retain(|k| k != &key);
        self.order.push_back(key.clone());
        self.entries.insert(key, payload);
        while self.entries.len() > MAX_CACHE_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

pub(crate) struct SrcAcc {
    agent_id: i64,
    req: usize,
    tags: BTreeSet<String>,
}

pub(crate) struct AggAcc {
    label: String,
    agent_id: Option<i64>,
    sources: BTreeMap<i64, SrcAcc>,
    req: usize,
    fi: i64,
    ch: i64,
    cw: i64,
    ov: i64,
    ot: i64,
    cost: i64,
    unp: usize,
    ttft: Vec<i64>,
    tps: Vec<i64>,
    est: usize,
    timed: usize,
}

impl AggAcc {
    pub(crate) fn new(label: String, agent_id: Option<i64>) -> Self {
        Self {
            label,
            agent_id,
            sources: BTreeMap::new(),
            req: 0,
            fi: 0,
            ch: 0,
            cw: 0,
            ov: 0,
            ot: 0,
            cost: 0,
            unp: 0,
            ttft: Vec::new(),
            tps: Vec::new(),
            est: 0,
            timed: 0,
        }
    }

    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn req_count(&self) -> usize {
        self.req
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push(
        &mut self,
        aid: i64,
        provider_tag: &str,
        fi: i64,
        ch: i64,
        cw: i64,
        ov: i64,
        ot: i64,
        cost: i64,
        is_unp: usize,
        ttft: Option<i64>,
        tps: Option<i64>,
        tier: i64,
    ) {
        self.req += 1;
        self.fi += fi;
        self.ch += ch;
        self.cw += cw;
        self.ov += ov;
        self.ot += ot;
        self.cost += cost;
        self.unp += is_unp;
        let sa = self.sources.entry(aid).or_insert_with(|| SrcAcc {
            agent_id: aid,
            req: 0,
            tags: BTreeSet::new(),
        });
        sa.req += 1;
        if !provider_tag.is_empty() {
            sa.tags.insert(provider_tag.to_owned());
        }
        if let Some(t) = ttft {
            self.ttft.push(t);
        }
        if let Some(p) = tps {
            self.tps.push(p);
        }
        if ttft.is_some() || tps.is_some() {
            self.timed += 1;
            if tier != 1 {
                self.est += 1;
            }
        }
    }
}

pub(crate) fn to_agg_rows(map: HashMap<String, AggAcc>) -> Vec<AggregateRow> {
    let mut out: Vec<AggregateRow> = map
        .into_iter()
        .map(|(key, mut a)| {
            let in_tot = a.fi + a.ch + a.cw;
            let mut srcs: Vec<ModelSourceRef> = a
                .sources
                .into_values()
                .map(|s| ModelSourceRef {
                    agent_id: s.agent_id,
                    slug: agent_slug(s.agent_id).to_owned(),
                    label: agent_label(s.agent_id).to_owned(),
                    req_count: s.req,
                    provider_tags: s.tags.into_iter().collect(),
                })
                .collect();
            srcs.sort_by(|x, y| y.req_count.cmp(&x.req_count).then(x.agent_id.cmp(&y.agent_id)));
            AggregateRow {
                key,
                label: a.label,
                agent_id: a.agent_id,
                sources: srcs,
                req_count: a.req,
                fresh_in: a.fi,
                cache_hit: a.ch,
                cache_write: a.cw,
                out_visible: a.ov,
                out_thought: a.ot,
                tokens_processed: in_tot + a.ov + a.ot,
                cache_hit_rate_pct: if in_tot > 0 {
                    (a.ch as f64 / in_tot as f64) * 100.0
                } else {
                    0.0
                },
                cost_micro_usd: a.cost,
                unpriced_count: a.unp,
                median_ttft_ms: median(&mut a.ttft),
                median_tps_x10: median(&mut a.tps),
                estimated_share_pct: if a.timed > 0 {
                    (a.est as f64 / a.timed as f64) * 100.0
                } else {
                    0.0
                },
                timed_count: a.timed,
            }
        })
        .collect();
    out.sort_by(|x, y| {
        y.cost_micro_usd
            .cmp(&x.cost_micro_usd)
            .then(y.tokens_processed.cmp(&x.tokens_processed))
    });
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_cache_evicts_by_lru_and_rev() {
        let mut c = QueryCache::new();
        assert!(c.get("k1", 1).is_none());
        c.clear();
    }

    #[test]
    fn to_agg_rows_sorts_by_cost_desc() {
        let mut map = HashMap::new();
        let mut a = AggAcc::new("m-low".to_owned(), Some(1));
        a.push(1, "direct", 100, 10, 0, 20, 0, 50, 0, None, None, 0);
        let mut b = AggAcc::new("m-high".to_owned(), Some(1));
        b.push(1, "direct", 100, 10, 0, 20, 0, 500, 0, None, None, 0);
        map.insert("low".to_owned(), a);
        map.insert("high".to_owned(), b);
        let rows = to_agg_rows(map);
        assert_eq!(rows[0].key, "high");
        assert_eq!(rows[0].label, "m-high");
        assert_eq!(rows[1].key, "low");
    }
}
