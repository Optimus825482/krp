use axum::{
    extract::{Request, State},
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

type HmacSha256 = Hmac<Sha256>;
pub const SESSION_COOKIE_NAME: &str = "csp_session";
const SESSION_TTL_SEC: i64 = 7 * 24 * 3600;

#[derive(Clone)]
pub struct AuthState {
    pub app_pin: String,
    pub session_secret: String,
    attempts: Arc<Mutex<HashMap<String, (u32, Instant)>>>,
}

impl AuthState {
    pub fn new(app_pin: String, session_secret: String) -> Self {
        Self {
            app_pin,
            session_secret,
            attempts: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn check_rate_limit(&self, key: &str) -> bool {
        let mut g = self.attempts.lock().unwrap();
        let now = Instant::now();
        if let Some((cnt, ts)) = g.get(key) {
            if now.duration_since(*ts).as_secs() < 300 && *cnt >= 8 {
                return false;
            }
            if now.duration_since(*ts).as_secs() >= 300 {
                g.remove(key);
            }
        }
        true
    }

    pub fn record_failure(&self, key: &str) {
        let mut g = self.attempts.lock().unwrap();
        let now = Instant::now();
        let entry = g.entry(key.to_string()).or_insert((0, now));
        if now.duration_since(entry.1).as_secs() >= 300 {
            *entry = (1, now);
        } else {
            entry.0 += 1;
        }
    }

    pub fn clear_failures(&self, key: &str) {
        self.attempts.lock().unwrap().remove(key);
    }

    pub fn issue_token(&self, now_sec: i64) -> String {
        let exp = now_sec + SESSION_TTL_SEC;
        let payload = format!("v1.{exp}");
        let sig = sign_hmac(&self.session_secret, &payload);
        format!("{payload}.{sig}")
    }

    pub fn verify_token(&self, token: &str, now_sec: i64) -> bool {
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() != 3 || parts[0] != "v1" {
            return false;
        }
        let Ok(exp) = parts[1].parse::<i64>() else {
            return false;
        };
        if exp < now_sec {
            return false;
        }
        let payload = format!("{}.{}", parts[0], parts[1]);
        let expected = sign_hmac(&self.session_secret, &payload);
        constant_time_eq(expected.as_bytes(), parts[2].as_bytes())
    }
}

fn sign_hmac(secret: &str, msg: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(msg.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn extract_cookie(req: &Request, name: &str) -> Option<String> {
    let raw = req.headers().get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

#[derive(Deserialize)]
pub struct LoginReq {
    pub pin: String,
}

#[derive(Serialize)]
pub struct AuthStatusResp {
    pub authenticated: bool,
}

pub async fn require_auth(
    State(auth): State<AuthState>,
    req: Request,
    next: Next,
) -> Response {
    let now_sec = chrono::Utc::now().timestamp();
    let ok = extract_cookie(&req, SESSION_COOKIE_NAME)
        .map(|tok| auth.verify_token(&tok, now_sec))
        .unwrap_or(false);
    if !ok {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Oturum gerekli" })),
        )
            .into_response();
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_roundtrip_and_expiry() {
        let auth = AuthState::new("2468".into(), "super-secret-key-for-testing-123".into());
        let tok = auth.issue_token(1_000_000);
        assert!(auth.verify_token(&tok, 1_000_010));
        assert!(!auth.verify_token(&tok, 1_000_000 + SESSION_TTL_SEC + 5));
        assert!(!auth.verify_token("v1.9999999999.deadbeef", 1_000_010));
    }
}
