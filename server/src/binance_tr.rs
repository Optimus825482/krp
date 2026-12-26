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

pub async fn get_tr_try_global_set(
    client: &reqwest::Client,
) -> Option<std::collections::HashSet<String>> {
    static CACHE: OnceLock<RwLock<Option<(std::time::Instant, std::collections::HashSet<String>)>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| RwLock::new(None));
    {
        let guard = cache.read().await;
        if let Some((ts, ref set)) = *guard {
            if ts.elapsed().as_secs() < 600 && !set.is_empty() {
                return Some(set.clone());
            }
        }
    }
    let resp = client
        .get("https://www.binance.tr/open/v1/common/symbols")
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    let v: Value = resp.json().await.ok()?;
    let arr = v.pointer("/data/list").and_then(|x| x.as_array())?;
    let mut set = std::collections::HashSet::new();
    for s in arr {
        let sym = s.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
        let base = s.get("baseAsset").and_then(|x| x.as_str()).unwrap_or("");
        let quote = s.get("quoteAsset").and_then(|x| x.as_str()).unwrap_or("");
        if (quote.eq_ignore_ascii_case("TRY") || sym.ends_with("_TRY")) && !base.is_empty() {
            set.insert(format!("{}USDT", base.to_ascii_uppercase()));
        }
    }
    if set.is_empty() {
        return None;
    }
    *cache.write().await = Some((std::time::Instant::now(), set.clone()));
    Some(set)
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
    pub live_price: f64,
    pub avg_cost: Option<f64>,
    pub pnl_try: Option<f64>,
    pub pnl_pct: Option<f64>,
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
    pub total_pnl_try: f64,
    pub total_pnl_pct: Option<f64>,
    pub updated_at_wall: String,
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
    let updated_at_wall = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
        .format("%H:%M:%S")
        .to_string();
    if api_key.trim().is_empty() || api_secret.trim().is_empty() {
        return TrAccountSummary {
            configured: false,
            free_try: 0.0,
            total_try_estimate: 0.0,
            total_pnl_try: 0.0,
            total_pnl_pct: None,
            updated_at_wall,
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
            let usdt_try = live_prices.get("USDTTRY").copied().unwrap_or(0.0);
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
                    let live_price = if asset == "TRY" {
                        free_try = free;
                        1.0
                    } else if let Some(&px) = live_prices.get(&format!("{asset}TRY")) {
                        px
                    } else if asset == "USDT" && usdt_try > 0.0 {
                        usdt_try
                    } else if usdt_try > 0.0 {
                        live_prices
                            .get(&format!("{asset}USDT"))
                            .copied()
                            .map(|u| u * usdt_try)
                            .unwrap_or(0.0)
                    } else {
                        0.0
                    };
                    let try_value = tot * live_price;
                    total_try_estimate += try_value;
                    if (asset != "TRY" && (try_value >= 1.0 || (live_price == 0.0 && tot > 0.0)))
                        || asset == "TRY"
                    {
                        balances.push(TrAssetBalance {
                            asset,
                            free,
                            locked,
                            try_value,
                            live_price,
                            avg_cost: None,
                            pnl_try: None,
                            pnl_pct: None,
                        });
                    }
                }
            }
            balances.sort_by(|a, b| b.try_value.partial_cmp(&a.try_value).unwrap());
            let mut total_pnl_try = 0.0;
            let mut total_cost_try = 0.0;
            for b in &mut balances {
                if b.asset != "TRY" && b.try_value >= 50.0 {
                    let held_qty = b.free + b.locked;
                    b.avg_cost =
                        compute_avg_entry_cost(client, api_key, api_secret, &b.asset, held_qty)
                            .await;
                    if let Some(cost) = b.avg_cost {
                        if cost > 0.0 && b.live_price > 0.0 {
                            let pnl = (b.live_price - cost) * held_qty;
                            let pct = (b.live_price - cost) / cost * 100.0;
                            b.pnl_try = Some(pnl);
                            b.pnl_pct = Some(pct);
                            total_pnl_try += pnl;
                            total_cost_try += cost * held_qty;
                        }
                    }
                }
            }
            let total_pnl_pct = if total_cost_try > 0.0 {
                Some(total_pnl_try / total_cost_try * 100.0)
            } else {
                None
            };
            let open_orders = list_open_orders(client, api_key, api_secret, None)
                .await
                .unwrap_or_default();
            TrAccountSummary {
                configured: true,
                free_try,
                total_try_estimate,
                total_pnl_try,
                total_pnl_pct,
                updated_at_wall,
                balances,
                open_orders,
                error: None,
            }
        }
        Err(e) => TrAccountSummary {
            configured: true,
            free_try: 0.0,
            total_try_estimate: 0.0,
            total_pnl_try: 0.0,
            total_pnl_pct: None,
            updated_at_wall,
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

fn parse_json_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn compute_avg_cost_from_fills(
    fills: &mut [(i64, bool, f64, f64)],
    held_qty: f64,
) -> Option<f64> {
    if held_qty <= 0.0 || fills.is_empty() {
        return None;
    }
    fills.sort_by(|a, b| b.0.cmp(&a.0));
    let mut rem = held_qty;
    let mut sum_q = 0.0;
    let mut sum_c = 0.0;
    for &(_ts, is_buy, qty, quote_total) in fills.iter() {
        if !is_buy || qty <= 0.0 || quote_total <= 0.0 {
            continue;
        }
        let take = qty.min(rem);
        let unit_price = quote_total / qty;
        sum_q += take;
        sum_c += take * unit_price;
        rem -= take;
        if rem <= held_qty * 0.001 {
            break;
        }
    }
    if sum_q > 0.0 {
        Some(sum_c / sum_q)
    } else {
        None
    }
}

async fn compute_avg_entry_cost(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    asset: &str,
    held_qty: f64,
) -> Option<f64> {
    if held_qty <= 0.0 {
        return None;
    }
    let tr_sym = to_tr_symbol(asset);

    // 1) Birincil kaynak: gerçekleşen trade fill'leri (/open/v1/orders/trades)
    if let Ok(v) = signed_request(
        client,
        api_key,
        api_secret,
        false,
        "/open/v1/orders/trades",
        &[("symbol", tr_sym.clone()), ("limit", "50".to_string())],
    )
    .await
    {
        let arr_opt = v
            .pointer("/data/list")
            .and_then(|x| x.as_array())
            .or_else(|| v.get("data").and_then(|x| x.as_array()));
        if let Some(arr) = arr_opt {
            let mut fills: Vec<(i64, bool, f64, f64)> = Vec::with_capacity(arr.len());
            for item in arr {
                let ts = item
                    .get("time")
                    .or_else(|| item.get("tradeTime"))
                    .or_else(|| item.get("id"))
                    .and_then(|x| {
                        x.as_i64()
                            .or_else(|| x.as_str().and_then(|s| s.parse::<i64>().ok()))
                    })
                    .unwrap_or(0);
                let is_buy = item
                    .get("isBuyer")
                    .and_then(|x| x.as_bool().or_else(|| x.as_i64().map(|n| n == 1)))
                    .unwrap_or_else(|| {
                        item.get("side")
                            .and_then(|s| {
                                s.as_i64()
                                    .map(|n| n == 0)
                                    .or_else(|| s.as_str().map(|st| st.eq_ignore_ascii_case("BUY")))
                            })
                            .unwrap_or(false)
                    });
                let qty = parse_json_f64(item.get("qty"));
                let price = parse_json_f64(item.get("price"));
                let raw_quote = parse_json_f64(item.get("quoteQty"));
                let quote = if raw_quote > 0.0 { raw_quote } else { qty * price };
                fills.push((ts, is_buy, qty, quote));
            }
            if let Some(avg) = compute_avg_cost_from_fills(&mut fills, held_qty) {
                return Some(avg);
            }
        }
    }

    // 2) Yedek kaynak: son emirler (/open/v1/orders)
    if let Ok(v) = signed_request(
        client,
        api_key,
        api_secret,
        false,
        "/open/v1/orders",
        &[("symbol", tr_sym), ("limit", "30".to_string())],
    )
    .await
    {
        if let Some(arr) = v.pointer("/data/list").and_then(|x| x.as_array()) {
            let mut fills: Vec<(i64, bool, f64, f64)> = Vec::with_capacity(arr.len());
            for o in arr {
                let ts = o
                    .get("createTime")
                    .or_else(|| o.get("orderId"))
                    .and_then(|x| {
                        x.as_i64()
                            .or_else(|| x.as_str().and_then(|s| s.parse::<i64>().ok()))
                    })
                    .unwrap_or(0);
                let is_buy = o.get("side").and_then(|x| x.as_i64()).unwrap_or(-1) == 0;
                let qty = parse_json_f64(o.get("executedQty"));
                let price = parse_json_f64(o.get("price"));
                let raw_quote = parse_json_f64(o.get("executedQuoteQty"));
                let quote = if raw_quote > 0.0 { raw_quote } else { qty * price };
                fills.push((ts, is_buy, qty, quote));
            }
            return compute_avg_cost_from_fills(&mut fills, held_qty);
        }
    }

    None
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
    let mut rows: Vec<(i64, TrTradeRecord)> = Vec::new();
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
            rows.push((
                ts_ms,
                TrTradeRecord {
                    order_id,
                    symbol: sym,
                    side,
                    price: pf("price"),
                    executed_qty: pf("executedQty"),
                    quote_qty: pf("executedQuoteQty"),
                    status,
                    time_wall,
                },
            ));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(rows.into_iter().map(|(_, r)| r).collect())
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
    if api_key.trim().is_empty() || api_secret.trim().is_empty() {
        return Err("Binance TR API Key / Secret tanımlı değil.".to_string());
    }
    let open_orders = list_open_orders(client, api_key, api_secret, None)
        .await
        .unwrap_or_default();
    let mut canceled = 0usize;
    for ord in &open_orders {
        if cancel_order(client, api_key, api_secret, &ord.symbol, &ord.order_id)
            .await
            .is_ok()
        {
            canceled += 1;
        }
    }
    if canceled > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(450)).await;
    }

    let summary = fetch_account_summary(client, api_key, api_secret, live_prices).await;
    if let Some(err) = summary.error {
        return Err(err);
    }

    let target_base = target_symbol
        .replace('_', "")
        .to_uppercase()
        .strip_suffix("TRY")
        .unwrap_or(&target_symbol.to_uppercase())
        .to_string();

    let mut sold = Vec::new();
    let mut sold_any = false;
    for b in &summary.balances {
        if b.asset != "TRY" && b.asset != target_base && b.try_value >= 10.0 && b.free > 0.0 {
            let mut sold_ok = false;
            if b.live_price > 0.0 {
                let limit_px = b.live_price * 0.996;
                if limit_sell(client, api_key, api_secret, &b.asset, b.free, limit_px)
                    .await
                    .is_ok()
                {
                    tokio::time::sleep(std::time::Duration::from_millis(2000)).await;
                    let check = fetch_account_summary(client, api_key, api_secret, live_prices).await;
                    let rem_total = check
                        .balances
                        .iter()
                        .find(|x| x.asset == b.asset)
                        .map(|x| x.free + x.locked)
                        .unwrap_or(0.0);
                    if rem_total > b.free * 0.01 {
                        if let Ok(ords) = list_open_orders(client, api_key, api_secret, Some(&b.asset)).await {
                            for o in ords {
                                let _ = cancel_order(client, api_key, api_secret, &o.symbol, &o.order_id).await;
                            }
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                        let after = fetch_account_summary(client, api_key, api_secret, live_prices).await;
                        let rem_free = after
                            .balances
                            .iter()
                            .find(|x| x.asset == b.asset)
                            .map(|x| x.free)
                            .unwrap_or(0.0);
                        if rem_free > 0.0 {
                            if market_sell(client, api_key, api_secret, &b.asset, rem_free).await.is_ok() {
                                sold_ok = true;
                            }
                        } else {
                            sold_ok = true;
                        }
                    } else {
                        sold_ok = true;
                    }
                }
            }
            if !sold_ok && market_sell(client, api_key, api_secret, &b.asset, b.free).await.is_ok() {
                sold_ok = true;
            }
            if sold_ok {
                sold_any = true;
                sold.push(format!("{} ({:.0} TL)", b.asset, b.try_value));
            }
        }
    }

    let mut free_now = summary.free_try;
    for attempt in 0..8 {
        if sold_any || attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
        let refreshed = fetch_account_summary(client, api_key, api_secret, live_prices).await;
        free_now = refreshed.free_try;
        if free_now >= 20.0 && (!sold_any || attempt >= 1) {
            break;
        }
    }

    let spend = (free_now * 0.992 * 100.0).floor() / 100.0;
    if spend < 15.0 {
        return Err(format!("Yeterli serbest TRY yok ({:.2} TL).", free_now));
    }
    market_buy(client, api_key, api_secret, target_symbol, spend).await?;
    Ok(format!(
        "{} için {:.2} TL piyasa alımı yapıldı. Satılanlar: {}",
        to_tr_symbol(target_symbol),
        spend,
        if sold.is_empty() { "yok".to_string() } else { sold.join(", ") }
    ))
}

#[cfg(test)]
mod tests {
    use super::compute_avg_cost_from_fills;

    #[test]
    fn avg_cost_uses_newest_fills_descending() {
        let mut fills = vec![
            (1000, true, 100.0, 100.0), // eski ucuz alım (1.0)
            (2000, true, 50.0, 100.0),  // yeni alım (2.0)
        ];
        let avg = compute_avg_cost_from_fills(&mut fills, 50.0).unwrap();
        assert!((avg - 2.0).abs() < 1e-6);

        let mut partial = vec![
            (1500, true, 100.0, 150.0), // 1.5
            (2000, true, 30.0, 60.0),   // 2.0
            (2500, false, 10.0, 22.0),  // satış sayılmamalı
        ];
        let avg2 = compute_avg_cost_from_fills(&mut partial, 50.0).unwrap();
        // 30 * 2.0 + 20 * 1.5 = 90 / 50 = 1.8
        assert!((avg2 - 1.8).abs() < 1e-6);
    }
}
