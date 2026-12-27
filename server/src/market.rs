use crate::binance_tr;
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
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, Mutex, Notify, RwLock};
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

#[derive(Debug, Clone, Serialize)]
pub struct RealAutoState {
    pub enabled: bool,
    pub generation: u64,
    pub alloc_pct: f64,
    pub prefer_maker: bool,
    pub last_scan_msg: Option<String>,
    pub last_opened: Vec<String>,
    pub entry_cfg: crate::paper::EntryGateConfig,
}

impl Default for RealAutoState {
    fn default() -> Self {
        Self {
            enabled: false,
            generation: 0,
            alloc_pct: 25.0,
            prefer_maker: false,
            last_scan_msg: None,
            last_opened: Vec::new(),
            entry_cfg: crate::paper::EntryGateConfig::default(),
        }
    }
}

impl RealAutoState {
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled || !enabled {
            self.generation = self.generation.wrapping_add(1);
        }
        self.enabled = enabled;
    }

    pub fn set_alloc_pct(&mut self, pct: f64) {
        if pct.is_finite() {
            self.alloc_pct = pct.clamp(5.0, 90.0);
        }
    }
}

pub struct AppRuntime {
    pub latest: RwLock<MarketSnapshotDto>,
    pub paper: RwLock<PaperPortfolio>,
    pub real_auto: RwLock<RealAutoState>,
    pub scan_exec_lock: Mutex<()>,
    pub settings: RwLock<RuntimeSettings>,
    pub mem_cache: RwLock<Vec<MemoryItem>>,
    pub smart_stops: RwLock<HashMap<String, SmartStop>>,
    pub trade_lock: Mutex<()>,
    pub stop_state_lock: Mutex<()>,
    pub stop_load_failed: bool,
    stop_prices: RwLock<HashMap<String, StopPrice>>,
    stop_exit_ready: Notify,
    pub tx: broadcast::Sender<String>,
    pub pool: Option<PgPool>,
    pub db_error: Option<String>,
    pub enc_key: String,
    pub client: reqwest::Client,
    pub liq_state: SharedLiqState,
    pub last_all_prices: RwLock<HashMap<String, f64>>,
    pub last_all_snapshots: RwLock<HashMap<String, TechSnapshot>>,
    pub last_all_snapshots_at: RwLock<HashMap<String, i64>>,
    pub desk: crate::desktop::Desk,
    pub(crate) mom_hist: RwLock<HashMap<String, VecDeque<(i64, f64)>>>,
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
        let stop_load_failed =
            smart_stops.is_err() || (cfg.database_url.is_some() && pool.is_none());
        if let Err(error) = &smart_stops {
            tracing::error!(%error, "Akıllı stop kayıtları yüklenemedi");
        }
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
            real_auto: RwLock::new(RealAutoState::default()),
            scan_exec_lock: Mutex::new(()),
            settings: RwLock::new(settings),
            mem_cache: RwLock::new(mem_cache),
            smart_stops: RwLock::new(smart_stops.unwrap_or_default()),
            trade_lock: Mutex::new(()),
            stop_state_lock: Mutex::new(()),
            stop_load_failed,
            stop_prices: RwLock::new(HashMap::new()),
            stop_exit_ready: Notify::new(),
            tx,
            desk: crate::desktop::Desk::load(pool.as_ref()).await,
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

    pub async fn save_stop(&self, stop: SmartStop) -> Result<(), sqlx::Error> {
        smart_stop::upsert(self.pool.as_ref(), &stop).await?;
        self.smart_stops
            .write()
            .await
            .insert(stop.symbol.clone(), stop);
        Ok(())
    }

    pub async fn remove_stop(&self, symbol: &str) -> Result<(), sqlx::Error> {
        smart_stop::delete_by_symbol(self.pool.as_ref(), symbol).await?;
        self.smart_stops.write().await.remove(symbol);
        self.stop_prices.write().await.remove(symbol);
        Ok(())
    }

    pub async fn stop_price_age_ms(&self, stop: &SmartStop) -> Option<i64> {
        let prices = self.stop_prices.read().await;
        let price = prices.get(&stop.symbol)?;
        (price.time_ms >= stop.opened_at_ms?)
            .then(|| price.age_ms(chrono::Utc::now().timestamp_millis()))
    }
}

pub async fn run_scan_now(rt: &Arc<AppRuntime>) -> Result<(), String> {
    let _guard = rt.scan_exec_lock.lock().await;
    let start = std::time::Instant::now();
    let result = scan_once(rt).await;
    if let Err(e) = &result {
        tracing::warn!("Manuel piyasa tarama hatası: {e}");
    }
    rt.desk.state.write().await.finish(start.elapsed(), result.is_ok());
    result
}

pub fn spawn_scanner_loop(rt: Arc<AppRuntime>) {
    tokio::spawn(async move {
        loop {
            let wait = {
                let mut state = rt.desk.state.write().await;
                if state.take_due() {
                    None
                } else {
                    Some(state.delay())
                }
            };
            if let Some(delay) = wait {
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {},
                    _ = rt.desk.wake.notified() => {},
                }
                continue;
            }
            let start = std::time::Instant::now();
            let result = {
                let _guard = rt.scan_exec_lock.lock().await;
                scan_once(&rt).await
            };
            if let Err(e) = &result {
                tracing::warn!("Piyasa tarama turu hatası: {e}");
            }
            rt.desk.state.write().await.finish(start.elapsed(), result.is_ok());
        }
    });
}

pub const STOP_PRICE_MAX_AGE_MS: i64 = 15_000;

#[derive(Clone, Copy, Deserialize)]
struct StopPrice {
    #[serde(rename = "a")]
    trade_id: u64,
    #[serde(rename = "T")]
    time_ms: i64,
    #[serde(rename = "p", deserialize_with = "deserialize_trade_price")]
    price: f64,
}

fn deserialize_trade_price<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    String::deserialize(d)?
        .parse()
        .map_err(serde::de::Error::custom)
}

impl StopPrice {
    fn age_ms(self, now_ms: i64) -> i64 {
        now_ms.saturating_sub(self.time_ms).max(0)
    }

    fn is_usable(self, now_ms: i64) -> bool {
        self.price.is_finite()
            && self.price > 0.0
            && self.time_ms <= now_ms.saturating_add(2_000)
            && self.age_ms(now_ms) <= STOP_PRICE_MAX_AGE_MS
    }

    fn follows(self, previous: Self) -> bool {
        (self.time_ms, self.trade_id) > (previous.time_ms, previous.trade_id)
    }
}

#[derive(Deserialize)]
struct StopTradeStream {
    data: StopTrade,
}

#[derive(Deserialize)]
struct StopTrade {
    #[serde(rename = "s")]
    symbol: String,
    #[serde(flatten)]
    tick: StopPrice,
}

async fn armed_price_symbols(rt: &AppRuntime) -> Vec<String> {
    let settings = rt.settings.read().await;
    let mut symbols: Vec<_> = rt
        .smart_stops
        .read()
        .await
        .values()
        .filter(|stop| {
            stop.belongs_to_account(&settings.binance_tr_api_key) && !stop.has_unresolved_sale()
        })
        .map(|stop| stop.symbol.clone())
        .collect();
    symbols.sort_unstable();
    symbols
}

async fn run_stop_trade_stream(rt: Arc<AppRuntime>, tx: mpsc::Sender<StopTrade>) {
    let hosts = ["stream.binance.com:443", "data-stream.binance.vision"];
    let mut attempt = 0usize;
    loop {
        let symbols = armed_price_symbols(&rt).await;
        if !symbols.is_empty() {
            let streams = symbols
                .iter()
                .map(|s| format!("{}@aggTrade", s.to_ascii_lowercase()))
                .collect::<Vec<_>>()
                .join("/");
            let url = format!(
                "wss://{}/stream?streams={streams}",
                hosts[attempt % hosts.len()]
            );
            attempt = attempt.wrapping_add(1);
            if let Ok(Ok((mut ws, _))) =
                tokio::time::timeout(Duration::from_secs(5), connect_async(&url)).await
            {
                let mut refresh = tokio::time::interval(Duration::from_secs(2));
                let mut last_frame = std::time::Instant::now();
                loop {
                    tokio::select! {
                        _ = refresh.tick() => {
                            if last_frame.elapsed() > Duration::from_secs(90)
                                || armed_price_symbols(&rt).await != symbols { break; }
                        }
                        frame = ws.next() => match frame {
                            Some(Ok(Message::Text(raw))) => {
                                last_frame = std::time::Instant::now();
                                if let Ok(event) = serde_json::from_str::<StopTradeStream>(&raw) {
                                    if tx.send(event.data).await.is_err() { return; }
                                }
                            }
                            Some(Ok(Message::Ping(body))) => {
                                last_frame = std::time::Instant::now();
                                if ws.send(Message::Pong(body)).await.is_err() { break; }
                            }
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

const STOP_PRICE_REST_URLS: &[&str] = &[
    "https://api.binance.com/api/v3/aggTrades",
    "https://data-api.binance.vision/api/v3/aggTrades",
];

async fn fetch_stop_fallback(
    client: &reqwest::Client,
    symbol: &str,
    urls: &[&str],
) -> Option<StopPrice> {
    for &url in urls {
        let response = client
            .get(url)
            .query(&[("symbol", symbol), ("limit", "1")])
            .timeout(Duration::from_secs(2))
            .send()
            .await;
        if let Ok(response) = response.and_then(reqwest::Response::error_for_status) {
            if let Ok(ticks) = response.json::<Vec<StopPrice>>().await {
                if let Some(&tick) = ticks.last() {
                    if tick.is_usable(chrono::Utc::now().timestamp_millis()) {
                        return Some(tick);
                    }
                }
            }
        }
    }
    None
}

async fn run_stop_price_fallback(rt: Arc<AppRuntime>, tx: mpsc::Sender<StopTrade>) {
    let mut warned = HashSet::new();
    loop {
        let active = armed_price_symbols(&rt).await;
        let mut stale = HashSet::new();
        {
            let prices = rt.stop_prices.read().await;
            let now = chrono::Utc::now().timestamp_millis();
            for symbol in active {
                if prices.get(&symbol).is_none_or(|tick| !tick.is_usable(now)) {
                    stale.insert(symbol);
                }
            }
        }
        warned.retain(|s| stale.contains(s));
        let results = futures_util::stream::iter(stale.into_iter().map(|symbol| {
            let client = &rt.client;
            async move {
                let result = fetch_stop_fallback(client, &symbol, STOP_PRICE_REST_URLS).await;
                (symbol, result)
            }
        }))
        .buffer_unordered(4);
        futures_util::pin_mut!(results);
        while let Some((symbol, tick)) = results.next().await {
            if let Some(tick) = tick {
                if tx.send(StopTrade { symbol, tick }).await.is_err() {
                    return;
                }
            } else if warned.insert(symbol.clone()) {
                tracing::warn!(%symbol, "Akıllı stop için güncel fiyat alınamadı");
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

async fn observe_stop_price(rt: &AppRuntime, trade: StopTrade) {
    let received_at = chrono::Utc::now().timestamp_millis();
    if !trade.tick.is_usable(received_at) {
        return;
    }
    let _state = rt.stop_state_lock.lock().await;
    let Some(mut stop) = rt.smart_stops.read().await.get(&trade.symbol).cloned() else {
        return;
    };
    let matches_account = stop.belongs_to_account(&rt.settings.read().await.binance_tr_api_key);
    if stop
        .opened_at_ms
        .is_none_or(|opened_at| trade.tick.time_ms < opened_at)
        || stop.has_unresolved_sale()
        || !matches_account
    {
        return;
    }
    {
        let mut prices = rt.stop_prices.write().await;
        if prices
            .get(&trade.symbol)
            .is_some_and(|&previous| !trade.tick.follows(previous))
        {
            return;
        }
        prices.insert(trade.symbol, trade.tick);
    }
    let prev_peak = stop.peak_price;
    let tick = stop.on_price(trade.tick.price);
    if !tick.activated_be && !tick.activated_trail && !tick.peak_updated && tick.exit.is_none() {
        if stop.peak_price > prev_peak {
            rt.smart_stops
                .write()
                .await
                .insert(stop.symbol.clone(), stop);
        }
        return;
    }
    if let Some(reason) = tick.exit {
        stop.exit_reason = Some(reason.label().to_owned());
    }
    let symbol = stop.symbol.clone();
    if let Err(error) = rt.save_stop(stop.clone()).await {
        // Keep the event available for recovery. The sale worker requires a
        // successful durable write before any exchange mutations.
        rt.smart_stops.write().await.insert(symbol.clone(), stop);
        tracing::error!(%symbol, %error, "Akıllı stop fiyat durumu kaydedilemedi");
    }
    for (activated, event) in [
        (tick.activated_be, "BE_AKTİF"),
        (tick.activated_trail, "TRL_AKTİF"),
    ] {
        if activated {
            smart_stop::log_event(
                rt.pool.as_ref(),
                &symbol,
                event,
                &format!("Fiyat {:.4}", trade.tick.price),
            )
            .await;
        }
    }
    if tick.exit.is_some() {
        rt.stop_exit_ready.notify_one();
    }
}

pub fn spawn_smart_stops(rt: Arc<AppRuntime>) {
    let (tx, mut rx) = mpsc::channel(4096);
    tokio::spawn(run_stop_trade_stream(rt.clone(), tx.clone()));
    tokio::spawn(run_stop_price_fallback(rt.clone(), tx));
    let prices = rt.clone();
    tokio::spawn(async move {
        while let Some(trade) = rx.recv().await {
            observe_stop_price(&prices, trade).await;
        }
    });
    tokio::spawn(run_stop_exits(rt));
}

pub async fn refresh_stop_quantity(
    rt: &AppRuntime,
    settings: &RuntimeSettings,
    stop: &mut SmartStop,
) -> Result<binance_tr::TrAssetQuantity, String> {
    let api_key = &settings.binance_tr_api_key;
    let secret = &settings.binance_tr_api_secret;
    if !stop.belongs_to_account(api_key) {
        return Err("Akıllı stop için kayıtlı Binance TR hesabı değişti.".to_owned());
    }
    let opened_at = stop
        .opened_at_ms
        .ok_or("Akıllı stop pozisyon kimliği eksik.")?;
    let balance =
        binance_tr::fetch_asset_quantity(&rt.client, api_key, secret, &stop.symbol).await?;
    let held = balance.total();
    let sold = if held > 0.0 {
        binance_tr::sold_quantity_since(&rt.client, api_key, secret, &stop.symbol, opened_at)
            .await?
    } else {
        0.0
    };
    stop.qty = stop.remaining_qty(held, sold);
    Ok(balance)
}

pub async fn submit_tracked_sale(
    rt: &AppRuntime,
    settings: &RuntimeSettings,
    mut stop: SmartStop,
    quantity: f64,
    request_id: Option<&str>,
) -> Result<serde_json::Value, TrackedSaleError> {
    let client_id = stop.start_sale();
    if let Some(request_id) = request_id {
        crate::trade_requests::register_pending_sale_with_qty(
            &client_id,
            request_id,
            Some(quantity),
        );
    }
    rt.save_stop(stop.clone())
        .await
        .map_err(|e| {
            crate::trade_requests::forget_pending_sale(&client_id);
            TrackedSaleError::Persistence(e)
        })?;
    let result = binance_tr::market_sell_with_client_id(
        &rt.client,
        &settings.binance_tr_api_key,
        &settings.binance_tr_api_secret,
        &stop.symbol,
        quantity,
        Some(&client_id),
    )
    .await;
    match result {
        Ok(mut response) => {
            if let Some(obj) = response.as_object_mut() {
                obj.entry("clientId".to_owned())
                    .or_insert_with(|| serde_json::json!(client_id));
                obj.entry("requestedQty".to_owned())
                    .or_insert_with(|| serde_json::json!(quantity));
            }
            rt.stop_exit_ready.notify_one();
            Ok(response)
        }
        Err(error) => {
            if error.rejected {
                crate::trade_requests::forget_pending_sale(&client_id);
                stop.account_sale(0.0, true);
                rt.save_stop(stop)
                    .await
                    .map_err(TrackedSaleError::Persistence)?;
                Err(TrackedSaleError::Rejected(error.message))
            } else {
                rt.stop_exit_ready.notify_one();
                Err(TrackedSaleError::Unconfirmed {
                    message: error.message,
                    client_id,
                })
            }
        }
    }
}

pub enum TrackedSaleError {
    Persistence(sqlx::Error),
    Rejected(String),
    Unconfirmed { message: String, client_id: String },
}

impl std::fmt::Display for TrackedSaleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Persistence(e) => write!(f, "Satış durumu kaydedilemedi: {e}"),
            Self::Rejected(e) => write!(f, "Satış reddedildi: {e}"),
            Self::Unconfirmed { message, .. } => write!(f, "Satış sonucu doğrulanıyor: {message}"),
        }
    }
}

async fn apply_sale_execution(
    rt: &AppRuntime,
    stop: SmartStop,
    execution: binance_tr::TrSaleExecution,
) -> Result<(), String> {
    if execution.executed_qty < stop.sale_accounted_qty {
        return Err("Binance TR gerçekleşen satış miktarı önceki teyidin altında.".to_owned());
    }
    if !execution.terminal && execution.executed_qty == stop.sale_accounted_qty {
        return Ok(());
    }
    let client_id = stop.sale_client_id.clone();
    let symbol = stop.symbol.clone();
    let mut next_stop = stop.clone();
    next_stop.account_sale(execution.executed_qty, execution.terminal);
    let remaining = next_stop.qty;

    // Persist trade_requests final response BEFORE removing/clearing the stop's sale_client_id.
    // On error, keep the stop record intact so the next reconciliation tick retries.
    if let Some(client_id) = client_id.as_deref() {
        let expect_request_record =
            crate::trade_requests::is_manual_pending_sale(client_id)
                || stop.exit_reason.is_none();
        crate::trade_requests::resolve_pending_sale_checked(
            rt.pool.as_ref(),
            client_id,
            execution.executed_qty,
            remaining,
            execution.terminal,
            None,
            expect_request_record,
        )
        .await
        .map_err(|error| {
            tracing::error!(
                %symbol,
                %client_id,
                %error,
                expect_request_record,
                "trade_requests yanıtı güncellenemedi; stop kaydı korunuyor"
            );
            format!("trade_requests yanıtı kaydedilemedi: {error}")
        })?;
    }

    if execution.terminal && remaining <= 0.0 {
        rt.remove_stop(&symbol).await.map_err(|e| e.to_string())?;
    } else {
        rt.save_stop(next_stop).await.map_err(|e| e.to_string())?;
    }

    smart_stop::log_event(
        rt.pool.as_ref(),
        &symbol,
        "SATIŞ_TEYİDİ",
        &format!(
            "Gerçekleşen {:.8} · Takipte kalan {:.8}",
            execution.executed_qty, remaining
        ),
    )
    .await;
    Ok(())
}

async fn process_stop_exit(rt: &AppRuntime, mut stop: SmartStop) -> Result<(), String> {
    let settings = rt.settings.read().await.clone();
    let api_key = &settings.binance_tr_api_key;
    let secret = &settings.binance_tr_api_secret;
    if !stop.belongs_to_account(api_key) || api_key.trim().is_empty() || secret.trim().is_empty() {
        return Err("Akıllı stop için kayıtlı Binance TR hesabı doğrulanamadı.".to_owned());
    }
    let symbol = stop.symbol.clone();
    if let Some(client_id) = &stop.sale_client_id {
        let execution =
            binance_tr::tracked_sale_execution(&rt.client, api_key, secret, &symbol, client_id)
                .await?;
        return apply_sale_execution(rt, stop, execution).await;
    }

    let mut balance = refresh_stop_quantity(rt, &settings, &mut stop).await?;
    if stop.qty <= 0.0 {
        rt.remove_stop(&symbol).await.map_err(|e| e.to_string())?;
        smart_stop::log_event(
            rt.pool.as_ref(),
            &symbol,
            "POZİSYON_KAPANDI",
            "Pozisyon bakiyesi/işlem geçmişi doğrulandı",
        )
        .await;
        return Ok(());
    }
    // Persist the trigger before even cancelling exchange orders.
    rt.save_stop(stop.clone())
        .await
        .map_err(|e| e.to_string())?;
    if balance.free < stop.qty && balance.locked > 0.0 {
        let orders =
            binance_tr::list_open_orders(&rt.client, api_key, secret, Some(&symbol)).await?;
        for order in orders.into_iter().filter(|order| order.side == "SATIŞ") {
            binance_tr::cancel_order(&rt.client, api_key, secret, &order.symbol, &order.order_id)
                .await?;
        }
        balance = refresh_stop_quantity(rt, &settings, &mut stop).await?;
        if stop.qty <= 0.0 {
            rt.remove_stop(&symbol).await.map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    let quantity = stop.qty.min(balance.free);
    if quantity <= 0.0 {
        return Err("Satış için serbest bakiye bulunamadı.".to_owned());
    }
    submit_tracked_sale(rt, &settings, stop, quantity, None)
        .await
        .map_err(|e| e.to_string())?;
    smart_stop::log_event(
        rt.pool.as_ref(),
        &symbol,
        "OTOMATİK_ÇIKIŞ",
        &format!("Satış gönderildi, miktar {quantity:.8}"),
    )
    .await;
    Ok(())
}

async fn run_stop_exits(rt: Arc<AppRuntime>) {
    let mut last_attempt = HashMap::<String, std::time::Instant>::new();
    loop {
        let pending: Vec<_> = rt
            .smart_stops
            .read()
            .await
            .values()
            .filter(|stop| stop.has_unresolved_sale())
            .map(|stop| stop.symbol.clone())
            .collect();
        last_attempt.retain(|symbol, _| pending.contains(symbol));
        for symbol in pending {
            if last_attempt
                .get(&symbol)
                .is_some_and(|attempt| attempt.elapsed() < Duration::from_secs(10))
            {
                continue;
            }
            let _trade = rt.trade_lock.lock().await;
            let stop = rt.smart_stops.read().await.get(&symbol).cloned();
            let Some(stop) = stop.filter(SmartStop::has_unresolved_sale) else {
                continue;
            };
            last_attempt.insert(symbol.clone(), std::time::Instant::now());
            if let Err(error) = process_stop_exit(&rt, stop).await {
                tracing::warn!(%symbol, %error, "Akıllı stop satışı takipte");
            }
        }
        tokio::select! {
            _ = rt.stop_exit_ready.notified() => {},
            _ = tokio::time::sleep(Duration::from_secs(2)) => {},
        }
    }
}

#[cfg(test)]
mod smart_stop_tests {
    use super::*;

    fn ws_trade(price: f64, time_ms: i64, trade_id: u64) -> StopTrade {
        serde_json::from_value::<StopTradeStream>(serde_json::json!({
            "stream": "ethtry@aggTrade",
            "data": {"s": "ETHTRY", "T": time_ms, "p": price.to_string(), "a": trade_id}
        }))
        .unwrap()
        .data
    }

    #[test]
    fn smart_stop_websocket_and_rest_share_price_age_and_ordering() {
        let now = 100_000;
        let live = ws_trade(107.0, now - 2, 10).tick;
        let rest: Vec<StopPrice> = serde_json::from_value(serde_json::json!([
            {"T": now - 2, "p": "107", "a": 10}
        ]))
        .unwrap();
        assert!(rest[0].is_usable(now));
        assert!(!rest[0].follows(live));
        assert!(!ws_trade(99.0, now - STOP_PRICE_MAX_AGE_MS - 1, 8)
            .tick
            .is_usable(now));
        assert!(!ws_trade(99.0, now + 5_000, 15).tick.is_usable(now));
        assert!(ws_trade(99.0, now - 1, 11).tick.follows(live));
    }

    #[tokio::test]
    async fn smart_stop_rest_uses_fresh_backup_when_primary_fails() {
        use axum::{http::StatusCode, routing::get, Json, Router};
        let app = Router::new()
            .route("/down", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
            .route(
                "/stale",
                get(|| async { Json(serde_json::json!([{"T": 123, "p": "1", "a": 3}])) }),
            )
            .route(
                "/backup",
                get(|| async {
                    Json(serde_json::json!([
                        {"T": chrono::Utc::now().timestamp_millis(), "p": "107.5", "a": 11}
                    ]))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let down = format!("http://{addr}/down");
        let stale = format!("http://{addr}/stale");
        let backup = format!("http://{addr}/backup");
        assert!(fetch_stop_fallback(&client, "ETHTRY", &[&down, &stale])
            .await
            .is_none());
        assert_eq!(
            fetch_stop_fallback(&client, "ETHTRY", &[&down, &backup])
                .await
                .unwrap()
                .price,
            107.5
        );
        server.abort();
    }

    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn smart_stop_websocket_trigger_and_restart_with_partial_fill(pool: PgPool) {
        let cfg = AppConfig::from_env();
        let rt = AppRuntime::new(Some(pool.clone()), None, Arc::default(), &cfg).await;
        rt.settings.write().await.binance_tr_api_key = "fixture-account".to_owned();
        let now = chrono::Utc::now().timestamp_millis();
        let mut stop = SmartStop::new("ETHTRY", 100.0, 100.0, 1.0);
        stop.bind_position("fixture-account", now - 60_000);
        stop.arm_trailing(2.0, 1.0);
        let original_position = stop.position_id.clone();
        rt.save_stop(stop).await.unwrap();

        // Feed the WebSocket consumer directly, with no scanner or REST prices.
        observe_stop_price(&rt, ws_trade(104.0, now - 3, 10)).await;
        observe_stop_price(&rt, ws_trade(100.0, now - 30_000, 11)).await;
        assert!(rt.smart_stops.read().await["ETHTRY"].exit_reason.is_none());
        observe_stop_price(&rt, ws_trade(100.0, now - 2, 12)).await;
        let mut pending = rt.smart_stops.read().await["ETHTRY"].clone();
        assert_eq!(pending.exit_reason.as_deref(), Some("TRAILING"));
        let client_id = pending.start_sale();
        rt.save_stop(pending).await.unwrap();

        let restarted = AppRuntime::new(Some(pool), None, Arc::default(), &cfg).await;
        let pending = restarted.smart_stops.read().await["ETHTRY"].clone();
        assert_eq!(pending.sale_client_id.as_deref(), Some(client_id.as_str()));
        let partial = binance_tr::TrSaleExecution {
            executed_qty: 40.0,
            terminal: false,
        };
        apply_sale_execution(&restarted, pending.clone(), partial)
            .await
            .unwrap();
        let pending = restarted.smart_stops.read().await["ETHTRY"].clone();
        assert_eq!(pending.qty, 60.0);
        assert_eq!(pending.sale_client_id.as_deref(), Some(client_id.as_str()));
        let cancelled = binance_tr::TrSaleExecution {
            executed_qty: 40.0,
            terminal: true,
        };
        apply_sale_execution(&restarted, pending, cancelled)
            .await
            .unwrap();
        let mut remaining = restarted.smart_stops.read().await["ETHTRY"].clone();
        assert_eq!(remaining.qty, 60.0);
        assert!(remaining.has_unresolved_sale());
        assert!(remaining.sale_client_id.is_none());

        assert_ne!(client_id, remaining.start_sale());
        restarted.save_stop(remaining.clone()).await.unwrap();
        let filled = binance_tr::TrSaleExecution {
            executed_qty: 60.0,
            terminal: true,
        };
        apply_sale_execution(&restarted, remaining, filled)
            .await
            .unwrap();
        assert!(!restarted.smart_stops.read().await.contains_key("ETHTRY"));
        assert!(smart_stop::load_all(restarted.pool.as_ref())
            .await
            .unwrap()
            .is_empty());

        let mut new_stop = SmartStop::new("ETHTRY", 129.0, 100.0, 1.0);
        new_stop.bind_position("fixture-account", now);
        assert_ne!(new_stop.position_id, original_position);
        assert!(!new_stop.has_unresolved_sale());
    }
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
            while matches!(dq.front(), Some((ts, _)) if now_sec - *ts > 3660) {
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
            rt.desk.state.write().await.count(&out.ui_rows);
            let mut snaps_g = rt.last_all_snapshots.write().await;
            let mut ts_g = rt.last_all_snapshots_at.write().await;
            for s in out.all_snapshots {
                ts_g.insert(s.symbol.clone(), now_sec);
                snaps_g.insert(s.symbol.clone(), s);
            }
        }
        Err(e) => {
            return Err(format!("Tam masaüstü tarama turu hatası: {e}"));
        }
    }

    const MAX_SNAPSHOT_AGE_SEC: i64 = 180;
    let fresh_snaps: Vec<TechSnapshot> = {
        let snaps_g = rt.last_all_snapshots.read().await;
        let ts_g = rt.last_all_snapshots_at.read().await;
        snaps_g
            .iter()
            .filter(|(sym, _)| {
                !scanner::is_banned_symbol(sym) && ts_g.get(*sym)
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

    let mut rows = opportunity::evaluate_batch(&fresh_snaps, &mom_snapshot, &liq_summary.per_symbol_5m);
    opportunity::attach_m1_candles(&rt.client, &mut rows, &mom_snapshot, now_sec).await;

    let paper_dto = {
        let mut pf = rt.paper.write().await;
        if pf.load_failed {
            *pf = PaperPortfolio::load_from_db(rt.pool.as_ref()).await;
        }
        let mut next = pf.clone();
        let closed = next.tick(&rows, now_sec, &wall);
        if let Err(e) = pf.commit_candidate(rt.pool.as_ref(), next, &closed, false).await {
            tracing::error!("Paper işlemleri kaydedilemedi, önceki durum korunuyor: {e}");
        }
        pf.summary()
    };

    let price_map = &all_prices;
    vector_memory::evaluate_due_predictions(rt.pool.as_ref(), price_map).await;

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

    let broadcast = serde_json::to_string(&WsBroadcastMsg {
        kind: "snapshot".to_string(),
        snapshot: snap.clone(),
    });
    *rt.latest.write().await = snap;
    if let Ok(json) = broadcast {
        let _ = rt.tx.send(json);
    }

    if rt.real_auto.read().await.enabled && rt.trade_lock.try_lock().is_ok() {
        let _ = execute_real_auto_entries(rt).await;
    }

    Ok(())
}

const REAL_AUTO_MIN_TRY: f64 = 250.0;
const REAL_AUTO_MAX_POS: usize = 3;
const HYBRID_MAKER_MAX_WAIT_MS: u64 = 4_000;

/// Optional spot buy helper that routes through Binance TR post-only `LIMIT_MAKER`
/// with toxicity cancel + market fallback when `prefer_maker` is true, and keeps
/// `market_buy` as the exact default otherwise.
pub async fn buy_spot_prefer_maker(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    try_amount: f64,
    prefer_maker: bool,
) -> Result<String, String> {
    if prefer_maker {
        let res = crate::binance_tr::execute_hybrid_maker_buy(
            client,
            api_key,
            api_secret,
            symbol,
            try_amount,
            HYBRID_MAKER_MAX_WAIT_MS,
            true,
        )
        .await?;
        Ok(res.mode.to_string())
    } else {
        crate::binance_tr::market_buy(client, api_key, api_secret, symbol, try_amount).await?;
        Ok("MARKET".to_string())
    }
}

pub async fn execute_real_auto_entries(
    rt: &Arc<AppRuntime>,
) -> Result<(Vec<String>, String), String> {
    let settings = rt.settings.read().await.clone();
    if settings.binance_tr_api_key.trim().is_empty()
        || settings.binance_tr_api_secret.trim().is_empty()
    {
        return Err("Binance TR API anahtarı tanımlı değil.".to_string());
    }
    let client = rt.client.clone();
    let api_key = settings.binance_tr_api_key.clone();
    let api_secret = settings.binance_tr_api_secret.clone();
    let rt_prices = rt.clone();
    let buy_client = rt.client.clone();
    let buy_key = settings.binance_tr_api_key.clone();
    let buy_secret = settings.binance_tr_api_secret.clone();

    run_real_auto_entries_with(
        rt,
        move || async move {
            let prices = rt_prices.last_all_prices.read().await.clone();
            crate::binance_tr::fetch_account_summary(&client, &api_key, &api_secret, &prices).await
        },
        move |norm, alloc, prefer_maker| {
            let c = buy_client.clone();
            let k = buy_key.clone();
            let s = buy_secret.clone();
            async move { buy_spot_prefer_maker(&c, &k, &s, &norm, alloc, prefer_maker).await }
        },
    )
    .await
}

async fn is_real_auto_active(rt: &AppRuntime, start_gen: u64) -> bool {
    let st = rt.real_auto.read().await;
    st.enabled && st.generation == start_gen
}

async fn run_real_auto_entries_with<FA, FAFut, FB, FBFut>(
    rt: &Arc<AppRuntime>,
    fetch_account: FA,
    mut place_buy: FB,
) -> Result<(Vec<String>, String), String>
where
    FA: FnOnce() -> FAFut,
    FAFut: std::future::Future<Output = crate::binance_tr::TrAccountSummary>,
    FB: FnMut(String, f64, bool) -> FBFut,
    FBFut: std::future::Future<Output = Result<String, String>>,
{
    let (enabled, start_gen, alloc_pct, prefer_maker, entry_cfg) = {
        let st = rt.real_auto.read().await;
        (
            st.enabled,
            st.generation,
            st.alloc_pct,
            st.prefer_maker,
            st.entry_cfg.clone(),
        )
    };
    if !enabled {
        return Err("Gerçek hesap otonom sistemi kapalı.".to_string());
    }

    let _trade = rt.trade_lock.lock().await;
    if !is_real_auto_active(rt, start_gen).await {
        return Err("Gerçek hesap otonom sistemi kapatıldı.".to_string());
    }

    let acct = fetch_account().await;
    if let Some(err) = acct.error {
        return Err(format!("Hesap okunamadı: {err}"));
    }
    if !is_real_auto_active(rt, start_gen).await {
        return Err("Gerçek hesap otonom sistemi kapatıldı.".to_string());
    }

    let mut held_symbols: HashSet<String> = acct
        .balances
        .iter()
        .filter(|b| b.asset != "TRY" && b.try_value > 10.0)
        .map(|b| format!("{}TRY", b.asset.to_uppercase()))
        .collect();
    if held_symbols.len() >= REAL_AUTO_MAX_POS {
        let msg = format!(
            "Gerçek otonom tarama: {}/{} pozisyon zaten açık.",
            held_symbols.len(),
            REAL_AUTO_MAX_POS
        );
        let mut st = rt.real_auto.write().await;
        st.last_opened.clear();
        st.last_scan_msg = Some(msg.clone());
        return Ok((Vec::new(), msg));
    }

    let mut free_try = acct.free_try.max(0.0);
    let rows = rt.latest.read().await.rows.clone();
    let mut opened = Vec::new();
    let mut errors = Vec::new();

    for row in &rows {
        if !is_real_auto_active(rt, start_gen).await {
            break;
        }
        if held_symbols.len() >= REAL_AUTO_MAX_POS {
            break;
        }
        if !crate::paper::qualifies_for_entry_with(row, &entry_cfg)
            || scanner::is_banned_symbol(&row.symbol)
        {
            continue;
        }
        let norm = row.symbol.replace('_', "").to_uppercase();
        if held_symbols.contains(&norm) {
            continue;
        }
        let alloc = (free_try * (alloc_pct / 100.0)).min(free_try);
        if alloc < REAL_AUTO_MIN_TRY {
            break;
        }
        if !is_real_auto_active(rt, start_gen).await {
            break;
        }
        match place_buy(norm.clone(), alloc, prefer_maker).await {
            Ok(_mode) => {
                held_symbols.insert(norm.clone());
                free_try = (free_try - alloc).max(0.0);
                opened.push(norm);
            }
            Err(e) => errors.push(format!("{norm}: {e}")),
        }
    }

    let msg = if !opened.is_empty() {
        format!(
            "Gerçek otonom tarama: {} işlem açıldı ({}).",
            opened.len(),
            opened.join(", ")
        )
    } else if !errors.is_empty() {
        format!("Gerçek otonom emir hatası: {}", errors.join(" | "))
    } else if free_try < REAL_AUTO_MIN_TRY {
        format!(
            "Gerçek otonom tarama tamamlandı: serbest TRY ({free_try:.2}) < {REAL_AUTO_MIN_TRY:.0} TL."
        )
    } else {
        "Gerçek otonom tarama tamamlandı: giriş şartını sağlayan yeni fırsat yok.".to_string()
    };

    let mut st = rt.real_auto.write().await;
    st.last_opened = opened.clone();
    st.last_scan_msg = Some(msg.clone());
    Ok((opened, msg))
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

pub(crate) fn window_change_pct(dq: &VecDeque<(i64, f64)>, now_sec: i64, lookback_sec: i64) -> Option<f64> {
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

#[cfg(test)]
mod tests {
    use super::RealAutoState;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[test]
    fn real_auto_defaults_disabled_and_clamps_alloc() {
        let mut st = RealAutoState::default();
        assert!(!st.enabled);
        assert_eq!(st.generation, 0);
        assert!(!st.prefer_maker);
        assert_eq!(st.alloc_pct, 25.0);
        st.set_enabled(true);
        let gen_on = st.generation;
        st.set_enabled(false);
        assert!(st.generation > gen_on);
        st.set_alloc_pct(1.0);
        assert_eq!(st.alloc_pct, 5.0);
        st.set_alloc_pct(150.0);
        assert_eq!(st.alloc_pct, 90.0);
    }

    #[tokio::test]
    async fn real_auto_disable_during_account_call_starts_zero_buys() {
        let cfg = crate::config::AppConfig {
            port: 0,
            web_dist_dir: String::new(),
            database_url: None,
            app_pin: String::new(),
            session_secret: "unit-test".into(),
            binance_tr_api_key: None,
            binance_tr_api_secret: None,
            llm_api_key: None,
            llm_api_url: None,
            llm_model: String::new(),
        };
        let rt = super::AppRuntime::new(None, None, Default::default(), &cfg).await;
        {
            let mut st = rt.real_auto.write().await;
            st.set_enabled(true);
            st.entry_cfg = crate::paper::EntryGateConfig::default();
        }
        let buy_calls = Arc::new(AtomicUsize::new(0));
        let rt_toggle = rt.clone();
        let buy_calls_ref = buy_calls.clone();

        let res = super::run_real_auto_entries_with(
            &rt,
            move || async move {
                // Simulate user disabling auto-trade while account summary is in flight.
                rt_toggle.real_auto.write().await.set_enabled(false);
                crate::binance_tr::TrAccountSummary {
                    configured: true,
                    free_try: 1000.0,
                    total_try_estimate: 1000.0,
                    total_pnl_try: 0.0,
                    total_pnl_pct: None,
                    updated_at_wall: String::new(),
                    balances: Vec::new(),
                    open_orders: Vec::new(),
                    error: None,
                }
            },
            move |_sym, _alloc, _maker| {
                let c = buy_calls_ref.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok("MARKET".to_string())
                }
            },
        )
        .await;

        assert!(res.is_err());
        assert_eq!(buy_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn buy_spot_prefer_maker_rejects_sub_minimum_amount() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let err = super::buy_spot_prefer_maker(&client, "k", "s", "ETHTRY", 10.0, true)
            .await
            .unwrap_err();
        assert!(err.contains("15 TL"), "unexpected error: {err}");
    }
}
