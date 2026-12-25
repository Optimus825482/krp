use futures_util::StreamExt;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, RwLock};
use tokio_tungstenite::connect_async;

#[derive(Debug, Clone)]
pub struct LiqEvent {
    pub ts_ms: i64,
    pub notional_usdt: f64,
}

#[derive(Debug, Clone, Default)]
pub struct ShortLiqSummary {
    pub total_5m_usdt: f64,
    pub total_5m_count: usize,
    pub per_symbol_5m: HashMap<String, (f64, usize)>,
}

pub type SharedLiqState = Arc<RwLock<HashMap<String, VecDeque<LiqEvent>>>>;

#[derive(Deserialize)]
struct ForceOrderMsg {
    o: Option<ForceOrderDetail>,
}

#[derive(Deserialize)]
struct ForceOrderDetail {
    s: String,
    #[serde(rename = "S")]
    side: String,
    p: String,
    q: String,
    #[serde(rename = "T")]
    ts: Option<i64>,
}

pub fn spawn_liquidation_listener() -> SharedLiqState {
    let state: SharedLiqState = Arc::new(RwLock::new(HashMap::new()));
    let cloned = state.clone();
    tokio::spawn(async move {
        let url = "wss://fstream.binance.com/ws/!forceOrder@arr";
        loop {
            match connect_async(url).await {
                Ok((mut ws, _)) => {
                    tracing::info!("Binance Futures Short Liq WS bağlandı.");
                    while let Some(msg) = ws.next().await {
                        let Ok(m) = msg else { break };
                        let tokio_tungstenite::tungstenite::Message::Text(txt) = m else {
                            continue;
                        };
                        let Ok(ev) = serde_json::from_str::<ForceOrderMsg>(&txt) else {
                            continue;
                        };
                        let Some(o) = ev.o else { continue };
                        // Short pozisyon likidasyonu = zorunlu BUY emri ("BUY")
                        if o.side != "BUY" {
                            continue;
                        }
                        let px: f64 = o.p.parse().unwrap_or(0.0);
                        let qty: f64 = o.q.parse().unwrap_or(0.0);
                        let notional = px * qty;
                        if notional <= 0.0 || !notional.is_finite() {
                            continue;
                        }
                        let base = o
                            .s
                            .strip_suffix("USDT")
                            .or_else(|| o.s.strip_suffix("BUSD"))
                            .unwrap_or(&o.s)
                            .to_uppercase();
                        let now_ms = o.ts.unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
                        let cutoff = now_ms - 300_000;
                        if let Ok(mut g) = cloned.write() {
                            let dq = g.entry(base).or_default();
                            dq.push_back(LiqEvent {
                                ts_ms: now_ms,
                                notional_usdt: notional,
                            });
                            while matches!(dq.front(), Some(f) if f.ts_ms < cutoff) {
                                dq.pop_front();
                            }
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("Short Liq WS bağlantı hatası: {e}; 5sn sonra tekrar...");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    state
}

pub fn snapshot_5m(state: &SharedLiqState) -> ShortLiqSummary {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let cutoff = now_ms - 300_000;
    let mut out = ShortLiqSummary::default();
    if let Ok(mut g) = state.write() {
        g.retain(|_, dq| {
            while matches!(dq.front(), Some(f) if f.ts_ms < cutoff) {
                dq.pop_front();
            }
            !dq.is_empty()
        });
        for (base, dq) in g.iter() {
            let sum: f64 = dq.iter().map(|e| e.notional_usdt).sum();
            let cnt = dq.len();
            if sum > 0.0 {
                out.total_5m_usdt += sum;
                out.total_5m_count += cnt;
                out.per_symbol_5m.insert(base.clone(), (sum, cnt));
            }
        }
    }
    out
}
