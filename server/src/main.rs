mod ai;
mod auth;
mod binance_tr;
mod config;
mod db;
mod desktop;
mod fast_rise_live;
mod liquidation;
mod m1_events;
mod market;
mod v4;
mod live_v4;
mod ml;
mod ml_challenger;
mod aggressive_paper_ml;
mod pump_model;
mod aggressive_depth;
mod opportunity;
mod opportunity_60s;
mod paper;
mod paper_shadow;
mod rotation_api;
mod reports;
mod scanner;
mod settings;
mod smart_stop;
mod ta;
mod trade_requests;
mod v6_gate;
mod vector_memory;

use auth::{require_auth, AuthState, AuthStatusResp, LoginReq, SESSION_COOKIE_NAME};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, Path, Query, State,
    },
    http::{header, StatusCode},
    middleware,
    response::IntoResponse,
    routing::{delete, get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use market::AppRuntime;
use serde::{Deserialize, Serialize};
use settings::SettingsUpdateReq;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tower_http::{
    compression::CompressionLayer,
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};

#[derive(Clone)]
struct ServerState {
    cfg: config::AppConfig,
    auth: AuthState,
    rt: Arc<AppRuntime>,
}

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "crypto_scanner_server=info,tower_http=warn".into()),
        )
        .init();

    let cfg = config::AppConfig::from_env();
    let (pool, db_error) = db::connect_and_migrate(cfg.database_url.as_deref()).await;
    let liq_state = liquidation::spawn_liquidation_listener();
    let rt = AppRuntime::new(pool, db_error, liq_state, &cfg).await;
    market::spawn_scanner_loop(rt.clone());
    tokio::spawn(v4::run(rt.clone()));
    market::spawn_live_price_ws(rt.clone());
    market::spawn_smart_stops(rt.clone());

    let auth = AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone());
    let state = ServerState {
        cfg: cfg.clone(),
        auth: auth.clone(),
        rt,
    };

    let orders = Router::new()
        .route("/api/tr/buy", post(api_tr_buy))
        .route("/api/tr/sell", post(api_tr_sell))
        .route("/api/tr/limit-buy", post(api_tr_limit_buy))
        .route("/api/tr/limit-sell", post(api_tr_limit_sell))
        .route("/api/tr/stop-limit-sell", post(api_tr_stop_limit_sell))
        .route("/api/tr/oco-sell", post(api_tr_oco_sell))
        .route("/api/tr/rotate", post(rotation_api::execute))
        .route_layer(middleware::from_fn_with_state(state.clone(), trade_requests::guard));
    let protected_api = Router::new()
        .merge(orders)
        .route("/api/opportunities", get(api_opportunities))
        .route("/api/symbols", get(api_symbols))
        .route("/api/desk", get(desktop::status).post(desktop::control))
        .route("/api/desk/symbols", get(desktop::symbols).put(desktop::update_symbol))
        .route("/api/klines", get(api_klines))
        .route("/api/ta", get(api_ta))
        .route("/api/paper", get(api_paper))
        .route("/api/paper/toggle", post(api_paper_toggle))
        .route("/api/paper/reset", post(api_paper_reset))
        .route("/api/paper/close", post(api_paper_close))
        .route("/api/paper/extend", post(api_paper_extend))
        .route("/api/paper/allocation", post(api_paper_allocation))
        .route("/api/paper/config", post(api_paper_config))
        .route("/api/paper/scan", post(api_paper_scan))
        .route("/api/tr/auto", get(api_tr_auto_status))
        .route("/api/tr/auto/toggle", post(api_tr_auto_toggle))
        .route("/api/tr/auto/scan", post(api_tr_auto_scan))
        .route("/api/ml/status", get(api_ml_status))
        .route("/api/reports", get(api_reports))
        .route("/api/reports/paper", get(reports::api_reports_paper))
        .route("/api/reports/ml", get(reports::api_reports_ml))
        .route("/api/settings", get(api_settings_get).put(api_settings_put))
        .route("/api/settings/test-llm", post(api_settings_test_llm))
        .route("/api/tr/account", get(api_tr_account))
        .route("/api/tr/rotate/preview", get(rotation_api::preview))
        .route("/api/tr/trades", get(api_tr_trades))
        .route("/api/tr/cancel", post(api_tr_cancel))
        .route("/api/tr/smart-stops", get(api_tr_smart_stops))
        .route("/api/tr/smart-stops/arm", post(api_tr_smart_stops_arm))
        .route("/api/tr/smart-stops/cancel", post(api_tr_smart_stops_cancel))
        .route("/api/tr/requests/{id}", get(trade_requests::get_status))
        .route("/api/ai/messages", get(api_ai_messages).delete(api_ai_clear))
        .route("/api/ai/ask", post(api_ai_ask))
        .route("/api/ai/reflect", post(api_ai_reflect))
        .route("/api/memory", get(api_memory_list).post(api_memory_add))
        .route("/api/memory/{id}", delete(api_memory_delete))
        .route("/api/predictions", get(api_predictions_list))
        .route("/ws", get(ws_handler))
        .layer(middleware::from_fn_with_state(auth.clone(), require_auth));

    let index_path = format!("{}/index.html", cfg.web_dist_dir);
    let spa_service =
        ServeDir::new(&cfg.web_dist_dir).not_found_service(ServeFile::new(index_path));

    let app = Router::new()
        .route("/api/health", get(api_health))
        .route("/api/auth/status", get(api_auth_status))
        .route("/api/auth/login", post(api_auth_login))
        .route("/api/auth/logout", post(api_auth_logout))
        .merge(protected_api)
        .fallback_service(spa_service)
        .layer(CompressionLayer::new())
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let addr = SocketAddr::from(([0, 0, 0, 0], cfg.port));
    tracing::info!("Crypto Scanner Pro Web sunucusu dinliyor: http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("serve");
}

async fn api_health(State(st): State<ServerState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "ok": true,
        "service": "crypto-scanner-pro-web",
        "stop_risk_version": v6_gate::stop_risk_model().version,
        "db_connected": st.rt.pool.is_some(),
        "db_error": st.rt.db_error,
    }))
}

async fn api_auth_status(
    State(st): State<ServerState>,
    req: axum::extract::Request,
) -> Json<AuthStatusResp> {
    let now_sec = chrono::Utc::now().timestamp();
    let authenticated = auth::extract_cookie(&req, SESSION_COOKIE_NAME)
        .map(|t| st.auth.verify_token(&t, now_sec))
        .unwrap_or(false);
    Json(AuthStatusResp { authenticated })
}

async fn api_auth_login(
    State(st): State<ServerState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<LoginReq>,
) -> impl IntoResponse {
    let ip = addr.ip().to_string();
    if !st.auth.check_rate_limit(&ip) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": "Çok fazla hatalı deneme, 5 dk bekleyin" })),
        )
            .into_response();
    }
    if body.pin.trim() != st.auth.app_pin {
        st.auth.record_failure(&ip);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Geçersiz PIN" })),
        )
            .into_response();
    }
    st.auth.clear_failures(&ip);
    let now_sec = chrono::Utc::now().timestamp();
    let tok = st.auth.issue_token(now_sec);
    let cookie = format!(
        "{SESSION_COOKIE_NAME}={tok}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}",
        7 * 24 * 3600
    );
    (
        StatusCode::OK,
        [(header::SET_COOKIE, cookie)],
        Json(serde_json::json!({ "authenticated": true })),
    )
        .into_response()
}

async fn api_auth_logout() -> impl IntoResponse {
    let cookie = format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    (
        StatusCode::OK,
        [(header::SET_COOKIE, cookie)],
        Json(serde_json::json!({ "authenticated": false })),
    )
}

async fn api_opportunities(State(st): State<ServerState>) -> Json<market::MarketSnapshotDto> {
    Json(st.rt.latest.read().await.clone())
}

async fn api_symbols(State(st): State<ServerState>) -> Json<serde_json::Value> {
    let mut syms = market::fetch_all_try_symbols(&st.rt.client).await;
    if syms.is_empty() {
        syms = st
            .rt
            .latest
            .read()
            .await
            .rows
            .iter()
            .map(|r| r.symbol.clone())
            .collect();
        syms.sort();
    }
    Json(serde_json::json!({ "symbols": syms }))
}

#[derive(Deserialize)]
struct KlineQuery {
    symbol: String,
    interval: Option<String>,
    limit: Option<u16>,
}

async fn api_klines(
    State(st): State<ServerState>,
    Query(q): Query<KlineQuery>,
) -> impl IntoResponse {
    let iv = q.interval.as_deref().unwrap_or("5m");
    let lim = q.limit.unwrap_or(150);
    match market::fetch_klines(&st.rt.client, &q.symbol, iv, lim).await {
        Ok(candles) => Json(
            serde_json::json!({ "symbol": q.symbol, "interval": iv, "candles": candles }),
        )
        .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

async fn api_ta(State(st): State<ServerState>, Query(q): Query<KlineQuery>) -> impl IntoResponse {
    let iv = q.interval.as_deref().unwrap_or("5m");
    let candles = market::fetch_klines(&st.rt.client, &q.symbol, iv, 120)
        .await
        .unwrap_or_default();
    let ta = ta::compute_ta(&candles);
    let book = ta::fetch_orderbook_walls(&st.rt.client, &q.symbol).await;
    Json(serde_json::json!({
        "symbol": q.symbol,
        "interval": iv,
        "ta": ta,
        "orderbook": book,
    }))
}

async fn api_paper(State(st): State<ServerState>) -> Json<paper::PaperSummaryDto> {
    Json(st.rt.paper.read().await.summary())
}

type PaperResponse = Result<Json<paper::PaperSummaryDto>, (StatusCode, Json<serde_json::Value>)>;

fn paper_error(e: sqlx::Error) -> (StatusCode, Json<serde_json::Value>) {
    tracing::error!("Paper portföy kaydedilemedi: {e}");
    (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Portföy kaydedilemedi."})))
}

async fn api_paper_toggle(State(st): State<ServerState>) -> PaperResponse {
    let mut pf = st.rt.paper.write().await;
    let mut next = pf.clone();
    next.enabled = !next.enabled;
    next.generation += 1;
    pf.commit_candidate(st.rt.pool.as_ref(), next, &[], false).await.map_err(paper_error)?;
    Ok(Json(pf.summary()))
}

async fn api_paper_reset(State(st): State<ServerState>) -> PaperResponse {
    let mut pf = st.rt.paper.write().await;
    let mut next = pf.clone();
    next.reset_10k();
    pf.commit_candidate(st.rt.pool.as_ref(), next, &[], true).await.map_err(paper_error)?;
    Ok(Json(pf.summary()))
}

#[derive(Deserialize)]
struct CloseReq {
    id: i64,
}

async fn api_paper_close(
    State(st): State<ServerState>,
    Json(req): Json<CloseReq>,
) -> PaperResponse {
    let now_sec = chrono::Utc::now().timestamp();
    let wall = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
        .format("%H:%M:%S")
        .to_string();
    let mut pf = st.rt.paper.write().await;
    if let Some(idx) = pf.open_positions.iter().position(|p| p.id == req.id) {
        let sc = pf.open_positions[idx].last_exit_score;
        let mut next = pf.clone();
        if let Some(closed) = next.close_position_idx(idx, now_sec, &wall, "Manuel Satış", sc, 0.12) {
            pf.commit_candidate(st.rt.pool.as_ref(), next, &[closed], false).await.map_err(paper_error)?;
        }
    }
    Ok(Json(pf.summary()))
}

/// Agresif modda "Sure Uzat": 60 sn geri sayim simdiki zamandan yeniden baslar.
async fn api_paper_extend(
    State(st): State<ServerState>,
    Json(req): Json<CloseReq>,
) -> PaperResponse {
    let now_sec = chrono::Utc::now().timestamp();
    let mut pf = st.rt.paper.write().await;
    if let Some(idx) = pf.open_positions.iter().position(|p| p.id == req.id) {
        let mut next = pf.clone();
        next.open_positions[idx].hold_ts = Some(now_sec);
        pf.commit_candidate(st.rt.pool.as_ref(), next, &[], false)
            .await
            .map_err(paper_error)?;
    }
    Ok(Json(pf.summary()))
}

async fn api_paper_config(
    State(st): State<ServerState>,
    Json(cfg): Json<paper::EntryGateConfig>,
) -> PaperResponse {
    let mut pf = st.rt.paper.write().await;
    let mut next = pf.clone();
    next.entry_cfg = cfg.sanitized();
    next.generation += 1;
    pf.commit_candidate(st.rt.pool.as_ref(), next, &[], false).await.map_err(paper_error)?;
    Ok(Json(pf.summary()))
}

#[derive(Deserialize)]
struct Allocation { alloc_pct: f64 }

async fn api_paper_allocation(State(st): State<ServerState>, Json(req): Json<Allocation>) -> PaperResponse {
    if !(5.0..=90.0).contains(&req.alloc_pct) {
        return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"Oran %5–90 aralığında olmalı."}))));
    }
    let mut pf = st.rt.paper.write().await;
    let mut next = pf.clone();
    next.alloc_pct = req.alloc_pct;
    next.generation += 1;
    pf.commit_candidate(st.rt.pool.as_ref(), next, &[], false).await.map_err(paper_error)?;
    Ok(Json(pf.summary()))
}

async fn api_paper_scan(State(st): State<ServerState>) -> impl IntoResponse {
    if !st.rt.paper.read().await.enabled {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Önce otonom paper sistemini AÇIK yapın." })),
        )
            .into_response();
    }
    let before_ids: std::collections::HashSet<i64> = st
        .rt
        .paper
        .read()
        .await
        .open_positions
        .iter()
        .map(|p| p.id)
        .collect();
    if let Err(e) = market::run_scan_now(&st.rt).await {
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "error": format!("Tarama tamamlanamadı: {e}") })),
        )
            .into_response();
    }
    let paper = st.rt.paper.read().await.summary();
    let opened: Vec<String> = paper
        .open_positions
        .iter()
        .filter(|p| !before_ids.contains(&p.id))
        .map(|p| p.symbol.clone())
        .collect();
    let message = if opened.is_empty() {
        "Paper tarandı. Uygun adaylar 30 saniye boyunca güncel fiyat ve derinlikle kontrol edilir.".to_string()
    } else {
        format!(
            "Tarama tamamlandı: {} yeni paper pozisyonu açıldı ({}).",
            opened.len(),
            opened.join(", ")
        )
    };
    Json(serde_json::json!({
        "ok": true,
        "paper": paper,
        "opened": opened,
        "message": message,
    }))
    .into_response()
}

async fn build_tr_auto_dto(rt: &market::AppRuntime) -> serde_json::Value {
    let s = rt.settings.read().await;
    let configured =
        !s.binance_tr_api_key.trim().is_empty() && !s.binance_tr_api_secret.trim().is_empty();
    let auto = rt.real_auto.read().await;
    serde_json::json!({
        "enabled": auto.enabled,
        "alloc_pct": auto.alloc_pct,
        "configured": configured,
        "last_scan_msg": auto.last_scan_msg,
        "last_opened": auto.last_opened,
        "entry_cfg": auto.entry_cfg,
    })
}

async fn api_tr_auto_status(State(st): State<ServerState>) -> Json<serde_json::Value> {
    Json(build_tr_auto_dto(&st.rt).await)
}

#[derive(Deserialize)]
struct TrAutoToggleReq {
    enabled: Option<bool>,
    alloc_pct: Option<f64>,
    entry_cfg: Option<paper::EntryGateConfig>,
}

async fn api_tr_auto_toggle(
    State(st): State<ServerState>,
    Json(req): Json<TrAutoToggleReq>,
) -> impl IntoResponse {
    if req.enabled == Some(true) {
        let s = st.rt.settings.read().await;
        if s.binance_tr_api_key.trim().is_empty() || s.binance_tr_api_secret.trim().is_empty() {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "ok": false,
                    "error": "Önce Ayarlar sekmesinden Binance TR API anahtarını kaydedin."
                })),
            )
                .into_response();
        }
    }
    {
        let mut state = st.rt.real_auto.write().await;
        if req.enabled == Some(false) { state.set_enabled(false); }
        let mut auto = state.clone();
        if req.enabled == Some(true) { auto.set_enabled(true); }
        if let Some(pct) = req.alloc_pct {
            if !(5.0..=90.0).contains(&pct) {
                return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"Oran %5–90 aralığında olmalı."}))).into_response();
            }
            auto.set_alloc_pct(pct);
        }
        if let Some(cfg) = req.entry_cfg { auto.entry_cfg = cfg.sanitized(); }
        auto.generation += 1;
        if auto.enabled || req.enabled != Some(false) {
            if let Err(e) = live_v4::save_preferences(&st.rt, &auto).await {
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":e}))).into_response();
            }
        }
        *state = auto;
    }
    Json(build_tr_auto_dto(&st.rt).await).into_response()
}

async fn api_tr_auto_scan(State(st): State<ServerState>) -> impl IntoResponse {
    if !st.rt.real_auto.read().await.enabled {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": "Önce gerçek hesap otonom sistemini devreye alın."
            })),
        )
            .into_response();
    }
    if let Err(e) = market::run_scan_now(&st.rt).await {
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "error": format!("Tarama hatası: {e}") })),
        )
            .into_response();
    }
    Json(serde_json::json!({"ok":true, "opened":[], "message":"V4 tarandı. İlk 30 saniyede fiyat ve derinlik kontrol edilir.",
        "state":build_tr_auto_dto(&st.rt).await})).into_response()
}

#[derive(Serialize)]
struct ForecastRowDto {
    symbol: String,
    entry_price: f64,
    actual_price: Option<f64>,
    pred_15m_pct: f64,
    actual_pct: Option<f64>,
    hit: Option<bool>,
    created_at: String,
}

fn compute_calibration_and_drift(samples: &[(f64, bool)]) -> (Option<f64>, Option<f64>, &'static str) {
    let n = samples.len();
    if n == 0 {
        return (None, None, "OK");
    }
    let mut brier_sum = 0.0_f64;
    let mut pos_sum = 0.0_f64;
    for &(pred_up, is_up) in samples {
        let p = pred_up.clamp(0.0, 1.0);
        let y = if is_up { 1.0 } else { 0.0 };
        brier_sum += (p - y).powi(2);
        pos_sum += y;
    }
    let brier = brier_sum / n as f64;
    let p_bar = pos_sum / n as f64;
    let brier_ref = p_bar * (1.0 - p_bar);
    if n < 10 {
        return (Some(brier), None, "OK");
    }
    let bss = if brier_ref > 1e-9 {
        (1.0 - brier / brier_ref).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let drift_status = if brier >= 0.30 || bss <= -0.10 {
        "DRIFT"
    } else if brier >= 0.25 || bss < 0.0 {
        "WARN"
    } else {
        "OK"
    };
    (Some(brier), Some(bss), drift_status)
}

#[derive(Deserialize, Default)]
struct MlStatusQuery {
    limit: Option<i64>,
}

async fn api_ml_status(
    State(st): State<ServerState>,
    Query(q): Query<MlStatusQuery>,
) -> Json<serde_json::Value> {
    let forecast_limit = q.limit.unwrap_or(500).clamp(1, 1000);
    let prices = st.rt.last_all_prices.read().await.clone();
    market::evaluate_due_ml_forecasts(st.rt.pool.as_ref(), &prices).await;
    vector_memory::evaluate_due_predictions(st.rt.pool.as_ref(), &prices).await;

    let meta = &ml::bundle().meta;
    let mut recent_forecasts = Vec::new();
    let mut matured_total = 0i64;
    let mut matured_hits = 0i64;
    let mut pending_total = 0i64;
    let mut avg_actual_pct = 0.0_f64;
    let mut mae_pct = 0.0_f64;
    let mut cal_samples: Vec<(f64, bool)> = Vec::new();

    if let Some(pool) = &st.rt.pool {
        if let Ok((tot, hits, avg_act, mae)) = sqlx::query_as::<_, (i64, i64, f64, f64)>(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN hit THEN 1 ELSE 0 END), 0), COALESCE(AVG(actual_pct), 0), COALESCE(AVG(ABS(actual_pct - pred_15m_pct)), 0) FROM ml_forecasts_15m WHERE hit IS NOT NULL AND created_at >= NOW() - INTERVAL '24 hours'",
        )
        .fetch_one(pool)
        .await
        {
            matured_total = tot;
            matured_hits = hits;
            avg_actual_pct = avg_act;
            mae_pct = mae;
        }

        if let Ok(rows) = sqlx::query_as::<_, (f64, f64)>(
            "SELECT pred_up, actual_pct FROM ml_forecasts_15m WHERE hit IS NOT NULL AND actual_pct IS NOT NULL AND pred_up IS NOT NULL AND created_at >= NOW() - INTERVAL '24 hours' ORDER BY id DESC LIMIT 500",
        )
        .fetch_all(pool)
        .await
        {
            cal_samples = rows
                .into_iter()
                .filter(|(p, a)| p.is_finite() && a.is_finite())
                .map(|(p, a)| (p, a >= 0.0))
                .collect();
        }

        pending_total = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM ml_forecasts_15m WHERE hit IS NULL AND created_at >= NOW() - INTERVAL '24 hours'",
        )
        .fetch_one(pool)
        .await
        .unwrap_or(0);

        if let Ok(rows) = sqlx::query_as::<_, (String, f64, Option<f64>, f64, Option<f64>, Option<bool>, chrono::DateTime<chrono::Utc>)>(
            "SELECT symbol, entry_price, actual_price, pred_15m_pct, actual_pct, hit, created_at FROM ml_forecasts_15m ORDER BY id DESC LIMIT $1",
        )
        .bind(forecast_limit)
        .fetch_all(pool)
        .await
        {
            let tr_tz = chrono::FixedOffset::east_opt(3 * 3600).unwrap();
            recent_forecasts = rows
                .into_iter()
                .map(|(symbol, entry_price, actual_price, pred_15m_pct, actual_pct, hit, created_at)| ForecastRowDto {
                    symbol,
                    entry_price,
                    actual_price,
                    pred_15m_pct,
                    actual_pct,
                    hit,
                    created_at: created_at.with_timezone(&tr_tz).format("%H:%M:%S").to_string(),
                })
                .collect();
        }
    }

    let hit_rate = if matured_total > 0 {
        matured_hits as f64 / matured_total as f64 * 100.0
    } else {
        0.0
    };
    let brier_samples = cal_samples.len() as i64;
    let (brier_score, brier_skill_score, drift_status) = compute_calibration_and_drift(&cal_samples);

    Json(serde_json::json!({
        "meta": meta,
        "matured_total": matured_total,
        "matured_hits": matured_hits,
        "pending_total": pending_total,
        "hit_rate_pct": hit_rate,
        "avg_actual_pct": avg_actual_pct,
        "mae_pct": mae_pct,
        "brier_score": brier_score,
        "brier_skill_score": brier_skill_score,
        "drift_status": drift_status,
        "brier_samples": brier_samples,
        "recent_forecasts": recent_forecasts,
    }))
}

async fn api_reports(State(st): State<ServerState>) -> Json<serde_json::Value> {
    let prices = st.rt.last_all_prices.read().await.clone();
    market::evaluate_due_ml_forecasts(st.rt.pool.as_ref(), &prices).await;
    vector_memory::evaluate_due_predictions(st.rt.pool.as_ref(), &prices).await;

    let paper = st.rt.paper.read().await.summary();
    let snap = st.rt.latest.read().await.clone();
    let mut scans_24h = 0i64;
    let mut elite_scans_24h = 0i64;
    let mut fast_scans_24h = 0i64;
    let mut opp_eval_total = 0i64;
    let mut opp_eval_hits = 0i64;
    let mut opp_avg_ret = 0.0_f64;
    let mut ai_pred_total = 0i64;
    let mut ai_pred_hits = 0i64;

    if let Some(pool) = &st.rt.pool {
        if let Ok((tot, el, fa)) = sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN tier = 'ELİT' THEN 1 ELSE 0 END), 0), COALESCE(SUM(CASE WHEN tier = 'HIZLI' THEN 1 ELSE 0 END), 0) FROM opportunity_scans WHERE scanned_at >= NOW() - INTERVAL '24 hours'",
        )
        .fetch_one(pool)
        .await
        {
            scans_24h = tot;
            elite_scans_24h = el;
            fast_scans_24h = fa;
        }

        if let Ok((tot, hits, avg_r)) = sqlx::query_as::<_, (i64, i64, f64)>(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN hit THEN 1 ELSE 0 END), 0), COALESCE(AVG(actual_pct), 0) FROM ml_forecasts_15m WHERE hit IS NOT NULL AND created_at >= NOW() - INTERVAL '24 hours'",
        )
        .fetch_one(pool)
        .await
        {
            opp_eval_total = tot;
            opp_eval_hits = hits;
            opp_avg_ret = avg_r;
        }

        if let Ok((tot, hits)) = sqlx::query_as::<_, (i64, i64)>(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN hit THEN 1 ELSE 0 END), 0) FROM ai_predictions WHERE hit IS NOT NULL AND created_at >= NOW() - INTERVAL '24 hours'",
        )
        .fetch_one(pool)
        .await
        {
            ai_pred_total = tot;
            ai_pred_hits = hits;
        }
    }

    Json(serde_json::json!({
        "scans_24h": scans_24h,
        "elite_scans_24h": elite_scans_24h,
        "fast_scans_24h": fast_scans_24h,
        "opp_eval_total": opp_eval_total,
        "opp_eval_hits": opp_eval_hits,
        "opp_eval_hit_pct": if opp_eval_total > 0 { opp_eval_hits as f64 / opp_eval_total as f64 * 100.0 } else { 0.0 },
        "opp_avg_ret_pct": opp_avg_ret,
        "ai_pred_total": ai_pred_total,
        "ai_pred_hits": ai_pred_hits,
        "ai_pred_hit_pct": if ai_pred_total > 0 { ai_pred_hits as f64 / ai_pred_total as f64 * 100.0 } else { 0.0 },
        "live_symbols": snap.total_symbols,
        "elite_now": snap.elite_count,
        "fast_now": snap.fast_count,
        "paper": paper,
    }))
}

async fn api_settings_get(State(st): State<ServerState>) -> Json<settings::SettingsPublicDto> {
    let dto = st
        .rt
        .settings
        .read()
        .await
        .to_public_dto(st.rt.pool.is_some(), st.rt.db_error.clone());
    Json(dto)
}

async fn api_settings_put(
    State(st): State<ServerState>,
    Json(req): Json<SettingsUpdateReq>,
) -> impl IntoResponse {
    let dto = {
        let mut s = st.rt.settings.write().await;
        // Binance TR anahtarları yalnızca .env / ortam değişkenlerinden okunur.
        if req.clear_llm_key.unwrap_or(false) {
            s.llm_api_key.clear();
        } else if let Some(k) = req.llm_api_key {
            if !k.trim().is_empty() {
                s.llm_api_key = k.trim().to_string();
            }
        }
        if let Some(p) = req.llm_provider {
            s.llm_provider = p.trim().to_string();
        }
        if let Some(u) = req.llm_base_url {
            s.llm_base_url = u.trim().to_string();
        }
        if let Some(m) = req.llm_model {
            if !m.trim().is_empty() {
                s.llm_model = m.trim().to_string();
            }
        }
        if let Some(models) = req.llm_models {
            let mut clean: Vec<String> = Vec::new();
            for m in models {
                let t = m.trim().to_string();
                if !t.is_empty() && !clean.contains(&t) {
                    clean.push(t);
                }
            }
            if !clean.is_empty() {
                s.llm_models = clean;
            }
        }
        if !s.llm_model.trim().is_empty() && !s.llm_models.contains(&s.llm_model) {
            let active = s.llm_model.clone();
            s.llm_models.insert(0, active);
        }
        if let Some(ea) = req.elite_alerts_enabled {
            s.elite_alerts_enabled = ea;
        }
        if let Err(e) = s.save_to_db(st.rt.pool.as_ref(), &st.rt.enc_key).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e })),
            )
                .into_response();
        }
        s.to_public_dto(st.rt.pool.is_some(), st.rt.db_error.clone())
    };
    Json(dto).into_response()
}

#[derive(Deserialize)]
struct TestLlmReq {
    llm_provider: Option<String>,
    llm_base_url: Option<String>,
    llm_api_key: Option<String>,
    llm_model: Option<String>,
    llm_models: Option<Vec<String>>,
}

async fn api_settings_test_llm(
    State(st): State<ServerState>,
    body: Option<Json<TestLlmReq>>,
) -> impl IntoResponse {
    let mut candidate = st.rt.settings.read().await.clone();
    if let Some(Json(req)) = body {
        if let Some(p) = req.llm_provider.filter(|v| !v.trim().is_empty()) {
            candidate.llm_provider = p.trim().to_string();
        }
        if let Some(u) = req.llm_base_url.filter(|v| !v.trim().is_empty()) {
            candidate.llm_base_url = u.trim().to_string();
        }
        if let Some(k) = req.llm_api_key.filter(|v| !v.trim().is_empty()) {
            candidate.llm_api_key = k.trim().to_string();
        }
        if let Some(m) = req.llm_model.filter(|v| !v.trim().is_empty()) {
            candidate.llm_model = m.trim().to_string();
        }
        if let Some(models) = req.llm_models {
            let clean: Vec<String> = models
                .into_iter()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .collect();
            if !clean.is_empty() {
                candidate.llm_models = clean;
            }
        }
        if !candidate.llm_model.trim().is_empty() && !candidate.llm_models.contains(&candidate.llm_model) {
            candidate.llm_models.insert(0, candidate.llm_model.clone());
        }
    }
    match ai::test_llm_connection(&st.rt.client, &candidate).await {
        Ok(msg) => {
            // Test başarılıysa belleğe ve PostgreSQL'e otomatik kaydet
            *st.rt.settings.write().await = candidate.clone();
            let db_res = candidate.save_to_db(st.rt.pool.as_ref(), &st.rt.enc_key).await;
            let dto = candidate.to_public_dto(st.rt.pool.is_some(), st.rt.db_error.clone());
            Json(serde_json::json!({
                "ok": true,
                "message": if db_res.is_ok() { format!("{msg} (Otomatik kaydedildi)") } else { msg },
                "settings": dto,
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "message": e })),
        )
            .into_response(),
    }
}

async fn live_price_map(rt: &AppRuntime) -> HashMap<String, f64> {
    let cached = rt.last_all_prices.read().await.clone();
    if !cached.is_empty() {
        return cached;
    }
    #[derive(Deserialize)]
    struct PriceTick {
        symbol: String,
        price: String,
    }
    let mut out = HashMap::new();
    if let Ok(resp) = rt
        .client
        .get("https://api.binance.com/api/v3/ticker/price")
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
    {
        if let Ok(items) = resp.json::<Vec<PriceTick>>().await {
            for it in items {
                if it.symbol.ends_with("TRY") || it.symbol.ends_with("USDT") {
                    if let Ok(px) = it.price.parse::<f64>() {
                        if px > 0.0 && px.is_finite() {
                            out.insert(it.symbol, px);
                        }
                    }
                }
            }
        }
    }
    if !out.is_empty() {
        *rt.last_all_prices.write().await = out.clone();
    }
    out
}

async fn api_tr_account(State(st): State<ServerState>) -> Json<binance_tr::TrAccountSummary> {
    let s = st.rt.settings.read().await.clone();
    let prices = live_price_map(&st.rt).await;
    Json(
        binance_tr::fetch_account_summary(
            &st.rt.client,
            &s.binance_tr_api_key,
            &s.binance_tr_api_secret,
            &prices,
        )
        .await,
    )
}

#[derive(Deserialize)]
struct TrTradesQuery {
    symbol: Option<String>,
}

async fn api_tr_trades(
    State(st): State<ServerState>,
    Query(q): Query<TrTradesQuery>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
    let sym = q.symbol.as_deref().unwrap_or("BTCTRY");
    match binance_tr::list_recent_trades(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        sym,
    )
    .await
    {
        Ok(list) => Json(serde_json::json!({ "ok": true, "trades": list })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct TrBuyReq {
    symbol: String,
    try_amount: f64,
    #[serde(default)]
    event_id: Option<String>,
}

async fn api_tr_buy(
    State(st): State<ServerState>,
    Json(req): Json<TrBuyReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
    if let Some(event_id) = req.event_id.as_deref() {
        return api_m1_buy(&st, &s, &req, event_id).await;
    }

    match binance_tr::market_buy(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        req.try_amount,
    )
    .await
    {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e })),
        ).into_response(),
    }
}

async fn api_m1_buy(
    st: &ServerState,
    settings: &settings::RuntimeSettings,
    req: &TrBuyReq,
    event_id: &str,
) -> axum::response::Response {
    let invalid_event = || (
        StatusCode::CONFLICT,
        Json(serde_json::json!({
            "ok": false,
            "code": "m1_event_invalid",
            "error": "M1 olayı geçerli tarama sinyaliyle eşleşmiyor."
        })),
    ).into_response();
    let Some(event) = m1_events::M1Event::parse(&req.symbol, event_id) else {
        return invalid_event();
    };
    if !(req.try_amount * 100.0).is_finite() || req.try_amount < 15.0 {
        return stop_error(StatusCode::BAD_REQUEST, "Alım tutarı en az 15 TL olmalı.").into_response();
    }
    let api_key = settings.binance_tr_api_key.trim();
    let api_secret = settings.binance_tr_api_secret.trim();
    if api_key.is_empty() || api_secret.is_empty() {
        return stop_error(StatusCode::BAD_REQUEST, "Binance TR hesabı yapılandırılmamış.").into_response();
    }
    let current_signal = {
        let latest = st.rt.latest.read().await;
        let now_ms = chrono::Utc::now().timestamp_millis();
        latest.rows.iter().any(|row| event.matches_signal(row, now_ms))
    };
    if !current_signal {
        return invalid_event();
    }

    let account = m1_events::account_key(api_key);
    let order = binance_tr::market_buy_with_outcome(
        &st.rt.client, api_key, api_secret, event.symbol(), req.try_amount,
    );
    match m1_events::buy(st.rt.pool.as_ref(), &account, &event, order).await {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v })).into_response(),
        Err(m1_events::BuyError::Duplicate) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "ok": false,
                "duplicate": true,
                "error": "Bu M1 olayı için bu hesapta zaten alım başlatıldı."
            })),
        ).into_response(),
        Err(m1_events::BuyError::StoreUnavailable) => stop_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "M1 alım kaydı doğrulanamadı. Emir gönderilmedi.",
        ).into_response(),
        Err(m1_events::BuyError::Order(error)) if error.rejected => {
            stop_error(StatusCode::BAD_REQUEST, &error.message).into_response()
        }
        Err(m1_events::BuyError::Order(error)) => stop_error(
            StatusCode::BAD_GATEWAY,
            &format!("{} {}", binance_tr::UNCERTAIN_ORDER, error.message),
        ).into_response(),
    }
}

#[derive(Deserialize)]
struct TrSellReq {
    #[serde(default)]
    request_id: Option<String>,
    symbol: String,
    quantity: f64,
}

async fn api_tr_sell(
    State(st): State<ServerState>,
    Json(req): Json<TrSellReq>,
) -> impl IntoResponse {
    if st.rt.stop_load_failed {
        return stop_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Akıllı stop kayıtları okunamadı.",
        )
        .into_response();
    }
    // trade_requests::guard holds st.rt.trade_lock for the duration of this handler.
    let _stop_state = st.rt.stop_state_lock.lock().await;
    let s = st.rt.settings.read().await.clone();
    let symbol = smart_stop::normalize_symbol(&req.symbol);
    let stop = st.rt.smart_stops.read().await.get(&symbol).cloned();
    if let Some(mut stop) = stop {
        if stop.has_unresolved_sale() {
            return stop_error(
                StatusCode::CONFLICT,
                "Bu pozisyonun bekleyen satışı doğrulanıyor.",
            )
            .into_response();
        }
        if stop.belongs_to_account(&s.binance_tr_api_key) {
            if let Err(e) = market::refresh_stop_quantity(&st.rt, &s, &mut stop).await {
                return stop_error(StatusCode::BAD_GATEWAY, &e).into_response();
            }
            if stop.qty > 0.0 {
                return match market::submit_tracked_sale(
                    &st.rt,
                    &s,
                    stop,
                    req.quantity,
                    req.request_id.as_deref(),
                )
                .await
                {
                    Ok(v) => (
                        StatusCode::ACCEPTED,
                        Json(serde_json::json!({
                            "ok": true, "data": v, "pending": true
                        })),
                    )
                        .into_response(),
                    Err(e) => match &e {
                        market::TrackedSaleError::Persistence(_) => {
                            stop_error(StatusCode::SERVICE_UNAVAILABLE, &e.to_string())
                                .into_response()
                        }
                        market::TrackedSaleError::Rejected(_) => {
                            stop_error(StatusCode::BAD_REQUEST, &e.to_string()).into_response()
                        }
                        market::TrackedSaleError::Unconfirmed { client_id, .. } => (
                            StatusCode::BAD_GATEWAY,
                            Json(serde_json::json!({
                                "ok": false,
                                "pending": true,
                                "error": e.to_string(),
                                "data": { "clientId": client_id }
                            })),
                        )
                            .into_response(),
                    },
                };
            }
            if let Err(e) = st.rt.remove_stop(&symbol).await {
                return stop_error(StatusCode::SERVICE_UNAVAILABLE, &e.to_string()).into_response();
            }
        }
    }
    match binance_tr::market_sell(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        req.quantity,
    )
    .await
    {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct TrLimitReq {
    symbol: String,
    quantity: f64,
    price: f64,
}

async fn api_tr_limit_buy(
    State(st): State<ServerState>,
    Json(req): Json<TrLimitReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
    match binance_tr::limit_buy(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        req.quantity,
        req.price,
    )
    .await
    {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
    }
}

async fn api_tr_limit_sell(
    State(st): State<ServerState>,
    Json(req): Json<TrLimitReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
    match binance_tr::limit_sell(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        req.quantity,
        req.price,
    )
    .await
    {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct TrStopLimitReq {
    symbol: String,
    quantity: f64,
    stop_price: f64,
    limit_price: f64,
}

async fn api_tr_stop_limit_sell(
    State(st): State<ServerState>,
    Json(req): Json<TrStopLimitReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
    match binance_tr::stop_limit_sell(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        req.quantity,
        req.stop_price,
        req.limit_price,
    )
    .await
    {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct TrOcoReq {
    symbol: String,
    quantity: f64,
    tp_price: f64,
    sl_stop_price: f64,
    sl_limit_price: f64,
}

async fn api_tr_oco_sell(
    State(st): State<ServerState>,
    Json(req): Json<TrOcoReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
    match binance_tr::oco_sell(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        req.quantity,
        req.tp_price,
        req.sl_stop_price,
        req.sl_limit_price,
    )
    .await
    {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
    }
}

async fn api_tr_smart_stops(
    State(st): State<ServerState>,
) -> (StatusCode, Json<serde_json::Value>) {
    if st.rt.stop_load_failed {
        return stop_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Akıllı stop kayıtları okunamadı.",
        );
    }
    let tracked: Vec<smart_stop::SmartStop> =
        st.rt.smart_stops.read().await.values().cloned().collect();
    let key = st.rt.settings.read().await.binance_tr_api_key.clone();
    let mut stops = Vec::with_capacity(tracked.len());
    for stop in tracked {
        let age = st.rt.stop_price_age_ms(&stop).await;
        let mut row = serde_json::json!(stop);
        row["needs_rearm"] = serde_json::json!(!stop.belongs_to_account(&key));
        row["price_age_ms"] = serde_json::json!(age);
        row["price_stale"] =
            serde_json::json!(age.is_none_or(|ms| ms > market::STOP_PRICE_MAX_AGE_MS));
        stops.push(row);
    }
    let logs = smart_stop::list_logs(st.rt.pool.as_ref()).await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "stops": stops, "logs": logs })),
    )
}

fn stop_error(status: StatusCode, error: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(serde_json::json!({ "ok": false, "error": error })),
    )
}

#[derive(Deserialize)]
struct ArmStopReq {
    symbol: String,
    entry_price: f64,
    qty: f64,
    mode: String,
    trigger_pct: Option<f64>,
    dist_pct: Option<f64>,
}

async fn api_tr_smart_stops_arm(
    State(st): State<ServerState>,
    Json(req): Json<ArmStopReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    let sym = smart_stop::normalize_symbol(&req.symbol);
    let dist = req.dist_pct.unwrap_or(1.0);
    let is_try_symbol = sym.strip_suffix("TRY").is_some_and(|base| {
        !base.is_empty() && base != "TRY" && base.bytes().all(|ch| ch.is_ascii_alphanumeric())
    });
    if !is_try_symbol
        || !matches!(req.mode.as_str(), "be" | "trail")
        || !req.entry_price.is_finite()
        || req.entry_price <= 0.0
        || !req.qty.is_finite()
        || req.qty <= 0.0
        || !dist.is_finite()
        || req
            .trigger_pct
            .is_some_and(|pct| !pct.is_finite() || pct < 0.0)
    {
        return stop_error(
            StatusCode::BAD_REQUEST,
            "Akıllı stop parametreleri geçersiz.",
        );
    }
    let _trade = st.rt.trade_lock.lock().await;
    let _stop_state = st.rt.stop_state_lock.lock().await;
    if st.rt.stop_load_failed || st.rt.pool.is_none() {
        return stop_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Akıllı stop için PostgreSQL bağlantısı gerekli.",
        );
    }
    let settings = st.rt.settings.read().await.clone();
    let key = &settings.binance_tr_api_key;
    let secret = &settings.binance_tr_api_secret;
    if key.trim().is_empty() || secret.trim().is_empty() {
        return stop_error(StatusCode::BAD_REQUEST, "Binance TR API anahtarları eksik.");
    }
    let mut existing = st.rt.smart_stops.read().await.get(&sym).cloned();
    if existing
        .as_ref()
        .is_some_and(smart_stop::SmartStop::has_unresolved_sale)
    {
        return stop_error(
            StatusCode::CONFLICT,
            "Bu pozisyonun bekleyen satışı doğrulanıyor.",
        );
    }
    if let Some(stop) = existing
        .as_mut()
        .filter(|stop| stop.belongs_to_account(key))
    {
        if let Err(e) = market::refresh_stop_quantity(&st.rt, &settings, stop).await {
            return stop_error(StatusCode::BAD_GATEWAY, &e);
        }
    }
    let mut updated = if let Some(stop) =
        existing.filter(|stop| stop.belongs_to_account(key) && stop.qty > 0.0)
    {
        stop
    } else {
        let balance = match binance_tr::fetch_asset_quantity(&st.rt.client, key, secret, &sym).await
        {
            Ok(balance) => balance,
            Err(e) => return stop_error(StatusCode::BAD_GATEWAY, &e),
        };
        if balance.total() <= 0.0 {
            return stop_error(
                StatusCode::BAD_REQUEST,
                "Akıllı stop için Binance TR üzerinde açık pozisyon bulunamadı.",
            );
        }
        let mut stop =
            smart_stop::SmartStop::new(&sym, req.entry_price, req.qty.min(balance.total()), dist);
        stop.bind_position(key, balance.observed_at_ms);
        stop
    };
    updated.qty = updated.qty.min(req.qty);
    if req.mode == "be" {
        updated.arm_breakeven(req.trigger_pct.unwrap_or(1.0));
    } else {
        updated.arm_trailing(req.trigger_pct.unwrap_or(2.5), dist);
    }
    if let Err(e) = st.rt.save_stop(updated.clone()).await {
        return stop_error(
            StatusCode::SERVICE_UNAVAILABLE,
            &format!("Akıllı stop kaydedilemedi: {e}"),
        );
    }
    smart_stop::log_event(
        st.rt.pool.as_ref(),
        &sym,
        if req.mode == "be" {
            "BE_SİLAH"
        } else {
            "TRL_SİLAH"
        },
        &format!(
            "Giriş {:.4} · Tetik %{:.1} · Mesafe %{:.1}",
            updated.entry_price,
            if req.mode == "be" {
                updated.be_trigger_pct
            } else {
                updated.trail_trigger_pct
            },
            updated.trail_dist_pct
        ),
    )
    .await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "stop": updated })),
    )
}

#[derive(Deserialize)]
struct CancelStopReq {
    symbol: String,
    mode: String,
}

async fn api_tr_smart_stops_cancel(
    State(st): State<ServerState>,
    Json(req): Json<CancelStopReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    if st.rt.stop_load_failed {
        return stop_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Akıllı stop kayıtları okunamadı.",
        );
    }
    if !matches!(req.mode.as_str(), "be" | "trail" | "all") {
        return stop_error(StatusCode::BAD_REQUEST, "Akıllı stop iptal modu geçersiz.");
    }
    let sym = smart_stop::normalize_symbol(&req.symbol);
    let _trade = st.rt.trade_lock.lock().await;
    let _stop_state = st.rt.stop_state_lock.lock().await;
    let existing = st.rt.smart_stops.read().await.get(&sym).cloned();
    let Some(mut stop) = existing else {
        return (StatusCode::OK, Json(serde_json::json!({ "ok": true })));
    };
    if stop.sale_client_id.is_some() {
        return stop_error(
            StatusCode::CONFLICT,
            "İptalden önce Binance TR satışının sonucu doğrulanmalı.",
        );
    }
    if matches!(req.mode.as_str(), "be" | "all") {
        stop.cancel_breakeven();
        if stop.exit_reason.as_deref() == Some(smart_stop::SmartStopExit::Breakeven.label()) {
            stop.exit_reason = None;
        }
    }
    if matches!(req.mode.as_str(), "trail" | "all") {
        stop.cancel_trailing();
        if stop.exit_reason.as_deref() == Some(smart_stop::SmartStopExit::Trailing.label()) {
            stop.exit_reason = None;
        }
    }
    let result = if stop.is_any_armed_or_active() {
        st.rt.save_stop(stop).await
    } else {
        st.rt.remove_stop(&sym).await
    };
    if let Err(e) = result {
        return stop_error(
            StatusCode::SERVICE_UNAVAILABLE,
            &format!("Akıllı stop iptali kaydedilemedi: {e}"),
        );
    }
    smart_stop::log_event(st.rt.pool.as_ref(), &sym, "İPTAL", &req.mode).await;
    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct TrCancelReq {
    symbol: String,
    order_id: String,
}

async fn api_tr_cancel(
    State(st): State<ServerState>,
    Json(req): Json<TrCancelReq>,
) -> impl IntoResponse {
    let Ok(_trade) = st.rt.trade_lock.try_lock() else {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"ok":false,"error":"Başka bir işlem devam ediyor."}))).into_response();
    };
    let s = st.rt.settings.read().await.clone();
    match binance_tr::cancel_order(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        &req.order_id,
    )
    .await
    {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
    }
}

async fn api_ai_messages(State(st): State<ServerState>) -> Json<Vec<ai::AiMessageItem>> {
    Json(ai::load_recent_messages(st.rt.pool.as_ref()).await)
}

async fn api_ai_clear(State(st): State<ServerState>) -> Json<serde_json::Value> {
    ai::clear_messages(st.rt.pool.as_ref()).await;
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct AiAskReq {
    symbol: Option<String>,
    question: String,
}

async fn api_ai_ask(
    State(st): State<ServerState>,
    Json(req): Json<AiAskReq>,
) -> Json<serde_json::Value> {
    let snap = st.rt.latest.read().await.clone();
    let s = st.rt.settings.read().await.clone();
    let all_prices = st.rt.last_all_prices.read().await.clone();
    let mut target_sym = req
        .symbol
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.to_uppercase());
    if target_sym.is_none() {
        let q_up = req.question.to_uppercase();
        target_sym = all_prices
            .keys()
            .filter(|k| k.ends_with("TRY") && k.len() >= 5)
            .filter(|k| q_up.contains(k.as_str()))
            .max_by_key(|k| k.len())
            .cloned();
    }

    let sym_row = target_sym
        .as_deref()
        .and_then(|sym| snap.rows.iter().find(|r| r.symbol.eq_ignore_ascii_case(sym)));

    let mut ctx_parts = vec![format!(
        "Tarama {} | {} parite ({} canlı fiyat) | ELİT:{} HIZLI:{} | Toplam ShortLiq:${:.0}",
        snap.scanned_at_wall,
        snap.total_symbols,
        all_prices.len(),
        snap.elite_count,
        snap.fast_count,
        snap.total_short_liq_usdt
    )];

    let mut entry_px = sym_row.map(|r| r.last_price).unwrap_or(0.0);
    let pred_pct = sym_row.map(|r| r.pred_15m_pct).unwrap_or(0.0);

    if let Some(sym) = target_sym.as_deref() {
        if let Some(r) = sym_row {
            ctx_parts.push(format!(
                "Seçili {}: Fiyat:{:.4} 1dk:{:+.2}% 5dk:{:+.2}% Skor:{:.0} ({}) ML15:{:+.2}% (Up:%{:.0}/Dn:%{:.0}/Rev:%{:.0}) Liq:${:.0}",
                r.symbol,
                r.last_price,
                r.chg_1m.unwrap_or(0.0),
                r.chg_5m.unwrap_or(0.0),
                r.final_score,
                r.tier,
                r.pred_15m_pct,
                r.pred_15m_up * 100.0,
                r.pred_15m_dn * 100.0,
                r.pred_15m_rev * 100.0,
                r.short_liq_usdt
            ));
        } else {
            if let Some(&px) = all_prices.get(sym) {
                entry_px = px;
                ctx_parts.push(format!("Seçili {} (genel evren): Anlık Fiyat:{:.4}", sym, px));
            }
            if let Some(ts) = st.rt.last_all_snapshots.read().await.get(sym) {
                ctx_parts.push(format!(
                    "Snapshot {}: 24s:{:+.2}% Skor:{:.0} RSI:{:.1} ADX:{:.1} Taker:%{:.0}",
                    sym, ts.ch24, ts.score, ts.rsi14, ts.adx14, ts.taker_buy_pct_last
                ));
            }
        }
        if let Ok(candles) = market::fetch_klines(&st.rt.client, sym, "5m", 60).await {
            if let Some(ta_s) = ta::compute_ta(&candles) {
                if entry_px <= 0.0 {
                    entry_px = ta_s.last_close;
                }
                ctx_parts.push(format!(
                    "TA(5m): Fiyat:{:.4} RSI:{:.1} ADX:{:.1} Ribbon:{} BB:{:.2} distVWAP:{:+.2}% ATR:{:.2}%",
                    ta_s.last_close, ta_s.rsi14, ta_s.adx14, ta_s.ribbon, ta_s.bb_pos, ta_s.dist_vwap_pct, ta_s.atr14_pct
                ));
            }
        }
        if let Some(ob) = ta::fetch_orderbook_walls(&st.rt.client, sym).await {
            ctx_parts.push(format!(
                "Defter: Spread:{:.3}% Dengesizlik:{:+.1}% BidTop:{:.0}TL AskTop:{:.0}TL",
                ob.spread_pct, ob.imbalance_pct, ob.bid_total_try, ob.ask_total_try
            ));
        }
    } else {
        let snapshots = st.rt.last_all_snapshots.read().await;
        let mut board: Vec<(f64, &crate::paper::OpportunityRow, Option<f64>, Option<f64>)> = snap
            .rows
            .iter()
            .map(|r| {
                let ml30 = r.ml30_score;
                let pump = snapshots
                    .get(&r.symbol)
                    .and_then(crate::pump_model::predict_pump);
                (ml30.unwrap_or(0.0) + pump.unwrap_or(0.0), r, ml30, pump)
            })
            .collect();
        board.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        ctx_parts.push(
            "FIRSAT PANOSU (30SN + M1 PATLAMA pump toplamina gore sirali; V6=false olanlar UZAK DUR/RISKLI sayilir ve elenir):"
                .to_string(),
        );
        for (i, (combined, r, ml30, pump)) in board.iter().take(12).enumerate() {
            ctx_parts.push(format!(
                "{}. {} | {} {} | fiyat {:.4} | 1dk {:+.2}% 5dk {:+.2}% | 30SN {} | M1pump {} | TOPLAM {:.0} | final {:.0} | stopRisk {:.0}% | ml15 {:+.2}% | fast {:.0}% | liq ${:.0} | spread {} | V6={}",
                i + 1,
                r.symbol,
                r.tier,
                r.eta_label,
                r.last_price,
                r.chg_1m.unwrap_or(0.0),
                r.chg_5m.unwrap_or(0.0),
                ml30.map(|v| format!("{v:.0}"))
                    .unwrap_or_else(|| "-".into()),
                pump.map(|v| format!("{v:.0}"))
                    .unwrap_or_else(|| "-".into()),
                combined,
                r.final_score,
                r.stop_risk_prob * 100.0,
                r.pred_15m_pct,
                r.pred_15m_fast * 100.0,
                r.short_liq_usdt,
                r.spread_pct
                    .map(|v| format!("{v:.2}%"))
                    .unwrap_or_else(|| "-".into()),
                r.v6_allow
            ));
        }
        drop(snapshots);
        ctx_parts.push(format!(
            "Paper 10K: Nakit:{:.0}TL Açık:{} Bakiye:{:.0}TL K/Z:{:+.2}TL",
            snap.paper.cash_try,
            snap.paper.open_positions.len(),
            snap.paper.total_equity_try,
            snap.paper.total_pnl_try
        ));
    }

    let reply = ai::ask_scanner_ai(
        &st.rt.client,
        st.rt.pool.as_ref(),
        &st.rt.mem_cache,
        &s,
        target_sym.as_deref(),
        entry_px,
        pred_pct,
        &req.question,
        &ctx_parts.join("\n"),
    )
    .await;
    Json(serde_json::json!({ "reply": reply }))
}

async fn api_ai_reflect(State(st): State<ServerState>) -> Json<serde_json::Value> {
    let s = st.rt.settings.read().await.clone();
    let rule = ai::run_self_reflection(&st.rt.client, st.rt.pool.as_ref(), &st.rt.mem_cache, &s).await;
    Json(serde_json::json!({ "rule": rule }))
}

#[derive(Deserialize)]
struct MemoryQuery {
    q: Option<String>,
    symbol: Option<String>,
}

async fn api_memory_list(
    State(st): State<ServerState>,
    Query(q): Query<MemoryQuery>,
) -> Json<Vec<vector_memory::MemoryItem>> {
    if let Some(query) = q.q.as_deref().filter(|s| !s.trim().is_empty()) {
        Json(
            vector_memory::recall_layered(
                &st.rt.mem_cache,
                query,
                q.symbol.as_deref(),
                30,
            )
            .await,
        )
    } else {
        Json(st.rt.mem_cache.read().await.iter().take(60).cloned().collect())
    }
}

#[derive(Deserialize)]
struct MemoryAddReq {
    layer: Option<String>,
    kind: Option<String>,
    symbol: Option<String>,
    content: String,
    importance: Option<f64>,
}

async fn api_memory_add(
    State(st): State<ServerState>,
    Json(req): Json<MemoryAddReq>,
) -> Json<serde_json::Value> {
    let item = vector_memory::remember(
        st.rt.pool.as_ref(),
        &st.rt.mem_cache,
        req.layer.as_deref().unwrap_or("semantic"),
        req.kind.as_deref().unwrap_or("lesson"),
        req.symbol.as_deref(),
        &req.content,
        req.importance.unwrap_or(0.8),
    )
    .await;
    Json(serde_json::json!({ "added": item.is_some(), "item": item }))
}

async fn api_memory_delete(
    State(st): State<ServerState>,
    Path(id): Path<i64>,
) -> Json<serde_json::Value> {
    vector_memory::delete_memory(st.rt.pool.as_ref(), &st.rt.mem_cache, id).await;
    Json(serde_json::json!({ "ok": true }))
}

async fn api_predictions_list(State(st): State<ServerState>) -> Json<Vec<vector_memory::PredictionItem>> {
    Json(vector_memory::list_predictions(st.rt.pool.as_ref()).await)
}

async fn ws_handler(ws: WebSocketUpgrade, State(st): State<ServerState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, st))
}

async fn handle_ws(socket: WebSocket, st: ServerState) {
    let (mut sender, mut receiver) = socket.split();
    let initial = st.rt.latest.read().await.clone();
    if let Ok(msg) = serde_json::to_string(&market::WsBroadcastMsg {
        kind: "snapshot".to_string(),
        snapshot: initial,
    }) {
        let _ = sender.send(Message::Text(msg.into())).await;
    }

    let mut rx = st.rt.tx.subscribe();
    let send_task = tokio::spawn(async move {
        while let Ok(txt) = rx.recv().await {
            if sender.send(Message::Text(txt.into())).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(_)) = receiver.next().await {}
    send_task.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn v4_independent_allocation_routes(pool: sqlx::PgPool) {
        let cfg = config::AppConfig {
            port: 0,
            web_dist_dir: String::new(),
            database_url: None,
            app_pin: "v4-test".into(),
            session_secret: "isolated-v4-test-secret".into(),
            binance_tr_api_key: Some("v4-test-key".into()),
            binance_tr_api_secret: Some("v4-test-secret".into()),
            llm_api_url: None,
            llm_api_key: None,
            llm_model: String::new(),
        };
        let rt = AppRuntime::new(Some(pool.clone()), None, Default::default(), &cfg).await;
        let auth = AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone());
        let st = ServerState { cfg, auth, rt };
        let save_real = |pct| api_tr_auto_toggle(State(st.clone()), Json(TrAutoToggleReq {
            enabled: None, alloc_pct: Some(pct), entry_cfg: None,
        }));
        assert_eq!(save_real(91.).await.into_response().status(), StatusCode::BAD_REQUEST);
        assert_eq!(save_real(32.5).await.into_response().status(), StatusCode::OK);
        assert_eq!(st.rt.paper.read().await.alloc_pct, 50.);
        let paper = api_paper_allocation(State(st.clone()), Json(Allocation { alloc_pct: 47.5 })).await.unwrap();
        assert_eq!(paper.alloc_pct, 47.5);
        let restored = AppRuntime::new(Some(pool), None, Default::default(), &st.cfg).await;
        assert_eq!(restored.paper.read().await.alloc_pct, 47.5);
        let auto = restored.real_auto.read().await;
        assert_eq!(auto.alloc_pct, 32.5);
        assert!(!auto.enabled);
    }

    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn m1_buy_route_blocks_a_reserved_event_with_different_request_ids(pool: sqlx::PgPool) {
        let cfg = config::AppConfig {
            port: 0,
            web_dist_dir: String::new(),
            database_url: None,
            app_pin: "m1-test".into(),
            session_secret: "isolated-m1-test-secret".into(),
            binance_tr_api_key: Some("m1-test-key".into()),
            binance_tr_api_secret: Some("m1-test-secret".into()),
            llm_api_url: None,
            llm_api_key: None,
            llm_model: String::new(),
        };
        let mut rt = AppRuntime::new(Some(pool.clone()), None, Default::default(), &cfg).await;
        Arc::get_mut(&mut rt).unwrap().client = reqwest::Client::builder()
            .no_proxy()
            .resolve("www.binance.tr", SocketAddr::from(([127, 0, 0, 1], 1)))
            .build()
            .unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let candle = now - now.rem_euclid(60_000);
        let mut row = opportunity::tests::sample_row("ETHTRY", true, 60.0);
        row.candle_ts = Some(candle);
        row.chg_1m = Some(3.0);
        rt.latest.write().await.rows = vec![row];
        sqlx::query(
            "INSERT INTO m1_events (account_key, symbol, candle_open_ms, state)
             VALUES ($1, 'ETHTRY', $2, 'ambiguous')",
        )
        .bind(m1_events::account_key("m1-test-key"))
        .bind(candle)
        .execute(&pool)
        .await
        .unwrap();
        let auth = AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone());
        let st = ServerState { cfg, auth, rt };

        for request_id in ["tab-1-click", "tab-2-click"] {
            let req = serde_json::from_value(serde_json::json!({
                "symbol": "ETHTRY",
                "event_id": format!("ETHTRY:ts:{candle}"),
                "try_amount": 500.0,
                "request_id": request_id,
            })).unwrap();
            let response = api_tr_buy(State(st.clone()), Json(req)).await.into_response();
            assert_eq!(response.status(), StatusCode::CONFLICT);
            let bytes = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["duplicate"], true);
        }
    }
}
