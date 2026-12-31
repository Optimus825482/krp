use crate::paper::OpportunityRow;
use crate::v6_gate::V6CompactModel;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

pub(crate) const SOURCE: &str = "ML 30 SN + 60 SN";
const FEATURES: [&str; 37] = [
    "m1",
    "m5",
    "acceleration",
    "log_turnover",
    "p_up",
    "p_down",
    "direction",
    "score",
    "m3",
    "recent_accel",
    "momentum_rank",
    "breadth_up",
    "group_size",
    "m1_vs_previous_2m",
    "m3_vs_previous_2m",
    "direction_by_breadth",
    "entry_spread",
    "quote_age_seconds",
    "recent_bid_move",
    "imbalance_1",
    "imbalance_5",
    "log_depth_5_try",
    "top_depth_share",
    "microprice_offset_bps",
    "bid_mid_move_20s_bps",
    "imbalance_5_change",
    "spread_change_bps",
    "relative_queue_growth",
    "mean_imbalance_30s",
    "short_liq_log",
    "short_liq_count_log",
    "liq_to_volume",
    "row_ch24",
    "row_stop_risk",
    "row_pred_pct",
    "row_pred_fast",
    "row_v6_allowed",
];

const MAX_ENTRY_AGE_MS: i64 = 12_000;
const MAX_PREVIOUS_GAP_MS: i64 = 25_000;
const HISTORY_MS: i64 = 45_000;
type DepthHistory = HashMap<String, VecDeque<DepthQuote>>;
static QUOTES: OnceLock<Mutex<DepthHistory>> = OnceLock::new();

#[derive(Clone, Copy)]
pub(crate) struct DepthQuote {
    time_ms: i64,
    bid: f64,
    mid: f64,
    spread: f64,
    spread_bps: f64,
    state: [f64; 5],
}

impl DepthQuote {
    pub(crate) fn new(time_ms: i64, bids: &[(f64, f64)], asks: &[(f64, f64)]) -> Option<Self> {
        let &(bid, bid_qty) = bids.first()?;
        let &(ask, ask_qty) = asks.first()?;
        let levels_valid = |side: &[(f64, f64)]| {
            side.iter()
                .all(|(p, q)| p.is_finite() && q.is_finite() && *p > 0.0 && *q > 0.0)
        };
        if bid >= ask
            || !levels_valid(bids)
            || !levels_valid(asks)
            || !bids.windows(2).all(|w| w[0].0 > w[1].0)
            || !asks.windows(2).all(|w| w[0].0 < w[1].0)
        {
            return None;
        }
        let top_bid = bid * bid_qty;
        let top_ask = ask * ask_qty;
        let bid_depth: f64 = bids.iter().take(5).map(|(p, q)| p * q).sum();
        let ask_depth: f64 = asks.iter().take(5).map(|(p, q)| p * q).sum();
        let total = bid_depth + ask_depth;
        let top_total = top_bid + top_ask;
        let mid = (bid + ask) * 0.5;
        let microprice = (ask * bid_qty + bid * ask_qty) / (bid_qty + ask_qty);
        let state = [
            (top_bid - top_ask) / top_total,
            (bid_depth - ask_depth) / total,
            total.ln_1p(),
            top_total / total,
            10_000.0 * (microprice / mid - 1.0),
        ];
        let spread = 100.0 * (ask / bid - 1.0);
        let spread_bps = 10_000.0 * (ask / bid - 1.0);
        (state.iter().all(|v| v.is_finite()) && spread.is_finite() && spread_bps.is_finite())
            .then_some(Self {
                time_ms,
                bid,
                mid,
                spread,
                spread_bps,
                state,
            })
    }
}

pub(crate) fn record_quotes(now_ms: i64, batch: impl IntoIterator<Item = (String, DepthQuote)>) {
    let Ok(mut cache) = QUOTES.get_or_init(Default::default).lock() else {
        return;
    };
    for (symbol, quote) in batch {
        let history = cache.entry(symbol).or_default();
        if history
            .back()
            .is_none_or(|latest| latest.time_ms < quote.time_ms)
        {
            history.push_back(quote);
        }
    }
    let cutoff = now_ms.saturating_sub(HISTORY_MS);
    cache.retain(|_, history| {
        while history.front().is_some_and(|q| q.time_ms < cutoff) {
            history.pop_front();
        }
        !history.is_empty()
    });
}

fn quote_features(history: &VecDeque<DepthQuote>, decision_ms: i64) -> Option<[f64; 13]> {
    let mut samples = history.iter().rev().filter(|q| q.time_ms <= decision_ms);
    let entry = samples.next()?;
    let age = decision_ms.saturating_sub(entry.time_ms);
    if age > MAX_ENTRY_AGE_MS || entry.spread > 0.25 {
        return None;
    }
    let previous_move = samples
        .next()
        .filter(|q| entry.time_ms.saturating_sub(q.time_ms) <= MAX_PREVIOUS_GAP_MS)
        .map_or(f64::NAN, |q| 100.0 * (entry.bid / q.bid - 1.0));
    let [imbalance_1, imbalance_5, depth, concentration, microprice] = entry.state;
    let window_start = decision_ms.saturating_sub(30_000);
    let mut sum = 0.0;
    let mut count = 0usize;
    for quote in history.iter().rev().filter(|q| q.time_ms <= decision_ms) {
        if quote.time_ms < window_start {
            break;
        }
        sum += quote.state[1];
        count += 1;
    }
    let mean_imbalance_30s = if count > 0 {
        sum / count as f64
    } else {
        f64::NAN
    };
    let earlier = history
        .iter()
        .rev()
        .find(|q| q.time_ms <= decision_ms - 15_000)
        .filter(|q| decision_ms.saturating_sub(q.time_ms) <= 32_000 && q.time_ms != entry.time_ms);
    let (mid_move, imbalance_change, spread_change, queue_growth) = match earlier {
        Some(q) => (
            10_000.0 * (entry.mid / q.mid - 1.0),
            entry.state[1] - q.state[1],
            entry.spread_bps - q.spread_bps,
            entry.state[3] - q.state[3],
        ),
        None => (f64::NAN, f64::NAN, f64::NAN, f64::NAN),
    };
    Some([
        entry.spread,
        age as f64 / 1_000.0,
        previous_move,
        imbalance_1,
        imbalance_5,
        depth,
        concentration,
        microprice,
        mid_move,
        imbalance_change,
        spread_change,
        queue_growth,
        mean_imbalance_30s,
    ])
}

fn momentum(value: Option<f64>) -> f64 {
    value.filter(|v| v.is_finite()).unwrap_or(f64::NAN)
}

fn momentum_rank(value: f64, sorted: &[f64]) -> f64 {
    if value.is_nan() {
        return f64::NAN;
    }
    let before = sorted.partition_point(|v| *v < value);
    let through = sorted.partition_point(|v| *v <= value);
    (before + through + 1) as f64 / (2 * sorted.len()) as f64
}

fn model() -> Option<&'static V6CompactModel> {
    static MODEL: OnceLock<Option<V6CompactModel>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let model = V6CompactModel::from_json_str(include_str!(
                "../assets/aggressive_30s_engineered.json"
            ))
            .ok()?;
            (model.features.iter().map(String::as_str).eq(FEATURES)).then_some(model)
        })
        .as_ref()
}

pub(crate) fn rank(rows: &[OpportunityRow], decision_ms: i64) -> Vec<usize> {
    scored(rows, decision_ms)
        .into_iter()
        .map(|(index, _)| index)
        .collect()
}

/// Sort rows by the 30-second model and keep each raw margin score so callers
/// can display a normalized probability-like value alongside the order.
pub(crate) fn scored(rows: &[OpportunityRow], decision_ms: i64) -> Vec<(usize, f64)> {
    let Some(cache) = QUOTES.get().and_then(|books| books.lock().ok()) else {
        return Vec::new();
    };
    let inputs: Vec<_> = rows
        .iter()
        .map(|row| {
            let symbol = row.symbol.replace('_', "").to_ascii_uppercase();
            cache
                .get(&symbol)
                .and_then(|history| quote_features(history, decision_ms))
        })
        .collect();
    drop(cache);
    rank_with_quotes_scored(rows, &inputs)
}

pub(crate) fn rank_with_quotes(
    rows: &[OpportunityRow],
    inputs: &[Option<[f64; 13]>],
) -> Vec<usize> {
    rank_with_quotes_scored(rows, inputs)
        .into_iter()
        .map(|(index, _)| index)
        .collect()
}

pub(crate) fn rank_with_quotes_scored(
    rows: &[OpportunityRow],
    inputs: &[Option<[f64; 13]>],
) -> Vec<(usize, f64)> {
    if rows.is_empty() {
        return Vec::new();
    }
    let Some(model) = model() else {
        return Vec::new();
    };

    // Compute relative inputs over the scan before applying Paper portfolio filters.
    let mut sorted: Vec<_> = rows
        .iter()
        .filter_map(|r| r.chg_1m.filter(|v| v.is_finite()))
        .collect();
    sorted.sort_by(f64::total_cmp);
    let size = rows.len() as f64;
    let breadth = (sorted.len() - sorted.partition_point(|v| *v <= 0.0)) as f64 / size;
    let mut scores: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, r)| {
            let [spread, age, bid_move, imbalance_1, imbalance_5, depth, concentration, microprice,
                mid_move, imbalance_change, spread_change, queue_growth, mean_imbalance] =
                inputs.get(index).copied().flatten()?;
            let [m1, m3, m5] = [r.chg_1m, r.chg_3m, r.chg_5m].map(momentum);
            let turnover = if r.quote_vol_try.is_finite() && r.quote_vol_try >= 0.0 {
                r.quote_vol_try.ln_1p()
            } else {
                f64::NAN
            };
            let up = momentum(Some(r.pred_15m_up));
            let down = momentum(Some(r.pred_15m_dn));
            let features = [
                m1,
                m5,
                m1 - m5 / 5.0,
                turnover,
                up,
                down,
                up - down,
                momentum(Some(r.final_score)),
                m3,
                m1 - m3 / 3.0,
                momentum_rank(m1, &sorted),
                breadth,
                size,
                m1 - (m3 - m1) / 2.0,
                m3 / 3.0 - (m5 - m3) / 2.0,
                (up - down) * (2.0 * breadth - 1.0),
                spread,
                age,
                bid_move,
                imbalance_1,
                imbalance_5,
                depth,
                concentration,
                microprice,
                mid_move,
                imbalance_change,
                spread_change,
                queue_growth,
                mean_imbalance,
                r.short_liq_usdt.max(0.0).ln_1p(),
                (r.short_liq_count as f64).ln_1p(),
                if r.quote_vol_try > 0.0 {
                    1e6 * r.short_liq_usdt.max(0.0) / r.quote_vol_try
                } else {
                    f64::NAN
                },
                r.ch24,
                r.stop_risk_prob,
                r.pred_15m_pct,
                r.pred_15m_fast,
                if r.v6_allow { 1.0 } else { 0.0 },
            ];
            let score = model.predict_raw(&features);
            score.is_finite().then_some((index, score))
        })
        .collect();
    scores.sort_by(|(a, a_score), (b, b_score)| {
        b_score
            .total_cmp(a_score)
            .then_with(|| rows[*a].symbol.cmp(&rows[*b].symbol))
    });
    scores
}

#[cfg(test)]
mod tests {
    use super::{model, momentum_rank, quote_features, DepthQuote, VecDeque};

    #[test]
    fn momentum_percentile_averages_ties_and_ignores_missing_values() {
        let sorted = [-0.2, 0.0, 0.3, 0.3];
        assert_eq!(momentum_rank(-0.2, &sorted), 0.25);
        assert_eq!(momentum_rank(0.3, &sorted), 0.875);
        assert!(momentum_rank(f64::NAN, &sorted).is_nan());
    }

    #[test]
    fn opportunity_model_matches_python_raw_score() {
        let bids = [(99.9, 10.0), (99.8, 4.0)];
        let asks = [(100.0, 2.0), (100.1, 4.0)];
        let history = VecDeque::from([
            DepthQuote::new(70_000, &[(99.85, 10.0)], &asks).unwrap(),
            DepthQuote::new(85_000, &[(99.88, 12.0)], &asks).unwrap(),
            DepthQuote::new(98_000, &bids, &asks).unwrap(),
            DepthQuote::new(100_001, &[(99.99, 100.0)], &asks).unwrap(),
        ]);
        let books = quote_features(&history, 100_000).unwrap();
        assert_eq!(books[1], 2.0);
        assert!(quote_features(&history, 113_000).is_none());
        let inputs = [
            -0.35,
            -0.8,
            -0.35 - (-0.8 / 5.0),
            1_000_000.0_f64.ln_1p(),
            0.6,
            0.15,
            0.6 - 0.15,
            80.0,
            -0.75,
            -0.35 - (-0.75 / 3.0),
            1.0 / 3.0,
            2.0 / 3.0,
            3.0,
            -0.35 - (-0.75 + 0.35) / 2.0,
            -0.75 / 3.0 - (-0.8 + 0.75) / 2.0,
            0.45 * (4.0 / 3.0 - 1.0),
            books[0],
            books[1],
            books[2],
            books[3],
            books[4],
            books[5],
            books[6],
            books[7],
            books[8],
            books[9],
            books[10],
            books[11],
            books[12],
            3.0,
            2.0,
            0.5,
            4.2,
            0.11,
            0.3,
            0.2,
            1.0,
        ];
        assert!((model().unwrap().predict_raw(&inputs) - (-0.581_164_931_782_485_7)).abs() < 1e-9);
    }
}
