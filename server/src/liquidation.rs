use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, RwLock};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

const MIN_LIQ_DUST_USDT: f64 = 10.0;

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

fn parse_json_f64(val: &Value) -> Option<f64> {
    let parsed = match val {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    if parsed.is_finite() {
        Some(parsed)
    } else {
        None
    }
}

fn parse_force_order_json(raw: &str) -> Option<(String, i64, f64)> {
    let root: Value = serde_json::from_str(raw).ok()?;
    let payload = root.get("data").unwrap_or(&root);

    if let Some(ev_type) = payload.get("e").and_then(Value::as_str) {
        if ev_type != "forceOrder" {
            return None;
        }
    }

    let order = payload.get("o")?;
    let symbol = order.get("s")?.as_str()?.trim().to_ascii_uppercase();
    if symbol.is_empty() {
        return None;
    }

    let side = order.get("S")?.as_str()?.trim();
    // Short pozisyon likidasyonu = zorunlu BUY emri ("BUY")
    if !side.eq_ignore_ascii_case("BUY") {
        return None;
    }

    let price = order
        .get("ap")
        .and_then(parse_json_f64)
        .filter(|&v| v > 0.0)
        .or_else(|| order.get("p").and_then(parse_json_f64))?;
    let qty = order
        .get("z")
        .and_then(parse_json_f64)
        .filter(|&v| v > 0.0)
        .or_else(|| order.get("l").and_then(parse_json_f64).filter(|&v| v > 0.0))
        .or_else(|| order.get("q").and_then(parse_json_f64))?;

    if price <= 0.0 || qty <= 0.0 {
        return None;
    }
    let notional_usdt = price * qty;
    if !notional_usdt.is_finite() || notional_usdt < MIN_LIQ_DUST_USDT {
        return None;
    }

    let base = symbol
        .strip_suffix("USDT")
        .or_else(|| symbol.strip_suffix("USDC"))
        .or_else(|| symbol.strip_suffix("BUSD"))
        .unwrap_or(&symbol)
        .to_string();

    let ts_ms = order
        .get("T")
        .and_then(Value::as_i64)
        .or_else(|| payload.get("E").and_then(Value::as_i64))
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

    Some((base, ts_ms, notional_usdt))
}

pub fn spawn_liquidation_listener() -> SharedLiqState {
    let state: SharedLiqState = Arc::new(RwLock::new(HashMap::new()));
    let cloned = state.clone();
    tokio::spawn(async move {
        let urls = [
            "wss://fstream.binance.com/market/ws/!forceOrder@arr",
            "wss://fstream.binance.com/ws/!forceOrder@arr",
        ];
        let mut idx = 0usize;
        let mut logged_first = false;
        loop {
            let url = urls[idx % urls.len()];
            idx = idx.wrapping_add(1);
            match connect_async(url).await {
                Ok((mut ws, _)) => {
                    tracing::info!("Binance Futures Short Liq WS bağlandı: {url}");
                    while let Some(msg) = ws.next().await {
                        match msg {
                            Ok(Message::Ping(payload)) => {
                                let _ = ws.send(Message::Pong(payload)).await;
                            }
                            Ok(Message::Text(txt)) => {
                                let Some((base, ts_ms, notional)) = parse_force_order_json(&txt) else {
                                    continue;
                                };
                                if !logged_first {
                                    logged_first = true;
                                    tracing::info!("İlk Short Liq olayı alındı: {base} ${notional:.0}");
                                }
                                let cutoff = ts_ms - 300_000;
                                if let Ok(mut g) = cloned.write() {
                                    let push_for = |map: &mut HashMap<String, VecDeque<LiqEvent>>, key: String| {
                                        let dq = map.entry(key).or_default();
                                        dq.push_back(LiqEvent {
                                            ts_ms,
                                            notional_usdt: notional,
                                        });
                                        while matches!(dq.front(), Some(f) if f.ts_ms < cutoff) {
                                            dq.pop_front();
                                        }
                                    };
                                    if let Some(stripped) = base.strip_prefix("1000") {
                                        if stripped.len() >= 2 {
                                            push_for(&mut g, stripped.to_string());
                                        }
                                    }
                                    push_for(&mut g, base);
                                }
                            }
                            Ok(Message::Close(_)) => {
                                tracing::warn!("Short Liq WS kapandı ({url}), yeniden bağlanılıyor...");
                                break;
                            }
                            Err(e) => {
                                tracing::warn!("Short Liq WS okuma hatası ({url}): {e}");
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("Short Liq WS bağlantı hatası ({url}): {e}; 5sn sonra tekrar...");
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

#[cfg(test)]
mod tests {
    use super::parse_force_order_json;

    #[test]
    fn parses_raw_and_wrapped_short_liq_and_filters_sell() {
        let raw = r#"{"e":"forceOrder","E":1700000000123,"o":{"s":"1000PEPEUSDT","S":"BUY","p":"0.015","q":"10000","T":1700000000100}}"#;
        let (base, ts, notional) = parse_force_order_json(raw).unwrap();
        assert_eq!(base, "1000PEPE");
        assert_eq!(ts, 1700000000100);
        assert!((notional - 150.0).abs() < 1e-6);

        let wrapped = r#"{"stream":"!forceOrder@arr","data":{"e":"forceOrder","E":1700000001000,"o":{"s":"SOLUSDT","S":"BUY","ap":180.0,"z":2.5,"p":"179.0","q":"2.5","T":1700000000900}}}"#;
        let (b2, ts2, n2) = parse_force_order_json(wrapped).unwrap();
        assert_eq!(b2, "SOL");
        assert_eq!(ts2, 1700000000900);
        assert!((n2 - 450.0).abs() < 1e-6);

        let long_liq = r#"{"e":"forceOrder","o":{"s":"BTCUSDT","S":"SELL","p":"90000","q":"1","T":1700000000100}}"#;
        assert!(parse_force_order_json(long_liq).is_none());
    }
}
