use hmac::{Hmac, Mac};
use serde::Serialize;
use serde_json::Value;
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::OnceLock;
use tokio::sync::RwLock;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy)]
pub struct SymbolFilter {
    pub step_size: f64,
    pub tick_size: f64,
}

impl Default for SymbolFilter {
    fn default() -> Self {
        Self {
            step_size: 0.0001,
            tick_size: 0.0001,
        }
    }
}

fn filter_cache() -> &'static RwLock<HashMap<String, SymbolFilter>> {
    static C: OnceLock<RwLock<HashMap<String, SymbolFilter>>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn format_step(val: f64, step: f64, floor_mode: bool) -> String {
    if step <= 0.0 || !step.is_finite() {
        return format!("{val:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string();
    }
    let ratio = val / step;
    let units = if floor_mode {
        (ratio + 1e-9).floor()
    } else {
        ratio.round()
    };
    let adjusted = (units * step).max(0.0);
    let decimals = (-step.log10()).ceil().clamp(0.0, 8.0) as usize;
    format!("{adjusted:.decimals$}")
}

pub async fn get_symbol_filter(client: &reqwest::Client, tr_sym: &str) -> SymbolFilter {
    if let Some(f) = filter_cache().read().await.get(tr_sym).copied() {
        return f;
    }
    let mut loaded = HashMap::new();
    if let Ok(resp) = client
        .get("https://www.binance.tr/open/v1/common/symbols")
        .send()
        .await
    {
        if let Ok(v) = resp.json::<Value>().await {
            if let Some(arr) = v.pointer("/data/list").and_then(|x| x.as_array()) {
                for s in arr {
                    let Some(sym) = s.get("symbol").and_then(|x| x.as_str()) else {
                        continue;
                    };
                    let mut step_size = 0.0001;
                    let mut tick_size = 0.0001;
                    if let Some(flts) = s.get("filters").and_then(|x| x.as_array()) {
                        for f in flts {
                            let ft = f.get("filterType").and_then(|x| x.as_str()).unwrap_or("");
                            if ft == "LOT_SIZE" {
                                step_size = f
                                    .get("stepSize")
                                    .and_then(|x| x.as_str())
                                    .and_then(|n| n.parse().ok())
                                    .unwrap_or(step_size);
                            } else if ft == "PRICE_FILTER" {
                                tick_size = f
                                    .get("tickSize")
                                    .and_then(|x| x.as_str())
                                    .and_then(|n| n.parse().ok())
                                    .unwrap_or(tick_size);
                            }
                        }
                    }
                    loaded.insert(sym.to_string(), SymbolFilter { step_size, tick_size });
                }
            }
        }
    }
    if !loaded.is_empty() {
        let mut g = filter_cache().write().await;
        *g = loaded;
        return g.get(tr_sym).copied().unwrap_or_default();
    }
    SymbolFilter::default()
}

#[derive(Debug, Clone, Serialize)]
pub struct TrAssetBalance {
    pub asset: String,
    pub free: f64,
    pub locked: f64,
    pub try_value: f64,
    pub avg_cost: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrOpenOrder {
    pub order_id: String,
    pub symbol: String,
    pub side: String,
    pub price: f64,
    pub orig_qty: f64,
    pub executed_qty: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrTradeRecord {
    pub order_id: String,
    pub symbol: String,
    pub side: String,
    pub price: f64,
    pub executed_qty: f64,
    pub quote_qty: f64,
    pub status: String,
    pub time_wall: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrAccountSummary {
    pub configured: bool,
    pub free_try: f64,
    pub total_try_estimate: f64,
    pub balances: Vec<TrAssetBalance>,
    pub open_orders: Vec<TrOpenOrder>,
    pub error: Option<String>,
}

pub fn to_tr_symbol(sym: &str) -> String {
    let up = sym.trim().to_uppercase();
    if up.contains('_') {
        return up;
    }
    if let Some(base) = up.strip_suffix("TRY") {
        return format!("{base}_TRY");
    }
    format!("{up}_TRY")
}

async fn signed_request(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    is_post: bool,
    path: &str,
    params: &[(&str, String)],
) -> Result<Value, String> {
    let ts = chrono::Utc::now().timestamp_millis();
    let mut all: Vec<(&str, String)> = params.to_vec();
    all.push(("timestamp", ts.to_string()));
    all.push(("recvWindow", "5000".to_string()));

    let qs = all
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    let mut mac = HmacSha256::new_from_slice(api_secret.as_bytes()).expect("hmac");
    mac.update(qs.as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    let full_qs = format!("{qs}&signature={sig}");

    let req = if is_post {
        client
            .post(format!("https://www.binance.tr{path}"))
            .header("X-MBX-APIKEY", api_key)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(full_qs)
    } else {
        client
            .get(format!("https://www.binance.tr{path}?{full_qs}"))
            .header("X-MBX-APIKEY", api_key)
    };

    let resp = req.send().await.map_err(|e| format!("Binance TR ağ hatası: {e}"))?;
    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("Binance TR JSON hatası: {e}"))?;
    let code = v.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
    if code != 0 {
        let msg = v
            .get("msg")
            .and_then(|m| m.as_str())
            .unwrap_or("Bilinmeyen API hatası");
        return Err(format!("Binance TR ({code}): {msg}"));
    }
    Ok(v)
}

pub async fn fetch_account_summary(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    live_prices: &HashMap<String, f64>,
) -> TrAccountSummary {
    if api_key.trim().is_empty() || api_secret.trim().is_empty() {
        return TrAccountSummary {
            configured: false,
            free_try: 0.0,
            total_try_estimate: 0.0,
            balances: Vec::new(),
            open_orders: Vec::new(),
            error: Some("Ayarlar sekmesinden Binance TR API Key / Secret ekleyin.".to_string()),
        };
    }

    match signed_request(client, api_key, api_secret, false, "/open/v1/account/spot", &[]).await {
        Ok(v) => {
            let mut free_try = 0.0;
            let mut total_try_estimate = 0.0;
            let mut balances = Vec::new();
            if let Some(arr) = v.pointer("/data/accountAssets").and_then(|x| x.as_array()) {
                for item in arr {
                    let asset = item
                        .get("asset")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let free: f64 = item
                        .get("free")
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0.0);
                    let locked: f64 = item
                        .get("locked")
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0.0);
                    let tot = free + locked;
                    if tot <= 0.0 {
                        continue;
                    }
                    let try_value = if asset == "TRY" {
                        free_try = free;
                        tot
                    } else {
                        let px = live_prices
                            .get(&format!("{asset}TRY"))
                            .copied()
                            .unwrap_or(0.0);
                        tot * px
                    };
                    total_try_estimate += try_value;
                    if asset != "TRY" && try_value >= 1.0 || asset == "TRY" {
                        balances.push(TrAssetBalance {
                            asset,
                            free,
                            locked,
                            try_value,
                            avg_cost: None,
                        });
                    }
                }
            }
            balances.sort_by(|a, b| b.try_value.partial_cmp(&a.try_value).unwrap());
            for b in &mut balances {
                if b.asset != "TRY" && b.try_value >= 50.0 {
                    if let Ok(trades) = list_recent_trades(client, api_key, api_secret, &b.asset).await {
                        let mut sum_qty = 0.0;
                        let mut sum_quote = 0.0;
                        for t in trades {
                            if t.side == "ALIŞ" && t.executed_qty > 0.0 && t.quote_qty > 0.0 {
                                sum_qty += t.executed_qty;
                                sum_quote += t.quote_qty;
                                if sum_qty >= (b.free + b.locked) * 0.98 {
                                    break;
                                }
                            }
                        }
                        if sum_qty > 0.0 {
                            b.avg_cost = Some(sum_quote / sum_qty);
                        }
                    }
                }
            }
            let open_orders = list_open_orders(client, api_key, api_secret, None)
                .await
                .unwrap_or_default();
            TrAccountSummary {
                configured: true,
                free_try,
                total_try_estimate,
                balances,
                open_orders,
                error: None,
            }
        }
        Err(e) => TrAccountSummary {
            configured: true,
            free_try: 0.0,
            total_try_estimate: 0.0,
            balances: Vec::new(),
            open_orders: Vec::new(),
            error: Some(e),
        },
    }
}

pub async fn list_open_orders(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: Option<&str>,
) -> Result<Vec<TrOpenOrder>, String> {
    let mut params = vec![("type", "1".to_string())];
    if let Some(s) = symbol {
        params.push(("symbol", to_tr_symbol(s)));
    }
    let v = signed_request(client, api_key, api_secret, false, "/open/v1/orders", &params).await?;
    let mut out = Vec::new();
    if let Some(arr) = v.pointer("/data/list").and_then(|x| x.as_array()) {
        for o in arr {
            let order_id = o
                .get("orderId")
                .and_then(|x| x.as_str().map(|s| s.to_string()).or_else(|| x.as_i64().map(|n| n.to_string())))
                .unwrap_or_default();
            let sym = o.get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let side_num = o.get("side").and_then(|x| x.as_i64()).unwrap_or(0);
            let side = if side_num == 0 { "ALIŞ" } else { "SATIŞ" }.to_string();
            let pf = |k: &str| -> f64 {
                o.get(k)
                    .and_then(|x| x.as_str())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0)
            };
            out.push(TrOpenOrder {
                order_id,
                symbol: sym,
                side,
                price: pf("price"),
                orig_qty: pf("origQty"),
                executed_qty: pf("executedQty"),
            });
        }
    }
    Ok(out)
}

pub async fn list_recent_trades(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
) -> Result<Vec<TrTradeRecord>, String> {
    if api_key.trim().is_empty() || api_secret.trim().is_empty() {
        return Ok(Vec::new());
    }
    let tr_sym = to_tr_symbol(symbol);
    let v = signed_request(
        client,
        api_key,
        api_secret,
        false,
        "/open/v1/orders",
        &[("symbol", tr_sym), ("limit", "25".to_string())],
    )
    .await?;
    let mut out = Vec::new();
    if let Some(arr) = v.pointer("/data/list").and_then(|x| x.as_array()) {
        for o in arr {
            let order_id = o
                .get("orderId")
                .and_then(|x| x.as_str().map(|s| s.to_string()).or_else(|| x.as_i64().map(|n| n.to_string())))
                .unwrap_or_default();
            let sym = o.get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let side = if o.get("side").and_then(|x| x.as_i64()).unwrap_or(0) == 0 {
                "ALIŞ"
            } else {
                "SATIŞ"
            }
            .to_string();
            let pf = |k: &str| -> f64 {
                o.get(k)
                    .and_then(|x| x.as_str())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0)
            };
            let ts_ms = o.get("createTime").and_then(|x| x.as_i64()).unwrap_or(0);
            let time_wall = chrono::DateTime::from_timestamp_millis(ts_ms)
                .map(|dt| {
                    dt.with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_else(|| "--".to_string());
            let status_code = o.get("status").and_then(|x| x.as_i64()).unwrap_or(0);
            let status = match status_code {
                2 => "DOLDU",
                3 | 4 => "İPTAL",
                1 => "KISMİ",
                _ => "AÇIK",
            }
            .to_string();
            out.push(TrTradeRecord {
                order_id,
                symbol: sym,
                side,
                price: pf("price"),
                executed_qty: pf("executedQty"),
                quote_qty: pf("executedQuoteQty"),
                status,
                time_wall,
            });
        }
    }
    Ok(out)
}

pub async fn market_buy(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    try_amount: f64,
) -> Result<Value, String> {
    if try_amount < 15.0 {
        return Err("Minimum alım tutarı 15 TL olmalıdır.".to_string());
    }
    let tr_sym = to_tr_symbol(symbol);
    let q_str = format!("{:.2}", (try_amount * 100.0).floor() / 100.0);
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &[
            ("symbol", tr_sym),
            ("side", "0".to_string()),
            ("type", "2".to_string()),
            ("quoteOrderQty", q_str),
        ],
    )
    .await
}

pub async fn market_sell(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    quantity: f64,
) -> Result<Value, String> {
    if quantity <= 0.0 {
        return Err("Satılacak miktar sıfırdan büyük olmalı.".to_string());
    }
    let tr_sym = to_tr_symbol(symbol);
    let flt = get_symbol_filter(client, &tr_sym).await;
    let q_str = format_step(quantity, flt.step_size, true);
    if q_str.parse::<f64>().unwrap_or(0.0) <= 0.0 {
        return Err("Satılabilir miktar minimum adımın altında.".to_string());
    }
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &[
            ("symbol", tr_sym),
            ("side", "1".to_string()),
            ("type", "2".to_string()),
            ("quantity", q_str),
        ],
    )
    .await
}

pub async fn limit_buy(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    quantity: f64,
    price: f64,
) -> Result<Value, String> {
    let tr_sym = to_tr_symbol(symbol);
    let flt = get_symbol_filter(client, &tr_sym).await;
    let q_str = format_step(quantity, flt.step_size, true);
    let p_str = format_step(price, flt.tick_size, false);
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &[
            ("symbol", tr_sym),
            ("side", "0".to_string()),
            ("type", "1".to_string()),
            ("quantity", q_str),
            ("price", p_str),
        ],
    )
    .await
}

pub async fn limit_sell(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    quantity: f64,
    price: f64,
) -> Result<Value, String> {
    let tr_sym = to_tr_symbol(symbol);
    let flt = get_symbol_filter(client, &tr_sym).await;
    let q_str = format_step(quantity, flt.step_size, true);
    let p_str = format_step(price, flt.tick_size, false);
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &[
            ("symbol", tr_sym),
            ("side", "1".to_string()),
            ("type", "1".to_string()),
            ("quantity", q_str),
            ("price", p_str),
        ],
    )
    .await
}

pub async fn stop_limit_sell(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    quantity: f64,
    stop_price: f64,
    limit_price: f64,
) -> Result<Value, String> {
    let tr_sym = to_tr_symbol(symbol);
    let flt = get_symbol_filter(client, &tr_sym).await;
    let q_str = format_step(quantity, flt.step_size, true);
    let sp_str = format_step(stop_price, flt.tick_size, false);
    let lp_str = format_step(limit_price, flt.tick_size, false);
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &[
            ("symbol", tr_sym),
            ("side", "1".to_string()),
            ("type", "4".to_string()),
            ("quantity", q_str),
            ("stopPrice", sp_str),
            ("price", lp_str),
        ],
    )
    .await
}

pub async fn oco_sell(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    quantity: f64,
    tp_price: f64,
    sl_stop_price: f64,
    sl_limit_price: f64,
) -> Result<Value, String> {
    let tr_sym = to_tr_symbol(symbol);
    let flt = get_symbol_filter(client, &tr_sym).await;
    let q_str = format_step(quantity, flt.step_size, true);
    let tp_str = format_step(tp_price, flt.tick_size, false);
    let sp_str = format_step(sl_stop_price, flt.tick_size, false);
    let slp_str = format_step(sl_limit_price, flt.tick_size, false);
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders/oco",
        &[
            ("symbol", tr_sym),
            ("side", "1".to_string()),
            ("quantity", q_str),
            ("price", tp_str),
            ("stopPrice", sp_str),
            ("stopLimitPrice", slp_str),
        ],
    )
    .await
}

pub async fn cancel_order(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    order_id: &str,
) -> Result<(), String> {
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders/cancel",
        &[
            ("symbol", to_tr_symbol(symbol)),
            ("orderId", order_id.to_string()),
        ],
    )
    .await
    .map(|_| ())
}

pub async fn quick_rotate_buy(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    target_symbol: &str,
    live_prices: &HashMap<String, f64>,
) -> Result<String, String> {
    let summary = fetch_account_summary(client, api_key, api_secret, live_prices).await;
    if let Some(err) = summary.error {
        return Err(err);
    }
    for ord in &summary.open_orders {
        let _ = cancel_order(client, api_key, api_secret, &ord.symbol, &ord.order_id).await;
    }
    let target_base = target_symbol
        .replace('_', "")
        .to_uppercase()
        .strip_suffix("TRY")
        .unwrap_or(&target_symbol.to_uppercase())
        .to_string();

    let mut sold = Vec::new();
    for b in &summary.balances {
        if b.asset != "TRY" && b.asset != target_base && b.try_value >= 50.0 && b.free > 0.0 {
            if market_sell(client, api_key, api_secret, &b.asset, b.free).await.is_ok() {
                sold.push(format!("{} ({:.0} TL)", b.asset, b.try_value));
            }
        }
    }
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let refreshed = fetch_account_summary(client, api_key, api_secret, live_prices).await;
    let spend = (refreshed.free_try * 0.992 * 100.0).floor() / 100.0;
    if spend < 20.0 {
        return Err(format!("Yeterli serbest TRY yok ({:.2} TL).", refreshed.free_try));
    }
    market_buy(client, api_key, api_secret, target_symbol, spend).await?;
    Ok(format!(
        "{} için {:.2} TL piyasa alımı yapıldı. Satılanlar: {}",
        to_tr_symbol(target_symbol),
        spend,
        if sold.is_empty() { "yok".to_string() } else { sold.join(", ") }
    ))
}
