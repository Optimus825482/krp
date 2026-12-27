use crate::{
    binance_tr::{self, RotationExecutionError, RotationPlan},
    live_price_map, ServerState,
};
use axum::{
    extract::{Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rand::{rngs::OsRng, RngCore};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{hash_map::Entry, HashMap},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

const PREVIEW_TTL: Duration = Duration::from_secs(120);
const MAX_PREVIEWS: usize = 256;
const TOKEN_BYTES: usize = 24;

type Token = [u8; TOKEN_BYTES];
type AccountKey = [u8; 32];

struct Approval {
    account: AccountKey,
    symbol: String,
    expires: Instant,
    plan: RotationPlan,
}

static APPROVALS: LazyLock<Mutex<HashMap<Token, Approval>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn account_key(api_key: &str) -> AccountKey {
    Sha256::digest(api_key.trim().as_bytes()).into()
}

fn register(approval: Approval, now: Instant) -> Result<String, &'static str> {
    let mut approvals = APPROVALS
        .lock()
        .map_err(|_| "Rotasyon planı kaydedilemedi.")?;
    approvals.retain(|_, previous| previous.expires > now);
    if approvals.len() >= MAX_PREVIEWS {
        return Err("Rotasyon önizleme kapasitesi dolu. Biraz sonra yeniden deneyin.");
    }
    let mut token = Token::default();
    OsRng
        .try_fill_bytes(&mut token)
        .map_err(|_| "Rotasyon planı kimliği üretilemedi.")?;
    let Entry::Vacant(slot) = approvals.entry(token) else {
        return Err("Rotasyon planı kimliği üretilemedi.");
    };
    slot.insert(approval);
    Ok(hex::encode(token))
}

fn take_from(
    approvals: &mut HashMap<Token, Approval>,
    token: Token,
    account: AccountKey,
    symbol: &str,
    now: Instant,
) -> Option<Approval> {
    approvals.retain(|_, approval| approval.expires > now);
    let approval = approvals.get(&token)?;
    if approval.account != account || approval.symbol != symbol {
        return None;
    }
    approvals.remove(&token)
}

fn fail(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"ok": false, "error": message}))).into_response()
}

fn rejected(message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"ok": false, "status": "REJECTED", "error": message})),
    )
        .into_response()
}

fn plan_changed(message: &str) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({"ok": false, "status": "REJECTED", "plan_changed": true, "error": message})),
    )
        .into_response()
}

const PLAN_CHANGED: &str =
    "Rotasyon planı değişti, kullanıldı veya süresi doldu. Güncel planı yeniden onaylayın.";

#[derive(Deserialize)]
pub(crate) struct PreviewQuery {
    symbol: String,
}

pub(crate) async fn preview(
    State(st): State<ServerState>,
    Query(query): Query<PreviewQuery>,
) -> Response {
    let symbol = match binance_tr::rotation_symbol(&query.symbol) {
        Ok(symbol) => symbol,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let s = st.rt.settings.read().await.clone();
    let prices = live_price_map(&st.rt).await;
    let plan = match binance_tr::prepare_rotation(
        &st.rt.client,
        &s.binance_tr_api_key,
        &s.binance_tr_api_secret,
        &symbol,
        &prices,
    )
    .await
    {
        Ok(plan) => plan,
        Err(e) => return fail(StatusCode::BAD_GATEWAY, &e),
    };
    let now = Instant::now();
    let token = match register(
        Approval {
            account: account_key(&s.binance_tr_api_key),
            symbol,
            expires: now + PREVIEW_TTL,
            plan: plan.clone(),
        },
        now,
    ) {
        Ok(token) => token,
        Err(e) => return fail(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "ok": true,
            "plan_fingerprint": token,
            "plan": plan,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
pub(crate) struct ExecuteRequest {
    symbol: String,
    expected_plan_fingerprint: Option<String>,
    request_id: String,
}

pub(crate) async fn execute(
    State(st): State<ServerState>,
    Json(request): Json<ExecuteRequest>,
) -> Response {
    // trade_requests::guard validates and reserves this identifier, and holds
    // the shared trade lock through validation and order execution.
    if request.request_id.is_empty() {
        return rejected("İstek kimliği gerekli.");
    }
    let symbol = match binance_tr::rotation_symbol(&request.symbol) {
        Ok(symbol) => symbol,
        Err(e) => return rejected(&e),
    };
    let mut token = Token::default();
    if !request
        .expected_plan_fingerprint
        .as_deref()
        .is_some_and(|value| hex::decode_to_slice(value, &mut token).is_ok())
    {
        return rejected("Geçerli rotasyon önizlemesi gerekli.");
    }

    let settings = st.rt.settings.read().await;
    let account = account_key(&settings.binance_tr_api_key);
    let approval = match APPROVALS.lock() {
        Ok(mut approvals) => take_from(&mut approvals, token, account, &symbol, Instant::now()),
        Err(_) => {
            return fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Rotasyon planı doğrulanamadı.",
            )
        }
    };
    let Some(approval) = approval else {
        return plan_changed(PLAN_CHANGED);
    };
    if approval.plan.below_min_buy {
        return rejected("Yeterli serbest TRY yok.");
    }
    let prices = live_price_map(&st.rt).await;
    let current = match binance_tr::prepare_rotation(
        &st.rt.client,
        &settings.binance_tr_api_key,
        &settings.binance_tr_api_secret,
        &symbol,
        &prices,
    )
    .await
    {
        Ok(plan) => plan,
        Err(e) => return plan_changed(&format!("{e} Güncel planı yeniden onaylayın.")),
    };
    if Instant::now() >= approval.expires {
        return plan_changed(PLAN_CHANGED);
    }
    match binance_tr::execute_rotation(
        &st.rt.client,
        &settings.binance_tr_api_key,
        &settings.binance_tr_api_secret,
        &approval.plan,
        current,
    )
    .await
    {
        Ok(message) => {
            Json(json!({ "ok": true, "terminal": true, "message": message })).into_response()
        }
        Err(RotationExecutionError::PlanChanged) => plan_changed(PLAN_CHANGED),
        Err(RotationExecutionError::Trading(e)) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_approval_is_bound_to_account_target_ttl_and_one_execution() {
        let now = Instant::now();
        let account = account_key("fixture");
        let usage_token = [1; TOKEN_BYTES];
        let expired_token = [2; TOKEN_BYTES];
        let approval = |expires| Approval {
            account,
            symbol: "ETH_TRY".into(),
            expires,
            plan: binance_tr::sample_rotation_plan(),
        };
        let mut approvals = HashMap::from([
            (usage_token, approval(now + PREVIEW_TTL)),
            (expired_token, approval(now)),
        ]);
        assert!(take_from(&mut approvals, expired_token, account, "ETH_TRY", now).is_none());
        assert!(take_from(
            &mut approvals,
            usage_token,
            account_key("another-account"),
            "ETH_TRY",
            now,
        )
        .is_none());
        assert!(take_from(&mut approvals, usage_token, account, "SOL_TRY", now).is_none());
        assert!(take_from(&mut approvals, usage_token, account, "ETH_TRY", now).is_some());
        assert!(take_from(&mut approvals, usage_token, account, "ETH_TRY", now).is_none());
    }
}
