use crate::config::AppConfig;
use crate::liquidation::{self, SharedLiqState, ShortLiqSummary};
use crate::opportunity;
use crate::paper::{OpportunityRow, PaperPortfolio, PaperSummaryDto};
use crate::scanner::{self, TechSnapshot, WsTicker};
use crate::settings::{self, RuntimeSettings};
use crate::smart_stop::{self, SmartStop};
use crate::vector_memory::{self, MemoryItem};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};
use tokio::sync::{broadcast, RwLock};
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[derive(Debug, Clone, Serialize)]
pub struct MarketSnapshotDto {
    pub scanned_at_wall: String,
    pub total_symbols: usize,
    pub elite_count: usize,
    pub fast_count: usize,
    pub total_short_liq_usdt: f64,
    pub total_short_liq_count: usize,
    pub rows: Vec<OpportunityRow>,
    pub paper: PaperSummaryDto,
}

#[derive(Debug, Clone, Serialize)]
pub struct WsBroadcastMsg {
    #[serde(rename = "type")]
    pub kind: String,
    pub snapshot: MarketSnapshotDto,
}

#[derive(Debug, Clone, Serialize)]
pub struct WsEliteAlertMsg {
    #[serde(rename = "type")]
    pub kind: String,
    pub row: OpportunityRow,
}

#[derive(Debug, Clone, Serialize)]
pub struct KlineCandleDto {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Deserialize)]
struct Ticker24h {
    symbol: String,
    #[serde(rename = "lastPrice")]
    last_price: String,
    #[serde(rename = "priceChangePercent")]
    price_change_percent: String,
    #[serde(rename = "highPrice")]
    high_price: String,
    #[serde(rename = "lowPrice")]
    low_price: String,
    #[serde(rename = "quoteVolume")]
    quote_volume: String,
}

#[derive(Deserialize)]
struct BookTicker {
    symbol: String,
    #[serde(rename = "bidPrice")]
    bid_price: String,
    #[serde(rename = "askPrice")]
    ask_price: String,
}

pub struct AppRuntime {
    pub latest: RwLock<MarketSnapshotDto>,
    pub paper: RwLock<PaperPortfolio>,
    pub settings: RwLock<RuntimeSettings>,
    pub mem_cache: RwLock<Vec<MemoryItem>>,
    pub smart_stops: RwLock<HashMap<String, SmartStop>>,
    pub tx: broadcast::Sender<String>,
    pub pool: Option<PgPool>,
    pub db_error: Option<String>,
    pub enc_key: String,
    pub client: reqwest::Client,
    pub liq_state: SharedLiqState,
    pub last_all_prices: RwLock<HashMap<String, f64>>,
    pub last_all_snapshots: RwLock<HashMap<String, TechSnapshot>>,
    pub last_all_snapshots_at: RwLock<HashMap<String, i64>>,
    mom_hist: RwLock<HashMap<String, VecDeque<(i64, f64)>>>,
    last_forecast_ts: RwLock<HashMap<String, i64>>,
    prev_elites: RwLock<HashSet<String>>,
}

impl AppRuntime {
    pub async fn new(
        pool: Option<PgPool>,
        db_error: Option<String>,
        liq_state: SharedLiqState,
        cfg: &AppConfig,
    ) -> Arc<Self> {
        let enc_key = settings::resolve_master_key(pool.as_ref(), &cfg.session_secret).await;
        let paper = PaperPortfolio::load_from_db(pool.as_ref()).await;
        let paper_dto = paper.summary();
        let settings = RuntimeSettings::load_from_db(pool.as_ref(), cfg, &enc_key).await;
        let mem_cache = vector_memory::load_cache_from_db(pool.as_ref()).await;
        let smart_stops = smart_stop::load_all(pool.as_ref()).await;
        let (tx, _) = broadcast::channel(64);
        let init_snap = MarketSnapshotDto {
            scanned_at_wall: "--:--:--".to_string(),
            total_symbols: 0,
            elite_count: 0,
            fast_count: 0,
            total_short_liq_usdt: 0.0,
            total_short_liq_count: 0,
            rows: Vec::new(),
            paper: paper_dto,
        };
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .expect("reqwest client");
        Arc::new(Self {
            latest: RwLock::new(init_snap),
            paper: RwLock::new(paper),
            settings: RwLock::new(settings),
            mem_cache: RwLock::new(mem_cache),
            smart_stops: RwLock::new(smart_stops),
            tx,
            pool,
            db_error,
            enc_key,
            client,
            liq_state,
            last_all_prices: RwLock::new(HashMap::new()),
            last_all_snapshots: RwLock::new(HashMap::new()),
            last_all_snapshots_at: RwLock::new(HashMap::new()),
            mom_hist: RwLock::new(HashMap::new()),
            last_forecast_ts: RwLock::new(HashMap::new()),
            prev_elites: RwLock::new(HashSet::new()),
        })
    }
}

pub fn spawn_scanner_loop(rt: Arc<AppRuntime>) {
    tokio::spawn(async move {
        loop {
            if let Err(e) = scan_once(&rt).await {
                tracing::warn!("Piyasa tarama turu hatası: {e}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
}

#[derive(Deserialize)]
struct MiniTickerItem {
    s: String,
    c: String,
}

#[derive(Serialize)]
struct WsPricesMsg {
    #[serde(rename = "type")]
    kind: &'static str,
    prices: HashMap<String, f64>,
}

pub fn spawn_live_price_ws(rt: Arc<AppRuntime>) {
    tokio::spawn(async move {
        let urls = [
            "wss://stream.binance.com:9443/ws/!miniTicker@arr",
            "wss://data-stream.binance.vision/ws/!miniTicker@arr",
        ];
        let mut idx = 0usize;
        let mut last_broadcast = std::time::Instant::now();
        loop {
            let url = urls[idx % urls.len()];
            idx = idx.wrapping_add(1);
            match connect_async(url).await {
                Ok((mut ws, _)) => {
                    tracing::info!("Binance canlı fiyat WS (!miniTicker@arr) bağlandı: {url}");
                    while let Some(msg) = ws.next().await {
                        match msg {
                            Ok(Message::Ping(payload)) => {
                                let _ = ws.send(Message::Pong(payload)).await;
                            }
                            Ok(Message::Text(txt)) => {
                                let Ok(items) = serde_json::from_str::<Vec<MiniTickerItem>>(&txt) else {
                                    continue;
                                };
                                let mut try_updates: HashMap<String, f64> = HashMap::new();
                                let mut all_updates: Vec<(String, f64)> = Vec::new();
                                for it in items {
                                    if !(it.s.ends_with("TRY") || it.s.ends_with("USDT")) {
                                        continue;
                                    }
                                    if let Ok(px) = it.c.parse::<f64>() {
                                        if px > 0.0 && px.is_finite() {
                                            if it.s.ends_with("TRY") {
                                                try_updates.insert(it.s.clone(), px);
                                            }
                                            all_updates.push((it.s, px));
                                        }
                                    }
                                }
                                if all_updates.is_empty() {
                                    continue;
                                }
                                {
                                    let mut ap = rt.last_all_prices.write().await;
                                    for (s, px) in all_updates {
                                        ap.insert(s, px);
                                    }
                                }

                                if !try_updates.is_empty()
                                    && last_broadcast.elapsed().as_millis() >= 1500
                                {
                                    last_broadcast = std::time::Instant::now();
                                    let now_sec = chrono::Utc::now().timestamp();
                                    let paper_dto = {
                                        let mut pf = rt.paper.write().await;
                                        for pos in &mut pf.open_positions {
                                            if let Some(&px) = try_updates.get(&pos.symbol) {
                                                pos.live_price = px;
                                                if px > pos.peak_price {
                                                    pos.peak_price = px;
                                                    pos.peak_ts = now_sec;
                                                }
                                            }
                                        }
                                        pf.summary()
                                    };
                                    {
                                        let mut lat = rt.latest.write().await;
                                        for r in &mut lat.rows {
                                            if let Some(&px) = try_updates.get(&r.symbol) {
                                                r.last_price = px;
                                            }
                                        }
                                        lat.paper = paper_dto;
                                    }
                                    if let Ok(json) = serde_json::to_string(&WsPricesMsg {
                                        kind: "prices",
                                        prices: try_updates,
                                    }) {
                                        let _ = rt.tx.send(json);
                                    }
                                }
                            }
                            Ok(Message::Close(_)) => {
                                tracing::warn!("Canlı fiyat WS kapandı ({url}), yeniden bağlanılıyor...");
                                break;
                            }
                            Err(e) => {
                                tracing::warn!("Canlı fiyat WS hatası ({url}): {e}");
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("Canlı fiyat WS bağlantı hatası ({url}): {e}; 5sn sonra tekrar...");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
}

async fn scan_once(rt: &Arc<AppRuntime>) -> Result<(), String> {
    let tickers: Vec<Ticker24h> = rt
        .client
        .get("https://api.binance.com/api/v3/ticker/24hr")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let now_sec = chrono::Utc::now().timestamp();
    let wall = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
        .format("%H:%M:%S")
        .to_string();

    // Tüm *TRY paritelerinin anlık fiyatları + masaüstü tarayıcı için WsTicker haritası (*TRY ve *USDT)
    let mut all_prices: HashMap<String, f64> = HashMap::new();
    let mut all_prices_with_usdt: HashMap<String, f64> = HashMap::new();
    let mut ws_tickers: HashMap<String, WsTicker> = HashMap::with_capacity(tickers.len());
    for t in &tickers {
        let last_price: f64 = t.last_price.parse().unwrap_or(0.0);
        if !(last_price > 0.0 && last_price.is_finite()) {
            continue;
        }
        if t.symbol.ends_with("TRY") {
            all_prices.insert(t.symbol.clone(), last_price);
        }
        if t.symbol.ends_with("TRY") || t.symbol.ends_with("USDT") {
            all_prices_with_usdt.insert(t.symbol.clone(), last_price);
            ws_tickers.insert(
                t.symbol.clone(),
                WsTicker {
                    symbol: t.symbol.clone(),
                    last_price,
                    ch24: t.price_change_percent.parse().unwrap_or(0.0),
                    high24: t.high_price.parse().unwrap_or(last_price),
                    low24: t.low_price.parse().unwrap_or(last_price),
                    quote_vol: t.quote_volume.parse().unwrap_or(0.0),
                },
            );
        }
    }
    *rt.last_all_prices.write().await = all_prices_with_usdt;

    {
        let mut mh = rt.mom_hist.write().await;
        for (sym, px) in &all_prices {
            let dq = mh.entry(sym.clone()).or_default();
            dq.push_back((now_sec, *px));
            while matches!(dq.front(), Some((ts, _)) if now_sec - *ts > 960) {
                dq.pop_front();
            }
        }
    }

    let mom_map: HashMap<String, (f64, f64)> = {
        let mh = rt.mom_hist.read().await;
        mh.iter()
            .filter_map(|(sym, dq)| {
                let m5 = window_change_pct(dq, now_sec, 300)?;
                let m15 = window_change_pct(dq, now_sec, 900)?;
                Some((sym.clone(), (m5, m15)))
            })
            .collect()
    };

    match scanner::run_scan(&rt.client, &ws_tickers, &mom_map).await {
        Ok(out) => {
            let mut snaps_g = rt.last_all_snapshots.write().await;
            let mut ts_g = rt.last_all_snapshots_at.write().await;
            for s in out.all_snapshots {
                ts_g.insert(s.symbol.clone(), now_sec);
                snaps_g.insert(s.symbol.clone(), s);
            }
        }
        Err(e) => {
            tracing::warn!("Tam masaüstü tarama turu hatası: {e}");
        }
    }

    const MAX_SNAPSHOT_AGE_SEC: i64 = 180;
    let fresh_snaps: Vec<TechSnapshot> = {
        let snaps_g = rt.last_all_snapshots.read().await;
        let ts_g = rt.last_all_snapshots_at.read().await;
        snaps_g
            .iter()
            .filter(|(sym, _)| {
                ts_g.get(*sym)
                    .map(|&ts| ts > 0 && now_sec.saturating_sub(ts) <= MAX_SNAPSHOT_AGE_SEC)
                    .unwrap_or(false)
            })
            .map(|(_, s)| s.clone())
            .collect()
    };

    let liq_summary: ShortLiqSummary = liquidation::snapshot_5m(&rt.liq_state);
    let mom_snapshot: HashMap<String, Vec<(i64, f64)>> = {
        let mh_guard = rt.mom_hist.read().await;
        fresh_snaps
            .iter()
            .filter_map(|s| {
                mh_guard
                    .get(&s.symbol)
                    .or_else(|| mh_guard.get(&s.symbol.replace('_', "")))
                    .map(|dq| (s.symbol.clone(), dq.iter().copied().collect()))
            })
            .collect()
    };

    let rows = opportunity::evaluate_batch(&fresh_snaps, &mom_snapshot, &liq_summary.per_symbol_5m);

    let (paper_dto, closed_batch) = {
        let mut pf = rt.paper.write().await;
        let closed = pf.tick(&rows, now_sec, &wall);
        let dto = pf.summary();
        (dto, closed)
    };
    if !closed_batch.is_empty() || !paper_dto.open_positions.is_empty() {
        let pf = rt.paper.read().await;
        pf.persist_state(rt.pool.as_ref()).await;
        for c in &closed_batch {
            PaperPortfolio::persist_closed_trade(rt.pool.as_ref(), c).await;
        }
    }

    let price_map = &all_prices;
    vector_memory::evaluate_due_predictions(rt.pool.as_ref(), price_map).await;

    // 7/24 Akıllı Stop (BE + Trailing) canlı fiyat değerlendirmesi
    {
        let mut to_persist: Vec<SmartStop> = Vec::new();
        let mut to_exit: Vec<(String, f64, f64, &'static str)> = Vec::new();
        let mut events: Vec<(String, &'static str, String)> = Vec::new();
        {
            let mut sg = rt.smart_stops.write().await;
            for (sym, st) in sg.iter_mut() {
                let norm = if sym.ends_with("TRY") {
                    sym.clone()
                } else {
                    format!("{sym}TRY")
                };
                if let Some(&px) = price_map.get(&norm) {
                    let t = st.on_price(px);
                    if t.activated_be {
                        events.push((
                            sym.clone(),
                            "BE_AKTİF",
                            format!("Fiyat {:.4} → Stop {:.4}", px, st.stop_price),
                        ));
                    }
                    if t.activated_trail {
                        events.push((
                            sym.clone(),
                            "TRL_AKTİF",
                            format!("Fiyat {:.4} → Stop {:.4}", px, st.stop_price),
                        ));
                    }
                    if let Some(ex) = t.exit {
                        to_exit.push((sym.clone(), st.qty, px, ex.label()));
                    } else if t.activated_be || t.activated_trail || t.peak_updated {
                        to_persist.push(st.clone());
                    }
                }
            }
            for (sym, _, _, _) in &to_exit {
                sg.remove(sym);
            }
        }
        for s in to_persist {
            smart_stop::upsert(rt.pool.as_ref(), &s).await;
        }
        for (sym, ev, det) in events {
            smart_stop::log_event(rt.pool.as_ref(), &sym, &ev, &det).await;
        }
        if !to_exit.is_empty() {
            let cfg_s = rt.settings.read().await.clone();
            for (sym, qty, px, label) in to_exit {
                smart_stop::delete_by_symbol(rt.pool.as_ref(), &sym).await;
                if !cfg_s.binance_tr_api_key.trim().is_empty() {
                    if let Ok(ords) = crate::binance_tr::list_open_orders(
                        &rt.client,
                        &cfg_s.binance_tr_api_key,
                        &cfg_s.binance_tr_api_secret,
                        Some(&sym),
                    )
                    .await
                    {
                        for o in ords {
                            let _ = crate::binance_tr::cancel_order(
                                &rt.client,
                                &cfg_s.binance_tr_api_key,
                                &cfg_s.binance_tr_api_secret,
                                &o.symbol,
                                &o.order_id,
                            )
                            .await;
                        }
                    }
                    let res = crate::binance_tr::market_sell(
                        &rt.client,
                        &cfg_s.binance_tr_api_key,
                        &cfg_s.binance_tr_api_secret,
                        &sym,
                        qty,
                    )
                    .await;
                    let detail = match res {
                        Ok(_) => format!("{label} @ {px:.4} → Piyasa satışı gönderildi (qty {qty:.4})"),
                        Err(e) => format!("{label} @ {px:.4} satış hatası: {e}"),
                    };
                    smart_stop::log_event(rt.pool.as_ref(), &sym, "OTOMATİK_ÇIKIŞ", &detail).await;
                }
            }
        }
    }

    if let Some(pool) = &rt.pool {
        for r in rows.iter().take(25) {
            let _ = sqlx::query(
                "INSERT INTO opportunity_scans (symbol, last_price, chg_1m, chg_5m, final_score, tier, short_liq_usdt, spread_pct, pred_15m_pct, pred_15m_up, pred_15m_dn, pred_15m_fast, pred_15m_rev)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
            )
            .bind(&r.symbol)
            .bind(r.last_price)
            .bind(r.chg_1m)
            .bind(r.chg_5m)
            .bind(r.final_score)
            .bind(&r.tier)
            .bind(r.short_liq_usdt)
            .bind(r.spread_pct)
            .bind(r.pred_15m_pct)
            .bind(r.pred_15m_up)
            .bind(r.pred_15m_dn)
            .bind(r.pred_15m_fast)
            .bind(r.pred_15m_rev)
            .execute(pool)
            .await;
        }

        let mut f_guard = rt.last_forecast_ts.write().await;
        for r in rows.iter().take(12) {
            let prev = f_guard.get(&r.symbol).copied().unwrap_or(0);
            if now_sec - prev >= 180 {
                f_guard.insert(r.symbol.clone(), now_sec);
                let _ = sqlx::query(
                    "INSERT INTO ml_forecasts_15m (symbol, entry_price, pred_15m_pct, pred_up, pred_dn, target_at)
                     VALUES ($1, $2, $3, $4, $5, NOW() + INTERVAL '15 minutes')",
                )
                .bind(&r.symbol)
                .bind(r.last_price)
                .bind(r.pred_15m_pct)
                .bind(r.pred_15m_up)
                .bind(r.pred_15m_dn)
                .execute(pool)
                .await;
            }
        }
        drop(f_guard);

        evaluate_due_ml_forecasts(Some(pool), &all_prices).await;
    }

    // Yeni ELİT fırsat bildirimi
    let alerts_on = rt.settings.read().await.elite_alerts_enabled;
    let cur_elites: HashSet<String> = rows
        .iter()
        .filter(|r| r.tier == "ELİT")
        .map(|r| r.symbol.clone())
        .collect();
    {
        let mut prev = rt.prev_elites.write().await;
        if alerts_on && !prev.is_empty() {
            for r in rows.iter().filter(|r| r.tier == "ELİT" && !prev.contains(&r.symbol)) {
                if let Ok(alert_json) = serde_json::to_string(&WsEliteAlertMsg {
                    kind: "elite_alert".to_string(),
                    row: r.clone(),
                }) {
                    let _ = rt.tx.send(alert_json);
                }
            }
        }
        *prev = cur_elites;
    }

    let elite_count = rows.iter().filter(|r| r.tier == "ELİT").count();
    let fast_count = rows.iter().filter(|r| r.tier == "HIZLI").count();
    let snap = MarketSnapshotDto {
        scanned_at_wall: wall,
        total_symbols: rows.len(),
        elite_count,
        fast_count,
        total_short_liq_usdt: liq_summary.total_5m_usdt,
        total_short_liq_count: liq_summary.total_5m_count,
        rows,
        paper: paper_dto,
    };

    if let Ok(json) = serde_json::to_string(&WsBroadcastMsg {
        kind: "snapshot".to_string(),
        snapshot: snap.clone(),
    }) {
        let _ = rt.tx.send(json);
    }

    *rt.latest.write().await = snap;
    Ok(())
}

pub async fn evaluate_due_ml_forecasts(
    pool: Option<&PgPool>,
    prices: &HashMap<String, f64>,
) -> usize {
    let Some(pool) = pool else { return 0 };
    if prices.is_empty() {
        return 0;
    }
    let Ok(pending) = sqlx::query_as::<_, (i64, String, f64, f64)>(
        "SELECT id, symbol, entry_price, pred_15m_pct FROM ml_forecasts_15m WHERE actual_price IS NULL AND target_at <= NOW() ORDER BY target_at ASC LIMIT 200",
    )
    .fetch_all(pool)
    .await
    else {
        return 0;
    };

    let mut updated = 0usize;
    for (id, sym, ep, pred_pct) in pending {
        let Some(&ap) = prices.get(&sym) else { continue };
        if ep <= 0.0 || !ap.is_finite() {
            continue;
        }
        let actual_pct = (ap - ep) / ep * 100.0;
        let hit = (pred_pct >= 0.0 && actual_pct >= 0.0)
            || (pred_pct < 0.0 && actual_pct < 0.0);
        if sqlx::query(
            "UPDATE ml_forecasts_15m SET actual_price = $1, actual_pct = $2, hit = $3 WHERE id = $4",
        )
        .bind(ap)
        .bind(actual_pct)
        .bind(hit)
        .bind(id)
        .execute(pool)
        .await
        .is_ok()
        {
            updated += 1;
        }
    }
    updated
}

fn window_change_pct(dq: &VecDeque<(i64, f64)>, now_sec: i64, lookback_sec: i64) -> Option<f64> {
    let &(_, last_px) = dq.back()?;
    if last_px <= 0.0 || !last_px.is_finite() {
        return None;
    }
    let target = now_sec - lookback_sec;
    let mut best: Option<(i64, f64)> = None;
    for &(ts, px) in dq {
        if px <= 0.0 || !px.is_finite() {
            continue;
        }
        let diff = (ts - target).abs();
        if diff <= 35 {
            match best {
                Some((bd, _)) if diff >= bd => {}
                _ => best = Some((diff, px)),
            }
        }
    }
    best.map(|(_, ref_px)| ((last_px - ref_px) / ref_px) * 100.0)
}

#[allow(dead_code)]
fn compute_1m_5m(dq: &VecDeque<(i64, f64)>) -> (Option<f64>, Option<f64>) {
    let Some(&(last_ts, last_px)) = dq.back() else {
        return (None, None);
    };
    if last_px <= 0.0 {
        return (None, None);
    }
    let at = |target: i64| -> Option<f64> {
        let mut best: Option<(i64, f64)> = None;
        for &(ts, px) in dq {
            let diff = (ts - target).abs();
            if diff <= 35 {
                match best {
                    Some((bd, _)) if diff >= bd => {}
                    _ => best = Some((diff, px)),
                }
            }
        }
        best.map(|(_, ref_px)| ((last_px - ref_px) / ref_px) * 100.0)
    };
    (at(last_ts - 60), at(last_ts - 300))
}

pub async fn fetch_klines(
    client: &reqwest::Client,
    symbol: &str,
    interval: &str,
    limit: u16,
) -> Result<Vec<KlineCandleDto>, String> {
    let url = format!(
        "https://api.binance.com/api/v3/klines?symbol={}&interval={}&limit={}",
        symbol.to_uppercase(),
        interval,
        limit.clamp(20, 300)
    );
    let raw: Vec<Vec<serde_json::Value>> = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let mut out = Vec::with_capacity(raw.len());
    for row in raw {
        if row.len() < 6 {
            continue;
        }
        let open_ms = row[0].as_i64().unwrap_or(0);
        let parse_f = |v: &serde_json::Value| -> f64 {
            v.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        out.push(KlineCandleDto {
            time: open_ms / 1000,
            open: parse_f(&row[1]),
            high: parse_f(&row[2]),
            low: parse_f(&row[3]),
            close: parse_f(&row[4]),
            volume: parse_f(&row[5]),
        });
    }
    Ok(out)
}

pub async fn fetch_all_try_symbols(client: &reqwest::Client) -> Vec<String> {
    static CACHE: OnceLock<RwLock<(i64, Vec<String>)>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| RwLock::new((0, Vec::new())));
    let now = chrono::Utc::now().timestamp();
    {
        let g = cache.read().await;
        if !g.1.is_empty() && now - g.0 < 600 {
            return g.1.clone();
        }
    }

    #[derive(Deserialize)]
    struct PriceItem {
        symbol: String,
    }
    if let Ok(resp) = client
        .get("https://api.binance.com/api/v3/ticker/price")
        .send()
        .await
    {
        if let Ok(items) = resp.json::<Vec<PriceItem>>().await {
            let mut syms: Vec<String> = items
                .into_iter()
                .map(|p| p.symbol)
                .filter(|s| s.ends_with("TRY"))
                .collect();
            syms.sort();
            syms.dedup();
            if !syms.is_empty() {
                *cache.write().await = (now, syms.clone());
                return syms;
            }
        }
    }
    cache.read().await.1.clone()
}
