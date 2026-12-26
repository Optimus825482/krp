//! Reserve a request before the exchange call. Unfinished reservations are
//! intentionally never replayed after a timeout, disconnect or process crash.
use crate::{smart_stop, ServerState};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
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
    async fn memory_dedup() {
        check(None, "local-test-1").await;
    }
    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn durable_dedup(pool: PgPool) {
        check(Some(&pool), "durable-test-1").await;
    }
}
