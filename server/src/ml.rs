use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

const FAST_RISER_JSON: &str = include_str!("../assets/master_fast_riser.json");
const EXIT_REVERSAL_JSON: &str = include_str!("../assets/master_exit_reversal.json");
const UP_15M_JSON: &str = include_str!("../assets/master_15m_up.json");
const DN_15M_JSON: &str = include_str!("../assets/master_15m_dn.json");
const RET_15M_JSON: &str = include_str!("../assets/master_15m_ret.json");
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
            dna: serde_json::from_str(DNA_PROFILES_JSON).expect("symbol_dna_profiles"),
            meta: serde_json::from_str(META_JSON).expect("master_models_meta"),
        }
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

        let p_up = self.up_15m.predict_proba(&x_up).clamp(0.01, 0.99);
        let p_dn = self.dn_15m.predict_proba(&x_dn).clamp(0.01, 0.99);
        let raw_ret = self.ret_15m.predict_raw(&x_ret).clamp(-8.0, 8.0);
        let p_fast = self.fast_riser.predict_proba(&x_fast).clamp(0.01, 0.99);
        let p_rev = self.exit_reversal.predict_proba(&x_rev).clamp(0.01, 0.99);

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
        let x24 = crate::v6_gate::extract_features_from_snapshot(snap, h60_up, h60_prob);
        let mut x28 = [0.0_f64; 28];
        x28[..24].copy_from_slice(&x24);
        x28[24] = dna.hit1_rate;
        x28[25] = dna.stop15_rate;
        x28[26] = dna.med_mfe_15m;
        x28[27] = dna.rev_rate;

        let p_fast_riser = self.fast_riser.predict_proba(&x28).clamp(0.0, 1.0);
        let p_exit_rev = self.exit_reversal.predict_proba(&x28).clamp(0.0, 1.0);
        let raw_up = self.up_15m.predict_proba(&x28).clamp(0.01, 0.99);
        let raw_dn = self.dn_15m.predict_proba(&x28).clamp(0.01, 0.99);
        let pred_ret_pct = self.ret_15m.predict_raw(&x28).clamp(-6.0, 6.0);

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
        } else if p_dn >= 0.42 || p_exit_rev >= 0.55 {
            "RİSK"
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
            gate_label: gate_label.to_string(),
            dna,
        }
    }
}

pub fn bundle() -> &'static MasterBundle {
    static B: OnceLock<MasterBundle> = OnceLock::new();
    B.get_or_init(MasterBundle::from_embedded)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
