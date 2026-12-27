use crate::{market::window_change_pct, scanner, ServerState};
use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::sync::{Notify, RwLock};

pub struct Desk {
    pub state: RwLock<ScanState>,
    pub wake: Notify,
    rules: RwLock<BTreeMap<String, String>>,
}
pub struct ScanState {
    seconds: u64,
    paused: bool,
    running: bool,
    manual: bool,
    round: u64,
    due: Instant,
    elapsed: f64,
    failed: bool,
    counts: [usize; 5],
}
impl Default for ScanState {
    fn default() -> Self {
        Self {
            seconds: 15,
            paused: false,
            running: false,
            manual: false,
            round: 0,
            due: Instant::now(),
            elapsed: 0.,
            failed: false,
            counts: [0; 5],
        }
    }
}
impl ScanState {
    pub fn take_due(&mut self) -> bool {
        if self.running || !self.manual && (self.paused || Instant::now() < self.due) {
            return false;
        }
        self.running = true;
        self.manual = false;
        true
    }
    pub fn delay(&self) -> Duration {
        if self.paused {
            Duration::from_secs(3600)
        } else {
            self.due.saturating_duration_since(Instant::now())
        }
    }
    pub fn count(&mut self, rows: &[scanner::ScanRow]) {
        self.counts = [
            rows.len(),
            rows.iter().filter(|r| r.dir == "YÜKSELİR").count(),
            rows.iter().filter(|r| r.is_a_plus).count(),
            rows.iter().filter(|r| r.is_rocket).count(),
            rows.iter().filter(|r| r.is_clean_trend).count(),
        ];
    }
    pub fn finish(&mut self, elapsed: Duration, ok: bool) {
        self.running = false;
        self.failed = !ok;
        self.elapsed = elapsed.as_secs_f64();
        if ok {
            self.round += 1
        }
        self.due = Instant::now() + Duration::from_secs(self.seconds);
    }
    fn apply(&mut self, req: Command) -> Result<(), StatusCode> {
        if let Some(sec) = req.seconds {
            if !matches!(sec, 5 | 10 | 15 | 30) {
                return Err(StatusCode::BAD_REQUEST);
            }
            self.seconds = sec;
            self.due = Instant::now() + Duration::from_secs(sec);
        }
        if let Some(p) = req.paused {
            self.paused = p;
            if !p {
                self.due = Instant::now()
            }
        }
        if req.scan && !self.running {
            self.manual = true
        }
        Ok(())
    }
}
fn normalize_rule_symbol(sym: &str) -> String {
    sym.chars()
        .filter(|c| *c != '_' && *c != '-' && *c != '/' && !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn resolve_mode<'a>(sym: &str, rules: &'a BTreeMap<String, String>) -> &'a str {
    if scanner::is_hard_banned(sym) {
        return "fixed";
    }
    let norm = normalize_rule_symbol(sym);
    rules
        .get(sym)
        .or_else(|| rules.get(&norm))
        .map(String::as_str)
        .unwrap_or("normal")
}

fn sync_rules(rules: &BTreeMap<String, String>) {
    let group = |kind: &str| {
        rules
            .iter()
            .filter(|(k, v)| v.as_str() == kind && (kind != "exempt" || !scanner::is_hard_banned(k)))
            .map(|(k, _)| normalize_rule_symbol(k))
            .collect::<Vec<_>>()
    };
    scanner::set_symbol_lists(&group("exempt"), &group("banned"));
}
impl Desk {
    pub async fn load(pool: Option<&sqlx::PgPool>) -> Self {
        let mut rules = BTreeMap::new();
        if let Some(db) = pool {
            match sqlx::query_as::<_, (String, String)>("SELECT symbol,mode FROM scanner_symbols")
                .fetch_all(db)
                .await
            {
                Ok(rows) => rules.extend(rows),
                Err(e) => tracing::error!("Sembol kuralları yüklenemedi: {e}"),
            }
        }
        sync_rules(&rules);
        Self {
            state: RwLock::new(ScanState::default()),
            wake: Notify::new(),
            rules: RwLock::new(rules),
        }
    }
}
#[derive(Deserialize)]
pub struct Command {
    paused: Option<bool>,
    seconds: Option<u64>,
    #[serde(default)]
    scan: bool,
}
pub async fn status(State(st): State<ServerState>) -> Json<Value> {
    let rt = &st.rt;
    let configured = !rt
        .settings
        .read()
        .await
        .binance_tr_api_key
        .trim()
        .is_empty();
    let count = rt
        .last_all_prices
        .read()
        .await
        .keys()
        .filter(|s| s.ends_with("TRY"))
        .count();
    let s = rt.desk.state.read().await;
    Json(
        json!({"seconds":s.seconds,"paused":s.paused,"running":s.running||s.manual,"round":s.round,
        "left":s.delay().as_secs_f64().ceil() as u64,"duration":s.elapsed,"counts":s.counts,"failed":s.failed,
        "configured":configured,"symbols":count,"persistent":rt.pool.is_some()}),
    )
}
pub async fn control(
    State(st): State<ServerState>,
    Json(req): Json<Command>,
) -> Result<Json<Value>, StatusCode> {
    st.rt.desk.state.write().await.apply(req)?;
    st.rt.desk.wake.notify_one();
    Ok(status(State(st)).await)
}

#[derive(Deserialize)]
pub struct SymbolRequest {
    symbol: String,
    mode: String,
}
pub async fn update_symbol(
    State(st): State<ServerState>,
    Json(req): Json<SymbolRequest>,
) -> Result<Json<Value>, StatusCode> {
    let sym = normalize_rule_symbol(&req.symbol);
    if !matches!(req.mode.as_str(), "normal" | "exempt" | "banned")
        || !sym.ends_with("TRY")
        || !st.rt.last_all_prices.read().await.contains_key(&sym)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    if scanner::is_hard_banned(&sym) {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut rules = st.rt.desk.rules.write().await;
    if let Some(db) = &st.rt.pool {
        let query = if req.mode == "normal" {
            sqlx::query("DELETE FROM scanner_symbols WHERE symbol=$1").bind(&sym)
        } else {
            sqlx::query("INSERT INTO scanner_symbols(symbol,mode) VALUES($1,$2) ON CONFLICT(symbol) DO UPDATE SET mode=EXCLUDED.mode").bind(&sym).bind(&req.mode)
        };
        query
            .execute(db)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    } else if st.cfg.database_url.is_some() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    if req.mode == "normal" {
        rules.remove(&sym);
    } else {
        rules.insert(sym.clone(), req.mode.clone());
    }
    sync_rules(&rules);
    Ok(Json(json!({"symbol":sym,"mode":req.mode})))
}
pub async fn symbols(State(st): State<ServerState>) -> Json<Value> {
    let rt = &st.rt;
    let now = chrono::Utc::now().timestamp();
    let prices = rt.last_all_prices.read().await;
    let hist = rt.mom_hist.read().await;
    let snaps = rt.last_all_snapshots.read().await;
    let stamps = rt.last_all_snapshots_at.read().await;
    let rules = rt.desk.rules.read().await;
    let mut rows = Vec::new();
    for (sym, px) in prices.iter().filter(|(k, _)| k.ends_with("TRY")) {
        let changes = [60, 180, 300, 900, 3600]
            .map(|win| hist.get(sym).and_then(|q| window_change_pct(q, now, win)));
        let s = snaps
            .get(sym)
            .filter(|_| stamps.get(sym).is_some_and(|ts| now - ts <= 180));
        let mode = resolve_mode(sym, &rules);
        rows.push(
            json!({"symbol":sym,"price":px,"changes":changes,"mode":mode,"chop":s.map(|v|v.chop14),
            "adx":s.map(|v|v.adx14),"plus":s.map(|v|v.plus_di14),"minus":s.map(|v|v.minus_di14),
            "spread":s.map(|v|v.spread_pct),"taker":s.map(|v|v.taker_buy_pct_last)}),
        );
    }
    Json(json!({"rows":rows,"persistent":rt.pool.is_some()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desk_scan_controls_serialize_and_preserve_pause() {
        let mut state = ScanState::default();
        assert!(state.take_due());
        assert!(!state.take_due());
        state.finish(Duration::from_secs(2), true);
        assert_eq!(state.round, 1);
        state
            .apply(Command {
                seconds: Some(5),
                paused: Some(true),
                scan: false,
            })
            .unwrap();
        assert!(!state.take_due());
        state
            .apply(Command {
                seconds: None,
                paused: None,
                scan: true,
            })
            .unwrap();
        assert!(state.take_due());
        state.finish(Duration::ZERO, false);
        assert!(state.paused && state.failed && !state.take_due());
        assert!(state
            .apply(Command {
                seconds: Some(0),
                paused: Some(false),
                scan: false
            })
            .is_err());
        assert_eq!(state.seconds, 5);
        assert!(state.paused);
    }

    #[test]
    fn resolve_mode_prioritizes_hard_ban_and_normalizes_symbols() {
        let mut rules = BTreeMap::new();
        rules.insert("PEPETRY".to_string(), "exempt".to_string());
        rules.insert("BARTRY".to_string(), "banned".to_string());
        rules.insert("TNSRTRY".to_string(), "exempt".to_string());

        assert_eq!(resolve_mode("AVAXTRY", &rules), "normal");
        assert_eq!(resolve_mode("pepe_try", &rules), "exempt");
        assert_eq!(resolve_mode("bar-try", &rules), "banned");
        assert_eq!(resolve_mode("TNSR_TRY", &rules), "fixed");
        assert_eq!(resolve_mode("fogo_try", &rules), "fixed");
    }
}
