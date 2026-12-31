use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::HashMap;

pub const INITIAL_CAPITAL_TRY: f64 = 10_000.0;
pub(crate) const COMMISSION_RATE: f64 = 0.0010;
pub(crate) const MAX_OPEN_POSITIONS: usize = 5;
pub const SYMBOL_COOLDOWN_SEC: i64 = 900;
const MIN_ORDER_TRY: f64 = 250.0;

/// 3-state causal market regime classification (Faz 4.2 parity with desktop).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketRegime {
    Calm,
    Trend,
    Panic,
}

impl MarketRegime {
    pub fn label_tr(self) -> &'static str {
        match self {
            MarketRegime::Calm => "Yatay",
            MarketRegime::Trend => "Trend",
            MarketRegime::Panic => "Panik",
        }
    }

    pub fn sizing_mult(self) -> f64 {
        match self {
            MarketRegime::Trend => 1.0,
            MarketRegime::Calm => 0.85,
            MarketRegime::Panic => 0.45,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegimeExitProfile {
    pub partial_tp_min_net_pct: f64,
    pub peak_lock_min_pct: f64,
    pub peak_lock_pullback_pct: f64,
    pub peak_lock_min_exit_score: f64,
    pub be_floor_mult: f64,
}

pub fn regime_exit_profile(regime: MarketRegime) -> RegimeExitProfile {
    match regime {
        MarketRegime::Trend => RegimeExitProfile {
            partial_tp_min_net_pct: 2.20,
            peak_lock_min_pct: 1.80,
            peak_lock_pullback_pct: 0.90,
            peak_lock_min_exit_score: 45.0,
            be_floor_mult: 1.0070,
        },
        MarketRegime::Calm => RegimeExitProfile {
            partial_tp_min_net_pct: 1.15,
            peak_lock_min_pct: 0.95,
            peak_lock_pullback_pct: 0.50,
            peak_lock_min_exit_score: 36.0,
            be_floor_mult: 1.0055,
        },
        MarketRegime::Panic => RegimeExitProfile {
            partial_tp_min_net_pct: 0.90,
            peak_lock_min_pct: 0.75,
            peak_lock_pullback_pct: 0.40,
            peak_lock_min_exit_score: 32.0,
            be_floor_mult: 1.0040,
        },
    }
}

/// Faz 4.2: Classifies the 3-state market regime (`Calm`, `Trend`, `Panic`) using soft evidence scores.
/// Returns `(regime, confidence_0_1, sizing_mult)` with `Trend: 1.0`, `Calm: 0.85`, `Panic: 0.45`.
pub fn classify_market_regime(
    breadth_up_pct: f64,
    atr_pct: f64,
    adx14: f64,
    chop14: f64,
    btc_chg_5m: f64,
) -> (MarketRegime, f64, f64) {
    let breadth = if breadth_up_pct.is_finite() {
        breadth_up_pct.clamp(0.0, 100.0)
    } else {
        50.0
    };
    let atr = if atr_pct.is_finite() {
        atr_pct.max(0.0)
    } else {
        1.0
    };
    let adx = if adx14.is_finite() {
        adx14.clamp(0.0, 100.0)
    } else {
        18.0
    };
    let chop = if chop14.is_finite() {
        chop14.clamp(0.0, 100.0)
    } else {
        55.0
    };
    let btc = if btc_chg_5m.is_finite() {
        btc_chg_5m
    } else {
        0.0
    };

    let mut panic_score = 0.0_f64;
    if btc <= -1.2 {
        panic_score += 2.6 + ((-1.2 - btc).min(2.0) * 0.6);
    } else if btc <= -0.6 {
        panic_score += 1.1;
    }
    if atr >= 2.8 {
        panic_score += 1.4 + ((atr - 2.8).min(3.0) * 0.5);
    }
    if breadth <= 30.0 {
        panic_score += 1.6 + ((30.0 - breadth) / 30.0) * 0.8;
    } else if breadth <= 38.0 && atr >= 2.2 {
        panic_score += 0.9;
    }

    let mut trend_score = 0.0_f64;
    if adx >= 25.0 {
        trend_score += 1.3 + ((adx - 25.0).min(25.0) / 25.0) * 1.2;
    }
    if chop <= 50.0 {
        trend_score += 1.2 + ((50.0 - chop).min(25.0) / 25.0) * 1.0;
    }
    if breadth >= 56.0 {
        trend_score += 0.7 + ((breadth - 56.0).min(30.0) / 30.0) * 0.6;
    }
    if btc >= 0.25 {
        trend_score += 0.5;
    } else if btc <= -0.8 {
        trend_score -= 1.0;
    }

    let mut calm_score = 1.4_f64;
    if atr < 1.6 {
        calm_score += 0.9;
    }
    if chop >= 52.0 {
        calm_score += 0.9;
    }
    if adx < 24.0 {
        calm_score += 0.7;
    }
    if btc.abs() < 0.45 {
        calm_score += 0.5;
    }

    let max_s = panic_score.max(trend_score).max(calm_score);
    let ep = (panic_score - max_s).exp();
    let et = (trend_score - max_s).exp();
    let ec = (calm_score - max_s).exp();
    let sum_e = (ep + et + ec).max(1e-9);

    let (regime, conf) = if panic_score >= 2.5 && panic_score >= trend_score && panic_score >= calm_score {
        (MarketRegime::Panic, ep / sum_e)
    } else if trend_score >= 2.4 && trend_score > calm_score {
        (MarketRegime::Trend, et / sum_e)
    } else {
        (MarketRegime::Calm, ec / sum_e)
    };

    (regime, conf.clamp(0.35, 0.99), regime.sizing_mult())
}

/// Infers the cross-sectional `MarketRegime` from opportunity rows.
pub fn infer_market_regime(opp_rows: &[OpportunityRow]) -> (MarketRegime, f64, f64) {
    infer_regime(opp_rows, None)
}

pub(crate) fn infer_paper_market_regime(
    opp_rows: &[OpportunityRow],
    snapshots: &HashMap<String, crate::scanner::TechSnapshot>,
) -> (MarketRegime, f64, f64) {
    infer_regime(opp_rows, Some(snapshots))
}

fn infer_regime(
    opp_rows: &[OpportunityRow],
    snapshots: Option<&HashMap<String, crate::scanner::TechSnapshot>>,
) -> (MarketRegime, f64, f64) {
    let mut up_count = 0usize;
    let mut chg_count = 0usize;
    let mut btc_chg_5m: Option<f64> = None;
    let mut chgs: Vec<f64> = Vec::new();
    let mut atr_sum = 0.0_f64;
    let mut atr_n = 0usize;
    let mut adx_sum = 0.;
    let mut chop_sum = 0.;

    for row in opp_rows {
        let norm = row.symbol.replace('_', "").to_uppercase();
        if let Some(c5) = row.chg_5m.filter(|v| v.is_finite()) {
            chg_count += 1;
            chgs.push(c5);
            if c5 > 0.0 {
                up_count += 1;
            }
            if norm == "BTCTRY" || norm == "BTCUSDT" {
                btc_chg_5m = Some(c5);
            }
        }
        if let Some(snapshot) = snapshots.and_then(|map| map.get(&norm).or_else(|| map.get(&row.symbol))) {
            if snapshot.atr14_pct.is_finite() && snapshot.atr14_pct > 0. {
                atr_sum += snapshot.atr14_pct;
                atr_n += 1;
                adx_sum += if snapshot.adx14.is_finite() { snapshot.adx14 } else { 18. };
                chop_sum += if snapshot.chop14.is_finite() && snapshot.chop14 > 0. {
                    snapshot.chop14
                } else {
                    55.
                };
            }
        } else if snapshots.is_none() && row.atr14_pct.is_finite() && row.atr14_pct > 0.0 {
            atr_sum += row.atr14_pct;
            atr_n += 1;
        }
    }

    let breadth_up_pct = if chg_count > 0 {
        (up_count as f64 / chg_count as f64) * 100.0
    } else {
        50.0
    };
    let atr_pct = if atr_n > 0 {
        atr_sum / atr_n as f64
    } else {
        1.0
    };
    let btc = btc_chg_5m.unwrap_or_else(|| {
        if chgs.is_empty() {
            0.0
        } else {
            chgs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            chgs[chgs.len() / 2]
        }
    });

    if snapshots.is_some() {
        let adx = if atr_n > 0 { adx_sum / atr_n as f64 } else { 18. };
        let chop = if atr_n > 0 { chop_sum / atr_n as f64 } else { 55. };
        return classify_market_regime(breadth_up_pct, atr_pct, adx, chop, btc);
    }

    // OpportunityRow lacks per-symbol ADX/CHOP, so derive conservative directional proxies
    // from cross-sectional breadth consensus and 5m move strength.
    let dir_strength = ((breadth_up_pct - 50.0).abs() / 50.0).clamp(0.0, 1.0);
    let mean_abs_c5 = if chgs.is_empty() {
        0.0
    } else {
        chgs.iter().map(|v| v.abs()).sum::<f64>() / chgs.len() as f64
    };
    let adx_proxy = (16.0 + dir_strength * 20.0 + (mean_abs_c5 * 6.0).min(8.0)).clamp(10.0, 50.0);
    let chop_proxy = (62.0 - dir_strength * 26.0 - (mean_abs_c5 * 4.0).min(6.0)).clamp(25.0, 75.0);

    classify_market_regime(breadth_up_pct, atr_pct, adx_proxy, chop_proxy, btc)
}

/// Faz 4.3: 0.25x Fractional Kelly sizing with volatility, uncertainty, and regime scaling.
/// Returns `0.0` when edge is non-positive or inputs are invalid/non-positive.
#[allow(clippy::too_many_arguments)]
pub fn fractional_kelly_size_try(
    equity_try: f64,
    win_prob: f64,
    payoff_ratio: f64,
    atr_pct: f64,
    uncertainty: f64,
    regime_mult: f64,
    min_try: f64,
    max_try: f64,
) -> f64 {
    if !equity_try.is_finite()
        || !win_prob.is_finite()
        || !payoff_ratio.is_finite()
        || !atr_pct.is_finite()
        || !uncertainty.is_finite()
        || !regime_mult.is_finite()
        || !min_try.is_finite()
        || !max_try.is_finite()
    {
        return 0.0;
    }
    if equity_try <= 0.0 || payoff_ratio <= 0.0 || regime_mult <= 0.0 || max_try <= 0.0 {
        return 0.0;
    }
    let p = win_prob.clamp(0.0, 1.0);
    let q = 1.0 - p;
    let b = payoff_ratio;
    let full_kelly = (p * b - q) / b;
    if !full_kelly.is_finite() || full_kelly <= 0.0 {
        return 0.0;
    }
    let frac_kelly = 0.25 * full_kelly;
    let vol_scale = (1.0 / atr_pct.max(0.5)).clamp(0.35, 1.25);
    let unc_scale = (1.0 - uncertainty.clamp(0.0, 1.0) * 0.70).clamp(0.30, 1.0);
    let reg_scale = regime_mult.clamp(0.10, 1.25);
    let raw = equity_try * frac_kelly * vol_scale * unc_scale * reg_scale;
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    let hi = max_try.max(0.0);
    let lo = min_try.max(0.0).min(hi);
    raw.clamp(lo, hi)
}

/// Agresif olmayan Paper pozisyonlarda breakeven (BE) esigi ve taban katsayisi.
pub const PAPER_BE_TRIGGER_PCT: f64 = 1.8;
pub const PAPER_BE_FLOOR_MULT: f64 = 1.0030;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpportunityRow {
    pub symbol: String,
    pub base: String,
    pub last_price: f64,
    pub chg_1m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chg_3m: Option<f64>,
    pub chg_5m: Option<f64>,
    pub ch24: f64,
    pub final_score: f64,
    pub tier: String,
    pub short_liq_usdt: f64,
    pub short_liq_count: usize,
    pub spread_pct: Option<f64>,
    pub quote_vol_try: f64,
    pub atr14_pct: f64,
    pub stop_risk_prob: f64,
    pub v6_allow: bool,
    pub eta_label: String,
    pub pred_15m_pct: f64,
    pub pred_15m_price: f64,
    pub pred_15m_up: f64,
    pub pred_15m_dn: f64,
    pub pred_15m_fast: f64,
    pub pred_15m_rev: f64,
    /// Canlı 15 dk "+%1'e ulaşma" modeli (fast_rise_live, 148 özellik).
    #[serde(default)]
    pub pred_rise15: f64,
    pub dna_hit1_rate: f64,
    pub dna_samples: usize,
    #[serde(default)]
    pub candle_ts: Option<i64>,
    /// 30 saniyelik modelin normalize skoru (0-100); model adayi secemedIYSE None.
    #[serde(default)]
    pub ml30_score: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct OpenOppPosition {
    pub id: i64,
    pub symbol: String,
    pub entry_ts: i64,
    pub entry_wall: String,
    pub entry_price: f64,
    pub live_price: f64,
    pub peak_price: f64,
    pub peak_ts: i64,
    pub qty: f64,
    pub invested_try: f64,
    pub entry_fee_try: f64,
    pub initial_equity_pct: f64,
    pub entry_score: f64,
    pub entry_tier: String,
    pub short_liq_usdt: f64,
    pub hard_stop_pct: f64,
    pub partial_tp_done: bool,
    pub be_floor_price: f64,
    pub entry_reason: String,
    pub size_reason: String,
    pub last_exit_score: f64,
    pub last_exit_label: String,
    /// Agresif geri sayimin baslangici; "Sure Uzat" ile simdiki zamana cekilir.
    #[serde(default)]
    pub hold_ts: Option<i64>,
}

impl OpenOppPosition {
    /// Agresif geri sayimin dayandigi baslangic zamani.
    pub fn hold_anchor_ts(&self) -> i64 {
        self.hold_ts.unwrap_or(self.entry_ts)
    }
    pub fn is_aggressive(&self) -> bool {
        self.entry_reason.starts_with("AGRESİF")
    }
}

/// Agresif dilim: 25 / 50 / 100 disindaki degerler 100'e cekilir.
pub fn aggressive_pct(pct: f64) -> f64 {
    if !pct.is_finite() {
        return 100.0;
    }
    if (pct - 25.0).abs() < 1.0 {
        25.0
    } else if (pct - 50.0).abs() < 1.0 {
        50.0
    } else {
        100.0
    }
}

/// Varsayilan agresif kara gecme suresi (sn).
pub const AGGRESSIVE_HOLD_SEC: i64 = 60;
/// Ayarlardan secilebilen agresif kara gecme sureleri (sn).
pub const AGGRESSIVE_HOLD_OPTIONS: [i64; 6] = [15, 30, 45, 60, 90, 120];

/// Secilen sureyi izin verilen degerlere oturtur (en yakin secenek).
pub fn aggressive_hold_sec(sec: i64) -> i64 {
    AGGRESSIVE_HOLD_OPTIONS
        .iter()
        .copied()
        .min_by_key(|o| (o - sec).abs())
        .unwrap_or(AGGRESSIVE_HOLD_SEC)
}

/// Agresif modda ayni anda acik tutulacak islem sayisi.
pub fn aggressive_slots(pct: f64) -> usize {
    match aggressive_pct(pct) as i64 {
        25 => 4,
        50 => 2,
        _ => 1,
    }
}

/// Agresif dilimler arasi bekleme (sn): %100 -> 0, %50 -> 10, %25 -> 5.
pub fn aggressive_stagger_sec(pct: f64) -> i64 {
    match aggressive_pct(pct) as i64 {
        25 => 5,
        50 => 10,
        _ => 0,
    }
}

/// Agresif dilim basina dusen tutar: serbest bakiye kalan dilime bolunur.
pub fn aggressive_stake_try(free: f64, pct: f64, open_aggressive: usize) -> f64 {
    let free = if free.is_finite() && free > 0.0 { free } else { 0.0 };
    let left = aggressive_slots(pct).saturating_sub(open_aggressive).max(1) as f64;
    (free / left).max(0.0)
}

pub fn is_v4_managed(entry_reason: &str) -> bool {
    entry_reason.starts_with("V4 ")
        || entry_reason.starts_with("M1 PATLAMA")
        || entry_reason.starts_with("AGRESİF")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClosedOppTrade {
    pub id: i64,
    pub symbol: String,
    pub entry_wall: String,
    pub exit_wall: String,
    pub exit_ts: i64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub qty_try: f64,
    pub net_pnl_try: f64,
    pub net_pnl_pct: f64,
    pub hold_sec: i64,
    pub is_partial: bool,
    pub entry_reason: String,
    pub size_reason: String,
    pub exit_reason: String,
    pub exit_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EntryGateConfig {
    pub min_score: f64,
    pub max_stop_risk: f64,
    pub max_stop_risk_fast: f64,
    pub max_climax_liq_usdt: f64,
    pub min_ml15_pct: f64,
    /// Canlı 15 dk +%1 modeli için alt sınır; 0 = kapalı.
    pub min_rise15_prob: f64,
    pub max_spread_pct: f64,
    pub min_edge_cost_mult: f64,
    pub require_up_gt_dn: bool,
    pub aggressive: bool,
    /// Agresif dilim: 100 = tek islem, 50 = iki islem, 25 = dort islem.
    pub aggressive_alloc_pct: f64,
    /// Agresif modda kara gecme suresi (sn): 15/30/45/60/90/120.
    pub aggressive_hold_sec: i64,
    /// 30 saniye modelinin normalize skoru (0-100) icin giris alt siniri.
    pub aggressive_min_score: f64,
    /// Onceki 1 dakikalik degisim (chg_1m) icin alt sinir (%).
    pub aggressive_m1_min_pct: f64,
    /// Paper: tepe kar bu yuzdeye ulasinca breakeven (BE) kurulur.
    pub paper_be_trigger_pct: f64,
    /// Paper: BE taban katsayisi (giris fiyati x katsayi).
    pub paper_be_floor_mult: f64,
    /// Paper: tepe kar bu yuzdeye ulasinca iz suren stop kurulur.
    pub paper_trail_trigger_pct: f64,
    /// Paper: iz suren stopun zirveden geri cekilme mesafesi (%).
    pub paper_trail_dist_pct: f64,
}

impl Default for EntryGateConfig {
    fn default() -> Self {
        Self {
            min_score: 38.0,
            max_stop_risk: 0.18,
            max_stop_risk_fast: 0.16,
            max_climax_liq_usdt: 7_500.0,
            min_ml15_pct: 0.0,
            min_rise15_prob: 0.0,
            max_spread_pct: 0.30,
            min_edge_cost_mult: 0.85,
            require_up_gt_dn: true,
            aggressive: false,
            aggressive_alloc_pct: 100.0,
            aggressive_hold_sec: AGGRESSIVE_HOLD_SEC,
            aggressive_min_score: 30.0,
            aggressive_m1_min_pct: 0.5,
            paper_be_trigger_pct: 1.8,
            paper_be_floor_mult: 1.0030,
            paper_trail_trigger_pct: 1.9,
            paper_trail_dist_pct: 0.8,
        }
    }
}

impl EntryGateConfig {
    pub fn v4() -> Self {
        Self { max_spread_pct: 1.5, min_edge_cost_mult: 0., require_up_gt_dn: false, ..Self::default() }
    }
    pub fn sanitized(&self) -> Self {
        let mut s = self.clone();
        if !s.min_score.is_finite() { s.min_score = 38.0; }
        s.min_score = s.min_score.clamp(15.0, 85.0);
        if !s.max_stop_risk.is_finite() { s.max_stop_risk = 0.18; }
        s.max_stop_risk = s.max_stop_risk.clamp(0.05, 0.50);
        if !s.max_stop_risk_fast.is_finite() { s.max_stop_risk_fast = 0.16; }
        s.max_stop_risk_fast = s.max_stop_risk_fast.clamp(0.05, 0.45).min(s.max_stop_risk);
        if !s.max_climax_liq_usdt.is_finite() { s.max_climax_liq_usdt = 7_500.0; }
        s.max_climax_liq_usdt = s.max_climax_liq_usdt.clamp(1_000.0, 50_000.0);
        if !s.min_ml15_pct.is_finite() { s.min_ml15_pct = 0.0; }
        s.min_ml15_pct = s.min_ml15_pct.clamp(-0.50, 1.00);
        if !s.min_rise15_prob.is_finite() { s.min_rise15_prob = 0.0; }
        s.min_rise15_prob = s.min_rise15_prob.clamp(0.0, 1.0);
        if !s.max_spread_pct.is_finite() { s.max_spread_pct = 0.30; }
        s.max_spread_pct = s.max_spread_pct.clamp(0.05, 1.50);
        if !s.min_edge_cost_mult.is_finite() { s.min_edge_cost_mult = 0.85; }
        s.min_edge_cost_mult = s.min_edge_cost_mult.clamp(0.0, 3.0);
        s.aggressive_alloc_pct = aggressive_pct(s.aggressive_alloc_pct);
        s.aggressive_hold_sec = aggressive_hold_sec(s.aggressive_hold_sec);
        if !s.aggressive_min_score.is_finite() { s.aggressive_min_score = 30.0; }
        s.aggressive_min_score = s.aggressive_min_score.clamp(0.0, 100.0);
        if !s.aggressive_m1_min_pct.is_finite() { s.aggressive_m1_min_pct = 0.5; }
        s.aggressive_m1_min_pct = s.aggressive_m1_min_pct.clamp(0.0, 10.0);
        if !s.paper_be_trigger_pct.is_finite() { s.paper_be_trigger_pct = 1.8; }
        s.paper_be_trigger_pct = s.paper_be_trigger_pct.clamp(0.2, 20.0);
        if !s.paper_be_floor_mult.is_finite() { s.paper_be_floor_mult = 1.0030; }
        s.paper_be_floor_mult = s.paper_be_floor_mult.clamp(1.0005, 1.0200);
        if !s.paper_trail_trigger_pct.is_finite() { s.paper_trail_trigger_pct = 1.9; }
        s.paper_trail_trigger_pct = s.paper_trail_trigger_pct.clamp(0.2, 20.0);
        if !s.paper_trail_dist_pct.is_finite() { s.paper_trail_dist_pct = 0.8; }
        s.paper_trail_dist_pct = s.paper_trail_dist_pct.clamp(0.1, 5.0);
        s
    }
}

pub const MAX_CLOSED_TRADES_MEMORY: usize = 2_000;
const DESKTOP_STATS_ROWS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperDiagnostics {
    pub scan_ts: i64,
    pub candidates: usize,
    pub opened: usize,
    pub pending_v4: usize,
    pub regime: String,
    pub first_reasons: std::collections::BTreeMap<String, usize>,
    pub example: Option<(String, String)>,
}

impl PaperDiagnostics {
    pub(crate) fn count(&mut self, reason: &str) {
        *self.first_reasons.entry(reason.to_owned()).or_default() += 1;
    }
}

fn trading_day(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .unwrap_or_else(chrono::Utc::now)
        .with_timezone(&chrono::FixedOffset::east_opt(3 * 3_600).expect("UTC+3"))
        .format("%Y-%m-%d")
        .to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperSummaryDto {
    pub enabled: bool,
    pub initial_capital_try: f64,
    pub cash_try: f64,
    pub open_value_try: f64,
    pub total_equity_try: f64,
    pub total_pnl_try: f64,
    pub total_pnl_pct: f64,
    pub daily_pnl_pct: f64,
    pub wins: usize,
    pub losses: usize,
    pub win_rate_pct: f64,
    pub profit_factor: f64,
    #[serde(default)]
    pub realized_pnl_try: f64,
    #[serde(default)]
    pub unrealized_pnl_try: f64,
    #[serde(default)]
    pub statistics_count: usize,
    #[serde(default)]
    pub diagnostics: Option<PaperDiagnostics>,
    #[serde(default)]
    pub shadow: crate::paper_shadow::ShadowSummary,
    pub open_positions: Vec<OpenOppPosition>,
    pub closed_trades: Vec<ClosedOppTrade>,
    #[serde(default)]
    pub closed_total: usize,
    pub alloc_pct: f64,
    pub entry_cfg: EntryGateConfig,
}

#[derive(Clone)]
pub struct PaperPortfolio {
    pub generation: u64,
    pub(crate) diagnostics: Option<PaperDiagnostics>,
    pub(crate) shadow: crate::paper_shadow::ShadowBook,
    pub(crate) load_failed: bool,
    pub enabled: bool,
    pub initial_capital_try: f64,
    pub cash_try: f64,
    pub day_str: String,
    pub day_start_equity_try: f64,
    pub next_id: i64,
    pub open_positions: Vec<OpenOppPosition>,
    pub closed_trades: Vec<ClosedOppTrade>,
    pub closed_total: usize,
    pub cooldowns: HashMap<String, i64>,
    pub alloc_pct: f64,
    pub entry_cfg: EntryGateConfig,
}

impl Default for PaperPortfolio {
    fn default() -> Self {
        Self {
            generation: 0,
            diagnostics: None,
            shadow: Default::default(),
            alloc_pct: 50.,
            load_failed: false,
            enabled: true,
            initial_capital_try: INITIAL_CAPITAL_TRY,
            cash_try: INITIAL_CAPITAL_TRY,
            day_str: trading_day(chrono::Utc::now().timestamp()),
            day_start_equity_try: INITIAL_CAPITAL_TRY,
            next_id: 1,
            open_positions: Vec::new(),
            closed_trades: Vec::new(),
            closed_total: 0,
            cooldowns: HashMap::new(),
            entry_cfg: EntryGateConfig::v4(),
        }
    }
}

impl PaperPortfolio {
    pub async fn load_from_db(pool: Option<&PgPool>) -> Self {
        let Some(p) = pool else {
            return Self::default();
        };
        Self::read_snapshot(p).await.unwrap_or_else(|e| {
            tracing::error!("Paper portföy okunamadı, kayıtlar korunuyor: {e}");
            Self { load_failed: true, enabled: false, ..Self::default() }
        })
    }

    async fn read_snapshot(p: &PgPool) -> Result<Self, sqlx::Error> {
        let mut tx = p.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx).await?;
        let state_row = sqlx::query_as::<_, (bool, f64, f64, String, f64, i64, serde_json::Value, f64, Option<sqlx::types::Json<EntryGateConfig>>, sqlx::types::Json<crate::paper_shadow::ShadowBook>)>(
            "SELECT enabled, initial_capital_try, cash_try, day_str, day_start_equity_try, next_pos_id, cooldowns, alloc_pct, entry_cfg, shadow FROM paper_portfolio_state WHERE id = 1",
        )
        .fetch_optional(&mut *tx).await?;

        let mut pf = Self::default();
        if let Some((en, init_cap, cash, day_str, day_eq, next_id, cds, pct, cfg, shadow)) = state_row {
            pf.shadow = shadow.0;
            pf.alloc_pct = pct;
            if let Some(c) = cfg { pf.entry_cfg = c.sanitized(); }
            pf.enabled = en;
            pf.initial_capital_try = init_cap;
            pf.cash_try = cash;
            pf.day_str = day_str;
            pf.day_start_equity_try = day_eq;
            pf.next_id = next_id;
            pf.cooldowns = serde_json::from_value(cds).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
        }

        pf.open_positions = sqlx::query_as::<_, OpenOppPosition>(
            "SELECT id, symbol, entry_ts, entry_wall, entry_price, live_price, peak_price, peak_ts, qty, invested_try, entry_fee_try, initial_equity_pct, entry_score, entry_tier, short_liq_usdt, hard_stop_pct, partial_tp_done, be_floor_price, entry_reason, size_reason, last_exit_score, last_exit_label, hold_ts FROM paper_open_positions ORDER BY entry_ts ASC",
        )
        .fetch_all(&mut *tx).await?;

        let closed_count_db: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM paper_closed_trades")
            .fetch_one(&mut *tx)
            .await?;

        let rows = sqlx::query_as::<_, (
            i64, String, String, String, i64, f64, f64, f64, f64, f64, i64, bool, String, String, String, f64
        )>(
            "SELECT pos_id, symbol, entry_wall, exit_wall, exit_ts, entry_price, exit_price, qty_try, net_pnl_try, net_pnl_pct, hold_sec, is_partial, entry_reason, size_reason, exit_reason, exit_score FROM paper_closed_trades ORDER BY seq DESC LIMIT $1",
        )
        .bind(MAX_CLOSED_TRADES_MEMORY as i64)
        .fetch_all(&mut *tx).await?;
        pf.closed_trades = rows
                .into_iter()
                .map(|r| ClosedOppTrade {
                    id: r.0,
                    symbol: r.1,
                    entry_wall: r.2,
                    exit_wall: r.3,
                    exit_ts: r.4,
                    entry_price: r.5,
                    exit_price: r.6,
                    qty_try: r.7,
                    net_pnl_try: r.8,
                    net_pnl_pct: r.9,
                    hold_sec: r.10,
                    is_partial: r.11,
                    entry_reason: r.12,
                    size_reason: r.13,
                    exit_reason: r.14,
                    exit_score: r.15,
                })
                .collect();
        pf.closed_total = (closed_count_db.max(0) as usize).max(pf.closed_trades.len());
        tx.commit().await?;
        Ok(pf)
    }

    /// Publish the candidate only after all portfolio rows have committed.
    pub async fn commit_candidate(
        &mut self, pool: Option<&PgPool>, next: Self, closed: &[ClosedOppTrade], reset: bool,
    ) -> Result<(), sqlx::Error> {
        if self.load_failed {
            return Err(sqlx::Error::Protocol("Portföy henüz yüklenmedi.".into()));
        }
        if let Some(pool) = pool {
            next.persist(pool, closed, reset).await?;
        }
        *self = next;
        Ok(())
    }

    async fn persist(
        &self, pool: &PgPool, closed: &[ClosedOppTrade], reset: bool,
    ) -> Result<(), sqlx::Error> {
        let mut tx = pool.begin().await?;
        if reset {
            sqlx::query("DELETE FROM paper_closed_trades").execute(&mut *tx).await?;
        }
        let cds = serde_json::to_value(&self.cooldowns).unwrap_or_else(|_| serde_json::json!({}));
        sqlx::query(
            "INSERT INTO paper_portfolio_state (id, enabled, initial_capital_try, cash_try, day_str, day_start_equity_try, next_pos_id, cooldowns, alloc_pct, entry_cfg, shadow, updated_at)
             VALUES (1, $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW())
             ON CONFLICT (id) DO UPDATE SET
               enabled = EXCLUDED.enabled,
               initial_capital_try = EXCLUDED.initial_capital_try,
               cash_try = EXCLUDED.cash_try,
               day_str = EXCLUDED.day_str,
               day_start_equity_try = EXCLUDED.day_start_equity_try,
               next_pos_id = EXCLUDED.next_pos_id,
               cooldowns = EXCLUDED.cooldowns,
               alloc_pct = EXCLUDED.alloc_pct, entry_cfg = EXCLUDED.entry_cfg, shadow = EXCLUDED.shadow,
               updated_at = NOW()",
        )
        .bind(self.enabled)
        .bind(self.initial_capital_try)
        .bind(self.cash_try)
        .bind(&self.day_str)
        .bind(self.day_start_equity_try)
        .bind(self.next_id)
        .bind(cds)
        .bind(self.alloc_pct)
        .bind(sqlx::types::Json(&self.entry_cfg))
        .bind(sqlx::types::Json(&self.shadow))
        .execute(&mut *tx)
        .await?;

        sqlx::query("DELETE FROM paper_open_positions").execute(&mut *tx).await?;
        for pos in &self.open_positions {
            sqlx::query(
                "INSERT INTO paper_open_positions (id, symbol, entry_ts, entry_wall, entry_price, live_price, peak_price, peak_ts, qty, invested_try, entry_fee_try, initial_equity_pct, entry_score, entry_tier, short_liq_usdt, hard_stop_pct, partial_tp_done, be_floor_price, entry_reason, size_reason, last_exit_score, last_exit_label, hold_ts)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23)",
            )
            .bind(pos.id)
            .bind(&pos.symbol)
            .bind(pos.entry_ts)
            .bind(&pos.entry_wall)
            .bind(pos.entry_price)
            .bind(pos.live_price)
            .bind(pos.peak_price)
            .bind(pos.peak_ts)
            .bind(pos.qty)
            .bind(pos.invested_try)
            .bind(pos.entry_fee_try)
            .bind(pos.initial_equity_pct)
            .bind(pos.entry_score)
            .bind(&pos.entry_tier)
            .bind(pos.short_liq_usdt)
            .bind(pos.hard_stop_pct)
            .bind(pos.partial_tp_done)
            .bind(pos.be_floor_price)
            .bind(&pos.entry_reason)
            .bind(&pos.size_reason)
            .bind(pos.last_exit_score)
            .bind(&pos.last_exit_label)
            .bind(pos.hold_ts)
            .execute(&mut *tx)
            .await?;
        }
        for t in closed {
            sqlx::query(
                "INSERT INTO paper_closed_trades (pos_id, symbol, entry_wall, exit_wall, exit_ts, entry_price, exit_price, qty_try, net_pnl_try, net_pnl_pct, hold_sec, is_partial, entry_reason, size_reason, exit_reason, exit_score)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)",
            )
            .bind(t.id)
            .bind(&t.symbol)
            .bind(&t.entry_wall)
            .bind(&t.exit_wall)
            .bind(t.exit_ts)
            .bind(t.entry_price)
            .bind(t.exit_price)
            .bind(t.qty_try)
            .bind(t.net_pnl_try)
            .bind(t.net_pnl_pct)
            .bind(t.hold_sec)
            .bind(t.is_partial)
            .bind(&t.entry_reason)
            .bind(&t.size_reason)
            .bind(&t.exit_reason)
            .bind(t.exit_score)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    pub fn total_equity(&self) -> f64 {
        let open_val: f64 = self
            .open_positions
            .iter()
            .map(|p| p.qty * p.live_price * (1.0 - COMMISSION_RATE))
            .sum();
        self.cash_try + open_val
    }

    pub fn daily_pnl_pct(&self) -> f64 {
        if self.day_start_equity_try <= 0.0 {
            return 0.0;
        }
        (self.total_equity() - self.day_start_equity_try) / self.day_start_equity_try * 100.0
    }

    pub fn summary(&self) -> PaperSummaryDto {
        let open_value_try: f64 = self
            .open_positions
            .iter()
            .map(|p| p.qty * p.live_price * (1.0 - COMMISSION_RATE))
            .sum();
        let total_equity_try = self.cash_try + open_value_try;
        let total_pnl_try = total_equity_try - self.initial_capital_try;
        let total_pnl_pct = if self.initial_capital_try > 0.0 {
            total_pnl_try / self.initial_capital_try * 100.0
        } else {
            0.0
        };
        // Match the desktop cards, which count each executed sale in the most recent 200.
        let results = &self.closed_trades[..self.closed_trades.len().min(DESKTOP_STATS_ROWS)];
        let wins = results.iter().filter(|t| t.net_pnl_try > 0.).count();
        let losses = results.len() - wins;
        let win_rate_pct = wins as f64 / results.len().max(1) as f64 * 100.;
        let gw: f64 = results.iter().map(|t| t.net_pnl_try.max(0.)).sum();
        let gl: f64 = results.iter().map(|t| (-t.net_pnl_try).max(0.)).sum();
        let unrealized_pnl_try =
            open_value_try - self.open_positions.iter().map(|p| p.invested_try).sum::<f64>();
        let profit_factor = if gl > 1e-6 {
            gw / gl
        } else if gw > 0.0 {
            99.0
        } else {
            0.0
        };
        PaperSummaryDto {
            enabled: self.enabled,
            initial_capital_try: self.initial_capital_try,
            cash_try: self.cash_try,
            open_value_try,
            total_equity_try,
            total_pnl_try,
            total_pnl_pct,
            daily_pnl_pct: self.daily_pnl_pct(),
            wins,
            losses,
            win_rate_pct,
            profit_factor,
            realized_pnl_try: results.iter().map(|trade| trade.net_pnl_try).sum(),
            unrealized_pnl_try,
            statistics_count: results.len(),
            diagnostics: self.diagnostics.clone(),
            shadow: self.shadow.summary(),
            open_positions: self.open_positions.clone(),
            closed_trades: self.closed_trades.clone(),
            closed_total: self.closed_total.max(self.closed_trades.len()),
            alloc_pct: self.alloc_pct,
            entry_cfg: self.entry_cfg.clone(),
        }
    }

    pub(crate) fn roll_day(&mut self, ts: i64) -> bool {
        let today = trading_day(ts);
        if self.day_str == today {
            return false;
        }
        self.day_str = today;
        self.day_start_equity_try = self.total_equity();
        true
    }

    pub fn tick(&mut self, opp_rows: &[OpportunityRow], now_sec: i64, wall: &str) -> Vec<ClosedOppTrade> {
        self.tick_in_regime(opp_rows, now_sec, wall, infer_market_regime(opp_rows).0)
    }

    pub fn tick_in_regime(
        &mut self, opp_rows: &[OpportunityRow], now_sec: i64, wall: &str, regime: MarketRegime,
    ) -> Vec<ClosedOppTrade> {
        let mut newly_closed = Vec::new();
        self.roll_day(now_sec);
        let _ = regime;

        let row_map: HashMap<String, &OpportunityRow> = opp_rows
            .iter()
            .map(|r| (r.symbol.to_uppercase(), r))
            .collect();

        // 1) Açık pozisyonları güncelle ve çıkış kararlarını uygula
        let (be_trigger, be_floor_mult, trail_trigger, trail_dist) = (
            self.entry_cfg.paper_be_trigger_pct,
            self.entry_cfg.paper_be_floor_mult,
            self.entry_cfg.paper_trail_trigger_pct,
            self.entry_cfg.paper_trail_dist_pct,
        );
        let mut actions: Vec<(usize, ExitDecision)> = Vec::new();
        for (idx, pos) in self.open_positions.iter_mut().enumerate() {
            if is_v4_managed(&pos.entry_reason) { continue; }
            let row = row_map.get(&pos.symbol.to_uppercase()).copied();
            if let Some(r) = row {
                if r.last_price > 0.0 && r.last_price.is_finite() {
                    pos.live_price = r.last_price;
                }
            }
            if pos.live_price > pos.peak_price {
                pos.peak_price = pos.live_price;
                pos.peak_ts = now_sec;
            }
            let gross_pnl_pct = if pos.entry_price > 0.0 {
                (pos.live_price - pos.entry_price) / pos.entry_price * 100.0
            } else {
                0.0
            };
            let peak_pnl_pct = if pos.entry_price > 0.0 {
                (pos.peak_price - pos.entry_price) / pos.entry_price * 100.0
            } else {
                0.0
            };
            let spread = row
                .and_then(|r| r.spread_pct)
                .unwrap_or(0.12)
                .clamp(0.0, 1.0);
            pos.last_exit_score = 0.0;
            pos.last_exit_label = format!("net {:+.2}%", gross_pnl_pct - 0.20);
            // Breakeven (BE): tepe kar esigi gecince taban girisin hemen ustune cekilir.
            if pos.be_floor_price <= 0.0 && peak_pnl_pct >= be_trigger {
                pos.be_floor_price = pos.entry_price * be_floor_mult;
            }
            if gross_pnl_pct <= -pos.hard_stop_pct {
                actions.push((
                    idx,
                    ExitDecision::Full(
                        format!("Sert Stop (-{:.2}%)", pos.hard_stop_pct),
                        0.0,
                        spread,
                    ),
                ));
            } else if pos.be_floor_price > 0.0 && pos.live_price <= pos.be_floor_price {
                actions.push((
                    idx,
                    ExitDecision::Full("Başabaş Kâr Kilidi".to_string(), 0.0, spread),
                ));
            } else if peak_pnl_pct >= trail_trigger
                && peak_pnl_pct - gross_pnl_pct >= trail_dist
            {
                actions.push((
                    idx,
                    ExitDecision::Full("İz süren stop".to_string(), 0.0, spread),
                ));
            }
        }

        actions.sort_by(|a, b| b.0.cmp(&a.0));
        for (idx, dec) in actions {
            match dec {
                ExitDecision::Full(reason, sc, spread) => {
                    if let Some(t) = self.close_position_idx(idx, now_sec, wall, &reason, sc, spread) {
                        newly_closed.push(t);
                    }
                }
                ExitDecision::PartialHalf(reason, sc, spread) => {
                    if let Some(t) = self.partial_close_half_with_floor_idx(
                        idx,
                        now_sec,
                        wall,
                        &reason,
                        sc,
                        spread,
                        0.5,
                    ) {
                        newly_closed.push(t);
                    }
                }
            }
        }

        // 2) Yeni fırsat girişleri
        self.cooldowns
            .retain(|_, ts| now_sec.saturating_sub(*ts) < SYMBOL_COOLDOWN_SEC);

        newly_closed
    }

    pub fn try_open_from_row(&mut self, row: &OpportunityRow, now_sec: i64, wall: &str) -> bool {
        self.try_open_from_row_in_regime(
            row,
            now_sec,
            wall,
            MarketRegime::Calm,
            MarketRegime::Calm.sizing_mult(),
        )
    }

    pub fn try_open_from_row_in_regime(
        &mut self,
        row: &OpportunityRow,
        now_sec: i64,
        wall: &str,
        regime: MarketRegime,
        regime_mult: f64,
    ) -> bool {
        if !qualifies_for_entry_in_regime(row, &self.entry_cfg, regime) {
            return false;
        }
        let norm = row.symbol.to_uppercase();
        if crate::scanner::is_symbol_banned(&norm) {
            return false;
        }
        let is_exempt = crate::scanner::is_symbol_exempt(&norm);
        if self.open_positions.iter().any(|p| p.symbol.to_uppercase() == norm) {
            return false;
        }
        let equity = self.total_equity();
        let (alloc_try, size_reason) =
            compute_position_size_in_regime_try(equity, self.cash_try, row, regime, regime_mult);
        if alloc_try < MIN_ORDER_TRY || row.last_price <= 0.0 {
            return false;
        }
        let spread_pct = row.spread_pct.unwrap_or(0.12).clamp(0.0, 1.0);
        let fill_price = row.last_price * (1.0 + (spread_pct * 0.5) / 100.0);
        let entry_fee = alloc_try * COMMISSION_RATE;
        let qty = (alloc_try - entry_fee).max(0.0) / fill_price;
        if qty <= 0.0 || !qty.is_finite() {
            return false;
        }
        let hard_stop_pct =
            crate::scanner::exempt_sl_pct((1.6 * row.atr14_pct.max(0.4)).clamp(1.4, 1.9), is_exempt);
        let entry_reason = format!(
            "{} · Skor {:.0} · ML15 {:+.2}% · Liq ${:.0}",
            row.tier, row.final_score, row.pred_15m_pct, row.short_liq_usdt
        );
        let id = self.next_id;
        self.next_id += 1;
        self.cash_try = (self.cash_try - alloc_try).max(0.0);
        self.cooldowns.insert(norm, now_sec);
        self.open_positions.push(OpenOppPosition {
            id,
            symbol: row.symbol.clone(),
            entry_ts: now_sec,
            entry_wall: wall.to_string(),
            entry_price: fill_price,
            live_price: row.last_price,
            peak_price: row.last_price.max(fill_price),
            peak_ts: now_sec,
            qty,
            invested_try: alloc_try,
            entry_fee_try: entry_fee,
            initial_equity_pct: if equity > 0.0 { alloc_try / equity * 100.0 } else { 0.0 },
            entry_score: row.final_score,
            entry_tier: row.tier.clone(),
            short_liq_usdt: row.short_liq_usdt,
            hard_stop_pct,
            partial_tp_done: false,
            be_floor_price: 0.0,
            entry_reason,
            size_reason,
            last_exit_score: 0.0,
            last_exit_label: "● TUT".to_string(),
            hold_ts: None,
        });
        true
    }

    pub fn partial_close_half_idx(
        &mut self,
        idx: usize,
        now_sec: i64,
        wall: &str,
        reason: &str,
        exit_score: f64,
        spread_pct: f64,
    ) -> Option<ClosedOppTrade> {
        self.partial_close_half_with_floor_idx(idx, now_sec, wall, reason, exit_score, spread_pct, 1.0060)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn partial_close_half_with_floor_idx(
        &mut self,
        idx: usize,
        now_sec: i64,
        wall: &str,
        reason: &str,
        exit_score: f64,
        spread_pct: f64,
        be_floor_mult: f64,
    ) -> Option<ClosedOppTrade> {
        let pos = self.open_positions.get_mut(idx)?;
        if pos.partial_tp_done || pos.qty <= 0.0 {
            return None;
        }
        let sell_qty = pos.qty * 0.5;
        let half_inv = pos.invested_try * 0.5;
        let fill_px = pos.live_price * (1.0 - (spread_pct.clamp(0.0, 1.0) * 0.5) / 100.0);
        let gross = sell_qty * fill_px;
        let net_proceeds = (gross * (1.0 - COMMISSION_RATE)).max(0.0);
        let net_pnl_try = net_proceeds - half_inv;
        let net_pnl_pct = if half_inv > 0.0 { net_pnl_try / half_inv * 100.0 } else { 0.0 };

        pos.qty -= sell_qty;
        pos.invested_try -= half_inv;
        pos.entry_fee_try *= 0.5;
        pos.partial_tp_done = true;
        let mult = if be_floor_mult.is_finite() && be_floor_mult > 1.0 {
            be_floor_mult
        } else {
            1.0060
        };
        pos.be_floor_price = pos.entry_price * mult; // rejim uyumlu komisyon + slipaj koruma tabanı
        self.cash_try += net_proceeds;

        let t = ClosedOppTrade {
            id: pos.id,
            symbol: pos.symbol.clone(),
            entry_wall: pos.entry_wall.clone(),
            exit_wall: wall.to_string(),
            exit_ts: now_sec,
            entry_price: pos.entry_price,
            exit_price: fill_px,
            qty_try: half_inv,
            net_pnl_try,
            net_pnl_pct,
            hold_sec: now_sec.saturating_sub(pos.entry_ts),
            is_partial: true,
            entry_reason: pos.entry_reason.clone(),
            size_reason: pos.size_reason.clone(),
            exit_reason: reason.to_string(),
            exit_score,
        };
        self.closed_trades.insert(0, t.clone());
        self.closed_trades.truncate(MAX_CLOSED_TRADES_MEMORY);
        self.closed_total = self.closed_total.saturating_add(1).max(self.closed_trades.len());
        Some(t)
    }

    pub fn close_position_idx(
        &mut self,
        idx: usize,
        now_sec: i64,
        wall: &str,
        reason: &str,
        exit_score: f64,
        spread_pct: f64,
    ) -> Option<ClosedOppTrade> {
        if idx >= self.open_positions.len() {
            return None;
        }
        let pos = self.open_positions.remove(idx);
        let fill_px = pos.live_price * (1.0 - (spread_pct.clamp(0.0, 1.0) * 0.5) / 100.0);
        let gross = pos.qty * fill_px;
        let net_proceeds = (gross * (1.0 - COMMISSION_RATE)).max(0.0);
        let net_pnl_try = net_proceeds - pos.invested_try;
        let net_pnl_pct = if pos.invested_try > 0.0 {
            net_pnl_try / pos.invested_try * 100.0
        } else {
            0.0
        };
        self.cash_try += net_proceeds;
        let norm = pos.symbol.to_uppercase();
        let cd_ts = if is_v4_managed(&pos.entry_reason) {
            let total = net_pnl_try + self.closed_trades.iter().filter(|t| t.id == pos.id && t.is_partial)
                .map(|t| t.net_pnl_try).sum::<f64>();
            now_sec - SYMBOL_COOLDOWN_SEC + if total < 0. { 600 } else { 300 }
        } else if net_pnl_try < 0.0 {
            now_sec + SYMBOL_COOLDOWN_SEC
        } else {
            now_sec
        };
        self.cooldowns.insert(norm, cd_ts);

        let t = ClosedOppTrade {
            id: pos.id,
            symbol: pos.symbol,
            entry_wall: pos.entry_wall,
            exit_wall: wall.to_string(),
            exit_ts: now_sec,
            entry_price: pos.entry_price,
            exit_price: fill_px,
            qty_try: pos.invested_try,
            net_pnl_try,
            net_pnl_pct,
            hold_sec: now_sec.saturating_sub(pos.entry_ts),
            is_partial: false,
            entry_reason: pos.entry_reason,
            size_reason: pos.size_reason,
            exit_reason: reason.to_string(),
            exit_score,
        };
        self.closed_trades.insert(0, t.clone());
        self.closed_trades.truncate(MAX_CLOSED_TRADES_MEMORY);
        self.closed_total = self.closed_total.saturating_add(1).max(self.closed_trades.len());
        Some(t)
    }

    pub fn reset_10k(&mut self) {
        *self = Self { enabled: self.enabled, generation: self.generation.wrapping_add(1),
            entry_cfg: self.entry_cfg.clone(), alloc_pct: self.alloc_pct, ..Self::default() };
    }
}

enum ExitDecision {
    Full(String, f64, f64),
    PartialHalf(String, f64, f64),
}

pub fn qualifies_for_entry(row: &OpportunityRow) -> bool {
    qualifies_for_entry_with(row, &EntryGateConfig::default())
}

pub fn qualifies_for_entry_in_regime(
    row: &OpportunityRow,
    raw_cfg: &EntryGateConfig,
    regime: MarketRegime,
) -> bool {
    let cfg = raw_cfg.sanitized();
    if regime == MarketRegime::Panic && row.final_score < cfg.min_score + 8.0 {
        return false;
    }
    qualifies_for_entry_with(row, &cfg)
}

pub fn qualifies_for_entry_with(row: &OpportunityRow, raw_cfg: &EntryGateConfig) -> bool {
    let cfg = raw_cfg.sanitized();
    if !row.v6_allow
        || row.stop_risk_prob > cfg.max_stop_risk
        || row.spread_pct.unwrap_or(0.15) > cfg.max_spread_pct
        || row.last_price < 0.02
    {
        return false;
    }
    if cfg.min_rise15_prob > 0.0 && row.pred_rise15 < cfg.min_rise15_prob {
        return false;
    }
    let dir_ok = !cfg.require_up_gt_dn || row.pred_15m_up > row.pred_15m_dn;
    let c1 = row.chg_1m.unwrap_or(0.0);
    let c5 = row.chg_5m.unwrap_or(0.0);
    let is_elite = row.tier == "ELİT"
        && row.final_score >= cfg.min_score
        && row.pred_15m_pct >= cfg.min_ml15_pct
        && dir_ok
        && (row.short_liq_usdt >= 250.0
            || (c5 >= 0.50 && c1 > 0.0 && row.pred_15m_fast >= 0.10));
    let is_liq_catalyst = row.short_liq_usdt >= 2_500.0
        && row.final_score >= cfg.min_score
        && c5 >= 0.20
        && row.pred_15m_pct >= (cfg.min_ml15_pct - 0.05)
        && (!cfg.require_up_gt_dn || (row.pred_15m_up + 0.04) >= row.pred_15m_dn);
    let is_fast_clean = row.tier == "HIZLI"
        && row.final_score >= cfg.min_score
        && row.stop_risk_prob <= cfg.max_stop_risk_fast
        && c5 >= 0.60
        && c1 >= 0.20
        && row.pred_15m_pct >= cfg.min_ml15_pct
        && dir_ok;
    let is_rise15_ml = row.pred_rise15 >= 0.55
        && row.final_score >= cfg.min_score
        && row.stop_risk_prob <= cfg.max_stop_risk_fast
        && row.pred_15m_pct >= cfg.min_ml15_pct
        && dir_ok
        && c1 > 0.0;
    is_elite || is_liq_catalyst || is_fast_clean || is_rise15_ml
}

pub fn compute_position_size_try(
    equity_try: f64,
    free_cash_try: f64,
    row: &OpportunityRow,
) -> (f64, String) {
    if equity_try <= 0.0 || free_cash_try < MIN_ORDER_TRY {
        return (0.0, "Yetersiz nakit".to_string());
    }
    let mut mult = 1.0_f64;
    let mut tags: Vec<&str> = Vec::new();
    if row.short_liq_usdt >= 6_000.0 {
        mult *= 0.75;
        tags.push("ClimaxLiq(-%25)");
    } else if row.tier == "ELİT" && row.short_liq_usdt >= 1_000.0 && row.pred_15m_fast >= 0.50 {
        mult *= 1.35;
        tags.push("Elit+Liq+ML(1.35x)");
    } else if row.tier == "ELİT" && row.short_liq_usdt >= 400.0 {
        mult *= 1.25;
        tags.push("Elit+Liq(1.25x)");
    } else if row.tier != "ELİT" && row.short_liq_usdt < 2_500.0 {
        mult *= 0.75;
        tags.push("HızlıTemiz(0.75x)");
    } else if row.short_liq_usdt < 250.0 {
        mult *= 0.70;
        tags.push("LiqYok(-%30)");
    } else {
        tags.push("Baz(%25)");
    }
    if row.stop_risk_prob > 0.18 {
        mult *= 0.75;
        tags.push("StopRisk(-%25)");
    }
    if row.atr14_pct > 1.8 {
        mult *= 0.75;
        tags.push("YüksekATR(-%25)");
    }
    if row.spread_pct.unwrap_or(0.10) > 0.25 {
        mult *= 0.80;
        tags.push("GenişSpread(-%20)");
    }
    let mut target = (equity_try * 0.25 * mult).clamp(equity_try * 0.15, equity_try * 0.45);
    if row.quote_vol_try < 15_000_000.0 {
        target = target.min(equity_try * 0.20);
        tags.push("SığHacim(max%20)");
    }
    let alloc = target.min(free_cash_try);
    if alloc < MIN_ORDER_TRY {
        return (0.0, "Minimum 250 TL altı".to_string());
    }
    (alloc, tags.join(" · "))
}

/// Regime-aware sizing bounded by `compute_position_size_try`
/// (scaled by `regime_mult`) and `MIN_ORDER_TRY`.
pub fn compute_position_size_in_regime_try(
    equity_try: f64,
    free_cash_try: f64,
    row: &OpportunityRow,
    regime: MarketRegime,
    regime_mult: f64,
) -> (f64, String) {
    let (base_cap_try, base_reason) = compute_position_size_try(equity_try, free_cash_try, row);
    if base_cap_try < MIN_ORDER_TRY {
        return (0.0, base_reason);
    }
    let reg_mult = if regime_mult.is_finite() && regime_mult > 0.0 {
        regime_mult.clamp(0.10, 1.25)
    } else {
        regime.sizing_mult()
    };
    let max_try = (base_cap_try * reg_mult).min(free_cash_try);
    if max_try < MIN_ORDER_TRY {
        return (0.0, format!("Rejim {} min 250 TL altı", regime.label_tr()));
    }
    let reason = format!(
        "{} · {}({:.2}x)",
        base_reason,
        regime.label_tr(),
        reg_mult
    );
    (max_try.min(free_cash_try), reason)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample_row(tier: &str, score: f64, liq: f64) -> OpportunityRow {
        OpportunityRow {
            symbol: "HOMETRY".into(),
            base: "HOME".into(),
            last_price: 0.45,
            chg_1m: Some(0.4),
            chg_5m: Some(1.1),
            ch24: 6.2,
            final_score: score,
            tier: tier.into(),
            short_liq_usdt: liq,
            short_liq_count: if liq > 0.0 { 2 } else { 0 },
            spread_pct: Some(0.12),
            quote_vol_try: 60_000_000.0,
            atr14_pct: 1.0,
            stop_risk_prob: 0.10,
            v6_allow: true,
            eta_label: "5-15 dk".into(),
            pred_15m_pct: 0.45,
            pred_15m_price: 0.452,
            pred_15m_up: 0.56,
            pred_15m_dn: 0.18,
            pred_15m_fast: 0.54,
            pred_15m_rev: 0.18,
            pred_rise15: 0.54,
            dna_hit1_rate: 0.35,
            dna_samples: 120,
            chg_3m: None,
            candle_ts: None,
            ml30_score: None,
        }
    }

    #[sqlx::test]
    #[ignore = "requires a disposable PostgreSQL instance with CREATE DATABASE"]
    async fn paper_rollback_after_delete(pool: PgPool) {
        let mut pf = PaperPortfolio::default();
        let mut next = pf.clone();
        assert!(next.try_open_from_row(&sample_row("ELİT", 64.0, 1500.0), 10_000, "10:00:00"));
        pf.commit_candidate(Some(&pool), next, &[], false).await.unwrap();
        let before = pf.cash_try;
        let mut broken = pf.clone();
        broken.cash_try = 1.0;
        // Duplicated primary key fails after DELETE and the first INSERT.
        broken.open_positions.push(broken.open_positions[0].clone());
        assert!(pf.commit_candidate(Some(&pool), broken, &[], false).await.is_err());
        let restored = PaperPortfolio::load_from_db(Some(&pool)).await;
        for state in [&pf, &restored] {
            assert_eq!(state.cash_try, before);
            assert_eq!(state.open_positions.len(), 1);
        }
        let mut next = pf.clone();
        let closed = next.close_position_idx(0, 10_300, "10:05:00", "Test", 70.0, 0.10).unwrap();
        pf.commit_candidate(Some(&pool), next, &[closed], false).await.unwrap();
        let restored = PaperPortfolio::load_from_db(Some(&pool)).await;
        assert_eq!(restored.closed_trades.len(), 1);
        assert!(restored.open_positions.is_empty());
        pf.commit_candidate(Some(&pool), PaperPortfolio::default(), &[], true).await.unwrap();
        assert!(PaperPortfolio::load_from_db(Some(&pool)).await.closed_trades.is_empty());
        sqlx::query("ALTER TABLE paper_open_positions RENAME TO unavailable").execute(&pool).await.unwrap();
        let mut offline = PaperPortfolio::load_from_db(Some(&pool)).await;
        assert!(offline.load_failed && !offline.enabled);
        assert!(offline.commit_candidate(Some(&pool), pf, &[], true).await.is_err());
    }

    #[test]
    fn rise15_floor_and_ml_path_block_or_allow_entries() {
        let row = sample_row("ELİT", 64.0, 2_500.0);
        // Varsayılan: kapı kapalı (0.0) → davranış değişmez.
        assert!(qualifies_for_entry(&row));
        let strict = EntryGateConfig {
            min_rise15_prob: 0.45,
            ..EntryGateConfig::default()
        };
        assert!(qualifies_for_entry_with(&row, &strict));
        let mut weak = row.clone();
        weak.pred_rise15 = 0.30;
        assert!(!qualifies_for_entry_with(&weak, &strict));

        // Yeni giriş yolu: yüksek rise15, katalizör olmadan da girişe izin verir.
        let mut ml_row = sample_row("HIZLI", 64.0, 0.0);
        ml_row.chg_5m = Some(0.10);
        ml_row.chg_1m = Some(0.40);
        ml_row.pred_rise15 = 0.60;
        assert!(qualifies_for_entry(&ml_row));
        ml_row.pred_rise15 = 0.50;
        assert!(!qualifies_for_entry(&ml_row));

        assert_eq!(
            EntryGateConfig {
                min_rise15_prob: 9.0,
                ..EntryGateConfig::default()
            }
            .sanitized()
            .min_rise15_prob,
            1.0
        );
        assert_eq!(
            EntryGateConfig {
                min_rise15_prob: f64::NAN,
                ..EntryGateConfig::default()
            }
            .sanitized()
            .min_rise15_prob,
            0.0
        );
    }

    #[test]
    fn paper_entry_and_lifecycle_work() {
        let mut pf = PaperPortfolio::default();
        let mut neg = sample_row("ELİT", 64.0, 1000.0);
        neg.pred_15m_pct = -0.05;
        assert!(!qualifies_for_entry(&neg));

        let mut climax = sample_row("ELİT", 64.0, 8_500.0);
        climax.chg_1m = Some(0.45);
        assert!(qualifies_for_entry(&climax));

        let mut high_sr = sample_row("ELİT", 64.0, 1_500.0);
        high_sr.stop_risk_prob = 0.19;
        assert!(!qualifies_for_entry(&high_sr));

        let score_38 = sample_row("ELİT", 38.0, 1_500.0);
        assert!(qualifies_for_entry(&score_38));
        let score_37 = sample_row("ELİT", 37.9, 1_500.0);
        assert!(!qualifies_for_entry(&score_37));

        let custom = EntryGateConfig {
            min_score: 30.0,
            max_stop_risk: 0.25,
            ..EntryGateConfig::default()
        };
        let mut relaxed = sample_row("ELİT", 32.0, 1_500.0);
        relaxed.stop_risk_prob = 0.22;
        assert!(!qualifies_for_entry(&relaxed));
        assert!(qualifies_for_entry_with(&relaxed, &custom));

        let ok = sample_row("ELİT", 64.0, 1500.0);
        assert!(pf.try_open_from_row(&ok, 10_000, "10:00:00"));
        assert_eq!(pf.open_positions.len(), 1);
        pf.open_positions[0].live_price = 0.47;
        let closed = pf.close_position_idx(0, 10_300, "10:05:00", "Test", 70.0, 0.10);
        assert!(closed.unwrap().net_pnl_try > 0.0);
    }

    #[test]
    fn edge_cost_gate_no_longer_blocks_low_edge() {
        let mut low_edge = sample_row("ELİT", 64.0, 1_500.0);
        low_edge.spread_pct = Some(0.20);
        low_edge.pred_15m_pct = 0.10;
        low_edge.pred_15m_fast = 0.20;
        low_edge.pred_15m_up = 0.55;
        assert!(qualifies_for_entry(&low_edge));

        let strict = EntryGateConfig {
            min_edge_cost_mult: 3.0,
            ..EntryGateConfig::default()
        };
        assert!(qualifies_for_entry_with(&low_edge, &strict));

        let nan_cfg = EntryGateConfig {
            min_edge_cost_mult: f64::NAN,
            ..EntryGateConfig::default()
        }
        .sanitized();
        assert!((nan_cfg.min_edge_cost_mult - 0.85).abs() < 1e-9);
        assert_eq!(
            EntryGateConfig {
                min_edge_cost_mult: 9.0,
                ..EntryGateConfig::default()
            }
            .sanitized()
            .min_edge_cost_mult,
            3.0
        );
        assert_eq!(
            EntryGateConfig {
                min_edge_cost_mult: -1.0,
                ..EntryGateConfig::default()
            }
            .sanitized()
            .min_edge_cost_mult,
            0.0
        );
    }

    #[test]
    fn exit_rules_are_stop_and_trailing_only() {
        let entry = sample_row("ELİT", 64.0, 1_500.0);
        let mut pf = PaperPortfolio::default();
        assert!(pf.try_open_from_row(&entry, 10_000, "10:00:00"));
        pf.enabled = false;
        let entry_price = pf.open_positions[0].entry_price;
        pf.open_positions[0].hard_stop_pct = 2.0;

        // Eski erken/zaman çıkış kuralları artık kapalı.
        let mut weak = entry.clone();
        weak.last_price = entry_price * (1.0 - 0.0085);
        weak.chg_5m = Some(-0.15);
        assert!(pf.tick(&[weak.clone()], 10_950, "10:15:50").is_empty());
        assert_eq!(pf.open_positions.len(), 1);
        assert!(pf.tick(&[weak], 12_500, "10:41:40").is_empty());
        assert_eq!(pf.open_positions.len(), 1);

        // Sert stop çalışır.
        let mut stop = entry.clone();
        stop.last_price = entry_price * 0.975;
        let closed = pf.tick(&[stop], 12_600, "10:43:20");
        assert_eq!(closed.len(), 1);
        assert!(closed[0].exit_reason.starts_with("Sert Stop"));

        // Tepe +%2 üzeri ve %0.90 geri çekilmede iz süren stop çalışır.
        let mut pf2 = PaperPortfolio::default();
        assert!(pf2.try_open_from_row(&entry, 10_000, "10:00:00"));
        pf2.enabled = false;
        let entry_price = pf2.open_positions[0].entry_price;
        let mut high = entry.clone();
        high.last_price = entry_price * 1.03;
        assert!(pf2.tick(&[high], 10_100, "10:01:40").is_empty());
        let mut fade = entry.clone();
        fade.last_price = entry_price * 1.015;
        let closed = pf2.tick(&[fade], 10_130, "10:02:10");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].exit_reason, "İz süren stop");
    }

    #[test]
    fn market_regime_classification_and_panic_gate() {
        let (r_panic, c_panic, m_panic) = classify_market_regime(22.0, 3.3, 30.0, 45.0, -1.7);
        assert_eq!(r_panic, MarketRegime::Panic);
        assert!(c_panic > 0.35 && c_panic <= 0.99);
        assert_eq!(m_panic, 0.45);

        let (r_trend, c_trend, m_trend) = classify_market_regime(68.0, 1.1, 33.0, 38.0, 0.65);
        assert_eq!(r_trend, MarketRegime::Trend);
        assert!(c_trend > 0.35 && c_trend <= 0.99);
        assert_eq!(m_trend, 1.0);

        let (r_calm, c_calm, m_calm) = classify_market_regime(50.0, 0.8, 16.0, 62.0, 0.05);
        assert_eq!(r_calm, MarketRegime::Calm);
        assert!(c_calm > 0.35 && c_calm <= 0.99);
        assert_eq!(m_calm, 0.85);

        let (r_nan, _, _) =
            classify_market_regime(f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN);
        assert_eq!(r_nan, MarketRegime::Calm);

        let cfg = EntryGateConfig::default();
        let border = sample_row("ELİT", cfg.min_score + 4.0, 1_500.0);
        assert!(qualifies_for_entry_in_regime(&border, &cfg, MarketRegime::Calm));
        assert!(qualifies_for_entry_in_regime(&border, &cfg, MarketRegime::Trend));
        assert!(!qualifies_for_entry_in_regime(&border, &cfg, MarketRegime::Panic));

        let panic_ok = sample_row("ELİT", cfg.min_score + 8.0, 1_500.0);
        assert!(qualifies_for_entry_in_regime(&panic_ok, &cfg, MarketRegime::Panic));
    }

    #[test]
    fn infer_market_regime_and_exit_profiles_match_parity() {
        let mut btc_panic = sample_row("ELİT", 45.0, 0.0);
        btc_panic.symbol = "BTCTRY".into();
        btc_panic.chg_5m = Some(-1.8);
        btc_panic.atr14_pct = 3.2;
        let mut alt_panic = sample_row("HIZLI", 40.0, 0.0);
        alt_panic.chg_5m = Some(-1.1);
        alt_panic.atr14_pct = 3.0;
        let (r_p, _, m_p) = infer_market_regime(&[btc_panic, alt_panic]);
        assert_eq!(r_p, MarketRegime::Panic);
        assert_eq!(m_p, 0.45);

        let mut btc_trend = sample_row("ELİT", 65.0, 1_000.0);
        btc_trend.symbol = "BTCTRY".into();
        btc_trend.chg_5m = Some(0.8);
        btc_trend.atr14_pct = 1.0;
        let mut alt_trend = sample_row("ELİT", 68.0, 1_000.0);
        alt_trend.symbol = "ETHTRY".into();
        alt_trend.chg_5m = Some(0.9);
        alt_trend.atr14_pct = 1.1;
        let (r_t, _, m_t) = infer_market_regime(&[btc_trend, alt_trend]);
        assert_eq!(r_t, MarketRegime::Trend);
        assert_eq!(m_t, 1.0);

        let trend = regime_exit_profile(MarketRegime::Trend);
        let calm = regime_exit_profile(MarketRegime::Calm);
        let panic = regime_exit_profile(MarketRegime::Panic);
        assert!(trend.partial_tp_min_net_pct > calm.partial_tp_min_net_pct);
        assert!(calm.partial_tp_min_net_pct > panic.partial_tp_min_net_pct);
        assert!(trend.be_floor_mult > calm.be_floor_mult);
        assert!(calm.be_floor_mult > panic.be_floor_mult);
    }

    #[test]
    fn paper_regime_uses_observed_adx_and_chop() {
        let mut btc = sample_row("ELİT", 65.0, 1_000.0);
        btc.symbol = "BTCTRY".into();
        btc.chg_5m = Some(0.1);
        let mut alt = sample_row("ELİT", 68.0, 1_000.0);
        alt.chg_5m = Some(-0.1);
        let snapshots = HashMap::from([(
            btc.symbol.clone(),
            crate::scanner::TechSnapshot {
                atr14_pct: 1.,
                adx14: 48.,
                chop14: 31.,
                ..Default::default()
            },
        )]);
        let rows = [btc, alt];
        assert_eq!(infer_market_regime(&rows).0, MarketRegime::Calm);
        assert_eq!(infer_paper_market_regime(&rows, &snapshots).0, MarketRegime::Trend);
    }

    #[test]
    fn fractional_kelly_and_regime_sizing_behave_safely() {
        assert_eq!(
            fractional_kelly_size_try(10_000.0, 0.35, 1.0, 1.0, 0.1, 1.0, 250.0, 4_000.0),
            0.0
        );
        assert_eq!(
            fractional_kelly_size_try(10_000.0, f64::NAN, 1.6, 1.0, 0.1, 1.0, 250.0, 4_000.0),
            0.0
        );
        let base = fractional_kelly_size_try(10_000.0, 0.60, 1.6, 1.0, 0.10, 1.0, 250.0, 4_000.0);
        let panic =
            fractional_kelly_size_try(10_000.0, 0.60, 1.6, 1.0, 0.10, 0.45, 250.0, 4_000.0);
        let high_atr =
            fractional_kelly_size_try(10_000.0, 0.60, 1.6, 2.5, 0.10, 1.0, 250.0, 4_000.0);
        let high_unc =
            fractional_kelly_size_try(10_000.0, 0.60, 1.6, 1.0, 0.80, 1.0, 250.0, 4_000.0);
        assert!(base > panic);
        assert!(base > high_atr);
        assert!(base > high_unc);
        assert!(panic >= 250.0 && base <= 4_000.0);

        let mut strong = sample_row("ELİT", 72.0, 1_500.0);
        strong.pred_15m_up = 0.72;
        strong.pred_15m_pct = 1.6;
        strong.pred_15m_fast = 0.85;
        strong.pred_15m_rev = 0.10;
        let (cap, _) = compute_position_size_try(10_000.0, 10_000.0, &strong);
        let (sz_trend, _) = compute_position_size_in_regime_try(
            10_000.0,
            10_000.0,
            &strong,
            MarketRegime::Trend,
            MarketRegime::Trend.sizing_mult(),
        );
        let (sz_calm, _) = compute_position_size_in_regime_try(
            10_000.0,
            10_000.0,
            &strong,
            MarketRegime::Calm,
            MarketRegime::Calm.sizing_mult(),
        );
        let (sz_panic, _) = compute_position_size_in_regime_try(
            10_000.0,
            10_000.0,
            &strong,
            MarketRegime::Panic,
            MarketRegime::Panic.sizing_mult(),
        );
        assert!(sz_trend >= MIN_ORDER_TRY && sz_trend <= cap);
        assert!(sz_calm <= sz_trend);
        assert!(sz_panic <= sz_calm);

        let mut bad = sample_row("ELİT", 55.0, 1_000.0);
        bad.pred_15m_up = 0.12;
        bad.pred_15m_pct = 0.05;
        let (base_bad, _) = compute_position_size_try(10_000.0, 10_000.0, &bad);
        let (sz_bad, _) = compute_position_size_in_regime_try(
            10_000.0,
            10_000.0,
            &bad,
            MarketRegime::Trend,
            1.0,
        );
        assert!(sz_bad >= MIN_ORDER_TRY && sz_bad <= base_bad + 1e-6);
    }

    #[test]
    fn closed_trades_preserve_beyond_120_and_track_total() {
        let mut pf = PaperPortfolio::default();
        let make_pos = |id: i64| OpenOppPosition {
            id,
            symbol: format!("COIN{id}TRY"),
            entry_ts: 10_000 + id,
            entry_wall: "10:00:00".into(),
            entry_price: 10.0,
            live_price: 10.5,
            peak_price: 10.5,
            peak_ts: 10_000 + id,
            qty: 100.0,
            invested_try: 1_000.0,
            entry_fee_try: 1.0,
            initial_equity_pct: 10.0,
            entry_score: 60.0,
            entry_tier: "ELİT".into(),
            short_liq_usdt: 0.0,
            hard_stop_pct: 2.0,
            partial_tp_done: false,
            be_floor_price: 0.0,
            entry_reason: "test".into(),
            size_reason: "test".into(),
            last_exit_score: 0.0,
            last_exit_label: String::new(),
            hold_ts: None,
        };

        for id in 1..=121 {
            pf.open_positions.push(make_pos(id));
            assert!(pf.close_position_idx(0, 10_500 + id, "10:05:00", "TP", 70.0, 0.05).is_some());
        }
        let s121 = pf.summary();
        assert_eq!(s121.closed_trades.len(), 121);
        assert_eq!(s121.closed_total, 121);

        // Exceed MAX_CLOSED_TRADES_MEMORY by 2 and confirm memory cap vs total count.
        for id in 122..=(MAX_CLOSED_TRADES_MEMORY as i64 + 2) {
            pf.open_positions.push(make_pos(id));
            assert!(pf.close_position_idx(0, 10_500 + id, "10:05:00", "TP", 70.0, 0.05).is_some());
        }
        let s_full = pf.summary();
        assert_eq!(s_full.closed_trades.len(), MAX_CLOSED_TRADES_MEMORY);
        assert_eq!(s_full.closed_total, MAX_CLOSED_TRADES_MEMORY + 2);
        assert_eq!(s_full.statistics_count, 200);
        assert_eq!(s_full.wins, 200);
        let expected = s_full.closed_trades.iter().take(200).map(|t| t.net_pnl_try).sum::<f64>();
        assert_eq!(s_full.realized_pnl_try, expected);
    }

    #[test]
    fn traded_day_rolls_over_at_turkey_midnight() {
        let mut paper = PaperPortfolio::default();
        paper.day_str.clear();
        assert!(paper.roll_day(1_798_664_399));
        let before = paper.day_str.clone();
        assert!(!paper.roll_day(1_798_664_399));
        assert!(paper.roll_day(1_798_664_400));
        assert_ne!(paper.day_str, before);
    }
}
