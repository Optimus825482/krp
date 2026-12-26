use crate::config::AppConfig;
use crate::liquidation::{self, SharedLiqState, ShortLiqSummary};
use crate::ml::{self, LiveFeatureInput};
use crate::paper::{OpportunityRow, PaperPortfolio, PaperSummaryDto};
use crate::settings::{self, RuntimeSettings};
use crate::smart_stop::{self, SmartStop};
use crate::vector_memory::{self, MemoryItem};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};
use tokio::sync::{broadcast, RwLock};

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

    let books: Vec<BookTicker> = rt
        .client
        .get("https://api.binance.com/api/v3/ticker/bookTicker")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let book_map: HashMap<String, (f64, f64)> = books
        .into_iter()
        .filter(|b| b.symbol.ends_with("TRY"))
        .filter_map(|b| {
            let bid: f64 = b.bid_price.parse().ok()?;
            let ask: f64 = b.ask_price.parse().ok()?;
            Some((b.symbol, (bid, ask)))
        })
        .collect();

    let now_sec = chrono::Utc::now().timestamp();
    let wall = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
        .format("%H:%M:%S")
        .to_string();

    // Tüm *TRY paritelerinin anlık fiyatları (tahmin değerlendirme ve Akıllı Stop için hacim filtresiz)
    let mut all_prices: HashMap<String, f64> = HashMap::new();
    for t in &tickers {
        if t.symbol.ends_with("TRY") {
            if let Ok(px) = t.last_price.parse::<f64>() {
                if px > 0.0 && px.is_finite() {
                    all_prices.insert(t.symbol.clone(), px);
                }
            }
        }
    }
    *rt.last_all_prices.write().await = all_prices.clone();

    let try_tickers: Vec<&Ticker24h> = tickers
        .iter()
        .filter(|t| t.symbol.ends_with("TRY"))
        .filter(|t| t.quote_volume.parse::<f64>().unwrap_or(0.0) >= 1_000_000.0)
        .collect();

    let up_count = try_tickers
        .iter()
        .filter(|t| t.price_change_percent.parse::<f64>().unwrap_or(0.0) > 0.0)
        .count();
    let breadth = if !try_tickers.is_empty() {
        up_count as f64 / try_tickers.len() as f64 * 100.0
    } else {
        50.0
    };

    {
        let mut mh = rt.mom_hist.write().await;
        for t in &try_tickers {
            let px: f64 = t.last_price.parse().unwrap_or(0.0);
            if px > 0.0 && px.is_finite() {
                let dq = mh.entry(t.symbol.clone()).or_default();
                dq.push_back((now_sec, px));
                while matches!(dq.front(), Some((ts, _)) if now_sec - *ts > 420) {
                    dq.pop_front();
                }
            }
        }
    }

    let liq_summary: ShortLiqSummary = liquidation::snapshot_5m(&rt.liq_state);
    let mh_guard = rt.mom_hist.read().await;
    let ml_bundle = ml::bundle();
    let mut rows = Vec::with_capacity(try_tickers.len());

    for t in try_tickers {
        let last_price: f64 = t.last_price.parse().unwrap_or(0.0);
        if last_price <= 0.0 {
            continue;
        }
        let ch24: f64 = t.price_change_percent.parse().unwrap_or(0.0);
        let high: f64 = t.high_price.parse().unwrap_or(last_price);
        let low: f64 = t.low_price.parse().unwrap_or(last_price);
        let qvol: f64 = t.quote_volume.parse().unwrap_or(0.0);

        let (chg_1m, chg_5m) = mh_guard
            .get(&t.symbol)
            .map(|dq| compute_1m_5m(dq))
            .unwrap_or((None, None));

        let spread_pct = book_map.get(&t.symbol).and_then(|&(bid, ask)| {
            if bid > 0.0 && ask > bid {
                Some((ask - bid) / bid * 100.0)
            } else {
                None
            }
        });

        let base = t.symbol.strip_suffix("TRY").unwrap_or(&t.symbol).to_string();
        let (short_liq_usdt, short_liq_count) = liq_summary
            .per_symbol_5m
            .get(&base)
            .copied()
            .unwrap_or((0.0, 0));

        let adr14_pct = if low > 0.0 {
            ((high - low) / low * 100.0).clamp(0.5, 35.0)
        } else {
            3.0
        };
        let atr14_pct = (adr14_pct * 0.24).clamp(0.4, 4.0);
        let vel_5m = chg_5m.unwrap_or(0.0);
        let vel_1m = chg_1m.unwrap_or(0.0);
        let rsi_est = (50.0 + vel_5m * 6.5 + ch24 * 0.4).clamp(20.0, 88.0);
        let raw_score = (35.0
            + vel_5m * 8.0
            + vel_1m * 10.0
            + (short_liq_usdt / 500.0).min(18.0)
            + (qvol / 25_000_000.0).min(8.0))
        .clamp(5.0, 95.0);

        let fc = ml_bundle.predict_15m(
            &t.symbol,
            last_price,
            &LiveFeatureInput {
                score: raw_score,
                ch24,
                rsi14: rsi_est,
                adx14: 26.0 + vel_5m.abs() * 3.0,
                chop14: 48.0,
                quote_vol_24h_try: qvol,
                atr14_pct,
                adr14_pct,
                dist_ema: vel_5m * 0.65,
                market_breadth_up_pct: breadth,
                taker_buy_pct_last: (0.50 + vel_1m * 0.04).clamp(0.30, 0.78),
                cvd_20_pct: (vel_5m * 4.0).clamp(-35.0, 35.0),
                vol_zscore_20: (vel_5m.abs() * 0.8 + if short_liq_usdt > 0.0 { 1.0 } else { 0.0 })
                    .clamp(-1.0, 4.5),
            },
        );

        let stop_risk_prob = (fc.dna.stop15_rate * 0.55
            + if spread_pct.unwrap_or(0.15) > 0.35 {
                0.14
            } else {
                0.03
            })
        .clamp(0.02, 0.45);
        let v6_allow = stop_risk_prob <= 0.30 && spread_pct.unwrap_or(0.15) <= 0.45;
        let climax_liq = short_liq_usdt > 7_500.0 && vel_1m <= 0.0;
        let mut final_score = (raw_score * 0.55 + fc.p_fast_riser * 100.0 * 0.45).clamp(1.0, 99.0);
        if climax_liq {
            final_score *= 0.80;
        }
        if stop_risk_prob > 0.18 {
            final_score *= (1.0 - (stop_risk_prob - 0.18) * 2.5).clamp(0.45, 1.0);
        }

        let tier = if v6_allow
            && stop_risk_prob <= 0.18
            && !climax_liq
            && fc.pred_ret_pct >= 0.02
            && fc.p_up > fc.p_dn
            && final_score >= 56.0
            && fc.p_fast_riser >= 0.45
        {
            "ELİT".to_string()
        } else if v6_allow && (final_score >= 42.0 || (short_liq_usdt >= 2_500.0 && short_liq_usdt <= 7_500.0)) {
            "HIZLI".to_string()
        } else {
            "İZLE".to_string()
        };

        let eta_label = if vel_5m >= 0.8 || short_liq_usdt >= 2_500.0 {
            "5-15 dk"
        } else if final_score >= 45.0 {
            "15-30 dk"
        } else {
            "30-60 dk"
        }
        .to_string();

        rows.push(OpportunityRow {
            symbol: t.symbol.clone(),
            base,
            last_price,
            chg_1m,
            chg_5m,
            ch24,
            final_score,
            tier,
            short_liq_usdt,
            short_liq_count,
            spread_pct,
            quote_vol_try: qvol,
            atr14_pct,
            stop_risk_prob,
            v6_allow,
            eta_label,
            pred_15m_pct: fc.pred_ret_pct,
            pred_15m_price: fc.target_price,
            pred_15m_up: fc.p_up,
            pred_15m_dn: fc.p_dn,
            pred_15m_fast: fc.p_fast_riser,
            pred_15m_rev: fc.p_exit_rev,
            dna_hit1_rate: fc.dna.hit1_rate,
            dna_samples: fc.dna.sample_count,
        });
    }
    drop(mh_guard);

    rows.sort_by(|a, b| b.final_score.partial_cmp(&a.final_score).unwrap());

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
