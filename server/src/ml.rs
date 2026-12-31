use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

const FAST_RISER_JSON: &str = include_str!("../assets/master_fast_riser.json");
const EXIT_REVERSAL_JSON: &str = include_str!("../assets/master_exit_reversal.json");
const UP_15M_JSON: &str = include_str!("../assets/master_15m_up.json");
const DN_15M_JSON: &str = include_str!("../assets/master_15m_dn.json");
const RET_15M_JSON: &str = include_str!("../assets/master_15m_ret.json");
const TOP_RANKER_JSON: &str = include_str!("../assets/master_top_ranker.json");
const META_GATE_JSON: &str = include_str!("../assets/master_meta_gate.json");
const DNA_PROFILES_JSON: &str = include_str!("../assets/symbol_dna_profiles.json");
const META_JSON: &str = include_str!("../assets/master_models_meta.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum LgbNode {
    Split {
        split_feature: usize,
        threshold: f64,
        #[serde(default = "default_true")]
        default_left: bool,
        left_child: Box<LgbNode>,
        right_child: Box<LgbNode>,
    },
    Leaf {
        leaf_value: f64,
    },
}

fn default_true() -> bool {
    true
}

impl LgbNode {
    #[inline]
    fn eval(&self, x: &[f64]) -> f64 {
        let mut node = self;
        loop {
            match node {
                LgbNode::Leaf { leaf_value } => return *leaf_value,
                LgbNode::Split {
                    split_feature,
                    threshold,
                    default_left,
                    left_child,
                    right_child,
                } => {
                    let v = x.get(*split_feature).copied().unwrap_or(f64::NAN);
                    let go_left = if v.is_nan() {
                        *default_left
                    } else {
                        v <= *threshold
                    };
                    node = if go_left { left_child } else { right_child };
                }
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CompactModel {
    pub model_name: String,
    pub features: Vec<String>,
    trees: Vec<LgbNode>,
}

impl CompactModel {
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let m: Self = serde_json::from_str(raw).map_err(|e| format!("ML JSON error: {e}"))?;
        if m.trees.is_empty() || m.features.is_empty() {
            return Err("ML model trees or features empty".to_string());
        }
        Ok(m)
    }

    pub fn predict_raw(&self, x: &[f64]) -> f64 {
        if x.len() != self.features.len() {
            return 0.0;
        }
        let mut margin = 0.0_f64;
        for t in &self.trees {
            margin += t.eval(x);
        }
        margin
    }

    pub fn predict_proba(&self, x: &[f64]) -> f64 {
        if x.len() != self.features.len() {
            return 0.5;
        }
        let margin = self.predict_raw(x);
        1.0 / (1.0 + (-margin).exp())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GlobalPrior {
    pub hit1: f64,
    pub stop15: f64,
    pub med_mfe: f64,
    pub med_mae: f64,
    pub rev: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SymbolDna {
    pub sample_count: usize,
    pub hit1_rate: f64,
    pub stop15_rate: f64,
    pub med_mfe_15m: f64,
    pub med_mae_15m: f64,
    pub rev_rate: f64,
    pub exit_threshold_override: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
struct DnaStore {
    global_prior: GlobalPrior,
    symbols: HashMap<String, SymbolDna>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MasterModelsMeta {
    pub trained_at: String,
    pub raw_rows: usize,
    pub episodes: usize,
    pub symbols: usize,
    pub oos_auc_fast_riser: f64,
    pub oos_auc_exit_reversal: f64,
    pub oos_auc_15m_up: f64,
    pub oos_auc_15m_dn: f64,
    pub oos_rmse_15m_ret: f64,
    pub oos_corr_15m_ret: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Forecast15m {
    pub last_price: f64,
    pub pred_ret_pct: f64,
    pub target_price: f64,
    pub p_up: f64,
    pub p_flat: f64,
    pub p_dn: f64,
    pub p_fast_riser: f64,
    pub p_exit_rev: f64,
    pub rank_score: Option<f64>,
    pub meta_prob: Option<f64>,
    pub gate_label: String,
    pub dna: SymbolDna,
}

#[derive(Debug, Clone, Default)]
pub struct LiveFeatureInput {
    pub score: f64,
    pub ch24: f64,
    pub rsi14: f64,
    pub adx14: f64,
    pub chop14: f64,
    pub quote_vol_24h_try: f64,
    pub atr14_pct: f64,
    pub adr14_pct: f64,
    pub dist_ema: f64,
    pub market_breadth_up_pct: f64,
    pub taker_buy_pct_last: f64,
    pub cvd_20_pct: f64,
    pub vol_zscore_20: f64,
}

pub struct MasterBundle {
    pub fast_riser: CompactModel,
    pub exit_reversal: CompactModel,
    pub up_15m: CompactModel,
    pub dn_15m: CompactModel,
    pub ret_15m: CompactModel,
    pub top_ranker: CompactModel,
    pub meta_gate: CompactModel,
    dna: DnaStore,
    pub meta: MasterModelsMeta,
}

impl MasterBundle {
    fn from_embedded() -> Self {
        Self {
            fast_riser: CompactModel::from_json_str(FAST_RISER_JSON).expect("master_fast_riser"),
            exit_reversal: CompactModel::from_json_str(EXIT_REVERSAL_JSON)
                .expect("master_exit_reversal"),
            up_15m: CompactModel::from_json_str(UP_15M_JSON).expect("master_15m_up"),
            dn_15m: CompactModel::from_json_str(DN_15M_JSON).expect("master_15m_dn"),
            ret_15m: CompactModel::from_json_str(RET_15M_JSON).expect("master_15m_ret"),
            top_ranker: CompactModel::from_json_str(TOP_RANKER_JSON).expect("master_top_ranker"),
            meta_gate: CompactModel::from_json_str(META_GATE_JSON).expect("master_meta_gate"),
            dna: serde_json::from_str(DNA_PROFILES_JSON).expect("symbol_dna_profiles"),
            meta: serde_json::from_str(META_JSON).expect("master_models_meta"),
        }
    }

    pub fn predict_top_ranker(&self, x28: &[f64; 28]) -> f64 {
        self.top_ranker.predict_raw(x28)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn predict_meta_gate(
        &self,
        pred_fast_riser: f64,
        pred_exit_reversal: f64,
        pred_15m_up: f64,
        pred_15m_dn: f64,
        pred_15m_ret: f64,
        pred_top_ranker: f64,
        v6_stop_risk: f64,
        atr14_pct: f64,
        spread_pct: f64,
        market_breadth_up_pct: f64,
    ) -> f64 {
        let x10 = [
            pred_fast_riser,
            pred_exit_reversal,
            pred_15m_up,
            pred_15m_dn,
            pred_15m_ret,
            pred_top_ranker,
            v6_stop_risk,
            atr14_pct,
            spread_pct,
            market_breadth_up_pct,
        ];
        self.meta_gate.predict_proba(&x10).clamp(0.0, 1.0)
    }

    pub fn compute_meta_prob(
        &self,
        fc: &Forecast15m,
        v6_stop_risk: f64,
        spread_pct: f64,
        atr14_pct: f64,
        market_breadth_up_pct: f64,
    ) -> Option<f64> {
        let rank_score = fc.rank_score?;
        Some(self.predict_meta_gate(
            fc.p_fast_riser,
            fc.p_exit_rev,
            fc.p_up,
            fc.p_dn,
            fc.pred_ret_pct,
            rank_score,
            v6_stop_risk,
            atr14_pct,
            spread_pct,
            market_breadth_up_pct,
        ))
    }

    pub fn dna_for(&self, sym: &str) -> SymbolDna {
        let norm = sym.replace('_', "").to_uppercase();
        if let Some(d) = self.dna.symbols.get(&norm) {
            return d.clone();
        }
        SymbolDna {
            sample_count: 0,
            hit1_rate: self.dna.global_prior.hit1,
            stop15_rate: self.dna.global_prior.stop15,
            med_mfe_15m: self.dna.global_prior.med_mfe,
            med_mae_15m: self.dna.global_prior.med_mae,
            rev_rate: self.dna.global_prior.rev,
            exit_threshold_override: None,
        }
    }

    fn build_feature_vec(&self, features: &[String], inp: &LiveFeatureInput, dna: &SymbolDna) -> Vec<f64> {
        features
            .iter()
            .map(|name| match name.as_str() {
                "score" => inp.score,
                "ch24" => inp.ch24,
                "h60_up" => 1.0,
                "h60_prob" => 0.55,
                "rsi14" => inp.rsi14,
                "adx14" => inp.adx14,
                "chop14" => inp.chop14,
                "mfi14" => inp.rsi14,
                "cmf20" => (inp.taker_buy_pct_last - 0.5) * 0.4,
                "cci20" => (inp.rsi14 - 50.0) * 3.0,
                "vol_zscore_20" => inp.vol_zscore_20,
                "corr_btc_60" => 0.4,
                "rs_vs_btc_24h" => inp.ch24,
                "quote_vol_24h_try" => inp.quote_vol_24h_try,
                "atr14_pct" => inp.atr14_pct,
                "adr14_pct" => inp.adr14_pct,
                "dist_ema" => inp.dist_ema,
                "dist_poc_pct" => inp.dist_ema * 0.5,
                "spot_fut_basis_pct" | "funding_rate_pct" | "oi_value_usdt" => f64::NAN,
                "market_breadth_up_pct" => inp.market_breadth_up_pct,
                "taker_buy_pct_last" => inp.taker_buy_pct_last,
                "cvd_20_pct" => inp.cvd_20_pct,
                "sym_hit1_rate" => dna.hit1_rate,
                "sym_stop15_rate" => dna.stop15_rate,
                "sym_med_mfe_15m" => dna.med_mfe_15m,
                "sym_rev_rate" => dna.rev_rate,
                _ => 0.0,
            })
            .collect()
    }

    pub fn predict_15m(&self, sym: &str, last_price: f64, inp: &LiveFeatureInput) -> Forecast15m {
        let dna = self.dna_for(sym);
        let x_up = self.build_feature_vec(&self.up_15m.features, inp, &dna);
        let x_dn = self.build_feature_vec(&self.dn_15m.features, inp, &dna);
        let x_ret = self.build_feature_vec(&self.ret_15m.features, inp, &dna);
        let x_fast = self.build_feature_vec(&self.fast_riser.features, inp, &dna);
        let x_rev = self.build_feature_vec(&self.exit_reversal.features, inp, &dna);
        let x_rank = self.build_feature_vec(&self.top_ranker.features, inp, &dna);

        let p_up = self.up_15m.predict_proba(&x_up).clamp(0.01, 0.99);
        let p_dn = self.dn_15m.predict_proba(&x_dn).clamp(0.01, 0.99);
        let raw_ret = self.ret_15m.predict_raw(&x_ret).clamp(-8.0, 8.0);
        let p_fast = self.fast_riser.predict_proba(&x_fast).clamp(0.01, 0.99);
        let p_rev = self.exit_reversal.predict_proba(&x_rev).clamp(0.01, 0.99);
        let rank_score = Some(self.top_ranker.predict_raw(&x_rank));

        let edge = (p_up - p_dn).clamp(-1.0, 1.0);
        let pred_ret_pct = (0.55 * raw_ret + 0.45 * (edge * 1.4)).clamp(-6.0, 6.0);
        let target_price = if last_price > 0.0 {
            last_price * (1.0 + pred_ret_pct / 100.0)
        } else {
            0.0
        };
        let p_flat = (1.0 - (p_up + p_dn) * 0.72).clamp(0.05, 0.85);
        let gate_label = if p_up >= 0.42 && p_up > p_dn * 1.35 && pred_ret_pct >= 0.15 {
            "ALIM YÖNLÜ"
        } else if p_dn >= 0.40 && p_dn > p_up * 1.35 && pred_ret_pct <= -0.15 {
            "DÜŞÜŞ RİSKİ"
        } else {
            "NÖTR"
        };

        Forecast15m {
            last_price,
            pred_ret_pct,
            target_price,
            p_up,
            p_flat,
            p_dn,
            p_fast_riser: p_fast,
            p_exit_rev: p_rev,
            rank_score,
            meta_prob: None,
            gate_label: gate_label.to_string(),
            dna,
        }
    }

    pub fn predict_15m_from_snapshot(
        &self,
        snap: &crate::scanner::TechSnapshot,
        h60_up: f64,
        h60_prob: f64,
    ) -> Forecast15m {
        let dna = self.dna_for(&snap.symbol);
        let x28 = extract_28_with_dna(snap, h60_up, h60_prob, &dna);

        let p_fast_riser = self.fast_riser.predict_proba(&x28).clamp(0.0, 1.0);
        let p_exit_rev = self.exit_reversal.predict_proba(&x28).clamp(0.0, 1.0);
        let model_up = self.up_15m.predict_proba(&x28);
        let model_dn = self.dn_15m.predict_proba(&x28);
        let model_ret = self.ret_15m.predict_raw(&x28);
        let rank_val = self.predict_top_ranker(&x28);
        let v6_stop_risk = crate::v6_gate::stop_risk_model().predict_proba(&x28[..24]);
        let meta_val = self.predict_meta_gate(
            p_fast_riser,
            p_exit_rev,
            model_up,
            model_dn,
            model_ret,
            rank_val,
            v6_stop_risk,
            snap.atr14_pct,
            snap.spread_pct.filter(|v| v.is_finite()).unwrap_or(f64::NAN),
            snap.market_breadth_up_pct,
        );

        let raw_up = model_up.clamp(0.01, 0.99);
        let raw_dn = model_dn.clamp(0.01, 0.99);
        let pred_ret_pct = model_ret.clamp(-6.0, 6.0);
        let raw_flat = (1.0 - 0.55 * (raw_up + raw_dn)).clamp(0.10, 0.85);
        let sum = raw_up + raw_dn + raw_flat;
        let p_up = raw_up / sum;
        let p_dn = raw_dn / sum;
        let p_flat = raw_flat / sum;

        let target_price = if snap.last_close > 0.0 {
            snap.last_close * (1.0 + pred_ret_pct / 100.0)
        } else {
            0.0
        };
        let gate_label = if p_up >= 0.45 && p_fast_riser >= 0.48 && p_dn <= 0.30 {
            "ALIM"
        } else if p_dn >= 0.46 || p_exit_rev >= 0.62 {
            "DÜŞÜŞ"
        } else {
            "NÖTR"
        };

        Forecast15m {
            last_price: snap.last_close,
            pred_ret_pct,
            target_price,
            p_up,
            p_flat,
            p_dn,
            p_fast_riser,
            p_exit_rev,
            rank_score: Some(rank_val),
            meta_prob: Some(meta_val),
            gate_label: gate_label.to_string(),
            dna,
        }
    }
}

pub fn extract_28_with_dna(
    snap: &crate::scanner::TechSnapshot,
    h60_up: f64,
    h60_prob: f64,
    dna: &SymbolDna,
) -> [f64; 28] {
    let x24 = crate::v6_gate::extract_features_from_snapshot(snap, h60_up, h60_prob);
    let mut x28 = [0.0_f64; 28];
    x28[..24].copy_from_slice(&x24);
    x28[24] = dna.hit1_rate;
    x28[25] = dna.stop15_rate;
    x28[26] = dna.med_mfe_15m;
    x28[27] = dna.rev_rate;
    x28
}

pub fn bundle() -> &'static MasterBundle {
    static B: OnceLock<MasterBundle> = OnceLock::new();
    B.get_or_init(MasterBundle::from_embedded)
}

pub(crate) fn compare_challenger(snap:&crate::scanner::TechSnapshot, up:f64, prob:f64) -> Option<serde_json::Value> {
    let g = bundle();
    let dna = g.dna_for(&snap.symbol);
    let x = extract_28_with_dna(snap,up,prob,&dna);
    let active = [g.fast_riser.predict_proba(&x),g.exit_reversal.predict_proba(&x),
        g.up_15m.predict_proba(&x),g.dn_15m.predict_proba(&x),g.ret_15m.predict_raw(&x)];
    crate::ml_challenger::compare(&x,active)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_platform_forecast_fixture() {
        let mut snap = crate::scanner::TechSnapshot::default();
        snap.symbol = "HOMETRY".to_string();
        snap.last_close = 0.469;
        snap.score = 72;
        snap.ch24 = 6.5;
        snap.rsi14 = 64.;
        snap.adx14 = 31.;
        snap.vol_zscore_20 = 2.4;
        snap.quote_vol_24h_try = 45_000_000.;
        snap.atr14_pct = 0.65;
        snap.dist_ema = 1.8;
        snap.taker_buy_pct_last = 58.;
        let sr = crate::v6_gate::compute_opportunity_score(&snap, 1.2, 62.).stop_risk_prob;
        let forecast = bundle().predict_15m_from_snapshot(&snap, 1.2, 62.);
        let output = [sr, forecast.p_fast_riser, forecast.pred_ret_pct, forecast.p_up, forecast.p_dn,
            forecast.p_exit_rev, forecast.rank_score.unwrap(), forecast.meta_prob.unwrap()];
        // Golden output from the Windows runtime with the December 31 AUC package.
        let expected = [0.09854381768748534, 0.1481523981051553, 0.039997061697991186,
            0.18305159273197957, 0.24492661841565233, 0.24221114672635766,
            -0.06263447142888638, 0.207273943382116];
        for (actual, target) in output.iter().zip(expected) {
            assert!((actual - target).abs() < 1e-10);
        }
        println!("ML_PARITY {output:?}");
    }

    #[test]
    fn embedded_master_models_load_and_predict() {
        let b = bundle();
        assert!(b.meta.symbols >= 200);
        let f = b.predict_15m(
            "HOMETRY",
            0.45,
            &LiveFeatureInput {
                score: 62.0,
                ch24: 5.5,
                rsi14: 61.0,
                adx14: 34.0,
                chop14: 44.0,
                quote_vol_24h_try: 45_000_000.0,
                atr14_pct: 1.1,
                adr14_pct: 4.5,
                dist_ema: 0.7,
                market_breadth_up_pct: 58.0,
                taker_buy_pct_last: 0.62,
                cvd_20_pct: 14.0,
                vol_zscore_20: 1.9,
            },
        );
        assert!(f.p_up > 0.0 && f.p_up < 1.0);
        assert!(f.p_fast_riser > 0.0 && f.p_fast_riser < 1.0);
        assert!(f.rank_score.is_some_and(f64::is_finite));
        assert!(f.meta_prob.is_none());
        let mp = b
            .compute_meta_prob(&f, 0.10, 0.12, 1.1, 58.0)
            .expect("meta prob computed");
        assert!(mp > 0.0 && mp < 1.0 && mp.is_finite());
    }

    #[test]
    fn top_ranker_and_meta_gate_load_and_predict_from_snapshot() {
        let b = bundle();
        assert_eq!(b.top_ranker.features.len(), 28);
        assert_eq!(b.meta_gate.features.len(), 10);
        assert_eq!(
            b.meta_gate.features,
            vec![
                "pred_fast_riser",
                "pred_exit_reversal",
                "pred_15m_up",
                "pred_15m_dn",
                "pred_15m_ret",
                "pred_top_ranker",
                "v6_stop_risk",
                "atr14_pct",
                "spread_pct",
                "market_breadth_up_pct",
            ]
        );

        let mut snap = crate::scanner::TechSnapshot::default();
        snap.symbol = "HOMETRY".to_string();
        snap.last_close = 0.45;
        snap.score = 68;
        snap.ch24 = 5.2;
        snap.rsi14 = 61.0;
        snap.adx14 = 32.0;
        snap.chop14 = 42.0;
        snap.atr14_pct = 0.95;
        snap.spread_pct = Some(0.11);
        snap.market_breadth_up_pct = 59.0;
        snap.quote_vol_24h_try = 35_000_000.0;

        let dna = b.dna_for(&snap.symbol);
        let x28 = extract_28_with_dna(&snap, 2.2, 60.0, &dna);
        let raw_rank = b.predict_top_ranker(&x28);
        assert!(raw_rank.is_finite());
        assert!((raw_rank - b.top_ranker.predict_raw(&x28)).abs() < 1e-12);

        let fc = b.predict_15m_from_snapshot(&snap, 2.2, 60.0);
        assert_eq!(fc.rank_score, Some(raw_rank));
        let mp = fc.meta_prob.expect("snapshot forecast includes meta_prob");
        assert!(mp > 0.0 && mp < 1.0 && mp.is_finite());
    }
}
