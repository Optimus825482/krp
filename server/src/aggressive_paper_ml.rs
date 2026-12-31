use crate::paper::OpportunityRow;
use crate::v6_gate::V6CompactModel;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

pub(crate) const SOURCE: &str = "ML 30 SN";
const FEATURES: [&str; 24] = [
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
    spread: f64,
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
        (state.iter().all(|v| v.is_finite()) && spread.is_finite()).then_some(Self {
            time_ms,
            bid,
            spread,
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

fn quote_features(history: &VecDeque<DepthQuote>, decision_ms: i64) -> Option<[f64; 8]> {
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
    Some([
        entry.spread,
        age as f64 / 1_000.0,
        previous_move,
        imbalance_1,
        imbalance_5,
        depth,
        concentration,
        microprice,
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
    rank_with_quotes(rows, &inputs)
}

pub(crate) fn rank_with_quotes(rows: &[OpportunityRow], inputs: &[Option<[f64; 8]>]) -> Vec<usize> {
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
            let [spread, age, bid_move, imbalance_1, imbalance_5, depth, concentration, microprice] = inputs.get(index).copied().flatten()?;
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
    scores.into_iter().map(|(index, _)| index).collect()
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
            DepthQuote::new(90_000, &[(99.85, 10.0)], &asks).unwrap(),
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
        ];
        assert!((model().unwrap().predict_raw(&inputs) - (-0.536_406_153_345_775_3)).abs() < 1e-9);
    }
}
