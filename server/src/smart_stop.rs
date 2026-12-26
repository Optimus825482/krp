use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::HashMap;

pub const FEE_BUFFER_PCT: f64 = 0.30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartStopExit {
    Breakeven,
    Trailing,
}

impl SmartStopExit {
    pub fn label(self) -> &'static str {
        match self {
            SmartStopExit::Breakeven => "BREAKEVEN",
            SmartStopExit::Trailing => "TRAILING",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SmartStopTick {
    pub activated_be: bool,
    pub activated_trail: bool,
    pub peak_updated: bool,
    pub exit: Option<SmartStopExit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct SmartStop {
    pub symbol: String,
    pub entry_price: f64,
    pub qty: f64,
    pub be_armed: bool,
    pub trail_armed: bool,
    pub be_active: bool,
    pub trail_active: bool,
    pub be_trigger_pct: f64,
    pub trail_trigger_pct: f64,
    pub trail_dist_pct: f64,
    pub peak_price: f64,
    pub stop_price: f64,
    pub position_id: Option<String>,
    #[serde(skip)]
    account_tag: Option<String>,
    pub opened_at_ms: Option<i64>,
    #[serde(skip)]
    initial_qty: Option<f64>,
    pub exit_reason: Option<String>,
    pub sale_client_id: Option<String>,
    #[serde(skip)]
    pub sale_accounted_qty: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmartStopLogDto {
    pub id: i64,
    pub created_at: String,
    pub symbol: String,
    pub event: String,
    pub detail: String,
}

impl SmartStop {
    pub fn new(symbol: &str, entry_price: f64, qty: f64, trail_dist_pct: f64) -> Self {
        Self {
            symbol: symbol.to_uppercase(),
            entry_price,
            qty,
            be_armed: false,
            trail_armed: false,
            be_active: false,
            trail_active: false,
            be_trigger_pct: 1.0,
            trail_trigger_pct: 2.5,
            trail_dist_pct: trail_dist_pct.clamp(0.2, 5.0),
            peak_price: entry_price,
            stop_price: 0.0,
            position_id: None,
            account_tag: None,
            opened_at_ms: None,
            initial_qty: None,
            exit_reason: None,
            sale_client_id: None,
            sale_accounted_qty: 0.0,
        }
    }

    pub fn bind_position(&mut self, api_key: &str, opened_at_ms: i64) {
        self.position_id = Some(hex::encode(rand::random::<[u8; 16]>()));
        self.account_tag = Some(account_tag(api_key));
        self.opened_at_ms = Some(opened_at_ms);
        self.initial_qty = Some(self.qty);
    }

    pub fn belongs_to_account(&self, api_key: &str) -> bool {
        self.account_tag.as_deref() == Some(account_tag(api_key).as_str())
    }

    pub fn has_unresolved_sale(&self) -> bool {
        self.exit_reason.is_some() || self.sale_client_id.is_some()
    }

    pub fn remaining_qty(&self, held_qty: f64, sold_since_open: f64) -> f64 {
        let original_qty = self.initial_qty.unwrap_or(self.qty);
        let remaining = self.qty.min(held_qty).min(original_qty - sold_since_open);
        round_remaining(remaining, original_qty)
    }

    pub fn start_sale(&mut self) -> String {
        let id = format!("ss{}", hex::encode(rand::random::<[u8; 12]>()));
        self.sale_client_id = Some(id.clone());
        self.sale_accounted_qty = 0.0;
        id
    }

    pub fn account_sale(&mut self, executed_qty: f64, terminal: bool) {
        let newly_executed = executed_qty - self.sale_accounted_qty;
        self.qty = round_remaining(self.qty - newly_executed, self.qty);
        self.sale_accounted_qty = executed_qty;
        if terminal {
            self.sale_client_id = None;
            self.sale_accounted_qty = 0.0;
        }
    }

    pub fn arm_breakeven(&mut self, trigger_pct: f64) {
        self.be_armed = true;
        self.be_trigger_pct = trigger_pct.max(0.0);
    }

    pub fn arm_trailing(&mut self, trigger_pct: f64, dist_pct: f64) {
        self.trail_armed = true;
        self.trail_trigger_pct = trigger_pct.max(0.0);
        self.trail_dist_pct = dist_pct.clamp(0.2, 5.0);
    }

    pub fn cancel_breakeven(&mut self) {
        self.be_armed = false;
        self.be_active = false;
        self.recompute();
    }

    pub fn cancel_trailing(&mut self) {
        self.trail_armed = false;
        self.trail_active = false;
        self.recompute();
    }

    pub fn is_any_armed_or_active(&self) -> bool {
        self.be_armed || self.trail_armed || self.be_active || self.trail_active
    }

    fn recompute(&mut self) {
        let mut stop = 0.0_f64;
        if self.be_active && self.entry_price > 0.0 {
            stop = stop.max(self.entry_price * (1.0 + FEE_BUFFER_PCT / 100.0));
        }
        if self.trail_active && self.peak_price > 0.0 {
            stop = stop.max(self.peak_price * (1.0 - self.trail_dist_pct / 100.0));
        }
        self.stop_price = stop;
    }

    pub fn on_price(&mut self, live_price: f64) -> SmartStopTick {
        let mut tick = SmartStopTick::default();
        if live_price <= 0.0 || !live_price.is_finite() || self.entry_price <= 0.0 {
            return tick;
        }
        if live_price > self.peak_price {
            self.peak_price = live_price;
            if self.trail_active {
                tick.peak_updated = true;
            }
        }
        let gain_pct = (live_price - self.entry_price) / self.entry_price * 100.0;

        if self.be_armed && !self.be_active && gain_pct >= self.be_trigger_pct {
            self.be_active = true;
            tick.activated_be = true;
        }
        if self.trail_armed && !self.trail_active && gain_pct >= self.trail_trigger_pct {
            self.trail_active = true;
            self.peak_price = self.peak_price.max(live_price);
            tick.activated_trail = true;
        }

        self.recompute();

        if self.stop_price > 0.0 && live_price <= self.stop_price {
            let reason = if self.trail_active {
                SmartStopExit::Trailing
            } else {
                SmartStopExit::Breakeven
            };
            tick.exit = Some(reason);
        }
        tick
    }
}

pub fn normalize_symbol(value: &str) -> String {
    crate::binance_tr::to_tr_symbol(value).replace('_', "")
}

fn account_tag(api_key: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(api_key.as_bytes()))
}

fn round_remaining(remaining: f64, original_qty: f64) -> f64 {
    if remaining <= original_qty * f64::EPSILON * 8.0 {
        0.0
    } else {
        remaining
    }
}

pub async fn load_all(pool: Option<&PgPool>) -> Result<HashMap<String, SmartStop>, sqlx::Error> {
    let Some(p) = pool else {
        return Ok(HashMap::new());
    };
    let rows = sqlx::query_as::<_, SmartStop>("SELECT * FROM smart_stops")
        .fetch_all(p)
        .await?;
    Ok(rows.into_iter().map(|s| (s.symbol.clone(), s)).collect())
}

pub async fn upsert(pool: Option<&PgPool>, s: &SmartStop) -> Result<(), sqlx::Error> {
    let p = pool.ok_or(sqlx::Error::PoolClosed)?;
    sqlx::query(
        "INSERT INTO smart_stops (symbol, entry_price, qty, be_armed, trail_armed, be_active, trail_active, be_trigger_pct, trail_trigger_pct, trail_dist_pct, peak_price, stop_price, position_id, account_tag, opened_at_ms, initial_qty, exit_reason, sale_client_id, sale_accounted_qty, updated_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,NOW())
         ON CONFLICT (symbol) DO UPDATE SET
           entry_price = EXCLUDED.entry_price,
           qty = EXCLUDED.qty,
           be_armed = EXCLUDED.be_armed,
           trail_armed = EXCLUDED.trail_armed,
           be_active = EXCLUDED.be_active,
           trail_active = EXCLUDED.trail_active,
           be_trigger_pct = EXCLUDED.be_trigger_pct,
           trail_trigger_pct = EXCLUDED.trail_trigger_pct,
           trail_dist_pct = EXCLUDED.trail_dist_pct,
           peak_price = EXCLUDED.peak_price,
           stop_price = EXCLUDED.stop_price,
           position_id = EXCLUDED.position_id,
           account_tag = EXCLUDED.account_tag,
           opened_at_ms = EXCLUDED.opened_at_ms,
           initial_qty = EXCLUDED.initial_qty,
           exit_reason = EXCLUDED.exit_reason,
           sale_client_id = EXCLUDED.sale_client_id,
           sale_accounted_qty = EXCLUDED.sale_accounted_qty,
           updated_at = NOW()",
    )
    .bind(&s.symbol)
    .bind(s.entry_price)
    .bind(s.qty)
    .bind(s.be_armed)
    .bind(s.trail_armed)
    .bind(s.be_active)
    .bind(s.trail_active)
    .bind(s.be_trigger_pct)
    .bind(s.trail_trigger_pct)
    .bind(s.trail_dist_pct)
    .bind(s.peak_price)
    .bind(s.stop_price)
    .bind(&s.position_id)
    .bind(&s.account_tag)
    .bind(s.opened_at_ms)
    .bind(s.initial_qty)
    .bind(&s.exit_reason)
    .bind(&s.sale_client_id)
    .bind(s.sale_accounted_qty)
    .execute(p)
    .await?;
    Ok(())
}

pub async fn delete_by_symbol(pool: Option<&PgPool>, symbol: &str) -> Result<(), sqlx::Error> {
    let p = pool.ok_or(sqlx::Error::PoolClosed)?;
    sqlx::query("DELETE FROM smart_stops WHERE symbol = $1")
        .bind(symbol.to_uppercase())
        .execute(p)
        .await?;
    Ok(())
}

pub async fn log_event(pool: Option<&PgPool>, symbol: &str, event: &str, detail: &str) {
    let Some(p) = pool else { return };
    let _ = sqlx::query("INSERT INTO smart_stop_logs (symbol, event, detail) VALUES ($1, $2, $3)")
        .bind(symbol.to_uppercase())
        .bind(event)
        .bind(detail)
        .execute(p)
        .await;
}

pub async fn list_logs(pool: Option<&PgPool>) -> Vec<SmartStopLogDto> {
    let Some(p) = pool else { return Vec::new() };
    let Ok(rows) = sqlx::query_as::<_, (i64, chrono::DateTime<chrono::Utc>, String, String, String)>(
        "SELECT id, created_at, symbol, event, detail FROM smart_stop_logs ORDER BY id DESC LIMIT 50",
    )
    .fetch_all(p)
    .await
    else {
        return Vec::new();
    };
    rows.into_iter()
        .map(|r| SmartStopLogDto {
            id: r.0,
            created_at: r
                .1
                .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
                .format("%m-%d %H:%M:%S")
                .to_string(),
            symbol: r.2,
            event: r.3,
            detail: r.4,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_stop_position_is_never_refilled_by_a_new_purchase() {
        let mut stop = SmartStop::new("ETHTRY", 100.0, 10.0, 1.0);
        assert!(!stop.belongs_to_account("fixture"));
        stop.bind_position("fixture", 1_000);
        assert!(stop.belongs_to_account("fixture"));
        assert!(!stop.belongs_to_account("other-fixture"));
        let old_position = stop.position_id.clone();
        assert_eq!(stop.remaining_qty(10.0, 10.0), 0.0);
        stop.account_sale(4.0, true);
        assert_eq!(stop.qty, 6.0);
        assert_eq!(stop.remaining_qty(18.0, 4.0), 6.0);
        assert_eq!(stop.remaining_qty(6.0, 5.0), 5.0);

        let mut new_stop = SmartStop::new("ETHTRY", 108.0, 10.0, 1.0);
        new_stop.bind_position("fixture", 2_000);
        assert_ne!(new_stop.position_id, old_position);
        assert!(!new_stop.has_unresolved_sale());
    }

    #[test]
    fn be_and_trailing_arm_activate_and_trigger_exit() {
        let mut s = SmartStop::new("HOMETRY", 1.0, 100.0, 1.0);
        s.arm_breakeven(1.0);
        s.arm_trailing(2.0, 1.0);

        let t1 = s.on_price(1.005);
        assert!(!s.be_active);
        assert!(t1.exit.is_none());

        let t2 = s.on_price(1.012);
        assert!(t2.activated_be);
        assert!(s.be_active);
        assert!(s.stop_price >= 1.003);

        let t3 = s.on_price(1.03);
        assert!(t3.activated_trail);
        assert!(s.trail_active);
        assert!((s.stop_price - 1.03 * 0.99).abs() < 1e-6);

        let t4 = s.on_price(1.018);
        assert_eq!(t4.exit, Some(SmartStopExit::Trailing));
    }
}
