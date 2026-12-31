use crate::paper::OpportunityRow;
use crate::v6_gate::V6CompactModel;
use std::sync::OnceLock;

pub(crate) const SOURCE: &str = "ML 60 SN";
const FEATURES: [&str; 13] = [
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
];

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
                "../assets/opportunity_60s_ranker.json"
            ))
            .ok()?;
            (model.features.iter().map(String::as_str).eq(FEATURES)).then_some(model)
        })
        .as_ref()
}

pub(crate) fn rank(rows: &[OpportunityRow]) -> Vec<usize> {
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
    use super::{model, momentum_rank};

    #[test]
    fn momentum_percentile_averages_ties_and_ignores_missing_values() {
        let sorted = [-0.2, 0.0, 0.3, 0.3];
        assert_eq!(momentum_rank(-0.2, &sorted), 0.25);
        assert_eq!(momentum_rank(0.3, &sorted), 0.875);
        assert!(momentum_rank(f64::NAN, &sorted).is_nan());
    }

    #[test]
    fn opportunity_model_matches_python_raw_score() {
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
        ];
        assert!((model().unwrap().predict_raw(&inputs) - (-2.559_423_474_076_088_4)).abs() < 1e-9);
    }
}
