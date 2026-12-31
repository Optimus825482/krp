//! Shadow ranking for the Paper aggressive candidate pool.

use crate::v6_gate::V6CompactModel;
use std::sync::OnceLock;

const FEATURES: [&str; 8] = [
    "m1",
    "m5",
    "acceleration",
    "log_turnover",
    "p_up",
    "p_down",
    "direction",
    "score",
];

pub(crate) fn score(
    m1: Option<f64>,
    m5: Option<f64>,
    turnover: f64,
    up: f64,
    down: f64,
    scan_score: f64,
) -> Option<f64> {
    let (m1, m5) = (m1?, m5?);
    if m1 <= 0.0 || turnover < 0.0 || !(0.0..=1.0).contains(&up) || !(0.0..=1.0).contains(&down) {
        return None;
    }
    let features = [
        m1,
        m5,
        m1 - m5 / 5.0,
        turnover.ln_1p(),
        up,
        down,
        up - down,
        scan_score,
    ];
    if !features.iter().all(|x| x.is_finite()) {
        return None;
    }
    static MODEL: OnceLock<Option<V6CompactModel>> = OnceLock::new();
    let model = MODEL
        .get_or_init(|| {
            let model = V6CompactModel::from_json_str(include_str!(
                "../assets/aggressive_paper_ranker.json"
            ))
            .ok()?;
            (model.features.iter().map(String::as_str).eq(FEATURES)).then_some(model)
        })
        .as_ref()?;
    let value = model.predict_raw(&features);
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn aggressive_paper_ml_requires_valid_inputs() {
        let reference = score(Some(0.35), Some(0.5), 12_000_000.0, 0.45, 0.2, 65.0).unwrap();
        assert!((reference - (-0.090_556_114_055_747_58)).abs() < 1e-9);
        assert!(score(Some(0.35), None, 12_000_000.0, 0.45, 0.2, 65.0).is_none());
        assert!(score(Some(-0.35), Some(0.5), 12_000_000.0, 0.45, 0.2, 65.0).is_none());
        assert!(score(Some(0.35), Some(0.5), f64::INFINITY, 0.45, 0.2, 65.0).is_none());
    }
}
