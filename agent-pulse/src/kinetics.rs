//! Tier 1/2/3 TTFT & TPS estimator with 4D Online Huber-RLS prefill-decode decoupling.

use crate::types::RawTurnTiming;

const DEFAULT_THETA: [f64; 4] = [600.0, 0.12, 0.015, 15.0];
const DEFAULT_COV: [f64; 16] = [
    1e5, 0.0, 0.0, 0.0,
    0.0, 10.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0,
    0.0, 0.0, 0.0, 100.0,
];
const FORGETTING_FACTOR: f64 = 0.98;
const MAX_TPS: f64 = 3_000.0;
const MIN_T1_STREAM_MS: i64 = 100;
const MIN_T1_OUTPUT: i64 = 50;
const MIN_T2_TAIL_OUTPUT: f64 = 100.0;
const MIN_T2_TAIL_MS: f64 = 200.0;
const MIN_EST_OUTPUT: i64 = 200;
const MIN_TTFT_FLOOR_MS: f64 = 150.0;

#[derive(Debug, Clone)]
pub struct KineticState {
    pub sample_count: i64,
    pub theta: [f64; 4],
    pub cov: [f64; 16],
}

impl Default for KineticState {
    fn default() -> Self {
        Self {
            sample_count: 0,
            theta: DEFAULT_THETA,
            cov: DEFAULT_COV,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputedTiming {
    pub duration_ms: Option<i64>,
    pub ttft_ms: Option<i64>,
    pub tps_x10: Option<i64>,
    pub timing_tier: u8,
}

fn project_theta(t: [f64; 4]) -> [f64; 4] {
    let t0 = t[0].clamp(80.0, 30_000.0);
    let alpha = t[1].clamp(0.005, 20.0);
    let beta = t[2].clamp(0.0, alpha);
    let gamma = t[3].clamp(0.1, 500.0);
    [t0, alpha, beta, gamma]
}

fn apply_guards(tier: u8, out_total: i64, ttft_ms: Option<i64>, gen_ms: Option<i64>) -> Option<i64> {
    let (Some(ttft), Some(gen)) = (ttft_ms, gen_ms) else {
        return None;
    };
    if ttft < 0 || gen <= 0 {
        return None;
    }
    let min_out = if tier == 1 { MIN_T1_OUTPUT } else { MIN_EST_OUTPUT };
    let min_gen = if tier == 1 { MIN_T1_STREAM_MS } else { MIN_T2_TAIL_MS as i64 };
    if out_total < min_out || gen < min_gen {
        return None;
    }
    let tps = out_total as f64 / (gen as f64 / 1000.0);
    if !tps.is_finite() || tps <= 0.0 || tps > MAX_TPS {
        return None;
    }
    // Reject buffered flushes only when raw TPS is genuinely implausible alongside long prefill stall.
    if tps > 1000.0 && ttft > 4 * gen {
        return None;
    }
    Some((tps * 10.0).round() as i64)
}

/// Recomputes Tier-1 native streaming TPS (x10) using the canonical v3 burst guard.
pub fn recompute_tier1_tps_x10(out_total: i64, ttft_ms: i64, gen_ms: i64) -> Option<i64> {
    apply_guards(1, out_total, Some(ttft_ms), Some(gen_ms))
}

pub fn evaluate_turn_timing(
    timing: &RawTurnTiming,
    fresh_in: i64,
    cache_total: i64,
    out_total: i64,
    state: &mut KineticState,
) -> (ComputedTiming, bool) {
    // Tier 1: Native exact streaming metrics.
    if timing.tier == 1 {
        if let (Some(nt), Some(ns)) = (timing.native_ttft_ms, timing.native_stream_ms) {
            let ttft = nt.round().max(0.0) as i64;
            let gen = ns.round().max(0.0) as i64;
            let tps_x10 = apply_guards(1, out_total, Some(ttft), Some(gen));
            return (
                ComputedTiming {
                    duration_ms: Some(ttft + gen),
                    ttft_ms: Some(ttft),
                    tps_x10,
                    timing_tier: 1,
                },
                false,
            );
        }
    }

    // Tier 2: Block-offset back-projection.
    if timing.tier == 2 {
        if let (Some(fb_delay), Some(fb_tok), Some(tail_ms)) = (
            timing.first_block_delay_ms,
            timing.first_block_tokens,
            timing.tail_decode_ms,
        ) {
            let tail_tokens = out_total as f64 - fb_tok;
            if tail_tokens >= MIN_T2_TAIL_OUTPUT && tail_ms >= MIN_T2_TAIL_MS {
                let tail_tps = tail_tokens / (tail_ms / 1000.0);
                if tail_tps.is_finite() && tail_tps > 0.0 && tail_tps <= MAX_TPS {
                    let first_decode_ms = (fb_tok / tail_tps) * 1000.0;
                    let est_ttft = (fb_delay - first_decode_ms).max(MIN_TTFT_FLOOR_MS).round() as i64;
                    let total_dur = (fb_delay + tail_ms).round() as i64;
                    let est_gen = (total_dur - est_ttft).max(1);
                    let tps_x10 = apply_guards(2, out_total, Some(est_ttft), Some(est_gen));
                    return (
                        ComputedTiming {
                            duration_ms: Some(total_dur),
                            ttft_ms: Some(est_ttft),
                            tps_x10,
                            timing_tier: 2,
                        },
                        false,
                    );
                }
            }
        }
    }

    // Tier 3: Online Huber-RLS.
    let duration_ms = timing
        .duration_ms
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d.round() as i64);

    let Some(dur) = duration_ms else {
        return (
            ComputedTiming {
                duration_ms: None,
                ttft_ms: None,
                tps_x10: None,
                timing_tier: 3,
            },
            false,
        );
    };

    let [t0, alpha, beta, gamma] = state.theta;
    let mu_ttft = (t0 + alpha * fresh_in as f64 + beta * cache_total as f64).max(1.0);
    let mu_gen = (gamma * out_total as f64).max(0.0);
    let mu_total = (mu_ttft + mu_gen).max(1.0);

    let ttft_ms = (dur as f64 * (mu_ttft / mu_total)).round() as i64;
    let gen_ms = (dur - ttft_ms).max(0);
    let tps_x10 = apply_guards(3, out_total, Some(ttft_ms), Some(gen_ms));

    let mut updated = false;
    if (50..=600_000).contains(&dur) {
        let x = [1.0, fresh_in as f64, cache_total as f64, out_total as f64];
        let pred = t0 * x[0] + alpha * x[1] + beta * x[2] + gamma * x[3];
        let err = dur as f64 - pred;
        let delta = (0.8 * pred).max(3000.0);
        let clamped = err.clamp(-delta, delta);

        let p = &state.cov;
        let mut px = [0.0f64; 4];
        for r in 0..4 {
            px[r] = p[r * 4] * x[0]
                + p[r * 4 + 1] * x[1]
                + p[r * 4 + 2] * x[2]
                + p[r * 4 + 3] * x[3];
        }
        let denom = FORGETTING_FACTOR + x[0] * px[0] + x[1] * px[1] + x[2] * px[2] + x[3] * px[3];
        if denom > 1e-9 && denom.is_finite() {
            let k = [px[0] / denom, px[1] / denom, px[2] / denom, px[3] / denom];
            state.theta = project_theta([
                t0 + k[0] * clamped,
                alpha + k[1] * clamped,
                beta + k[2] * clamped,
                gamma + k[3] * clamped,
            ]);

            let mut next_p = [0.0f64; 16];
            let inv_lambda = 1.0 / FORGETTING_FACTOR;
            for r in 0..4 {
                for c in 0..4 {
                    next_p[r * 4 + c] = (p[r * 4 + c] - k[r] * px[c]) * inv_lambda;
                }
            }
            let mut ok = true;
            for r in 0..4 {
                for c in r..4 {
                    let avg = 0.5 * (next_p[r * 4 + c] + next_p[c * 4 + r]);
                    if !avg.is_finite() || (r == c && avg < 0.0) {
                        ok = false;
                        break;
                    }
                    // Cap covariance growth to prevent windup on unexcited dimensions.
                    let bounded = if r == c {
                        avg.min(DEFAULT_COV[r * 4 + c] * 10.0)
                    } else {
                        avg.clamp(-1e6, 1e6)
                    };
                    next_p[r * 4 + c] = bounded;
                    next_p[c * 4 + r] = bounded;
                }
                if !ok {
                    break;
                }
            }
            if ok {
                state.cov = next_p;
            }
            state.sample_count += 1;
            updated = true;
        }
    }

    (
        ComputedTiming {
            duration_ms: Some(dur),
            ttft_ms: Some(ttft_ms),
            tps_x10,
            timing_tier: 3,
        },
        updated,
    )
}

pub fn median(values: &mut [i64]) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        Some(values[mid])
    } else {
        Some(((values[mid - 1] + values[mid]) as f64 / 2.0).round() as i64)
    }
}

/// Computes percentile `p` (0..=100) assuming `values` is already sorted ascending.
pub fn percentile_sorted(sorted: &[i64], pct: f64) -> Option<i64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = ((pct.clamp(0.0, 100.0) / 100.0) * ((sorted.len() - 1) as f64)).round() as usize;
    sorted.get(idx).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier1_native_and_guard_rejection() {
        let mut st = KineticState::default();
        let (res, upd) = evaluate_turn_timing(
            &RawTurnTiming {
                tier: 1,
                native_ttft_ms: Some(500.0),
                native_stream_ms: Some(2000.0),
                ..Default::default()
            },
            100,
            0,
            100,
            &mut st,
        );
        assert!(!upd);
        assert_eq!(res.timing_tier, 1);
        assert_eq!(res.duration_ms, Some(2500));
        assert_eq!(res.ttft_ms, Some(500));
        assert_eq!(res.tps_x10, Some(500));

        // High-context short reply with normal streaming speed must NOT be gated.
        let (short_normal, _) = evaluate_turn_timing(
            &RawTurnTiming {
                tier: 1,
                native_ttft_ms: Some(10_400.0),
                native_stream_ms: Some(569.0),
                ..Default::default()
            },
            2_300,
            196_000,
            106,
            &mut st,
        );
        assert_eq!(short_normal.tps_x10, Some(1863));

        // Guard rejects long stall followed by implausibly fast buffered burst (> 1000 tok/s).
        let (gated, _) = evaluate_turn_timing(
            &RawTurnTiming {
                tier: 1,
                native_ttft_ms: Some(5000.0),
                native_stream_ms: Some(500.0),
                ..Default::default()
            },
            100,
            0,
            600,
            &mut st,
        );
        assert_eq!(gated.tps_x10, None);

        // Guard rejects long prefill stall followed by multi-second buffered flush (e.g. 8880 tok/s).
        let (burst, _) = evaluate_turn_timing(
            &RawTurnTiming {
                tier: 1,
                native_ttft_ms: Some(75_700.0),
                native_stream_ms: Some(1_700.0),
                ..Default::default()
            },
            100,
            0,
            15_096,
            &mut st,
        );
        assert_eq!(burst.tps_x10, None);

        // Genuine high-speed streaming with low TTFT remains intact.
        let (fast, _) = evaluate_turn_timing(
            &RawTurnTiming {
                tier: 1,
                native_ttft_ms: Some(300.0),
                native_stream_ms: Some(2_000.0),
                ..Default::default()
            },
            100,
            0,
            4_000,
            &mut st,
        );
        assert_eq!(fast.tps_x10, Some(20_000));
    }

    #[test]
    fn tier2_and_tier3_update_correctly() {
        let mut st = KineticState::default();
        let (t2, upd2) = evaluate_turn_timing(
            &RawTurnTiming {
                tier: 2,
                first_block_delay_ms: Some(1000.0),
                first_block_tokens: Some(50.0),
                tail_decode_ms: Some(2000.0),
                ..Default::default()
            },
            500,
            0,
            250,
            &mut st,
        );
        assert!(!upd2);
        assert_eq!(t2.timing_tier, 2);
        assert!(t2.tps_x10.is_some());

        let (t3, upd3) = evaluate_turn_timing(
            &RawTurnTiming {
                tier: 3,
                duration_ms: Some(8000.0),
                ..Default::default()
            },
            1000,
            500,
            400,
            &mut st,
        );
        assert!(upd3);
        assert_eq!(t3.timing_tier, 3);
        assert_eq!(st.sample_count, 1);
        assert!(t3.ttft_ms.is_some());
    }

    #[test]
    fn median_even_and_odd() {
        assert_eq!(median(&mut []), None);
        assert_eq!(median(&mut [9, 1, 5]), Some(5));
        assert_eq!(median(&mut [10, 2, 4, 8]), Some(6));
    }
}
