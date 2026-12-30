use crate::m1_events;
use crate::market::{self, KlineCandleDto};
use crate::ml;
use crate::paper::OpportunityRow;
use crate::scanner::TechSnapshot;
use crate::v6_gate::{self, LobRegime};
use futures_util::{stream, StreamExt};
use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct OppWeights {
    pub w_ignition: f64,
    pub w_v6_opp: f64,
    pub w_triple_b: f64,
    pub w_velocity: f64,
    pub elite_min_score: f64,
    pub elite_max_stop_risk: f64,
}

impl Default for OppWeights {
    fn default() -> Self {
        Self {
            w_ignition: 0.14,
            w_v6_opp: 0.22,
            w_triple_b: 0.40,
            w_velocity: 0.24,
            elite_min_score: 56.0,
            elite_max_stop_risk: 0.18,
        }
    }
}

pub(crate) fn resolve_h60(snap: &TechSnapshot, chg_5m: Option<f64>) -> (f64, f64) {
    let (up, prob) = (snap.h60.up, snap.h60.prob);
    if up.is_finite() && prob.is_finite() && prob > 0. && prob <= 100. {
        (up, prob)
    } else {
        (chg_5m.unwrap_or(snap.ch24 * 0.25).clamp(-10., 15.),
         (50. + (snap.score as f64 - 50.) * 0.45).clamp(20., 85.))
    }
}

fn fresh_history(pts: &[(i64, f64)], now: i64) -> &[(i64, f64)] {
    if pts.last().is_some_and(|&(ts, px)| ts > 0 && ts <= now && now - ts <= 180
        && px.is_finite() && px > 0.) && pts.windows(2).all(|w| w[0].0 <= w[1].0) {
        pts
    } else {
        &[]
    }
}

pub fn evaluate_batch(
    snaps: &[TechSnapshot],
    mom_map: &HashMap<String, Vec<(i64, f64)>>,
    liq_map: &HashMap<String, (f64, usize)>,
) -> Vec<OpportunityRow> {
    let w = OppWeights::default();
    let ml_bundle = ml::bundle();
    let now_sec = chrono::Utc::now().timestamp();
    let mut out = Vec::with_capacity(snaps.len());

    for snap in snaps {
        let base = base_from_symbol(&snap.symbol);
        let pts = mom_map
            .get(&snap.symbol)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let pts = fresh_history(pts, now_sec);
        let (chg_1m, chg_3m, chg_5m) = compute_window_speeds(pts);
        let sample_ts = pts.last().map(|&(ts, _)| ts).unwrap_or(now_sec);
        let qh_vol_mult = quarter_hour_vol_mult(sample_ts);

        let (h60_up, h60_prob) = resolve_h60(snap, chg_5m);
        let v6 = v6_gate::compute_opportunity_score(snap, h60_up, h60_prob);

        let (short_liq_usdt, short_liq_count) = liq_map.get(&base).copied().unwrap_or((0.0, 0));

        // Mikroyapı & LOB rejimi proxy'si
        let taker_ratio = (snap.taker_buy_pct_last / 100.0).clamp(0.0, 1.0);
        let thin_ask = (0.55 * taker_ratio
            + 0.45 * ((snap.cvd_20_pct + 10.0) / 20.0).clamp(0.0, 1.0))
        .clamp(0.0, 1.0);
        let micro_skew_bps =
            ((snap.taker_buy_pct_last - 50.0) * 0.45) + (snap.cvd_20_pct * 0.8);

        let spread = snap.spread_pct.unwrap_or(0.10);
        let c1 = chg_1m.unwrap_or(0.0);
        let c5 = chg_5m.unwrap_or(0.0);
        let ignition_score = compute_ignition_score(snap);
        let is_ignition = snap.score >= 65
            && snap.vol_zscore_20 >= 2.0
            && snap.adx14 >= 28.0
            && snap.atr14_pct <= 1.25
            && snap.dist_ema >= 0.3
            && snap.dist_ema <= 7.5
            && spread <= 0.55;
        let effective_allow = v6.v6_allow || is_ignition;

        let is_parabolic = !is_ignition
            && (c5 >= 1.5 || (c1 >= 0.8 && snap.adx14 >= 25.0))
            && (v6.stop_risk_prob > 0.25 || snap.atr14_pct >= 2.5 || snap.dist_ema > 8.5);
        let is_toxic = !is_ignition
            && !is_parabolic
            && (spread > 0.55 || (v6.stop_risk_prob > 0.35 && c5 < 0.0));

        let lob_regime = if is_ignition || is_parabolic || (c5 >= 0.35 && snap.adx14 >= 20.0) {
            LobRegime::Trending
        } else if is_toxic {
            LobRegime::Toxic
        } else {
            LobRegime::Quiet
        };

        let _boosted_opp = v6_gate::boost_opp_with_micro_and_liq(
            v6.opp_score_0_100,
            thin_ask,
            micro_skew_bps,
            short_liq_usdt,
            lob_regime,
        );

        let tb_norm = ((v6.triple_barrier_prob - 0.12) / 0.22).clamp(0.0, 1.0);
        let bm_norm = ((v6.big_move_prob - 0.08) / 0.18).clamp(0.0, 1.0);
        let fc15 = ml_bundle.predict_15m_from_snapshot(snap, h60_up, h60_prob);
        let fr_norm = ((fc15.p_fast_riser - 0.06) / 0.18).clamp(0.0, 1.0);
        let ml_power = (tb_norm * 0.42 + bm_norm * 0.28 + fr_norm * 0.30) * 100.0;

        let c3 = chg_3m.unwrap_or(0.0);
        let vel_score = (c1.max(0.0) * 35.0 * qh_vol_mult
            + c3.max(0.0) * 28.0
            + c5.max(0.0) * 22.0
            + snap.vol_zscore_20.max(0.0) * 4.0 * qh_vol_mult)
            .clamp(0.0, 100.0);

        let vol_norm = ((snap.quote_vol_24h_try.max(1.0).log10() - 6.5) / 2.0).clamp(0.0, 1.0);
        let ch24_norm = if snap.ch24 <= 35.0 {
            ((snap.ch24 - 1.0) / 14.0).clamp(0.0, 1.0)
        } else {
            (1.0 - (snap.ch24 - 35.0) / 30.0).clamp(0.2, 1.0)
        };
        let energy_score = vol_norm * 55.0 + ch24_norm * 45.0;

        let liq_score = if short_liq_usdt >= 250.0 {
            ((1.0 + short_liq_usdt / 400.0).log10() * 65.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let catalyst_score = if short_liq_usdt >= 250.0 {
            liq_score * 0.75 + ignition_score * 0.25
        } else {
            ignition_score * 0.20
        };

        let mut final_score = (w.w_triple_b * ml_power
            + w.w_velocity * vel_score
            + w.w_v6_opp * energy_score
            + w.w_ignition * catalyst_score)
            .clamp(0.0, 100.0);

        let no_live_pulse = c3 <= 0.05 && c5 <= 0.10;
        let ignition_breakout = is_ignition && snap.vol_zscore_20 >= 3.0 && snap.ch24 >= 5.0;
        if no_live_pulse && short_liq_usdt < 500.0 && !ignition_breakout {
            final_score *= 0.65;
        }
        let climax_liq = short_liq_usdt > 7_500.0 && c1 <= 0.0;
        if climax_liq {
            final_score *= 0.80;
        }
        if snap.market_breadth_up_pct > 0.0 && snap.market_breadth_up_pct < 35.0 {
            final_score = (final_score - 6.0).max(0.0);
        }
        let (adjusted_score, meta_soft_veto) =
            apply_rank_and_meta_adjustments(final_score, fc15.rank_score, fc15.meta_prob);
        final_score = adjusted_score;
        if !effective_allow {
            final_score = final_score.min(35.0);
        } else if v6.stop_risk_prob > 0.18 && !is_ignition {
            final_score *= (1.0 - (v6.stop_risk_prob - 0.18) * 2.5).clamp(0.45, 1.0);
        }

        let has_live_move = match (chg_1m, chg_5m) {
            (Some(v1), Some(v5)) => v1 >= 0.15 || v5 >= 0.35,
            (_, Some(v5)) => v5 >= 0.35,
            (Some(v1), None) => v1 >= 0.15,
            (None, None) => false,
        };
        let has_ml_upside = (v6.big_move_prob >= 0.14 && v6.triple_barrier_prob >= 0.22)
            || v6.triple_barrier_prob >= 0.26
            || fc15.p_fast_riser >= 0.16;
        let elite_by_score = final_score >= w.elite_min_score
            && (has_live_move || short_liq_usdt >= 400.0)
            && has_ml_upside;
        let elite_by_liq = short_liq_usdt >= 2_500.0
            && short_liq_usdt <= 7_500.0
            && final_score >= 46.0
            && v6.stop_risk_prob <= 0.18
            && (v6.big_move_prob >= 0.12 || v6.triple_barrier_prob >= 0.20);

        let max_elite_sr = w.elite_max_stop_risk.min(0.18);
        let tier = if !effective_allow {
            "VETO"
        } else if v6.stop_risk_prob <= max_elite_sr
            && !climax_liq
            && !meta_soft_veto
            && fc15.pred_ret_pct >= 0.0
            && fc15.p_up > fc15.p_dn
            && (elite_by_score || elite_by_liq)
        {
            "ELİT"
        } else if final_score >= 46.0
            || (c5 >= 0.50 && v6.stop_risk_prob <= 0.22)
            || (short_liq_usdt >= 1_500.0 && final_score >= 38.0)
            || (ignition_breakout && final_score >= 40.0)
        {
            "HIZLI"
        } else {
            "İZLE"
        }
        .to_string();

        let eta_label = if is_ignition {
            "5-15 dk"
        } else if is_parabolic && !effective_allow {
            "GEÇ GİRİŞ"
        } else if !effective_allow {
            "RİSKLİ"
        } else if c1 >= 0.35 || short_liq_usdt >= 2_500.0 {
            "5-15 dk"
        } else if c5 >= 0.45 || v6.triple_barrier_prob >= 0.28 {
            "15-30 dk"
        } else {
            "30-60 dk"
        }
        .to_string();

        out.push(OpportunityRow {
            symbol: snap.symbol.clone(),
            base,
            last_price: snap.last_close,
            chg_1m,
            chg_5m,
            ch24: snap.ch24,
            final_score,
            tier,
            short_liq_usdt,
            short_liq_count,
            spread_pct: snap.spread_pct,
            quote_vol_try: snap.quote_vol_24h_try,
            atr14_pct: snap.atr14_pct,
            stop_risk_prob: v6.stop_risk_prob,
            v6_allow: effective_allow,
            eta_label,
            pred_15m_pct: fc15.pred_ret_pct,
            pred_15m_price: fc15.target_price,
            pred_15m_up: fc15.p_up,
            pred_15m_dn: fc15.p_dn,
            pred_15m_fast: fc15.p_fast_riser,
            pred_15m_rev: fc15.p_exit_rev,
            dna_hit1_rate: fc15.dna.hit1_rate,
            dna_samples: fc15.dna.sample_count,
            candle_ts: None,
        });
    }

    sort_opportunities(&mut out);
    out
}

pub async fn attach_m1_candles(
    client: &reqwest::Client,
    rows: &mut [OpportunityRow],
    price_history: &HashMap<String, Vec<(i64, f64)>>,
    scan_sample_sec: i64,
) {
    let candidates: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            if !row.chg_1m.is_some_and(m1_events::triggers) {
                return None;
            }
            let symbol = m1_events::canonical_symbol(&row.symbol)?;
            let &(sample_sec, _) = price_history.get(&row.symbol)?.last()?;
            (sample_sec == scan_sample_sec).then_some((index, symbol))
        })
        .collect();
    let mut lookups = stream::iter(candidates)
        .map(|(index, symbol)| async move {
            let open_ms = market::fetch_klines(client, &symbol, "1m", 20)
                .await
                .ok()
                .and_then(|candles| source_candle_open_ms(&candles, scan_sample_sec));
            (index, open_ms)
        })
        .buffer_unordered(8);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while let Ok(Some((index, open_ms))) = tokio::time::timeout_at(deadline, lookups.next()).await {
        rows[index].candle_ts = open_ms;
    }
}

fn source_candle_open_ms(candles: &[KlineCandleDto], sample_sec: i64) -> Option<i64> {
    let expected_open_sec = sample_sec - sample_sec.rem_euclid(60);
    candles
        .iter()
        .find(|candle| {
            candle.time == expected_open_sec && candle.close.is_finite() && candle.close > 0.0
        })?
        .time
        .checked_mul(1000)
        .filter(|&open_ms| open_ms > 0)
}

fn sort_opportunities(rows: &mut [OpportunityRow]) {
    rows.sort_by(|a, b| {
        b.v6_allow
            .cmp(&a.v6_allow)
            .then_with(|| cmp_desc(a.final_score, b.final_score))
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
}

fn quarter_hour_vol_mult(sample_ts: i64) -> f64 {
    let sec_of_hour = sample_ts.rem_euclid(3600);
    if sec_of_hour % 900 < 60 { 0.85 } else { 1.0 }
}

fn apply_rank_and_meta_adjustments(
    base_score: f64,
    rank_score: Option<f64>,
    meta_prob: Option<f64>,
) -> (f64, bool) {
    let rank_boost = rank_score
        .filter(|v| v.is_finite())
        .map(|r| r.clamp(-0.5, 0.5) * 4.0)
        .unwrap_or(0.0);
    let mut score = (base_score + rank_boost).clamp(0.0, 100.0);
    let meta_soft_veto = meta_prob.is_some_and(|p| p.is_finite() && p < 0.12);
    if meta_soft_veto {
        score *= 0.85;
    }
    (score, meta_soft_veto)
}

fn compute_ignition_score(s: &TechSnapshot) -> f64 {
    let p_sc = ((s.score as f64 - 45.0) / 45.0).clamp(0.0, 1.0) * 32.0;
    let p_vz = (s.vol_zscore_20 / 3.5).clamp(0.0, 1.0) * 26.0;
    let p_adx = ((s.adx14 - 18.0) / 25.0).clamp(0.0, 1.0) * 18.0;
    let p_rsi = ((s.rsi14 - 55.0) / 35.0).clamp(0.0, 1.0) * 12.0;
    let p_ema = if (0.5..=6.5).contains(&s.dist_ema) {
        12.0
    } else if s.dist_ema > 6.5 && s.dist_ema <= 10.0 {
        6.0
    } else if s.dist_ema > 10.0 {
        -12.0
    } else {
        2.0
    };
    let mut raw = p_sc + p_vz + p_adx + p_rsi + p_ema;
    if s.atr14_pct <= 1.2 {
        raw *= 1.08;
    } else if s.atr14_pct >= 2.5 {
        raw *= 0.60;
    }
    if s.spread_pct.unwrap_or(0.15) > 0.55 {
        raw *= 0.65;
    }
    if s.quote_vol_24h_try < 2_000_000.0 {
        raw *= 0.75;
    }
    raw.clamp(0.0, 100.0)
}

fn compute_window_speeds(pts: &[(i64, f64)]) -> (Option<f64>, Option<f64>, Option<f64>) {
    let Some(&(last_ts, last_px)) = pts.last() else {
        return (None, None, None);
    };
    if last_px <= 0.0 || !last_px.is_finite() {
        return (None, None, None);
    }
    let chg_1m = pct_change_at(pts, last_ts - 60, last_px);
    let chg_3m = pct_change_at(pts, last_ts - 180, last_px);
    let chg_5m = pct_change_at(pts, last_ts - 300, last_px);
    (chg_1m, chg_3m, chg_5m)
}

fn pct_change_at(pts: &[(i64, f64)], target_ts: i64, last_px: f64) -> Option<f64> {
    let mut best: Option<(i64, f64)> = None;
    for &(ts, px) in pts {
        if px <= 0.0 || !px.is_finite() {
            continue;
        }
        let diff = (ts - target_ts).abs();
        if diff <= 35 {
            match best {
                Some((bdiff, _)) if diff >= bdiff => {}
                _ => best = Some((diff, px)),
            }
        }
    }
    best.map(|(_, ref_px)| ((last_px - ref_px) / ref_px) * 100.0)
}

fn base_from_symbol(sym: &str) -> String {
    let u = sym.to_uppercase();
    if let Some(b) = u.strip_suffix("_TRY") {
        b.to_string()
    } else if let Some(b) = u.strip_suffix("TRY") {
        b.to_string()
    } else {
        u
    }
}

fn cmp_desc(a: f64, b: f64) -> std::cmp::Ordering {
    b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample_row(symbol: &str, v6_allow: bool, final_score: f64) -> OpportunityRow {
        OpportunityRow {
            symbol: symbol.into(),
            base: base_from_symbol(symbol),
            last_price: 1.0,
            chg_1m: None,
            chg_5m: None,
            ch24: 0.0,
            final_score,
            tier: String::new(),
            short_liq_usdt: 0.0,
            short_liq_count: 0,
            spread_pct: None,
            quote_vol_try: 0.0,
            atr14_pct: 0.0,
            stop_risk_prob: 0.0,
            v6_allow,
            eta_label: String::new(),
            pred_15m_pct: 0.0,
            pred_15m_price: 0.0,
            pred_15m_up: 0.0,
            pred_15m_dn: 0.0,
            pred_15m_fast: 0.0,
            pred_15m_rev: 0.0,
            dna_hit1_rate: 0.0,
            dna_samples: 0,
            candle_ts: None,
        }
    }

    #[test]
    fn m1_source_candle_is_the_one_containing_the_sample_even_at_the_boundary() {
        let candle = |time| KlineCandleDto {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 0.0,
        };
        let open = 1_700_000_040;
        let source = [candle(open), candle(open + 60)];
        assert_eq!(source_candle_open_ms(&source, open + 59), Some(open * 1000));
        assert_eq!(source_candle_open_ms(&source, open + 60), Some((open + 60) * 1000));
        assert_eq!(source_candle_open_ms(&source[..1], open + 60), None);
        assert_eq!(source_candle_open_ms(&source[1..], open + 59), None);
    }

    #[test]
    fn m1_signal_requires_fresh_matching_server_row_and_active_trigger() {
        let candle = 1_700_000_040_000;
        let event = m1_events::M1Event::parse("ETHTRY", &format!("ETHTRY:ts:{candle}")).unwrap();
        let mut row = sample_row("ETH_TRY", true, 60.0);
        row.candle_ts = Some(candle);
        row.chg_1m = Some(m1_events::MIN_CHANGE_PCT);
        assert!(event.matches_signal(&row, candle));
        assert!(event.matches_signal(&row, candle + 359_999));
        assert!(!event.matches_signal(&row, candle + 360_000));
        assert!(!event.matches_signal(&row, candle - 1));
        row.chg_1m = Some(m1_events::MIN_CHANGE_PCT - 0.01);
        assert!(!event.matches_signal(&row, candle));
        row.chg_1m = Some(10.0);
        row.candle_ts = Some(candle + 60_000);
        assert!(!event.matches_signal(&row, candle + 60_000));
        row.candle_ts = Some(candle);
        row.symbol = "BTCTRY".into();
        assert!(!event.matches_signal(&row, candle));
    }

    #[test]
    fn desktop_h60_and_history_contract() {
        let mut snap = TechSnapshot::default();
        snap.score = 50;
        assert_eq!(resolve_h60(&snap, Some(1.)), (1., 50.));
        snap.h60.up = 2.4;
        snap.h60.prob = 58.;
        assert_eq!(resolve_h60(&snap, Some(1.)), (2.4, 58.));
        snap.h60.prob = f64::NAN;
        assert_eq!(resolve_h60(&snap, Some(1.)), (1., 50.));
        assert!(fresh_history(&[(800,1.)],1000).is_empty());
        assert!(fresh_history(&[(1001,1.)],1000).is_empty());
        assert!(fresh_history(&[(999,1.),(900,2.)],1000).is_empty());
        assert_eq!(fresh_history(&[(820,1.)],1000).len(),1);
    }

    #[test]
    fn sort_opportunities_orders_by_v6_allow_then_score_desc() {
        let mut rows = vec![
            sample_row("AAA_TRY", false, 95.0),
            sample_row("BBB_TRY", true, 52.0),
            sample_row("CCC_TRY", false, 40.0),
            sample_row("EEE_TRY", true, 78.5),
            sample_row("DDD_TRY", true, 78.5),
        ];
        sort_opportunities(&mut rows);
        let ordered: Vec<(&str, bool, f64)> = rows
            .iter()
            .map(|r| (r.symbol.as_str(), r.v6_allow, r.final_score))
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("DDD_TRY", true, 78.5),
                ("EEE_TRY", true, 78.5),
                ("BBB_TRY", true, 52.0),
                ("AAA_TRY", false, 95.0),
                ("CCC_TRY", false, 40.0),
            ]
        );
    }

    #[test]
    fn quarter_hour_vol_mult_dampens_first_minute() {
        assert_eq!(quarter_hour_vol_mult(0), 0.85);
        assert_eq!(quarter_hour_vol_mult(59), 0.85);
        assert_eq!(quarter_hour_vol_mult(60), 1.0);
        assert_eq!(quarter_hour_vol_mult(900), 0.85);
        assert_eq!(quarter_hour_vol_mult(960), 1.0);
    }

    #[test]
    fn rank_and_meta_adjustments_match_windows() {
        let (s1, v1) = apply_rank_and_meta_adjustments(50.0, Some(0.5), Some(0.25));
        assert!((s1 - 52.0).abs() < 1e-9);
        assert!(!v1);

        let (s2, v2) = apply_rank_and_meta_adjustments(50.0, Some(-1.0), Some(0.08));
        assert!((s2 - 48.0 * 0.85).abs() < 1e-9);
        assert!(v2);

        let (s3, v3) = apply_rank_and_meta_adjustments(99.0, Some(f64::NAN), None);
        assert!((s3 - 99.0).abs() < 1e-9);
        assert!(!v3);
    }
}
