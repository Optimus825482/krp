//! Sub-millisecond Rust evaluator for V6 compact LightGBM models:
//! - `assets/v6_stop_risk_compact.json` (24 live features, scan-walk-20261230)
//! - `assets/v6_big_move_compact.json` (24 live features, blind OOS AUC 0.6133)
//! - `assets/v6_triple_barrier_compact.json` (24 live features, blind OOS AUC 0.6493)

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LobRegime {
    Quiet,
    Trending,
    Toxic,
}

const STOP_RISK_JSON: &str = include_str!("../assets/v6_stop_risk_compact.json");
const BIG_MOVE_JSON: &str = include_str!("../assets/v6_big_move_compact.json");
const TRIPLE_BARRIER_JSON: &str = include_str!("../assets/v6_triple_barrier_compact.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum LgbNode {
    Split {
        split_feature: usize,
        threshold: f64,
        #[serde(default = "default_true")]
        default_left: bool,
        left_child: Box<LgbNode>,
        right_child: Box<LgbNode>,
    },
    Leaf {
        leaf_value: f64,
    },
}

fn default_true() -> bool {
    true
}

impl LgbNode {
    #[inline]
    fn eval(&self, x: &[f64]) -> f64 {
        let mut node = self;
        loop {
            match node {
                LgbNode::Leaf { leaf_value } => return *leaf_value,
                LgbNode::Split {
                    split_feature,
                    threshold,
                    default_left,
                    left_child,
                    right_child,
                } => {
                    let v = x.get(*split_feature).copied().unwrap_or(f64::NAN);
                    let go_left = if v.is_nan() {
                        *default_left
                    } else {
                        v <= *threshold
                    };
                    node = if go_left { left_child } else { right_child };
                }
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct V6CompactModel {
    pub model_name: String,
    pub version: String,
    pub feature_schema_hash: String,
    pub features: Vec<String>,
    trees: Vec<LgbNode>,
}

impl V6CompactModel {
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let m: Self = serde_json::from_str(raw).map_err(|e| format!("V6 model JSON error: {e}"))?;
        if m.trees.is_empty() || m.features.is_empty() {
            return Err("V6 model has empty trees or features".to_string());
        }
        Ok(m)
    }

    /// Evaluates raw margin (used directly by regression models).
    pub fn predict_raw(&self, x: &[f64]) -> f64 {
        if x.len() != self.features.len() {
            return 0.0;
        }
        let mut margin = 0.0_f64;
        for t in &self.trees {
            margin += t.eval(x);
        }
        margin
    }

    /// Evaluates binary probability in O(trees * depth) without heap allocations.
    pub fn predict_proba(&self, x: &[f64]) -> f64 {
        if x.len() != self.features.len() {
            return 0.5;
        }
        let margin = self.predict_raw(x);
        1.0 / (1.0 + (-margin).exp())
    }
}

/// Decision produced by the V6 dual-model entry gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct V6GateDecision {
    pub allow: bool,
    pub stop_risk_prob: f64,
    pub big_move_prob: f64,
    pub reason: &'static str,
}

pub fn stop_risk_model() -> &'static V6CompactModel {
    static M: OnceLock<V6CompactModel> = OnceLock::new();
    M.get_or_init(|| V6CompactModel::from_json_str(STOP_RISK_JSON).expect("valid v6_stop_risk_compact"))
}

pub fn big_move_model() -> &'static V6CompactModel {
    static M: OnceLock<V6CompactModel> = OnceLock::new();
    M.get_or_init(|| V6CompactModel::from_json_str(BIG_MOVE_JSON).expect("valid v6_big_move_compact"))
}

pub fn triple_barrier_model() -> &'static V6CompactModel {
    static M: OnceLock<V6CompactModel> = OnceLock::new();
    M.get_or_init(|| {
        V6CompactModel::from_json_str(TRIPLE_BARRIER_JSON).expect("valid v6_triple_barrier_compact")
    })
}

/// Evaluates the 24-feature live vector against both V6 compact models and
/// optional high-volatility regime veto (to prevent Simpson's paradox).
pub fn evaluate_v6_gate(
    features_24: &[f64; 24],
    is_high_vol_regime: bool,
    max_stop_risk: f64,
    min_big_move: f64,
) -> V6GateDecision {
    let p_stop = stop_risk_model().predict_proba(features_24);
    let p_big = big_move_model().predict_proba(features_24);

    if is_high_vol_regime {
        return V6GateDecision {
            allow: false,
            stop_risk_prob: p_stop,
            big_move_prob: p_big,
            reason: "HIGH_VOL_REGIME_VETO",
        };
    }
    if p_stop > max_stop_risk {
        return V6GateDecision {
            allow: false,
            stop_risk_prob: p_stop,
            big_move_prob: p_big,
            reason: "STOP_RISK_VETO",
        };
    }
    if p_big < min_big_move {
        return V6GateDecision {
            allow: false,
            stop_risk_prob: p_stop,
            big_move_prob: p_big,
            reason: "LOW_BIG_MOVE_PROB",
        };
    }

    V6GateDecision {
        allow: true,
        stop_risk_prob: p_stop,
        big_move_prob: p_big,
        reason: "V6_GATE_PASS",
    }
}

/// Extracts the exact 24-feature vector from a live `TechSnapshot` + `h60` stats.
pub fn extract_features_from_snapshot(
    s: &crate::scanner::TechSnapshot,
    h60_up: f64,
    h60_prob: f64,
) -> [f64; 24] {
    [
        s.score as f64,
        s.ch24,
        h60_up,
        h60_prob,
        s.rsi14,
        s.adx14,
        s.chop14,
        s.mfi14,
        s.cmf20,
        s.cci20,
        s.vol_zscore_20,
        s.corr_btc_60,
        s.rs_vs_btc_24h,
        s.quote_vol_24h_try,
        s.atr14_pct,
        s.adr14_pct.unwrap_or(f64::NAN),
        s.dist_ema,
        s.dist_poc_pct,
        s.spot_fut_basis_pct.unwrap_or(f64::NAN),
        s.funding_rate_pct.unwrap_or(f64::NAN),
        s.oi_value_usdt.unwrap_or(f64::NAN),
        s.market_breadth_up_pct,
        s.taker_buy_pct_last,
        s.cvd_20_pct,
    ]
}

/// Evaluates a live `TechSnapshot` against the calibrated V6 Stop-Risk & Big-Move models.
///
/// Vetoes entries with extreme stop-loss trap probability (`p_stop > 0.35`) or
/// high-volatility + elevated stop-risk combinations (`atr14_pct >= 2.5 && p_stop > 0.22`).
pub fn evaluate_live_snapshot(
    s: &crate::scanner::TechSnapshot,
    h60_up: f64,
    h60_prob: f64,
) -> V6GateDecision {
    let x = extract_features_from_snapshot(s, h60_up, h60_prob);
    let p_stop = stop_risk_model().predict_proba(&x);
    let p_big = big_move_model().predict_proba(&x);

    if p_stop > 0.35 {
        return V6GateDecision {
            allow: false,
            stop_risk_prob: p_stop,
            big_move_prob: p_big,
            reason: "V6_STOP_RISK_HIGH",
        };
    }
    if s.atr14_pct >= 2.5 && p_stop > 0.22 {
        return V6GateDecision {
            allow: false,
            stop_risk_prob: p_stop,
            big_move_prob: p_big,
            reason: "V6_HIGH_VOL_STOP_VETO",
        };
    }

    V6GateDecision {
        allow: true,
        stop_risk_prob: p_stop,
        big_move_prob: p_big,
        reason: "V6_PASS",
    }
}

/// Composite opportunity score combining Big-Move upside, Stop-Risk avoidance,
/// liquidity/spread quality, and volatility regime (0..100).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpportunityEval {
    pub opp_score_0_100: f64,
    pub big_move_prob: f64,
    pub triple_barrier_prob: f64,
    pub stop_risk_prob: f64,
    pub v6_allow: bool,
    pub regime: &'static str,
    pub veto_reason: &'static str,
}

pub fn compute_opportunity_score(
    s: &crate::scanner::TechSnapshot,
    h60_up: f64,
    h60_prob: f64,
) -> OpportunityEval {
    let x = extract_features_from_snapshot(s, h60_up, h60_prob);
    let dec = evaluate_live_snapshot(s, h60_up, h60_prob);
    let p_tb = triple_barrier_model().predict_proba(&x);
    let spread = s.spread_pct.unwrap_or(0.10);
    let mut liq_mult = if spread > 0.45 {
        0.60
    } else if spread > 0.25 {
        0.85
    } else {
        1.0
    };
    if s.quote_vol_24h_try < 10_000_000.0 {
        liq_mult *= 0.80;
    }
    let regime = if s.atr14_pct >= 2.5 { "HIGH" } else { "NORMAL" };
    let regime_mult = if regime == "HIGH" { 0.65 } else { 1.0 };
    let stop_penalty = (1.0 - dec.stop_risk_prob).powi(3)
        * if dec.stop_risk_prob > 0.15 { 0.55 } else { 1.0 };
    let opp = (dec.big_move_prob * stop_penalty * liq_mult * regime_mult * 100.0)
        .clamp(0.0, 100.0);

    OpportunityEval {
        opp_score_0_100: opp,
        big_move_prob: dec.big_move_prob,
        triple_barrier_prob: p_tb,
        stop_risk_prob: dec.stop_risk_prob,
        v6_allow: dec.allow,
        regime,
        veto_reason: dec.reason,
    }
}

/// Adjusts the V6 Opportunity Score using live microstructure (thin ask,
/// microprice skew), short liquidation cascade pressure, and LOB HMM regime.
pub fn boost_opp_with_micro_and_liq(
    base_opp: f64,
    thin_ask_0_1: f64,
    micro_skew_bps: f64,
    short_liq_usdt: f64,
    regime: LobRegime,
) -> f64 {
    let regime_mult = match regime {
        LobRegime::Toxic => 0.45,
        LobRegime::Trending => 1.12,
        LobRegime::Quiet => 0.95,
    };
    let thin_bonus = 1.0 + 0.15 * thin_ask_0_1.clamp(0.0, 1.0);
    let skew_bonus = if micro_skew_bps > 2.0 {
        1.0 + (micro_skew_bps / 50.0).min(0.12)
    } else {
        1.0
    };
    let liq_bonus = if short_liq_usdt >= 250.0 {
        1.0 + (0.08 * (short_liq_usdt / 250.0).ln_1p()).min(0.36)
    } else {
        1.0
    };
    (base_opp * regime_mult * thin_bonus * skew_bonus * liq_bonus).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_rust_parity_exact() {
        let x1: [f64; 24] = [
            50.0, 2.5, 1.8, 55.0, 58.0, 26.0, 45.0, 52.0, 0.1, 40.0, 1.2, 0.5, 1.1, 15_000_000.0,
            1.4, 3.2, 0.8, 1.2, -0.05, 0.01, 5_000_000.0, 55.0, 53.0, 2.1,
        ];
        let x2: [f64; 24] = [
            78.0, 8.5, 3.2, 64.0, 68.0, 38.0, 35.0, 65.0, 0.25, 110.0, 2.5, 0.7, 4.5, 45_000_000.0,
            0.8, 2.0, 1.5, 2.5, 0.02, 0.01, 12_000_000.0, 65.0, 59.0, 6.5,
        ];

        let sr = stop_risk_model();
        let bm = big_move_model();
        assert_eq!(sr.features.len(), 24);
        assert_eq!(bm.features.len(), 24);
        assert_eq!(sr.feature_schema_hash, bm.feature_schema_hash);

        assert!((sr.predict_proba(&x1) - 0.07582024061192447).abs() < 1e-6);
        assert!((sr.predict_proba(&x2) - 0.07437689278792937).abs() < 1e-6);
        assert!((bm.predict_proba(&x1) - 0.12601881525339445).abs() < 1e-6);
        assert!((bm.predict_proba(&x2) - 0.10762408758998179).abs() < 1e-6);
        let tb = triple_barrier_model();
        assert!((tb.predict_proba(&x1) - 0.21455655344874563).abs() < 1e-6);
        assert!((tb.predict_proba(&x2) - 0.25696343900016977).abs() < 1e-6);
    }

    #[test]
    fn gate_vetoes_and_passes_correctly() {
        let x1: [f64; 24] = [
            50.0, 2.5, 1.8, 55.0, 58.0, 26.0, 45.0, 52.0, 0.1, 40.0, 1.2, 0.5, 1.1, 15_000_000.0,
            1.4, 3.2, 0.8, 1.2, -0.05, 0.01, 5_000_000.0, 55.0, 53.0, 2.1,
        ];

        let high_vol = evaluate_v6_gate(&x1, true, 0.20, 0.40);
        assert!(!high_vol.allow);
        assert_eq!(high_vol.reason, "HIGH_VOL_REGIME_VETO");

        let stop_veto = evaluate_v6_gate(&x1, false, 0.05, 0.40);
        assert!(!stop_veto.allow);
        assert_eq!(stop_veto.reason, "STOP_RISK_VETO");

        let pass = evaluate_v6_gate(&x1, false, 0.20, 0.10);
        assert!(pass.allow);
        assert_eq!(pass.reason, "V6_GATE_PASS");
    }

    #[test]
    fn live_snapshot_extractor_and_gate_work() {
        let mut snap = crate::scanner::TechSnapshot::default();
        snap.score = 65;
        snap.ch24 = 4.2;
        snap.rsi14 = 61.0;
        snap.adx14 = 31.0;
        snap.chop14 = 41.0;
        snap.atr14_pct = 0.85;
        snap.quote_vol_24h_try = 25_000_000.0;
        let dec = evaluate_live_snapshot(&snap, 2.1, 58.0);
        assert!(dec.stop_risk_prob.is_finite() && dec.stop_risk_prob > 0.0 && dec.stop_risk_prob < 1.0);
        assert!(dec.big_move_prob.is_finite() && dec.big_move_prob > 0.0 && dec.big_move_prob < 1.0);
    }

    #[test]
    fn opportunity_score_penalizes_high_vol_and_wide_spread() {
        let mut clean = crate::scanner::TechSnapshot::default();
        clean.score = 72;
        clean.atr14_pct = 0.95;
        clean.spread_pct = Some(0.08);
        clean.quote_vol_24h_try = 30_000_000.0;

        let mut noisy = clean.clone();
        noisy.atr14_pct = 3.2;
        noisy.spread_pct = Some(0.65);
        noisy.quote_vol_24h_try = 4_000_000.0;

        let ev_clean = compute_opportunity_score(&clean, 2.5, 60.0);
        let ev_noisy = compute_opportunity_score(&noisy, 2.5, 60.0);
        assert!(ev_clean.opp_score_0_100 > ev_noisy.opp_score_0_100);
        assert_eq!(ev_clean.regime, "NORMAL");
        assert_eq!(ev_noisy.regime, "HIGH");
    }

    #[test]
    fn micro_and_liq_boost_respects_toxic_and_trending() {
        let boosted = boost_opp_with_micro_and_liq(
            50.0,
            0.8,
            6.0,
            60_000.0,
            LobRegime::Trending,
        );
        let toxic = boost_opp_with_micro_and_liq(
            50.0,
            0.8,
            6.0,
            60_000.0,
            LobRegime::Toxic,
        );
        assert!(boosted > 50.0);
        assert!(toxic < boosted);
    }

    #[test]
    fn triple_barrier_model_loads_and_scores() {
        let tb = triple_barrier_model();
        assert_eq!(tb.features.len(), 24);
        assert_eq!(tb.feature_schema_hash, stop_risk_model().feature_schema_hash);
        let mut snap = crate::scanner::TechSnapshot::default();
        snap.score = 68;
        snap.atr14_pct = 0.90;
        snap.quote_vol_24h_try = 25_000_000.0;
        let ev = compute_opportunity_score(&snap, 2.2, 60.0);
        assert!(
            ev.triple_barrier_prob.is_finite()
                && ev.triple_barrier_prob > 0.0
                && ev.triple_barrier_prob < 1.0
        );
    }
}
