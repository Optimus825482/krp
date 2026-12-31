//! Binance TR depth feed for Paper model inputs, sampled on the training archive cadence.

use crate::{
    aggressive_paper_ml::{self, DepthQuote},
    market::AppRuntime,
};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

fn levels(value: &Value) -> Option<Vec<(f64, f64)>> {
    value
        .as_array()?
        .iter()
        .take(5)
        .map(|entry| {
            Some((
                crate::binance_tr::number(entry.get(0)?)?,
                crate::binance_tr::number(entry.get(1)?)?,
            ))
        })
        .collect()
}

fn parse_message(text: &str, now_ms: i64) -> Option<(String, DepthQuote)> {
    let message: Value = serde_json::from_str(text).ok()?;
    let symbol = message
        .get("stream")?
        .as_str()?
        .strip_suffix("@depth5")?
        .to_ascii_uppercase();
    let quote = message.get("data")?;
    Some((
        symbol,
        DepthQuote::new(
            now_ms,
            &levels(quote.get("bids")?)?,
            &levels(quote.get("asks")?)?,
        )?,
    ))
}

pub(crate) async fn run(rt: Arc<AppRuntime>) {
    let initial_delay = Duration::from_secs(5);
    let mut retry = initial_delay;
    loop {
        let symbols: BTreeSet<String> = rt
            .tr_symbols
            .read()
            .await
            .iter()
            .map(|symbol| symbol.replace('_', "").to_ascii_uppercase())
            .filter(|symbol| symbol.ends_with("TRY"))
            .collect();
        if symbols.is_empty() {
            tokio::time::sleep(initial_delay).await;
            continue;
        }
        let connection = tokio::time::timeout(
            Duration::from_secs(8),
            connect_async("wss://stream-cloud.binance.tr/stream"),
        )
        .await;
        if let Ok(Ok((mut ws, _))) = connection {
            let subscriptions: Vec<_> = symbols
                .iter()
                .map(|symbol| format!("{}@depth5", symbol.to_ascii_lowercase()))
                .collect();
            let request = json!({"method": "SUBSCRIBE", "params": subscriptions, "id": 1});
            if ws
                .send(Message::Text(request.to_string().into()))
                .await
                .is_ok()
            {
                let mut batch = HashMap::new();
                let mut flush = tokio::time::interval(Duration::from_secs(10));
                let refresh = tokio::time::sleep(Duration::from_secs(600));
                tokio::pin!(refresh);
                let mut watchdog = Instant::now();
                loop {
                    tokio::select! {
                        _ = &mut refresh => break,
                        _ = flush.tick() => {
                            if watchdog.elapsed() > Duration::from_secs(40) { break; }
                            aggressive_paper_ml::record_quotes(Utc::now().timestamp_millis(), std::mem::take(&mut batch));
                        }
                        item = ws.next() => {
                            match item {
                                Some(Ok(Message::Text(text))) => {
                                    if let Some((symbol, quote)) = parse_message(text.as_str(), Utc::now().timestamp_millis()) {
                                        if symbols.contains(&symbol) {
                                            watchdog = Instant::now();
                                            retry = initial_delay;
                                            batch.insert(symbol, quote);
                                        }
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    if ws.send(Message::Pong(payload)).await.is_err() { break; }
                                }
                                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                                _ => {}
                            }
                        }
                    }
                }
                aggressive_paper_ml::record_quotes(Utc::now().timestamp_millis(), batch);
            }
        }
        tokio::time::sleep(retry).await;
        retry = (retry * 2).min(Duration::from_secs(180));
    }
}

#[cfg(test)]
mod tests {
    use super::parse_message;

    #[test]
    fn aggressive_depth_accepts_sorted_partial_depth_and_rejects_crossed_books() {
        let packet = r#"{"stream":"hometry@depth5","data":{"bids":[["99.9","10"],["99.8","4"]],"asks":[["100","2"],["100.1","4"]]}}"#;
        assert_eq!(parse_message(packet, 7_000).unwrap().0, "HOMETRY");
        assert!(parse_message(&packet.replace("99.9", "100.2"), 7_000).is_none());
    }
}
