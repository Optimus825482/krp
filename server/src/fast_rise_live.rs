//! Live fast-rise model (15 dk içinde +%1'e ulaşma olasılığı).
//!
//! Model: `assets/fast_rise_live_15m.json` — `scripts/ml_fast_riser/export_live_model.py`
//! 148 özellik, hepsi `TechSnapshot`'tan anlık hesaplanabilir (bar/1m verisi yok).
//! Test dönemi: top-1 isabet %66.6 (taban %19.8).

use crate::scanner::TechSnapshot;
use crate::v6_gate::V6CompactModel;
use std::sync::OnceLock;

const LIVE_JSON: &str = include_str!("../assets/fast_rise_live_15m.json");

pub fn live_model() -> &'static V6CompactModel {
    static M: OnceLock<V6CompactModel> = OnceLock::new();
    M.get_or_init(|| V6CompactModel::from_json_str(LIVE_JSON).expect("valid fast_rise_live_15m"))
}

/// Bir snapshot için 15 dk +%1 olasılığı. Model yoksa 0.0 (sinyal yok).
pub fn predict(s: &TechSnapshot) -> f64 {
    let model = live_model();
    let x: Vec<f64> = model
        .features
        .iter()
        .map(|name| feature_value(name, s))
        .collect();
    let p = model.predict_proba(&x);
    if p.is_finite() {
        p
    } else {
        0.0
    }
}

fn log1p_signed(v: f64) -> f64 {
    if !v.is_finite() {
        return f64::NAN;
    }
    v.signum() * v.abs().ln_1p()
}

fn div(a: f64, b: f64) -> f64 {
    if b == 0.0 || !b.is_finite() {
        f64::NAN
    } else {
        a / b
    }
}

fn opt(v: Option<f64>) -> f64 {
    v.filter(|x| x.is_finite()).unwrap_or(f64::NAN)
}

fn b2f(v: bool) -> f64 {
    if v {
        1.0
    } else {
        0.0
    }
}

fn category_code(v: &str, dict: &[(&str, f64)]) -> f64 {
    dict.iter()
        .find(|(k, _)| *k == v)
        .map(|(_, c)| *c)
        .unwrap_or(f64::NAN)
}

fn dir_code(v: &str) -> f64 {
    category_code(
        v,
        &[
            ("YÜKSELİR*", 2.0),
            ("YÜKSELİR", 1.0),
            ("YATAY", 0.0),
            ("DÜŞER", -1.0),
            ("DÜŞER*", -2.0),
        ],
    )
}

fn vol_regime_code(v: &str) -> f64 {
    category_code(
        v,
        &[("LOW", 0.0), ("NORMAL", 1.0), ("ORTA", 1.0), ("HIGH", 2.0), ("YÜKSEK", 2.0)],
    )
}

fn ichi_cloud_pos_code(v: &str) -> f64 {
    category_code(v, &[("ABOVE", 1.0), ("BELOW", -1.0), ("INSIDE", 0.0)])
}

fn vpvr_pos_code(v: &str) -> f64 {
    category_code(
        v,
        &[("ABOVE_VA", 1.0), ("BELOW_VA", -1.0), ("INSIDE_VA", 0.0), ("IN_VA", 0.0)],
    )
}

fn zigzag_trend_code(v: &str) -> f64 {
    category_code(v, &[("UP", 1.0), ("DOWN", -1.0), ("FLAT", 0.0)])
}

/// Python `build_dataset.snapshot_features` + `add_features_v2.ratio_features` +
/// `hour_sin/hour_cos` dönüşümlerinin birebir karşılığı. Bilinmeyen ad → NaN.
fn feature_value(name: &str, s: &TechSnapshot) -> f64 {
    match name {
        "ch24" => s.ch24,
        "up24h" => s.up24h,
        "ema9_20_spread_pct" => s.ema9_20_spread_pct,
        "ema20_50_spread_pct" => s.ema20_50_spread_pct,
        "dist_ema" => s.dist_ema,
        "dist_ema50" => s.dist_ema50,
        "dist_sma99" => s.dist_sma99,
        "adx14" => s.adx14,
        "plus_di14" => s.plus_di14,
        "minus_di14" => s.minus_di14,
        "supertrend_dist_pct" => s.supertrend_dist_pct,
        "rsi14" => s.rsi14,
        "rsi7" => s.rsi7,
        "stoch_k" => s.stoch_k,
        "stoch_d" => s.stoch_d,
        "stoch_rsi_k" => s.stoch_rsi_k,
        "mfi14" => s.mfi14,
        "cci20" => s.cci20,
        "williams_r14" => s.williams_r14,
        "cmf20" => s.cmf20,
        "chop14" => s.chop14,
        "aroon_up" => s.aroon_up,
        "aroon_down" => s.aroon_down,
        "aroon_osc" => s.aroon_osc,
        "linreg_slope_20_pct" => s.linreg_slope_20_pct,
        "linreg_r2_20" => s.linreg_r2_20,
        "kc_pos" => s.kc_pos,
        "mom_accel" => s.mom_accel,
        "consec_green" => s.consec_green as f64,
        "avg_bar_range_pct_20" => s.avg_bar_range_pct_20,
        "r15_x" => s.r15,
        "r1h" => s.r1h,
        "r4h" => s.r4h,
        "atr14_pct" => s.atr14_pct,
        "bb_width_pct" => s.bb_width_pct,
        "bb_pos" => s.bb_pos,
        "volatility_sd" => s.volatility_sd,
        "drift_mu" => s.drift_mu,
        "dist_vwap_pct" => s.dist_vwap_pct,
        "vol_ratio" => s.vol_ratio,
        "vol_zscore_20" => s.vol_zscore_20,
        "cvd_20_pct" => s.cvd_20_pct,
        "taker_buy_pct_last" => s.taker_buy_pct_last,
        "obv_slope_12_pct" => s.obv_slope_12_pct,
        "candle_body_pct" => s.candle_body_pct,
        "upper_wick_pct" => s.upper_wick_pct,
        "lower_wick_pct" => s.lower_wick_pct,
        "dist_poc_pct" => s.dist_poc_pct,
        "dist_high20" => s.dist_high20,
        "dist_low20" => s.dist_low20,
        "range_pos_20" => s.range_pos_20,
        "dist_pivot_pct" => s.dist_pivot_pct,
        "dist_r1_pct" => s.dist_r1_pct,
        "zigzag_swing_pct" => s.zigzag_swing_pct,
        "zigzag_bars_since" => s.zigzag_bars_since as f64,
        "btc_ch24" => s.btc_ch24,
        "rs_vs_btc_24h" => s.rs_vs_btc_24h,
        "btc_ratio_1h_pct" => s.btc_ratio_1h_pct,
        "btc_ratio_4h_pct" => s.btc_ratio_4h_pct,
        "corr_btc_60" => s.corr_btc_60,
        "beta_btc_60" => s.beta_btc_60,
        "market_breadth_up_pct" => s.market_breadth_up_pct,
        "g_buy" => opt(s.g_buy),
        "f_ratio" => opt(s.f_ratio),
        "funding_rate_pct" => opt(s.funding_rate_pct),
        "spot_fut_basis_pct" => opt(s.spot_fut_basis_pct),
        "is_trap" => b2f(s.is_trap),
        "s_trend" => s.s_trend as f64,
        "s_mom" => s.s_mom as f64,
        "s_global" => s.s_global as f64,
        "s_fut" => s.s_fut as f64,
        "s_trap" => s.s_trap as f64,
        "s_high" => s.s_high as f64,
        "s_vol" => s.s_vol as f64,
        "score" => s.score as f64,
        "utc_hour" => s.utc_hour as f64,
        "ema_ribbon_bull" => b2f(s.ema_ribbon_bull),
        "supertrend_bull" => b2f(s.supertrend_bull),
        "ichi_tk_bull" => b2f(s.ichi_tk_bull),
        "hma16_rising" => b2f(s.hma16_rising),
        "donchian_breakout_up" => b2f(s.donchian_breakout_up),
        "macd_hist_rising" => b2f(s.macd_hist_rising),
        "kc_squeeze" => b2f(s.kc_squeeze),
        "last5m_green" => b2f(s.last5m_green),
        "has_futures" => b2f(s.has_futures),
        "mtf_15m_ema9_20_bull" => b2f(s.mtf_15m_ema9_20_bull),
        "mtf_15m_supertrend_bull" => b2f(s.mtf_15m_supertrend_bull),
        "mtf_1h_ema9_above" => b2f(s.mtf_1h_ema9_above),
        "mtf_aligned_bull" => b2f(s.mtf_aligned_bull),
        "mtf_ema20_gt_50_15m" => b2f(s.mtf_ema20_gt_50_15m),
        "macd_pct" => div(s.macd, s.last_close) * 100.0,
        "macd_signal_pct" => div(s.macd_signal, s.last_close) * 100.0,
        "macd_hist_pct" => div(s.macd_hist, s.last_close) * 100.0,
        "log_quote_vol_24h" => log1p_signed(s.quote_vol_24h_try),
        "log_last_bar_vol" => log1p_signed(s.last_bar_vol_try),
        "log_oi_value" => log1p_signed(opt(s.oi_value_usdt)),
        "log_ob_bid_20" => log1p_signed(opt(s.ob_bid_try_20)),
        "dir_code" => dir_code(&s.dir),
        "vol_regime_code" => vol_regime_code(&s.vol_regime),
        "ichi_cloud_pos_code" => ichi_cloud_pos_code(&s.ichi_cloud_pos),
        "vpvr_pos_code" => vpvr_pos_code(&s.vpvr_pos),
        "zigzag_trend_code" => zigzag_trend_code(&s.zigzag_trend),
        "h5_up" => s.h5.up,
        "h5_prob" => s.h5.prob,
        "h15_up" => s.h15.up,
        "h15_prob" => s.h15.prob,
        "h30_up" => s.h30.up,
        "h30_prob" => s.h30.prob,
        "h60_up" => s.h60.up,
        "h60_prob" => s.h60.prob,
        "oi_change_1h_pct" => opt(s.oi_change_1h_pct),
        "top_ls_ratio" => opt(s.top_ls_ratio),
        "spread_pct" => opt(s.spread_pct),
        "ob_imbalance_20" => opt(s.ob_imbalance_20),
        "adr14_pct" => opt(s.adr14_pct),
        "adr_used_pct" => opt(s.adr_used_pct),
        "mtf_15m_rsi14" => s.mtf_15m_rsi14,
        "mtf_1h_rsi7" => s.mtf_1h_rsi7,
        "mtf_ret1_5m" => s.mtf_ret1_5m,
        "mtf_ret1_15m" => s.mtf_ret1_15m,
        "mtf_body_15m" => s.mtf_body_15m,
        "mtf_lin_slope_15m" => s.mtf_lin_slope_15m,
        "mtf_bb_width_15m" => s.mtf_bb_width_15m,
        "mtf_ema_stack_15m" => s.mtf_ema_stack_15m,
        "mtf_mdi_15m" => s.mtf_mdi_15m,
        "mtf_ret1_1h" => s.mtf_ret1_1h,
        "mtf_upper_wick_1h" => s.mtf_upper_wick_1h,
        "mtf_lower_wick_1h" => s.mtf_lower_wick_1h,
        "mtf_consec_green_1h" => s.mtf_consec_green_1h,
        "mtf_pdi_1h" => s.mtf_pdi_1h,
        "mtf_rsi14_1h" => s.mtf_rsi14_1h,
        "mtf_ret1_4h" => s.mtf_ret1_4h,
        "mtf_body_4h" => s.mtf_body_4h,
        "mtf_consec_green_4h" => s.mtf_consec_green_4h,
        "mtf_upper_wick_4h" => s.mtf_upper_wick_4h,
        "mtf_lower_wick_4h" => s.mtf_lower_wick_4h,
        "mtf_atr_ratio_1h" => s.mtf_atr_ratio_1h,
        "mtf_rsi_spread_1h" => s.mtf_rsi_spread_1h,
        "mtf_ema_stack_5m" => s.mtf_ema_stack_5m,
        "mtf_trend_age_5m" => s.mtf_trend_age_5m,
        "dist_ema_norm" => div(s.dist_ema, s.atr14_pct),
        "ch24_over_atr" => div(s.ch24, s.atr14_pct),
        "rsi_mtf_spread" => s.rsi14 - s.mtf_15m_rsi14,
        "taker_x_volz" => (s.taker_buy_pct_last - 50.0) / 50.0 * s.vol_zscore_20,
        "score_x_atr" => s.score as f64 * s.atr14_pct,
        "bb_over_atr" => div(s.bb_width_pct, s.atr14_pct),
        "hour_sin" => (2.0 * std::f64::consts::PI * s.utc_hour as f64 / 24.0).sin(),
        "hour_cos" => (2.0 * std::f64::consts::PI * s.utc_hour as f64 / 24.0).cos(),
        _ => f64::NAN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_model_loads_and_scores_sanitized() {
        let model = live_model();
        assert_eq!(model.features.len(), 148);
        let mut s = TechSnapshot::default();
        s.symbol = "TESTTRY".to_string();
        s.last_close = 10.0;
        s.atr14_pct = 0.7;
        s.score = 70;
        s.ch24 = 6.0;
        s.rsi14 = 62.0;
        s.vol_zscore_20 = 2.0;
        s.utc_hour = 13;
        let p = predict(&s);
        assert!(p.is_finite() && (0.0..=1.0).contains(&p), "p={p}");
        // Aynı girdi → aynı çıktı.
        assert!((p - predict(&s)).abs() < 1e-12);
    }

    #[test]
    fn every_model_feature_has_a_mapping() {
        let s = TechSnapshot::default();
        for name in &live_model().features {
            let v = feature_value(name, &s);
            assert!(!(v.is_nan() && !is_allowed_nan(name)), "unmapped feature {name}");
        }
    }

    /// TechSnapshot::default() ile NaN kalması beklenen (Option alanlardan gelen) özellikler.
    fn is_allowed_nan(name: &str) -> bool {
        matches!(
            name,
            "g_buy"
                | "f_ratio"
                | "funding_rate_pct"
                | "spot_fut_basis_pct"
                | "oi_change_1h_pct"
                | "top_ls_ratio"
                | "spread_pct"
                | "ob_imbalance_20"
                | "oi_value_usdt"
                | "log_oi_value"
                | "log_ob_bid_20"
                | "adr14_pct"
                | "adr_used_pct"
                | "macd_pct"
                | "macd_signal_pct"
                | "macd_hist_pct"
                | "dist_ema_norm"
                | "ch24_over_atr"
                | "bb_over_atr"
                | "dir_code"
                | "vol_regime_code"
                | "ichi_cloud_pos_code"
                | "vpvr_pos_code"
                | "zigzag_trend_code"
        )
    }
}
