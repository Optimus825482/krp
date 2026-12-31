//! 60 saniyelik kâra geçme olasılığı: `assets/opportunity_60s_ranker.json`.
//!
//! Model, tarama kohortunu 60 saniye içinde ilk net +%0,30 seviyesine ulaşan
//! sembolü tahmin etmek üzere sıralar. Agresif paper seçiminde aday skoruna
//! bu olasılık eklenir.
use crate::paper::OpportunityRow;
use crate::v6_gate::V6CompactModel;
use std::sync::OnceLock;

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

/// Her satır için 60 saniye içinde kâra geçme olasılığı (0..1). Model yoksa boş.
pub(crate) fn scored(rows: &[OpportunityRow]) -> Vec<(usize, f64)> {
    let Some(model) = model() else {
        return Vec::new();
    };
    let mut sorted: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.chg_1m.filter(|v| v.is_finite()))
        .collect();
    sorted.sort_by(f64::total_cmp);
    let size = rows.len() as f64;
    let breadth = (sorted.len() - sorted.partition_point(|v| *v <= 0.0)) as f64 / size;
    rows.iter()
        .enumerate()
        .map(|(index, r)| {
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
            (index, model.predict_proba(&features))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{model, momentum_rank};

    #[test]
    fn percentiles_match_the_scan_ranker() {
        let sorted = [-0.2, 0.0, 0.3, 0.3];
        assert_eq!(momentum_rank(-0.2, &sorted), 0.25);
        assert_eq!(momentum_rank(0.3, &sorted), 0.875);
        assert!(momentum_rank(f64::NAN, &sorted).is_nan());
    }

    #[test]
    fn embedded_model_matches_the_training_feature_order() {
        assert!(model().is_some());
    }
}
