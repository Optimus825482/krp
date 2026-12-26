mod ai;
mod auth;
mod binance_tr;
mod config;
mod db;
mod liquidation;
mod market;
mod ml;
mod opportunity;
mod paper;
mod scanner;
mod settings;
mod smart_stop;
mod ta;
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
    market::spawn_live_price_ws(rt.clone());

    let auth = AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone());
    let state = ServerState {
        cfg: cfg.clone(),
        auth: auth.clone(),
        rt,
    };

    let protected_api = Router::new()
        .route("/api/opportunities", get(api_opportunities))
        .route("/api/symbols", get(api_symbols))
        .route("/api/klines", get(api_klines))
        .route("/api/ta", get(api_ta))
        .route("/api/paper", get(api_paper))
        .route("/api/paper/toggle", post(api_paper_toggle))
        .route("/api/paper/reset", post(api_paper_reset))
        .route("/api/paper/close", post(api_paper_close))
        .route("/api/ml/status", get(api_ml_status))
        .route("/api/reports", get(api_reports))
        .route("/api/settings", get(api_settings_get).put(api_settings_put))
        .route("/api/settings/test-llm", post(api_settings_test_llm))
        .route("/api/tr/account", get(api_tr_account))
        .route("/api/tr/trades", get(api_tr_trades))
        .route("/api/tr/buy", post(api_tr_buy))
        .route("/api/tr/sell", post(api_tr_sell))
        .route("/api/tr/limit-buy", post(api_tr_limit_buy))
        .route("/api/tr/limit-sell", post(api_tr_limit_sell))
        .route("/api/tr/stop-limit-sell", post(api_tr_stop_limit_sell))
        .route("/api/tr/oco-sell", post(api_tr_oco_sell))
        .route("/api/tr/cancel", post(api_tr_cancel))
        .route("/api/tr/rotate", post(api_tr_rotate))
        .route("/api/tr/smart-stops", get(api_tr_smart_stops))
        .route("/api/tr/smart-stops/arm", post(api_tr_smart_stops_arm))
        .route("/api/tr/smart-stops/cancel", post(api_tr_smart_stops_cancel))
        .route("/api/ai/messages", get(api_ai_messages))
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

async fn api_paper_toggle(State(st): State<ServerState>) -> Json<paper::PaperSummaryDto> {
    let dto = {
        let mut pf = st.rt.paper.write().await;
        pf.enabled = !pf.enabled;
        pf.persist_state(st.rt.pool.as_ref()).await;
        pf.summary()
    };
    Json(dto)
}

async fn api_paper_reset(State(st): State<ServerState>) -> Json<paper::PaperSummaryDto> {
    paper::PaperPortfolio::clear_closed_trades_db(st.rt.pool.as_ref()).await;
    let dto = {
        let mut pf = st.rt.paper.write().await;
        pf.reset_10k();
        pf.persist_state(st.rt.pool.as_ref()).await;
        pf.summary()
    };
    Json(dto)
}

#[derive(Deserialize)]
struct CloseReq {
    id: i64,
}

async fn api_paper_close(
    State(st): State<ServerState>,
    Json(req): Json<CloseReq>,
) -> Json<paper::PaperSummaryDto> {
    let now_sec = chrono::Utc::now().timestamp();
    let wall = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
        .format("%H:%M:%S")
        .to_string();
    let dto = {
        let mut pf = st.rt.paper.write().await;
        if let Some(idx) = pf.open_positions.iter().position(|p| p.id == req.id) {
            let sc = pf.open_positions[idx].last_exit_score;
            if let Some(closed) = pf.close_position_idx(idx, now_sec, &wall, "Manuel Satış", sc, 0.12) {
                paper::PaperPortfolio::persist_closed_trade(st.rt.pool.as_ref(), &closed).await;
            }
            pf.persist_state(st.rt.pool.as_ref()).await;
        }
        pf.summary()
    };
    Json(dto)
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

async fn api_ml_status(State(st): State<ServerState>) -> Json<serde_json::Value> {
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

        pending_total = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM ml_forecasts_15m WHERE hit IS NULL AND created_at >= NOW() - INTERVAL '24 hours'",
        )
        .fetch_one(pool)
        .await
        .unwrap_or(0);

        if let Ok(rows) = sqlx::query_as::<_, (String, f64, Option<f64>, f64, Option<f64>, Option<bool>, chrono::DateTime<chrono::Utc>)>(
            "SELECT symbol, entry_price, actual_price, pred_15m_pct, actual_pct, hit, created_at FROM ml_forecasts_15m ORDER BY id DESC LIMIT 40",
        )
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

    Json(serde_json::json!({
        "meta": meta,
        "matured_total": matured_total,
        "matured_hits": matured_hits,
        "pending_total": pending_total,
        "hit_rate_pct": hit_rate,
        "avg_actual_pct": avg_actual_pct,
        "mae_pct": mae_pct,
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
}

async fn api_tr_buy(
    State(st): State<ServerState>,
    Json(req): Json<TrBuyReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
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
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct TrSellReq {
    symbol: String,
    quantity: f64,
}

async fn api_tr_sell(
    State(st): State<ServerState>,
    Json(req): Json<TrSellReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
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
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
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

async fn api_tr_smart_stops(State(st): State<ServerState>) -> Json<serde_json::Value> {
    let stops: Vec<smart_stop::SmartStop> =
        st.rt.smart_stops.read().await.values().cloned().collect();
    let logs = smart_stop::list_logs(st.rt.pool.as_ref()).await;
    Json(serde_json::json!({ "stops": stops, "logs": logs }))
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
) -> Json<serde_json::Value> {
    let sym = req.symbol.replace('_', "").to_uppercase();
    let dist = req.dist_pct.unwrap_or(1.0);
    let updated = {
        let mut g = st.rt.smart_stops.write().await;
        let entry = g
            .entry(sym.clone())
            .or_insert_with(|| smart_stop::SmartStop::new(&sym, req.entry_price, req.qty, dist));
        if req.entry_price > 0.0 && entry.entry_price <= 0.0 {
            entry.entry_price = req.entry_price;
        }
        if req.qty > 0.0 {
            entry.qty = req.qty;
        }
        if req.mode == "be" {
            entry.arm_breakeven(req.trigger_pct.unwrap_or(1.0));
        } else {
            entry.arm_trailing(req.trigger_pct.unwrap_or(2.5), dist);
        }
        entry.clone()
    };
    smart_stop::upsert(st.rt.pool.as_ref(), &updated).await;
    smart_stop::log_event(
        st.rt.pool.as_ref(),
        &sym,
        if req.mode == "be" { "BE_SİLAH" } else { "TRL_SİLAH" },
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
    Json(serde_json::json!({ "ok": true, "stop": updated }))
}

#[derive(Deserialize)]
struct CancelStopReq {
    symbol: String,
    mode: String,
}

async fn api_tr_smart_stops_cancel(
    State(st): State<ServerState>,
    Json(req): Json<CancelStopReq>,
) -> Json<serde_json::Value> {
    let sym = req.symbol.replace('_', "").to_uppercase();
    let mut remove_db = false;
    let mut updated_opt = None;
    {
        let mut g = st.rt.smart_stops.write().await;
        if let Some(entry) = g.get_mut(&sym) {
            if req.mode == "be" {
                entry.cancel_breakeven();
            } else if req.mode == "trail" {
                entry.cancel_trailing();
            } else {
                entry.cancel_breakeven();
                entry.cancel_trailing();
            }
            if !entry.is_any_armed_or_active() {
                g.remove(&sym);
                remove_db = true;
            } else {
                updated_opt = Some(entry.clone());
            }
        }
    }
    if remove_db {
        smart_stop::delete_by_symbol(st.rt.pool.as_ref(), &sym).await;
    } else if let Some(u) = updated_opt {
        smart_stop::upsert(st.rt.pool.as_ref(), &u).await;
    }
    smart_stop::log_event(st.rt.pool.as_ref(), &sym, "İPTAL", &req.mode).await;
    Json(serde_json::json!({ "ok": true }))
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

#[derive(Deserialize)]
struct TrRotateReq {
    symbol: String,
}

async fn api_tr_rotate(
    State(st): State<ServerState>,
    Json(req): Json<TrRotateReq>,
) -> impl IntoResponse {
    let s = st.rt.settings.read().await.clone();
    let prices = live_price_map(&st.rt).await;
    match binance_tr::quick_rotate_buy(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &req.symbol,
        &prices,
    )
    .await
    {
        Ok(msg) => Json(serde_json::json!({ "ok": true, "message": msg })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": e }))).into_response(),
    }
}

async fn api_ai_messages(State(st): State<ServerState>) -> Json<Vec<ai::AiMessageItem>> {
    Json(ai::load_recent_messages(st.rt.pool.as_ref()).await)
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
    let sym_row = req
        .symbol
        .as_deref()
        .and_then(|sym| snap.rows.iter().find(|r| r.symbol.eq_ignore_ascii_case(sym)));

    let mut ctx_parts = vec![format!(
        "Tarama {} | {} parite | ELİT:{} HIZLI:{} | Toplam ShortLiq:${:.0}",
        snap.scanned_at_wall,
        snap.total_symbols,
        snap.elite_count,
        snap.fast_count,
        snap.total_short_liq_usdt
    )];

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
        if let Ok(candles) = market::fetch_klines(&st.rt.client, &r.symbol, "5m", 60).await {
            if let Some(ta_s) = ta::compute_ta(&candles) {
                ctx_parts.push(format!(
                    "TA(5m): RSI:{:.1} ADX:{:.1} Ribbon:{} BB:{:.2} distVWAP:{:+.2}% ATR:{:.2}%",
                    ta_s.rsi14, ta_s.adx14, ta_s.ribbon, ta_s.bb_pos, ta_s.dist_vwap_pct, ta_s.atr14_pct
                ));
            }
        }
        if let Some(ob) = ta::fetch_orderbook_walls(&st.rt.client, &r.symbol).await {
            ctx_parts.push(format!(
                "Defter: Spread:{:.3}% Dengesizlik:{:+.1}% BidTop:{:.0}TL AskTop:{:.0}TL",
                ob.spread_pct, ob.imbalance_pct, ob.bid_total_try, ob.ask_total_try
            ));
        }
    } else {
        for r in snap.rows.iter().take(5) {
            ctx_parts.push(format!(
                "{} ({}) Skor:{:.0} 5dk:{:+.2}% ML15:{:+.2}% Liq:${:.0}",
                r.symbol,
                r.tier,
                r.final_score,
                r.chg_5m.unwrap_or(0.0),
                r.pred_15m_pct,
                r.short_liq_usdt
            ));
        }
    }

    let entry_px = sym_row.map(|r| r.last_price).unwrap_or(0.0);
    let pred_pct = sym_row.map(|r| r.pred_15m_pct).unwrap_or(0.0);
    let reply = ai::ask_scanner_ai(
        &st.rt.client,
        st.rt.pool.as_ref(),
        &st.rt.mem_cache,
        &s,
        req.symbol.as_deref(),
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
