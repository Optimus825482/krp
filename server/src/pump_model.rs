//! M1 PATLAMA (pump) modeli: ani patlamanin sonraki 45 dakikada TP(+%3) /
//! SL(-%2) ilk-dokunma olasiligi (0..100). Windows ml_engine pump modelinin
//! web kopyasi; agresif Paper seciminde 30 sn model skoru ile birlikte kullanilir.

use crate::scanner::TechSnapshot;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
enum TreeNode {
    Leaf(f64),
    Split {
        feat: usize,
        thr: f64,
        left: usize,
        right: usize,
        missing_left: bool,
    },
}

pub struct PumpModel {
    pub baseline: f64,
    pub thr_pump_pct: f64,
    trees: Vec<Vec<TreeNode>>,
}

static PUMP: OnceLock<Option<PumpModel>> = OnceLock::new();

fn parse_trees(raw: &Value) -> Option<Vec<Vec<TreeNode>>> {
    let trees = raw.as_array()?;
    let mut out = Vec::with_capacity(trees.len());
    for tree in trees {
        let nodes = tree.as_array()?;
        let mut parsed = Vec::with_capacity(nodes.len());
        for node in nodes {
            let fields = node.as_array()?;
            if fields.len() == 1 {
                parsed.push(TreeNode::Leaf(fields[0].as_f64()?));
            } else if fields.len() >= 5 {
                parsed.push(TreeNode::Split {
                    feat: fields[0].as_u64()? as usize,
                    thr: fields[1].as_f64()?,
                    left: fields[2].as_u64()? as usize,
                    right: fields[3].as_u64()? as usize,
                    missing_left: fields[4].as_u64()? != 0,
                });
            } else {
                return None;
            }
        }
        out.push(parsed);
    }
    Some(out)
}

fn load() -> Option<&'static PumpModel> {
    PUMP.get_or_init(|| {
        let raw: Value = serde_json::from_str(include_str!("../assets/pump_model.json")).ok()?;
        let baseline = raw.get("baseline")?.as_f64()?;
        let thr_pump_pct = raw
            .get("thr_pump_pct")
            .and_then(Value::as_f64)
            .unwrap_or(45.0);
        let trees = parse_trees(raw.get("trees")?)?;
        Some(PumpModel { baseline, thr_pump_pct, trees })
    })
    .as_ref()
}

fn eval_trees(model: &PumpModel, feats: &[f64]) -> f64 {
    let mut score = model.baseline;
    for tree in &model.trees {
        let mut idx = 0usize;
        let mut steps = 0usize;
        loop {
            steps += 1;
            if steps > tree.len() {
                break;
            }
            let Some(node) = tree.get(idx) else { break };
            match node {
                TreeNode::Leaf(value) => {
                    score += *value;
                    break;
                }
                TreeNode::Split { feat, thr, left, right, missing_left } => {
                    let value = feats.get(*feat).copied().unwrap_or(f64::NAN);
                    let go_left = if value.is_nan() { *missing_left } else { value <= *thr };
                    idx = if go_left { *left } else { *right };
                }
            }
        }
    }
    score
}

/// M1 patlama olasiligi (0..100). Model yoksa None.
pub fn predict_pump(s: &TechSnapshot) -> Option<f64> {
    let model = load()?;
    let p = 1.0 / (1.0 + (-eval_trees(model, &pump_feature_vector(s))).exp());
    Some((p * 100.0).clamp(0.0, 99.0))
}

/// Modelin varsayilan M1 patlama onay esigi (pump skoru bu degerin uzerinde olmali).
pub fn pump_threshold() -> f64 {
    load().map(|m| m.thr_pump_pct).unwrap_or(45.0)
}

pub fn pump_feature_vector(s: &TechSnapshot) -> [f64; 103] {
    let opt = |v: Option<f64>| v.unwrap_or(f64::NAN);
    let b = |v: bool| if v { 1.0 } else { 0.0 };
    let px = s.last_close;
    let pct_of_px = |v: f64| {
        if px > 0.0 && v.is_finite() {
            v / px * 100.0
        } else {
            f64::NAN
        }
    };
    let body_range_ratio = if s.avg_bar_range_pct_20 > 0.0
        && s.avg_bar_range_pct_20.is_finite()
        && s.candle_body_pct.is_finite()
    {
        s.candle_body_pct / s.avg_bar_range_pct_20
    } else {
        f64::NAN
    };
    let hour = s.utc_hour as f64;
    let ang = 2.0 * std::f64::consts::PI * hour / 24.0;
    let is_weekend = match s.weekday.as_str() {
        "Mon" | "Tue" | "Wed" | "Thu" | "Fri" => 0.0,
        "Sat" | "Sun" => 1.0,
        _ => f64::NAN,
    };
    [
        s.r15,
        s.r1h,
        s.r4h,
        s.ch24,
        s.up24h,
        s.quote_vol_24h_try,
        s.last_bar_vol_try,
        s.rsi14,
        s.rsi7,
        s.adx14,
        s.plus_di14,
        s.minus_di14,
        s.mfi14,
        s.cci20,
        s.cmf20,
        s.chop14,
        s.aroon_osc,
        s.linreg_slope_20_pct,
        s.linreg_r2_20,
        s.mom_accel,
        s.consec_green as f64,
        s.atr14_pct,
        s.bb_width_pct,
        s.bb_pos,
        s.kc_pos,
        s.dist_ema,
        s.dist_vwap_pct,
        s.dist_high20,
        s.dist_low20,
        s.range_pos_20,
        s.vol_ratio,
        s.vol_zscore_20,
        s.cvd_20_pct,
        s.taker_buy_pct_last,
        s.obv_slope_12_pct,
        s.candle_body_pct,
        s.upper_wick_pct,
        s.lower_wick_pct,
        s.rs_vs_btc_24h,
        s.btc_ratio_1h_pct,
        s.btc_ratio_4h_pct,
        s.corr_btc_60,
        s.beta_btc_60,
        s.market_breadth_up_pct,
        opt(s.g_buy),
        opt(s.f_ratio),
        opt(s.funding_rate_pct),
        opt(s.spot_fut_basis_pct),
        opt(s.oi_change_1h_pct),
        opt(s.top_ls_ratio),
        s.mtf_15m_rsi14,
        s.mtf_1h_rsi7,
        opt(s.spread_pct),
        opt(s.ob_imbalance_20),
        opt(s.adr14_pct),
        opt(s.adr_used_pct),
        s.h60.up,
        s.h60.prob,
        s.h5.up,
        s.h15.up,
        s.h30.up,
        s.score as f64,
        // pump-v2 ek sayısal
        s.dist_ema50,
        s.dist_sma99,
        s.williams_r14,
        s.stoch_k,
        s.stoch_d,
        s.dist_poc_pct,
        s.avg_bar_range_pct_20,
        s.ema9_20_spread_pct,
        s.ema20_50_spread_pct,
        s.supertrend_dist_pct,
        s.stoch_rsi_k,
        s.aroon_up,
        s.aroon_down,
        s.dist_pivot_pct,
        s.dist_r1_pct,
        // pump-v2 türetilmiş
        pct_of_px(s.macd_hist),
        pct_of_px(s.macd),
        pct_of_px(s.macd_signal),
        s.stoch_k - s.stoch_d,
        s.rsi7 - s.rsi14,
        body_range_ratio,
        ang.sin(),
        ang.cos(),
        is_weekend,
        s.zigzag_swing_pct,
        s.zigzag_bars_since as f64,
        s.r15 - s.r1h,
        s.range_pos_20 - s.bb_pos,
        // bool
        b(s.ema_ribbon_bull),
        b(s.supertrend_bull),
        b(s.ichi_tk_bull),
        b(s.hma16_rising),
        b(s.macd_hist_rising),
        b(s.mtf_15m_ema9_20_bull),
        b(s.mtf_15m_supertrend_bull),
        b(s.mtf_1h_ema9_above),
        b(s.mtf_aligned_bull),
        b(s.donchian_breakout_up),
        b(s.kc_squeeze),
        b(s.is_trap),
        b(s.has_futures),
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn pump_model_loads_with_threshold() {
        assert!(super::load().is_some(), "pump model asset gömülü olmalı");
        let thr = super::pump_threshold();
        assert!((0.0..=100.0).contains(&thr), "esik {thr}");
        assert!(thr > 20.0, "beklenen esik %30-50 araliginda: {thr}");
    }
}
