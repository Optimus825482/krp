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
    signed_request_with_outcome(client, api_key, api_secret, is_post, path, params)
        .await
        .map_err(|e| request_message(e, is_post))
}

pub const UNCERTAIN_ORDER: &str = "Emir sonucu belirsiz. Emir geçmişini kontrol edin.";

fn request_message(e: TrRequestError, is_post: bool) -> String {
    if is_post && !e.rejected {
        format!("{UNCERTAIN_ORDER} {}", e.message)
    } else {
        e.message
    }
}

pub struct TrRequestError {
    pub message: String,
    pub rejected: bool,
}

async fn signed_request_with_outcome(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    is_post: bool,
    path: &str,
    params: &[(&str, String)],
) -> Result<Value, TrRequestError> {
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

    let resp = req.send().await.map_err(|e| TrRequestError {
        message: format!("Binance TR ağ hatası: {}", e.without_url()),
        rejected: false,
    })?;
    let status = resp.status();
    let body: Value = resp.json().await.map_err(|e| TrRequestError {
        message: format!("Binance TR HTTP {status}, JSON hatası: {}", e.without_url()),
        rejected: false,
    })?;
    parse_signed_result(status, body)
}

fn parse_signed_result(status: reqwest::StatusCode, body: Value) -> Result<Value, TrRequestError> {
    let code = body.get("code").and_then(Value::as_i64);
    if status.is_success() && code == Some(0) {
        return Ok(body);
    }
    let msg = body
        .get("msg")
        .and_then(Value::as_str)
        .unwrap_or("Bilinmeyen API hatası");
    // A 5xx or malformed response can follow an accepted order. Only explicit
    // request rejections may release a persisted sale attempt for another POST.
    let rejected = !status.is_server_error()
        && (matches!(status.as_u16(), 400 | 401 | 403 | 429)
            && code.is_some_and(|code| !matches!(code, 0 | -1000 | -1001 | -1006 | -1007))
            || matches!(code, Some(-1013 | -1021 | -2010 | -2014 | -2015)));
    Err(TrRequestError {
        message: format!("Binance TR HTTP {status} ({code:?}): {msg}"),
        rejected,
    })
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
            let (open_orders, error) = match list_open_orders(client, api_key, api_secret, None).await {
                Ok(orders) => (orders, None),
                Err(e) => (Vec::new(), Some(format!("Açık emirler doğrulanamadı: {e}"))),
            };
            TrAccountSummary {
                configured: true,
                free_try,
                total_try_estimate,
                total_pnl_try,
                total_pnl_pct,
                updated_at_wall,
                balances,
                open_orders,
                error,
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
    if !v.pointer("/data/list").is_some_and(Value::is_array) {
        return Err("Açık emir listesi doğrulanamadı.".into());
    }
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
    market_sell_with_client_id(client, api_key, api_secret, symbol, quantity, None)
        .await
        .map_err(|e| request_message(e, true))
}

pub async fn market_sell_with_client_id(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    quantity: f64,
    client_id: Option<&str>,
) -> Result<Value, TrRequestError> {
    let rejected = |message: &str| TrRequestError {
        message: message.to_owned(),
        rejected: true,
    };
    if !quantity.is_finite() || quantity <= 0.0 {
        return Err(rejected("Satılacak miktar sıfırdan büyük olmalı."));
    }
    let tr_sym = to_tr_symbol(symbol);
    let flt = get_symbol_filter(client, &tr_sym).await;
    let q_str = format_step(quantity, flt.step_size, true);
    if q_str.parse::<f64>().unwrap_or(0.0) <= 0.0 {
        return Err(rejected("Satılabilir miktar minimum adımın altında."));
    }
    let mut params = vec![
        ("symbol", tr_sym),
        ("side", "1".to_owned()),
        ("type", "2".to_owned()),
        ("quantity", q_str),
    ];
    if let Some(id) = client_id {
        params.push(("clientId", id.to_owned()));
    }
    signed_request_with_outcome(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &params,
    )
    .await
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

fn integer(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

#[derive(Default)]
pub struct TrAssetQuantity {
    pub free: f64,
    pub locked: f64,
    pub observed_at_ms: i64,
}

impl TrAssetQuantity {
    pub fn total(&self) -> f64 {
        self.free + self.locked
    }
}

pub async fn fetch_asset_quantity(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
) -> Result<TrAssetQuantity, String> {
    let tr_symbol = to_tr_symbol(symbol);
    let asset = tr_symbol
        .strip_suffix("_TRY")
        .ok_or("Geçersiz TRY sembolü.")?;
    let body = signed_request(
        client,
        api_key,
        api_secret,
        false,
        "/open/v1/account/spot",
        &[],
    )
    .await?;
    let timestamp = integer(&body["timestamp"])
        .filter(|ts| *ts > 0)
        .ok_or("Binance TR bakiye zaman damgası eksik.")?;
    let assets = body
        .pointer("/data/accountAssets")
        .and_then(Value::as_array)
        .ok_or("Binance TR bakiye listesi eksik.")?;
    for item in assets {
        let name = item["asset"]
            .as_str()
            .ok_or("Binance TR bakiye satırı geçersiz.")?;
        if name == asset {
            return Ok(TrAssetQuantity {
                free: number(&item["free"])
                    .filter(|n| *n >= 0.0)
                    .ok_or("Serbest bakiye geçersiz.")?,
                locked: number(&item["locked"])
                    .filter(|n| *n >= 0.0)
                    .ok_or("Kilitli bakiye geçersiz.")?,
                observed_at_ms: timestamp,
            });
        }
    }
    Ok(TrAssetQuantity {
        observed_at_ms: timestamp,
        ..Default::default()
    })
}

pub async fn sold_quantity_since(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    since_ms: i64,
) -> Result<f64, String> {
    const LIMIT: usize = 1000;
    let symbol = to_tr_symbol(symbol);
    let mut total = 0.0;
    let mut cursor: Option<i64> = None;
    loop {
        let mut params = vec![
            ("symbol", symbol.clone()),
            ("startTime", since_ms.to_string()),
            ("limit", LIMIT.to_string()),
        ];
        if let Some(from_id) = cursor {
            params.push(("fromId", from_id.to_string()));
            params.push(("direct", "next".to_owned()));
        }
        let body = signed_request(
            client,
            api_key,
            api_secret,
            false,
            "/open/v1/orders/trades",
            &params,
        )
        .await?;
        let trades = body
            .pointer("/data/list")
            .and_then(Value::as_array)
            .ok_or("Binance TR işlem listesi eksik.")?;
        let mut oldest = i64::MAX;
        let mut seen = std::collections::HashSet::new();
        for trade in trades {
            let id = integer(&trade["tradeId"])
                .filter(|id| *id >= 0)
                .ok_or("İşlem kimliği eksik.")?;
            if cursor.is_some_and(|from_id| from_id < id)
                || trade["symbol"].as_str() != Some(symbol.as_str())
            {
                return Err("Binance TR işlem geçmişi doğrulanamadı.".to_owned());
            }
            if !seen.insert(id) {
                continue;
            }
            oldest = oldest.min(id);
            let time = integer(&trade["time"]).ok_or("İşlem zamanı eksik.")?;
            let buyer = trade["isBuyer"]
                .as_bool()
                .or_else(|| match integer(&trade["isBuyer"]) {
                    Some(0) => Some(false),
                    Some(1) => Some(true),
                    _ => None,
                })
                .ok_or("İşlem yönü eksik.")?;
            if !buyer && time >= since_ms {
                total += number(&trade["qty"])
                    .filter(|n| *n >= 0.0)
                    .ok_or("İşlem miktarı eksik.")?;
            }
        }
        if trades.len() < LIMIT || oldest == 0 {
            return Ok(total);
        }
        cursor = Some(oldest - 1);
    }
}

#[derive(Debug, PartialEq)]
pub struct TrSaleExecution {
    pub executed_qty: f64,
    pub terminal: bool,
}

fn parse_sale_execution(
    body: &Value,
    symbol: &str,
    client_id: &str,
) -> Result<TrSaleExecution, String> {
    let order = &body["data"];
    let matches_sale = order["clientId"].as_str() == Some(client_id)
        && order["symbol"]
            .as_str()
            .is_some_and(|s| to_tr_symbol(s) == to_tr_symbol(symbol))
        && integer(&order["side"]) == Some(1);
    if !matches_sale {
        return Err("Binance TR satış kimliği doğrulanamadı.".to_owned());
    }
    let terminal = match integer(&order["status"]) {
        Some(2 | 3 | 5 | 6) => true,
        Some(-2 | 0 | 1 | 4) => false,
        _ => return Err("Binance TR emir durumu doğrulanamadı.".to_owned()),
    };
    let executed_qty = number(&order["executedQty"])
        .filter(|n| *n >= 0.0)
        .ok_or("Binance TR gerçekleşen miktarı bildirmedi.")?;
    if integer(&order["status"]) == Some(2) && executed_qty <= 0.0 {
        return Err("Binance TR tam dolum için geçerli miktar bildirmedi.".to_owned());
    }
    Ok(TrSaleExecution {
        executed_qty,
        terminal,
    })
}

pub async fn tracked_sale_execution(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    client_id: &str,
) -> Result<TrSaleExecution, String> {
    let body = signed_request(
        client,
        api_key,
        api_secret,
        false,
        "/open/v1/orders/detail",
        &[("clientId", client_id.to_owned())],
    )
    .await?;
    parse_sale_execution(&body, symbol, client_id)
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

mod rotation;
pub use rotation::quick_rotate_buy;

#[cfg(test)]
mod tests {
    #[test]
    fn smart_stop_exchange_reject_and_timeout_are_distinct() {
        use super::parse_signed_result;
        use reqwest::StatusCode;
        use serde_json::json;

        for (status, body, rejected) in [
            (
                StatusCode::OK,
                json!({"code": -2010, "msg": "Rejected"}),
                true,
            ),
            (StatusCode::BAD_REQUEST, json!({"code": -1013}), true),
            (StatusCode::GATEWAY_TIMEOUT, json!({"code": -2010}), false),
            (StatusCode::OK, json!({"code": -1007}), false),
            (StatusCode::OK, json!({"data": {}}), false),
        ] {
            assert_eq!(
                parse_signed_result(status, body).unwrap_err().rejected,
                rejected
            );
        }
    }

    #[test]
    fn smart_stop_only_uses_confirmed_executed_quantity() {
        use super::parse_sale_execution;
        use serde_json::json;

        let mut body = json!({"data": {
            "clientId": "ss123", "symbol": "ETH_TRY", "side": 1,
            "status": 1, "origQty": "100", "executedQty": "45.5"
        }});
        let partial = parse_sale_execution(&body, "ETHTRY", "ss123").unwrap();
        assert_eq!(partial.executed_qty, 45.5);
        assert!(!partial.terminal);
        body["data"]["status"] = json!("6");
        assert!(
            parse_sale_execution(&body, "ETHTRY", "ss123")
                .unwrap()
                .terminal
        );
        body["data"]["executedQty"] = json!(null);
        assert!(parse_sale_execution(&body, "ETHTRY", "ss123").is_err());
        body["data"]["executedQty"] = json!(0);
        assert_eq!(
            parse_sale_execution(&body, "ETHTRY", "ss123")
                .unwrap()
                .executed_qty,
            0.0
        );
        assert!(parse_sale_execution(&body, "ETHTRY", "wrong").is_err());
    }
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
