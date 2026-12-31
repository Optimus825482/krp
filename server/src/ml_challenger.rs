//! Passive forecasts only. No decision or order path reads these predictions.
use crate::v6_gate::{self, V6CompactModel};
use serde_json::{json, Value};
use std::sync::OnceLock;

const INPUTS: [(&str, &str); 8] = [
    (
        "fast_riser",
        include_str!("../assets/challenger/master_fast_riser.json"),
    ),
    (
        "exit_reversal",
        include_str!("../assets/challenger/master_exit_reversal.json"),
    ),
    (
        "up_15m",
        include_str!("../assets/challenger/master_15m_up.json"),
    ),
    (
        "dn_15m",
        include_str!("../assets/challenger/master_15m_dn.json"),
    ),
    (
        "ret_15m",
        include_str!("../assets/challenger/master_15m_ret.json"),
    ),
    (
        "stop_risk",
        include_str!("../assets/challenger/v6_stop_risk_compact.json"),
    ),
    (
        "big_move",
        include_str!("../assets/challenger/v6_big_move_compact.json"),
    ),
    (
        "triple_barrier",
        include_str!("../assets/challenger/v6_triple_barrier_compact.json"),
    ),
];

fn models() -> Option<&'static [V6CompactModel]> {
    static MODELS: OnceLock<Option<Vec<V6CompactModel>>> = OnceLock::new();
    MODELS
        .get_or_init(|| {
            let models: Vec<_> = INPUTS
                .iter()
                .map(|(_, source)| V6CompactModel::from_json_str(source).ok())
                .collect::<Option<_>>()?;
            let base = &v6_gate::stop_risk_model().features;
            models
                .iter()
                .enumerate()
                .all(|(i, m)| {
                    m.features.len() == (if i < 5 { 28 } else { 24 })
                        && m.features.get(..24) == Some(base.as_slice())
                })
                .then_some(models)
        })
        .as_deref()
}

pub(crate) fn compare(x: &[f64; 28], master: [f64; 5]) -> Option<Value> {
    let models = models()?;
    let mut scores = json!({"version":"auc-refresh-20261231","active_stop_version":v6_gate::stop_risk_model().version});
    let active = master.into_iter().chain([
        v6_gate::stop_risk_model().predict_proba(&x[..24]),
        v6_gate::big_move_model().predict_proba(&x[..24]),
        v6_gate::triple_barrier_model().predict_proba(&x[..24]),
    ]);
    for ((model, (name, _)), current) in models.iter().zip(INPUTS).zip(active) {
        let features = &x[..model.features.len()];
        let new = if name == "ret_15m" {
            model.predict_raw(features)
        } else {
            model.predict_proba(features)
        };
        if !new.is_finite() || !current.is_finite() {
            return None;
        }
        scores[name] = json!({"active":current,"candidate":new,"candidate_version":model.version});
    }
    Some(scores)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ml_challenger_predicts_all_eight_without_mutating_input() {
        let mut x = [0.; 28];
        x[0] = 62.;
        x[1] = 3.5;
        x[2] = 1.7;
        x[3] = 53.;
        x[15] = f64::NAN;
        let scores = compare(&x, [0.12, 0.35, 0.23, 0.16, -0.03]).unwrap();
        for (name, _) in INPUTS {
            let v = scores[name]["candidate"].as_f64().unwrap();
            assert!(v.is_finite() && (name == "ret_15m" || (0.0..=1.0).contains(&v)));
        }
        assert_eq!(scores["ret_15m"]["active"], -0.03);
        assert!(x[15].is_nan());
        println!("CHALLENGER {}", scores);
    }
}
