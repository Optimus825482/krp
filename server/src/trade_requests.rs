//! Reserve a request before the exchange call. Unfinished reservations are
//! intentionally never replayed after a timeout, disconnect or process crash.
use crate::{smart_stop, ServerState};
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

type Reply = (StatusCode, Json<Value>);
type Record = (String, Option<Reply>);
static LOCAL: LazyLock<Mutex<HashMap<String, Record>>> = LazyLock::new(Default::default);
static PENDING_SALES: LazyLock<Mutex<HashMap<String, (String, Option<f64>)>>> =
    LazyLock::new(Default::default);

pub fn register_pending_sale(client_id: &str, request_id: &str) {
    register_pending_sale_with_qty(client_id, request_id, None);
}

pub fn register_pending_sale_with_qty(
    client_id: &str,
    request_id: &str,
    requested_qty: Option<f64>,
) {
    let valid_qty = requested_qty.filter(|q| q.is_finite() && *q > 0.0);
    PENDING_SALES
        .lock()
        .unwrap()
        .insert(client_id.to_owned(), (request_id.to_owned(), valid_qty));
}

pub fn forget_pending_sale(client_id: &str) {
    PENDING_SALES.lock().unwrap().remove(client_id);
}

pub fn is_manual_pending_sale(client_id: &str) -> bool {
    PENDING_SALES.lock().unwrap().contains_key(client_id)
}

pub async fn get_status(
    State(st): State<ServerState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if let Some(pool) = st.rt.pool.as_ref() {
        match sqlx::query_as::<_, (Option<i32>, Option<Value>)>(
            "SELECT http_status, response FROM trade_requests WHERE request_id=$1",
        )
        .bind(&id)
        .fetch_optional(pool)
        .await
        {
            Ok(Some((Some(code), Some(body)))) => {
                let status = StatusCode::from_u16(code as u16).unwrap_or(StatusCode::OK);
                return (status, Json(body)).into_response();
            }
            Ok(Some(_)) => {
                return (
                    StatusCode::ACCEPTED,
                    Json(json!({
                        "ok": true,
                        "pending": true,
                        "status": "PENDING",
                        "requestId": id
                    })),
                )
                    .into_response();
            }
            Ok(None) => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({"ok": false, "error": "İstek bulunamadı."})),
                )
                    .into_response();
            }
            Err(e) => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"ok": false, "error": format!("İstek durumu okunamadı: {e}")})),
                )
                    .into_response();
            }
        }
    }

    let found = LOCAL.lock().unwrap().get(&id).cloned();
    match found {
        Some((_, Some((status, Json(body))))) => (status, Json(body)).into_response(),
        Some((_, None)) => (
            StatusCode::ACCEPTED,
            Json(json!({
                "ok": true,
                "pending": true,
                "status": "PENDING",
                "requestId": id
            })),
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"ok": false, "error": "İstek bulunamadı."})),
        )
            .into_response(),
    }
}

pub async fn update_response(
    pool: Option<&PgPool>,
    id: &str,
    status: StatusCode,
    body: Value,
) -> Result<bool, sqlx::Error> {
    if let Some(pool) = pool {
        let result = sqlx::query(
            "UPDATE trade_requests SET http_status=$2,response=$3 WHERE request_id=$1",
        )
        .bind(id)
        .bind(i32::from(status.as_u16()))
        .bind(&body)
        .execute(pool)
        .await?;
        return Ok(result.rows_affected() > 0);
    }
    let mut map = LOCAL.lock().unwrap();
    if let Some(record) = map.get_mut(id) {
        record.1 = Some((status, Json(body)));
        return Ok(true);
    }
    Ok(false)
}

fn build_reconciled_response(
    existing: Option<Value>,
    client_id: &str,
    executed_qty: f64,
    remaining_position_qty: f64,
    terminal: bool,
    requested_qty: Option<f64>,
) -> (StatusCode, Value) {
    let mut body = existing.filter(Value::is_object).unwrap_or_else(|| json!({}));
    let data = body
        .as_object_mut()
        .unwrap()
        .entry("data".to_owned())
        .or_insert_with(|| json!({}));
    if !data.is_object() {
        *data = json!({});
    }
    let data_obj = data.as_object_mut().unwrap();
    let effective_requested = requested_qty
        .filter(|q| q.is_finite() && *q > 0.0)
        .or_else(|| {
            data_obj
                .get("requestedQty")
                .and_then(|v| v.as_f64())
                .filter(|q| q.is_finite() && *q > 0.0)
        })
        .unwrap_or_else(|| (executed_qty + remaining_position_qty).max(0.0));
    let raw_order_remaining = (effective_requested - executed_qty).max(0.0);
    let order_filled = raw_order_remaining <= 1e-9;
    let order_remaining_qty = if order_filled {
        0.0
    } else {
        raw_order_remaining
    };

    data_obj
        .entry("clientId".to_owned())
        .or_insert_with(|| json!(client_id));
    data_obj.insert("requestedQty".to_owned(), json!(effective_requested));
    data_obj.insert("executedQty".to_owned(), json!(executed_qty));
    data_obj.insert("orderRemainingQty".to_owned(), json!(order_remaining_qty));
    data_obj.insert("remainingQty".to_owned(), json!(remaining_position_qty));
    data_obj.insert("terminal".to_owned(), json!(terminal));

    let root = body.as_object_mut().unwrap();
    if !terminal {
        root.insert("ok".to_owned(), json!(true));
        root.insert("pending".to_owned(), json!(true));
        root.remove("error");
        (StatusCode::ACCEPTED, body)
    } else if executed_qty > 0.0 {
        root.insert("ok".to_owned(), json!(true));
        root.insert("pending".to_owned(), json!(false));
        root.insert(
            "status".to_owned(),
            json!(if order_filled {
                "FILLED"
            } else {
                "PARTIAL_FILLED"
            }),
        );
        root.remove("error");
        (StatusCode::OK, body)
    } else {
        root.insert("ok".to_owned(), json!(false));
        root.insert("pending".to_owned(), json!(false));
        root.insert("status".to_owned(), json!("REJECTED"));
        root.insert(
            "error".to_owned(),
            json!("Satış emri gerçekleşmeden sonlandı."),
        );
        (StatusCode::BAD_REQUEST, body)
    }
}

pub async fn resolve_pending_sale(
    pool: Option<&PgPool>,
    client_id: &str,
    executed_qty: f64,
    remaining_position_qty: f64,
    terminal: bool,
    requested_qty: Option<f64>,
) -> Result<bool, sqlx::Error> {
    resolve_pending_sale_checked(
        pool,
        client_id,
        executed_qty,
        remaining_position_qty,
        terminal,
        requested_qty,
        false,
    )
    .await
}

pub async fn resolve_pending_sale_checked(
    pool: Option<&PgPool>,
    client_id: &str,
    executed_qty: f64,
    remaining_position_qty: f64,
    terminal: bool,
    requested_qty: Option<f64>,
    expect_request_record: bool,
) -> Result<bool, sqlx::Error> {
    let mapped = PENDING_SALES.lock().unwrap().get(client_id).cloned();
    let is_manual_sale = expect_request_record || mapped.is_some();
    let (request_id, mapped_requested_qty, existing) = match (pool, mapped) {
        (Some(pool), Some((id, req_qty))) => {
            let row = sqlx::query_as::<_, (Option<Value>,)>(
                "SELECT response FROM trade_requests WHERE request_id=$1",
            )
            .bind(&id)
            .fetch_optional(pool)
            .await?;
            let Some((resp,)) = row else {
                tracing::error!(
                    %client_id,
                    request_id = %id,
                    "manuel satış için beklenen trade_requests kaydı bulunamadı; pending kaydı korunuyor"
                );
                return Err(sqlx::Error::Protocol(format!(
                    "manuel satış için trade_requests kaydı bulunamadı (client_id={client_id}, request_id={id})"
                )));
            };
            (id, req_qty, resp)
        }
        (Some(pool), None) => {
            let row = sqlx::query_as::<_, (String, Option<Value>)>(
                "SELECT request_id, response FROM trade_requests WHERE response->'data'->>'clientId'=$1 LIMIT 1",
            )
            .bind(client_id)
            .fetch_optional(pool)
            .await?;
            let Some((id, resp)) = row else {
                if is_manual_sale {
                    tracing::error!(
                        %client_id,
                        "manuel satış için beklenen trade_requests kaydı bulunamadı"
                    );
                    return Err(sqlx::Error::Protocol(format!(
                        "manuel satış için trade_requests kaydı bulunamadı (client_id={client_id})"
                    )));
                }
                return Ok(false);
            };
            (id, None, resp)
        }
        (None, Some((id, req_qty))) => {
            let resp = {
                let map = LOCAL.lock().unwrap();
                let Some(record) = map.get(&id) else {
                    tracing::error!(
                        %client_id,
                        request_id = %id,
                        "manuel satış için beklenen yerel trade_requests kaydı bulunamadı; pending kaydı korunuyor"
                    );
                    return Err(sqlx::Error::Protocol(format!(
                        "manuel satış için yerel trade_requests kaydı bulunamadı (client_id={client_id}, request_id={id})"
                    )));
                };
                record.1.as_ref().map(|(_, Json(v))| v.clone())
            };
            (id, req_qty, resp)
        }
        (None, None) => {
            if is_manual_sale {
                tracing::error!(
                    %client_id,
                    "manuel satış için beklenen yerel trade_requests kaydı bulunamadı"
                );
                return Err(sqlx::Error::Protocol(format!(
                    "manuel satış için yerel trade_requests kaydı bulunamadı (client_id={client_id})"
                )));
            }
            return Ok(false);
        }
    };

    let effective_requested = requested_qty.or(mapped_requested_qty);
    let (status, body) = build_reconciled_response(
        existing,
        client_id,
        executed_qty,
        remaining_position_qty,
        terminal,
        effective_requested,
    );
    let updated = update_response(pool, &request_id, status, body).await?;
    if !updated && is_manual_sale {
        tracing::error!(
            %client_id,
            %request_id,
            "manuel satış için trade_requests satırı güncellenemedi; pending kaydı korunuyor"
        );
        return Err(sqlx::Error::Protocol(format!(
            "manuel satış için trade_requests satırı güncellenemedi (client_id={client_id}, request_id={request_id})"
        )));
    }
    if terminal {
        forget_pending_sale(client_id);
    }
    Ok(updated)
}

fn error(status: StatusCode, message: &str, pending: bool) -> Reply {
    (
        status,
        Json(json!({"ok":false,"error":message,"pending":pending})),
    )
}

fn replay(existing: &Record, payload: &str) -> Reply {
    if existing.0 != payload {
        return error(
            StatusCode::CONFLICT,
            "İstek kimliği başka işlemde kullanıldı.",
            false,
        );
    }
    existing.1.clone().unwrap_or_else(|| {
        error(
            StatusCode::CONFLICT,
            "İşlem sonucu bekleniyor. Emir geçmişini kontrol edin.",
            true,
        )
    })
}

async fn reserve(
    pool: Option<&PgPool>,
    id: &str,
    payload: &str,
) -> Result<Option<Reply>, sqlx::Error> {
    let Some(pool) = pool else {
        let mut map = LOCAL.lock().unwrap();
        if let Some(row) = map.get(id) {
            return Ok(Some(replay(row, payload)));
        }
        map.insert(id.into(), (payload.into(), None));
        return Ok(None);
    };
    let result = sqlx::query(
        "INSERT INTO trade_requests(request_id,payload) VALUES($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(payload)
    .execute(pool)
    .await?;
    if result.rows_affected() == 1 {
        return Ok(None);
    }
    let (original, status, body) = sqlx::query_as::<_, (String, Option<i32>, Option<Value>)>(
        "SELECT payload,http_status,response FROM trade_requests WHERE request_id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    let reply = status
        .zip(body)
        .and_then(|(code, data)| Some((StatusCode::from_u16(code as u16).ok()?, Json(data))));
    Ok(Some(replay(&(original, reply), payload)))
}

async fn finish(pool: Option<&PgPool>, id: &str, reply: &Reply) -> Result<(), sqlx::Error> {
    if let Some(pool) = pool {
        sqlx::query("UPDATE trade_requests SET http_status=$2,response=$3 WHERE request_id=$1")
            .bind(id)
            .bind(i32::from(reply.0.as_u16()))
            .bind(&reply.1 .0)
            .execute(pool)
            .await?;
    } else if let Some(record) = LOCAL.lock().unwrap().get_mut(id) {
        record.1 = Some(reply.clone());
    }
    Ok(())
}

fn valid_order_id(id: &Value) -> bool {
    id.as_u64()
        .or_else(|| id.as_str()?.parse().ok())
        .is_some_and(|n| n > 0)
}

pub async fn guard(State(st): State<ServerState>, req: Request, next: Next) -> Response {
    let invalid = || {
        error(
            StatusCode::BAD_REQUEST,
            "Geçersiz işlem veya istek kimliği. Uygulamayı yenileyin.",
            false,
        )
        .into_response()
    };
    let unavailable = || {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "İşlem kaydı doğrulanamadı. Emir geçmişini kontrol edin.",
            true,
        )
        .into_response()
    };
    let (parts, body) = req.into_parts();
    let Ok(bytes) = to_bytes(body, 8192).await else {
        return invalid();
    };
    let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
        return invalid();
    };
    let Some(id) = data["request_id"].as_str() else {
        return invalid();
    };
    let Some(symbol) = data["symbol"].as_str() else {
        return invalid();
    };
    if !(8..=96).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || symbol.is_empty()
        || !symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return invalid();
    }
    let pool = st.rt.pool.as_ref();
    if st.rt.stop_load_failed || (pool.is_none() && st.cfg.database_url.is_some()) {
        return unavailable();
    }
    let path = parts.uri.path();
    let payload = format!("{path}:{data}");
    match reserve(pool, id, &payload).await {
        Ok(Some(reply)) => return reply.into_response(),
        Err(e) => {
            tracing::error!("Emir kaydı açılamadı: {e}");
            return unavailable();
        }
        Ok(None) => {}
    }
    let reply = if let Ok(_trade) = st.rt.trade_lock.try_lock() {
        let stops = st.rt.smart_stops.read().await;
        let blocked = if path == "/api/tr/rotate" {
            stops.values().any(|s| {
                s.has_unresolved_sale() || s.symbol != smart_stop::normalize_symbol(symbol)
            })
        } else {
            stops
                .get(&smart_stop::normalize_symbol(symbol))
                .is_some_and(|s| s.has_unresolved_sale())
        };
        drop(stops);
        if blocked {
            error(
                StatusCode::CONFLICT,
                "Önce ilgili aktif stopları ve bekleyen satışları kontrol edin.",
                false,
            )
        } else {
            let res = next
                .run(Request::from_parts(parts, Body::from(bytes)))
                .await;
            let status = res.status();
            let Ok(body) = to_bytes(res.into_body(), 1024 * 1024).await else {
                return unavailable();
            };
            let mut data: Value = serde_json::from_slice(&body)
                .unwrap_or_else(|_| json!({"ok":false,"error":"Emir verileri geçersiz."}));
            if status.is_success()
                && data["ok"] == true
                && data.get("message").is_none()
                && !valid_order_id(&data["data"]["orderId"])
            {
                data = json!({"ok":false,"error":crate::binance_tr::UNCERTAIN_ORDER});
            }
            if data["error"]
                .as_str()
                .is_some_and(|e| e.starts_with(crate::binance_tr::UNCERTAIN_ORDER))
            {
                data["pending"] = json!(true);
                (StatusCode::CONFLICT, Json(data))
            } else {
                (status, Json(data))
            }
        }
    } else {
        error(
            StatusCode::CONFLICT,
            "Başka bir işlem sürüyor. Tamamlanmasını bekleyin.",
            false,
        )
    };
    if let Err(e) = finish(pool, id, &reply).await {
        tracing::error!("Emir yanıtı yazılamadı: {e}");
        return unavailable();
    }
    reply.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn check(pool: Option<&PgPool>, id: &str) {
        let (a, b) = tokio::join!(reserve(pool, id, "buy"), reserve(pool, id, "buy"));
        let results = [a.unwrap(), b.unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_none()).count(), 1);
        assert_eq!(
            results.iter().flatten().next().unwrap().1 .0["pending"],
            true
        );
        let reply = (StatusCode::OK, Json(json!({"ok":true,"order":7})));
        finish(pool, id, &reply).await.unwrap();
        assert_eq!(
            reserve(pool, id, "buy").await.unwrap().unwrap().1 .0,
            reply.1 .0
        );
        assert_eq!(
            reserve(pool, id, "rotate").await.unwrap().unwrap().0,
            StatusCode::CONFLICT
        );
    }
    #[tokio::test]
    async fn order_http_replay_and_conflicting_payload() {
        use axum::{middleware, routing::post, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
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
        let state = ServerState {
            auth: crate::auth::AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone()),
            rt: crate::market::AppRuntime::new(None, None, Default::default(), &cfg).await,
            cfg,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let app = Router::new()
            .route(
                "/api/tr/buy",
                post(move || async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"ok":true,"data":{"orderId":42}}))
                }),
            )
            .route_layer(middleware::from_fn_with_state(state, guard));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/tr/buy", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (symbol, id, expected) in [
            ("ADATRY", "", 400),
            ("ADATRY", "http-test1", 200),
            ("ADATRY", "http-test1", 200),
            ("ETHTRY", "http-test1", 409),
        ] {
            let res = client
                .post(&url)
                .json(&json!({"request_id":id,"symbol":symbol}))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status().as_u16(), expected);
            if expected == 200 {
                assert_eq!(res.json::<Value>().await.unwrap()["data"]["orderId"], 42);
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        server.abort();
    }
    #[tokio::test]
    async fn sell_http_replay_and_conflicting_payload() {
        use axum::{middleware, routing::post, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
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
        let state = ServerState {
            auth: crate::auth::AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone()),
            rt: crate::market::AppRuntime::new(None, None, Default::default(), &cfg).await,
            cfg,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let app = Router::new()
            .route(
                "/api/tr/sell",
                post(move || async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"ok":true,"data":{"orderId":99}}))
                }),
            )
            .route_layer(middleware::from_fn_with_state(state, guard));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/tr/sell", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (symbol, qty, id, expected) in [
            ("ADATRY", 10.0, "", 400),
            ("ADATRY", 10.0, "sell-test-1", 200),
            ("ADATRY", 10.0, "sell-test-1", 200),
            ("ADATRY", 20.0, "sell-test-1", 409),
            ("ETHTRY", 10.0, "sell-test-1", 409),
        ] {
            let res = client
                .post(&url)
                .json(&json!({"request_id":id,"symbol":symbol,"quantity":qty}))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status().as_u16(), expected);
            if expected == 200 {
                assert_eq!(res.json::<Value>().await.unwrap()["data"]["orderId"], 99);
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        server.abort();
    }
    #[tokio::test]
    async fn pending_sale_reconciles_to_final_response() {
        let id = "pending-fill-1";
        let client_id = "ss-fill-1";
        let payload = "/api/tr/sell:{\"symbol\":\"ADATRY\",\"quantity\":10.0}";
        assert!(reserve(None, id, payload).await.unwrap().is_none());
        let initial = (
            StatusCode::ACCEPTED,
            Json(json!({"ok":true,"pending":true,"data":{"orderId":23,"clientId":client_id}})),
        );
        finish(None, id, &initial).await.unwrap();
        register_pending_sale(client_id, id);

        // Unresolved replay returns 202
        let replayed = reserve(None, id, payload).await.unwrap().unwrap();
        assert_eq!(replayed.0, StatusCode::ACCEPTED);
        assert_eq!(replayed.1 .0["pending"], true);
        assert_eq!(replayed.1 .0["data"]["orderId"], 23);

        // Non-terminal partial fill stays 202 with updated quantities
        assert!(resolve_pending_sale(None, client_id, 4.0, 6.0, false, None)
            .await
            .unwrap());
        let partial_pending = reserve(None, id, payload).await.unwrap().unwrap();
        assert_eq!(partial_pending.0, StatusCode::ACCEPTED);
        assert_eq!(partial_pending.1 .0["pending"], true);
        assert_eq!(partial_pending.1 .0["data"]["executedQty"], 4.0);
        assert_eq!(partial_pending.1 .0["data"]["remainingQty"], 6.0);

        // Terminal fill updates replay to 200 final result
        assert!(resolve_pending_sale(None, client_id, 10.0, 0.0, true, None)
            .await
            .unwrap());
        let settled = reserve(None, id, payload).await.unwrap().unwrap();
        assert_eq!(settled.0, StatusCode::OK);
        assert_eq!(settled.1 .0["ok"], true);
        assert_eq!(settled.1 .0["pending"], false);
        assert_eq!(settled.1 .0["status"], "FILLED");
        assert_eq!(settled.1 .0["data"]["orderId"], 23);
        assert_eq!(settled.1 .0["data"]["executedQty"], 10.0);
        assert_eq!(settled.1 .0["data"]["remainingQty"], 0.0);
        assert_eq!(settled.1 .0["data"]["terminal"], true);

        // Conflicting payload with same request_id still returns 409
        let conflict = reserve(None, id, "/api/tr/sell:{\"symbol\":\"ADATRY\",\"quantity\":20.0}")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(conflict.0, StatusCode::CONFLICT);

        // A new request_id with the same symbol/quantity proceeds as a fresh request
        assert!(reserve(None, "pending-fill-2", payload)
            .await
            .unwrap()
            .is_none());
    }
    #[tokio::test]
    async fn pending_sale_partial_and_rejected_states() {
        let partial_id = "pending-partial-1";
        let partial_cid = "ss-partial-1";
        let payload = "/api/tr/sell:{\"symbol\":\"ADATRY\",\"quantity\":10.0}";
        assert!(reserve(None, partial_id, payload).await.unwrap().is_none());
        finish(
            None,
            partial_id,
            &(
                StatusCode::ACCEPTED,
                Json(json!({"ok":true,"pending":true,"data":{"orderId":31,"clientId":partial_cid}})),
            ),
        )
        .await
        .unwrap();
        register_pending_sale(partial_cid, partial_id);
        assert!(
            resolve_pending_sale(None, partial_cid, 6.0, 4.0, true, None)
                .await
                .unwrap()
        );
        let settled = reserve(None, partial_id, payload).await.unwrap().unwrap();
        assert_eq!(settled.0, StatusCode::OK);
        assert_eq!(settled.1 .0["ok"], true);
        assert_eq!(settled.1 .0["pending"], false);
        assert_eq!(settled.1 .0["status"], "PARTIAL_FILLED");
        assert_eq!(settled.1 .0["data"]["executedQty"], 6.0);
        assert_eq!(settled.1 .0["data"]["remainingQty"], 4.0);

        let rejected_id = "pending-reject-1";
        let rejected_cid = "ss-reject-1";
        assert!(reserve(None, rejected_id, payload).await.unwrap().is_none());
        finish(
            None,
            rejected_id,
            &(
                StatusCode::BAD_GATEWAY,
                Json(json!({"ok":false,"pending":true,"error":"Satış sonucu doğrulanıyor: timeout","data":{"clientId":rejected_cid}})),
            ),
        )
        .await
        .unwrap();
        register_pending_sale(rejected_cid, rejected_id);
        assert!(
            resolve_pending_sale(None, rejected_cid, 0.0, 10.0, true, None)
                .await
                .unwrap()
        );
        let rejected = reserve(None, rejected_id, payload).await.unwrap().unwrap();
        assert_eq!(rejected.0, StatusCode::BAD_REQUEST);
        assert_eq!(rejected.1 .0["ok"], false);
        assert_eq!(rejected.1 .0["pending"], false);
        assert_eq!(rejected.1 .0["status"], "REJECTED");
        assert_eq!(rejected.1 .0["data"]["executedQty"], 0.0);
        assert_eq!(rejected.1 .0["data"]["remainingQty"], 10.0);
    }
    #[tokio::test]
    async fn sell_http_pending_202_reconciles_to_200_and_allows_new_request_id() {
        use axum::{middleware, routing::post, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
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
        let state = ServerState {
            auth: crate::auth::AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone()),
            rt: crate::market::AppRuntime::new(None, None, Default::default(), &cfg).await,
            cfg,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let app = Router::new()
            .route(
                "/api/tr/sell",
                post(move |Json(body): Json<Value>| {
                    let counter = counter.clone();
                    async move {
                        let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
                        let req_id = body["request_id"].as_str().unwrap().to_owned();
                        let cid = format!("ss-http-pending-{n}");
                        register_pending_sale(&cid, &req_id);
                        (
                            StatusCode::ACCEPTED,
                            Json(json!({
                                "ok": true,
                                "pending": true,
                                "data": { "orderId": 23, "clientId": cid }
                            })),
                        )
                    }
                }),
            )
            .route_layer(middleware::from_fn_with_state(state, guard));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/tr/sell", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // Initial 202
        let res1 = client
            .post(&url)
            .json(&json!({"request_id":"http-pend-1","symbol":"ADATRY","quantity":10.0}))
            .send()
            .await
            .unwrap();
        assert_eq!(res1.status().as_u16(), 202);
        let body1: Value = res1.json().await.unwrap();
        assert_eq!(body1["pending"], true);
        let cid = body1["data"]["clientId"].as_str().unwrap().to_owned();

        // Replay while pending stays 202
        let res2 = client
            .post(&url)
            .json(&json!({"request_id":"http-pend-1","symbol":"ADATRY","quantity":10.0}))
            .send()
            .await
            .unwrap();
        assert_eq!(res2.status().as_u16(), 202);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Settle the pending sale
        assert!(resolve_pending_sale(None, &cid, 10.0, 0.0, true, None)
            .await
            .unwrap());

        // Replay now returns final 200
        let res3 = client
            .post(&url)
            .json(&json!({"request_id":"http-pend-1","symbol":"ADATRY","quantity":10.0}))
            .send()
            .await
            .unwrap();
        assert_eq!(res3.status().as_u16(), 200);
        let body3: Value = res3.json().await.unwrap();
        assert_eq!(body3["ok"], true);
        assert_eq!(body3["pending"], false);
        assert_eq!(body3["status"], "FILLED");
        assert_eq!(body3["data"]["orderId"], 23);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Conflicting payload still returns 409
        let res4 = client
            .post(&url)
            .json(&json!({"request_id":"http-pend-1","symbol":"ADATRY","quantity":20.0}))
            .send()
            .await
            .unwrap();
        assert_eq!(res4.status().as_u16(), 409);

        // New request_id with same symbol/quantity proceeds as fresh
        let res5 = client
            .post(&url)
            .json(&json!({"request_id":"http-pend-2","symbol":"ADATRY","quantity":10.0}))
            .send()
            .await
            .unwrap();
        assert_eq!(res5.status().as_u16(), 202);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        server.abort();
    }
    #[tokio::test]
    async fn order_fill_status_distinguishes_order_vs_position_remaining() {
        // Position = 10, request sell = 4, executed = 4 -> order FILLED, position remaining = 6
        let id_partial_pos = "order-vs-pos-filled-1";
        let cid_partial_pos = "ss-order-vs-pos-filled-1";
        let payload_4 = "/api/tr/sell:{\"symbol\":\"ADATRY\",\"quantity\":4.0}";
        assert!(reserve(None, id_partial_pos, payload_4)
            .await
            .unwrap()
            .is_none());
        finish(
            None,
            id_partial_pos,
            &(
                StatusCode::ACCEPTED,
                Json(json!({"ok":true,"pending":true,"data":{"orderId":41,"clientId":cid_partial_pos,"requestedQty":4.0}})),
            ),
        )
        .await
        .unwrap();
        register_pending_sale_with_qty(cid_partial_pos, id_partial_pos, Some(4.0));
        assert!(
            resolve_pending_sale(None, cid_partial_pos, 4.0, 6.0, true, None)
                .await
                .unwrap()
        );
        let settled_4 = reserve(None, id_partial_pos, payload_4)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settled_4.0, StatusCode::OK);
        assert_eq!(settled_4.1 .0["status"], "FILLED");
        assert_eq!(settled_4.1 .0["data"]["executedQty"], 4.0);
        assert_eq!(settled_4.1 .0["data"]["orderRemainingQty"], 0.0);
        assert_eq!(settled_4.1 .0["data"]["remainingQty"], 6.0);

        // Position = 10, request sell = 10, executed = 4 -> order PARTIAL_FILLED, orderRemaining = 6, position remaining = 6
        let id_partial_ord = "order-vs-pos-partial-1";
        let cid_partial_ord = "ss-order-vs-pos-partial-1";
        let payload_10 = "/api/tr/sell:{\"symbol\":\"ADATRY\",\"quantity\":10.0}";
        assert!(reserve(None, id_partial_ord, payload_10)
            .await
            .unwrap()
            .is_none());
        finish(
            None,
            id_partial_ord,
            &(
                StatusCode::ACCEPTED,
                Json(json!({"ok":true,"pending":true,"data":{"orderId":42,"clientId":cid_partial_ord,"requestedQty":10.0}})),
            ),
        )
        .await
        .unwrap();
        register_pending_sale_with_qty(cid_partial_ord, id_partial_ord, Some(10.0));
        assert!(
            resolve_pending_sale(None, cid_partial_ord, 4.0, 6.0, true, None)
                .await
                .unwrap()
        );
        let settled_10 = reserve(None, id_partial_ord, payload_10)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settled_10.0, StatusCode::OK);
        assert_eq!(settled_10.1 .0["status"], "PARTIAL_FILLED");
        assert_eq!(settled_10.1 .0["data"]["executedQty"], 4.0);
        assert_eq!(settled_10.1 .0["data"]["orderRemainingQty"], 6.0);
        assert_eq!(settled_10.1 .0["data"]["remainingQty"], 6.0);
    }
    #[tokio::test]
    async fn get_status_returns_saved_response_and_404_when_missing() {
        use axum::{routing::get, Router};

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
        let state = ServerState {
            auth: crate::auth::AuthState::new(cfg.app_pin.clone(), cfg.session_secret.clone()),
            rt: crate::market::AppRuntime::new(None, None, Default::default(), &cfg).await,
            cfg,
        };
        let req_id = "status-endpoint-1";
        assert!(reserve(None, req_id, "/api/tr/sell:{\"symbol\":\"ADATRY\"}")
            .await
            .unwrap()
            .is_none());
        finish(
            None,
            req_id,
            &(
                StatusCode::OK,
                Json(json!({"ok":true,"pending":false,"status":"FILLED","data":{"executedQty":4.0}})),
            ),
        )
        .await
        .unwrap();

        let app = Router::new()
            .route("/api/tr/requests/{id}", get(get_status))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let missing = client
            .get(format!("{base}/api/tr/requests/does-not-exist"))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status().as_u16(), 404);

        let found = client
            .get(format!("{base}/api/tr/requests/{req_id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(found.status().as_u16(), 200);
        let body: Value = found.json().await.unwrap();
        assert_eq!(body["status"], "FILLED");
        assert_eq!(body["data"]["executedQty"], 4.0);

        server.abort();
    }
    #[tokio::test]
    async fn resolve_pending_sale_distinguishes_auto_exit_and_missing_manual_record() {
        // Automatic stop exit: no pending mapping and no record expected -> Ok(false)
        let auto_cid = "ss-auto-exit-no-record-1";
        assert!(!resolve_pending_sale_checked(None, auto_cid, 5.0, 0.0, true, None, false)
            .await
            .unwrap());

        // Manual sale explicitly expecting a record, with no mapping and no row -> Err
        let unmapped_manual_cid = "ss-manual-unmapped-missing-1";
        let unmapped_err =
            resolve_pending_sale_checked(None, unmapped_manual_cid, 5.0, 0.0, true, None, true)
                .await
                .unwrap_err();
        assert!(unmapped_err.to_string().contains(unmapped_manual_cid));

        // Manual sale registered in PENDING_SALES whose trade_requests row is missing -> Err
        // and keeps PENDING_SALES entry intact for retry.
        let manual_cid = "ss-manual-mapped-missing-1";
        let missing_req_id = "manual-missing-req-1";
        register_pending_sale(manual_cid, missing_req_id);
        let mapped_err = resolve_pending_sale(None, manual_cid, 5.0, 0.0, true, None)
            .await
            .unwrap_err();
        assert!(mapped_err.to_string().contains(missing_req_id));
        assert!(is_manual_pending_sale(manual_cid));
        forget_pending_sale(manual_cid);
    }
    #[tokio::test]
    async fn memory_dedup() {
        check(None, "local-test-1").await;
    }
    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn durable_dedup(pool: PgPool) {
        check(Some(&pool), "durable-test-1").await;
    }
}
