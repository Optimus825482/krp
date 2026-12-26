use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::HashMap;

pub const INITIAL_CAPITAL_TRY: f64 = 10_000.0;
const COMMISSION_RATE: f64 = 0.0010;
const MAX_OPEN_POSITIONS: usize = 3;
pub const SYMBOL_COOLDOWN_SEC: i64 = 900;
const DAILY_DRAWDOWN_LIMIT_PCT: f64 = -4.0;
const MIN_ORDER_TRY: f64 = 250.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpportunityRow {
    pub symbol: String,
    pub base: String,
    pub last_price: f64,
    pub chg_1m: Option<f64>,
    pub chg_5m: Option<f64>,
    pub ch24: f64,
    pub final_score: f64,
    pub tier: String,
    pub short_liq_usdt: f64,
    pub short_liq_count: usize,
    pub spread_pct: Option<f64>,
    pub quote_vol_try: f64,
    pub atr14_pct: f64,
    pub stop_risk_prob: f64,
    pub v6_allow: bool,
    pub eta_label: String,
    pub pred_15m_pct: f64,
    pub pred_15m_price: f64,
    pub pred_15m_up: f64,
    pub pred_15m_dn: f64,
    pub pred_15m_fast: f64,
    pub pred_15m_rev: f64,
    pub dna_hit1_rate: f64,
    pub dna_samples: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct OpenOppPosition {
    pub id: i64,
    pub symbol: String,
    pub entry_ts: i64,
    pub entry_wall: String,
    pub entry_price: f64,
    pub live_price: f64,
    pub peak_price: f64,
    pub peak_ts: i64,
    pub qty: f64,
    pub invested_try: f64,
    pub entry_fee_try: f64,
    pub initial_equity_pct: f64,
    pub entry_score: f64,
    pub entry_tier: String,
    pub short_liq_usdt: f64,
    pub hard_stop_pct: f64,
    pub partial_tp_done: bool,
    pub be_floor_price: f64,
    pub entry_reason: String,
    pub size_reason: String,
    pub last_exit_score: f64,
    pub last_exit_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClosedOppTrade {
    pub id: i64,
    pub symbol: String,
    pub entry_wall: String,
    pub exit_wall: String,
    pub exit_ts: i64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub qty_try: f64,
    pub net_pnl_try: f64,
    pub net_pnl_pct: f64,
    pub hold_sec: i64,
    pub is_partial: bool,
    pub entry_reason: String,
    pub size_reason: String,
    pub exit_reason: String,
    pub exit_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EntryGateConfig {
    pub min_score: f64,
    pub max_stop_risk: f64,
    pub max_stop_risk_fast: f64,
    pub max_climax_liq_usdt: f64,
    pub min_ml15_pct: f64,
    pub max_spread_pct: f64,
    pub min_edge_cost_mult: f64,
    pub require_up_gt_dn: bool,
}

impl Default for EntryGateConfig {
    fn default() -> Self {
        Self {
            min_score: 38.0,
            max_stop_risk: 0.18,
            max_stop_risk_fast: 0.16,
            max_climax_liq_usdt: 7_500.0,
            min_ml15_pct: 0.0,
            max_spread_pct: 0.30,
            min_edge_cost_mult: 0.85,
            require_up_gt_dn: true,
        }
    }
}

impl EntryGateConfig {
    pub fn sanitized(&self) -> Self {
        let mut s = self.clone();
        if !s.min_score.is_finite() { s.min_score = 38.0; }
        s.min_score = s.min_score.clamp(15.0, 85.0);
        if !s.max_stop_risk.is_finite() { s.max_stop_risk = 0.18; }
        s.max_stop_risk = s.max_stop_risk.clamp(0.05, 0.50);
        if !s.max_stop_risk_fast.is_finite() { s.max_stop_risk_fast = 0.16; }
        s.max_stop_risk_fast = s.max_stop_risk_fast.clamp(0.05, 0.45).min(s.max_stop_risk);
        if !s.max_climax_liq_usdt.is_finite() { s.max_climax_liq_usdt = 7_500.0; }
        s.max_climax_liq_usdt = s.max_climax_liq_usdt.clamp(1_000.0, 50_000.0);
        if !s.min_ml15_pct.is_finite() { s.min_ml15_pct = 0.0; }
        s.min_ml15_pct = s.min_ml15_pct.clamp(-0.50, 1.00);
        if !s.max_spread_pct.is_finite() { s.max_spread_pct = 0.30; }
        s.max_spread_pct = s.max_spread_pct.clamp(0.05, 1.50);
        if !s.min_edge_cost_mult.is_finite() { s.min_edge_cost_mult = 0.85; }
        s.min_edge_cost_mult = s.min_edge_cost_mult.clamp(0.0, 3.0);
        s
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperSummaryDto {
    pub enabled: bool,
    pub initial_capital_try: f64,
    pub cash_try: f64,
    pub open_value_try: f64,
    pub total_equity_try: f64,
    pub total_pnl_try: f64,
    pub total_pnl_pct: f64,
    pub daily_pnl_pct: f64,
    pub wins: usize,
    pub losses: usize,
    pub win_rate_pct: f64,
    pub profit_factor: f64,
    pub open_positions: Vec<OpenOppPosition>,
    pub closed_trades: Vec<ClosedOppTrade>,
    pub entry_cfg: EntryGateConfig,
}

#[derive(Clone)]
pub struct PaperPortfolio {
    pub(crate) load_failed: bool,
    pub enabled: bool,
    pub initial_capital_try: f64,
    pub cash_try: f64,
    pub day_str: String,
    pub day_start_equity_try: f64,
    pub next_id: i64,
    pub open_positions: Vec<OpenOppPosition>,
    pub closed_trades: Vec<ClosedOppTrade>,
    pub cooldowns: HashMap<String, i64>,
    pub entry_cfg: EntryGateConfig,
}

impl Default for PaperPortfolio {
    fn default() -> Self {
        Self {
            load_failed: false,
            enabled: true,
            initial_capital_try: INITIAL_CAPITAL_TRY,
            cash_try: INITIAL_CAPITAL_TRY,
            day_str: chrono::Utc::now().format("%Y-%m-%d").to_string(),
            day_start_equity_try: INITIAL_CAPITAL_TRY,
            next_id: 1,
            open_positions: Vec::new(),
            closed_trades: Vec::new(),
            cooldowns: HashMap::new(),
            entry_cfg: EntryGateConfig::default(),
        }
    }
}

impl PaperPortfolio {
    pub async fn load_from_db(pool: Option<&PgPool>) -> Self {
        let Some(p) = pool else {
            return Self::default();
        };
        Self::read_snapshot(p).await.unwrap_or_else(|e| {
            tracing::error!("Paper portföy okunamadı, kayıtlar korunuyor: {e}");
            Self { load_failed: true, enabled: false, ..Self::default() }
        })
    }

    async fn read_snapshot(p: &PgPool) -> Result<Self, sqlx::Error> {
        let mut tx = p.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx).await?;
        let state_row = sqlx::query_as::<_, (bool, f64, f64, String, f64, i64, serde_json::Value)>(
            "SELECT enabled, initial_capital_try, cash_try, day_str, day_start_equity_try, next_pos_id, cooldowns FROM paper_portfolio_state WHERE id = 1",
        )
        .fetch_optional(&mut *tx).await?;

        let mut pf = Self::default();
        if let Some((en, init_cap, cash, day_str, day_eq, next_id, cds)) = state_row {
            pf.enabled = en;
            pf.initial_capital_try = init_cap;
            pf.cash_try = cash;
            pf.day_str = day_str;
            pf.day_start_equity_try = day_eq;
            pf.next_id = next_id;
            pf.cooldowns = serde_json::from_value(cds).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
        }

        pf.open_positions = sqlx::query_as::<_, OpenOppPosition>(
            "SELECT id, symbol, entry_ts, entry_wall, entry_price, live_price, peak_price, peak_ts, qty, invested_try, entry_fee_try, initial_equity_pct, entry_score, entry_tier, short_liq_usdt, hard_stop_pct, partial_tp_done, be_floor_price, entry_reason, size_reason, last_exit_score, last_exit_label FROM paper_open_positions ORDER BY entry_ts ASC",
        )
        .fetch_all(&mut *tx).await?;

        let rows = sqlx::query_as::<_, (
            i64, String, String, String, i64, f64, f64, f64, f64, f64, i64, bool, String, String, String, f64
        )>(
            "SELECT pos_id, symbol, entry_wall, exit_wall, exit_ts, entry_price, exit_price, qty_try, net_pnl_try, net_pnl_pct, hold_sec, is_partial, entry_reason, size_reason, exit_reason, exit_score FROM paper_closed_trades ORDER BY seq DESC LIMIT 120",
        )
        .fetch_all(&mut *tx).await?;
        pf.closed_trades = rows
                .into_iter()
                .map(|r| ClosedOppTrade {
                    id: r.0,
                    symbol: r.1,
                    entry_wall: r.2,
                    exit_wall: r.3,
                    exit_ts: r.4,
                    entry_price: r.5,
                    exit_price: r.6,
                    qty_try: r.7,
                    net_pnl_try: r.8,
                    net_pnl_pct: r.9,
                    hold_sec: r.10,
                    is_partial: r.11,
                    entry_reason: r.12,
                    size_reason: r.13,
                    exit_reason: r.14,
                    exit_score: r.15,
                })
                .collect();
        tx.commit().await?;
        Ok(pf)
    }

    /// Publish the candidate only after all portfolio rows have committed.
    pub async fn commit_candidate(
        &mut self, pool: Option<&PgPool>, next: Self, closed: &[ClosedOppTrade], reset: bool,
    ) -> Result<(), sqlx::Error> {
        if self.load_failed {
            return Err(sqlx::Error::Protocol("Portföy henüz yüklenmedi.".into()));
        }
        if let Some(pool) = pool {
            next.persist(pool, closed, reset).await?;
        }
        *self = next;
        Ok(())
    }

    async fn persist(
        &self, pool: &PgPool, closed: &[ClosedOppTrade], reset: bool,
    ) -> Result<(), sqlx::Error> {
        let mut tx = pool.begin().await?;
        if reset {
            sqlx::query("DELETE FROM paper_closed_trades").execute(&mut *tx).await?;
        }
        let cds = serde_json::to_value(&self.cooldowns).unwrap_or_else(|_| serde_json::json!({}));
        sqlx::query(
            "INSERT INTO paper_portfolio_state (id, enabled, initial_capital_try, cash_try, day_str, day_start_equity_try, next_pos_id, cooldowns, updated_at)
             VALUES (1, $1, $2, $3, $4, $5, $6, $7, NOW())
             ON CONFLICT (id) DO UPDATE SET
               enabled = EXCLUDED.enabled,
               initial_capital_try = EXCLUDED.initial_capital_try,
               cash_try = EXCLUDED.cash_try,
               day_str = EXCLUDED.day_str,
               day_start_equity_try = EXCLUDED.day_start_equity_try,
               next_pos_id = EXCLUDED.next_pos_id,
               cooldowns = EXCLUDED.cooldowns,
               updated_at = NOW()",
        )
        .bind(self.enabled)
        .bind(self.initial_capital_try)
        .bind(self.cash_try)
        .bind(&self.day_str)
        .bind(self.day_start_equity_try)
        .bind(self.next_id)
        .bind(cds)
        .execute(&mut *tx)
        .await?;

        sqlx::query("DELETE FROM paper_open_positions").execute(&mut *tx).await?;
        for pos in &self.open_positions {
            sqlx::query(
                "INSERT INTO paper_open_positions (id, symbol, entry_ts, entry_wall, entry_price, live_price, peak_price, peak_ts, qty, invested_try, entry_fee_try, initial_equity_pct, entry_score, entry_tier, short_liq_usdt, hard_stop_pct, partial_tp_done, be_floor_price, entry_reason, size_reason, last_exit_score, last_exit_label)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)",
            )
            .bind(pos.id)
            .bind(&pos.symbol)
            .bind(pos.entry_ts)
            .bind(&pos.entry_wall)
            .bind(pos.entry_price)
            .bind(pos.live_price)
            .bind(pos.peak_price)
            .bind(pos.peak_ts)
            .bind(pos.qty)
            .bind(pos.invested_try)
            .bind(pos.entry_fee_try)
            .bind(pos.initial_equity_pct)
            .bind(pos.entry_score)
            .bind(&pos.entry_tier)
            .bind(pos.short_liq_usdt)
            .bind(pos.hard_stop_pct)
            .bind(pos.partial_tp_done)
            .bind(pos.be_floor_price)
            .bind(&pos.entry_reason)
            .bind(&pos.size_reason)
            .bind(pos.last_exit_score)
            .bind(&pos.last_exit_label)
            .execute(&mut *tx)
            .await?;
        }
        for t in closed {
            sqlx::query(
                "INSERT INTO paper_closed_trades (pos_id, symbol, entry_wall, exit_wall, exit_ts, entry_price, exit_price, qty_try, net_pnl_try, net_pnl_pct, hold_sec, is_partial, entry_reason, size_reason, exit_reason, exit_score)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)",
            )
            .bind(t.id)
            .bind(&t.symbol)
            .bind(&t.entry_wall)
            .bind(&t.exit_wall)
            .bind(t.exit_ts)
            .bind(t.entry_price)
            .bind(t.exit_price)
            .bind(t.qty_try)
            .bind(t.net_pnl_try)
            .bind(t.net_pnl_pct)
            .bind(t.hold_sec)
            .bind(t.is_partial)
            .bind(&t.entry_reason)
            .bind(&t.size_reason)
            .bind(&t.exit_reason)
            .bind(t.exit_score)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    pub fn total_equity(&self) -> f64 {
        let open_val: f64 = self
            .open_positions
            .iter()
            .map(|p| p.qty * p.live_price * (1.0 - COMMISSION_RATE))
            .sum();
        self.cash_try + open_val
    }

    pub fn daily_pnl_pct(&self) -> f64 {
        if self.day_start_equity_try <= 0.0 {
            return 0.0;
        }
        (self.total_equity() - self.day_start_equity_try) / self.day_start_equity_try * 100.0
    }

    pub fn summary(&self) -> PaperSummaryDto {
        let open_value_try: f64 = self
            .open_positions
            .iter()
            .map(|p| p.qty * p.live_price * (1.0 - COMMISSION_RATE))
            .sum();
        let total_equity_try = self.cash_try + open_value_try;
        let total_pnl_try = total_equity_try - self.initial_capital_try;
        let total_pnl_pct = if self.initial_capital_try > 0.0 {
            total_pnl_try / self.initial_capital_try * 100.0
        } else {
            0.0
        };
        let wins = self
            .closed_trades
            .iter()
            .filter(|t| t.net_pnl_try > 0.0)
            .count();
        let losses = self.closed_trades.len().saturating_sub(wins);
        let win_rate_pct = if !self.closed_trades.is_empty() {
            wins as f64 / self.closed_trades.len() as f64 * 100.0
        } else {
            0.0
        };
        let gw: f64 = self
            .closed_trades
            .iter()
            .filter(|t| t.net_pnl_try > 0.0)
            .map(|t| t.net_pnl_try)
            .sum();
        let gl: f64 = self
            .closed_trades
            .iter()
            .filter(|t| t.net_pnl_try < 0.0)
            .map(|t| t.net_pnl_try.abs())
            .sum();
        let profit_factor = if gl > 1e-6 {
            gw / gl
        } else if gw > 0.0 {
            99.0
        } else {
            0.0
        };
        PaperSummaryDto {
            enabled: self.enabled,
            initial_capital_try: self.initial_capital_try,
            cash_try: self.cash_try,
            open_value_try,
            total_equity_try,
            total_pnl_try,
            total_pnl_pct,
            daily_pnl_pct: self.daily_pnl_pct(),
            wins,
            losses,
            win_rate_pct,
            profit_factor,
            open_positions: self.open_positions.clone(),
            closed_trades: self.closed_trades.clone(),
            entry_cfg: self.entry_cfg.clone(),
        }
    }

    pub fn tick(&mut self, opp_rows: &[OpportunityRow], now_sec: i64, wall: &str) -> Vec<ClosedOppTrade> {
        let mut newly_closed = Vec::new();
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        if self.day_str != today {
            self.day_str = today;
            self.day_start_equity_try = self.total_equity();
        }

        let row_map: HashMap<String, &OpportunityRow> = opp_rows
            .iter()
            .map(|r| (r.symbol.to_uppercase(), r))
            .collect();

        // 1) Açık pozisyonları güncelle ve çıkış kararlarını uygula
        let mut actions: Vec<(usize, ExitDecision)> = Vec::new();
        for (idx, pos) in self.open_positions.iter_mut().enumerate() {
            let row = row_map.get(&pos.symbol.to_uppercase()).copied();
            if let Some(r) = row {
                if r.last_price > 0.0 && r.last_price.is_finite() {
                    pos.live_price = r.last_price;
                }
            }
            if pos.live_price > pos.peak_price {
                pos.peak_price = pos.live_price;
                pos.peak_ts = now_sec;
            }
            let gross_pnl_pct = if pos.entry_price > 0.0 {
                (pos.live_price - pos.entry_price) / pos.entry_price * 100.0
            } else {
                0.0
            };
            let net_pnl_pct = gross_pnl_pct - 0.20;
            let peak_pnl_pct = if pos.entry_price > 0.0 {
                (pos.peak_price - pos.entry_price) / pos.entry_price * 100.0
            } else {
                0.0
            };
            let pullback_pct = peak_pnl_pct - gross_pnl_pct;
            let hold_sec = now_sec.saturating_sub(pos.entry_ts);
            let chg_5m = row.and_then(|r| r.chg_5m).unwrap_or(0.0);
            let rev_prob = row.map(|r| r.pred_15m_rev).unwrap_or(0.25);
            let spread = row.and_then(|r| r.spread_pct).unwrap_or(0.12);

            let exit_score = (rev_prob * 60.0
                + (pullback_pct.max(0.0) * 18.0)
                + if chg_5m < -0.20 { 16.0 } else { 0.0 })
            .clamp(0.0, 100.0);
            pos.last_exit_score = exit_score;
            pos.last_exit_label = if exit_score >= 64.0 {
                format!("🔥 DÖNÜŞ {:.0}", exit_score)
            } else if exit_score >= 45.0 {
                format!("⚠ SIKILAŞTIR {:.0}", exit_score)
            } else {
                format!("● TUT {:.0}", exit_score)
            };

            if gross_pnl_pct <= -pos.hard_stop_pct {
                actions.push((
                    idx,
                    ExitDecision::Full(format!("Sert Stop (-{:.2}%)", pos.hard_stop_pct), exit_score, spread),
                ));
            } else if pos.partial_tp_done && pos.live_price <= pos.be_floor_price {
                actions.push((
                    idx,
                    ExitDecision::Full("Başabaş Kâr Kilidi".to_string(), exit_score, spread),
                ));
            } else if exit_score >= 64.0 {
                actions.push((
                    idx,
                    ExitDecision::Full(format!("Çıkış Radarı 🔥 DÖNÜŞ ({exit_score:.0})"), exit_score, spread),
                ));
            } else if !pos.partial_tp_done && exit_score >= 45.0 && net_pnl_pct >= 1.5 {
                actions.push((
                    idx,
                    ExitDecision::PartialHalf(format!("Kısmi Kâr Kilidi %50 ({exit_score:.0})"), exit_score, spread),
                ));
            } else if !pos.partial_tp_done
                && peak_pnl_pct >= 1.20
                && pullback_pct >= 0.70
                && exit_score >= 40.0
                && net_pnl_pct >= 0.25
            {
                actions.push((
                    idx,
                    ExitDecision::PartialHalf(format!("Tepe Kâr Koruma %50 ({exit_score:.0})"), exit_score, spread),
                ));
            } else if peak_pnl_pct < pos.hard_stop_pct * 0.75
                && hold_sec >= 900
                && gross_pnl_pct <= -0.80
                && chg_5m <= -0.10
            {
                actions.push((
                    idx,
                    ExitDecision::Full("Erken Zayıf Çıkış (15dk)".to_string(), exit_score, spread),
                ));
            } else if peak_pnl_pct < pos.hard_stop_pct * 0.75
                && ((hold_sec >= 1500 && gross_pnl_pct < 0.40 && chg_5m < 0.20)
                    || (hold_sec >= 2400 && gross_pnl_pct < 0.50))
            {
                actions.push((
                    idx,
                    ExitDecision::Full("Zaman Çıkışı (yatay)".to_string(), exit_score, spread),
                ));
            }
        }

        actions.sort_by(|a, b| b.0.cmp(&a.0));
        for (idx, dec) in actions {
            match dec {
                ExitDecision::Full(reason, sc, spread) => {
                    if let Some(t) = self.close_position_idx(idx, now_sec, wall, &reason, sc, spread) {
                        newly_closed.push(t);
                    }
                }
                ExitDecision::PartialHalf(reason, sc, spread) => {
                    if let Some(t) = self.partial_close_half_idx(idx, now_sec, wall, &reason, sc, spread) {
                        newly_closed.push(t);
                    }
                }
            }
        }

        // 2) Yeni fırsat girişleri
        self.cooldowns
            .retain(|_, ts| now_sec.saturating_sub(*ts) < SYMBOL_COOLDOWN_SEC);

        if self.enabled && self.daily_pnl_pct() > DAILY_DRAWDOWN_LIMIT_PCT {
            for row in opp_rows {
                if self.open_positions.len() >= MAX_OPEN_POSITIONS {
                    break;
                }
                self.try_open_from_row(row, now_sec, wall);
            }
        }

        newly_closed
    }

    pub fn try_open_from_row(&mut self, row: &OpportunityRow, now_sec: i64, wall: &str) -> bool {
        if !qualifies_for_entry_with(row, &self.entry_cfg) {
            return false;
        }
        let norm = row.symbol.to_uppercase();
        if self.open_positions.iter().any(|p| p.symbol.to_uppercase() == norm) {
            return false;
        }
        if self.cooldowns.contains_key(&norm) {
            return false;
        }
        let equity = self.total_equity();
        let (alloc_try, size_reason) = compute_position_size_try(equity, self.cash_try, row);
        if alloc_try < MIN_ORDER_TRY || row.last_price <= 0.0 {
            return false;
        }
        let spread_pct = row.spread_pct.unwrap_or(0.12).clamp(0.0, 1.0);
        let fill_price = row.last_price * (1.0 + (spread_pct * 0.5) / 100.0);
        let entry_fee = alloc_try * COMMISSION_RATE;
        let qty = (alloc_try - entry_fee).max(0.0) / fill_price;
        if qty <= 0.0 || !qty.is_finite() {
            return false;
        }
        let hard_stop_pct = (1.6 * row.atr14_pct.max(0.4)).clamp(1.4, 1.9);
        let entry_reason = format!(
            "{} · Skor {:.0} · ML15 {:+.2}% · Liq ${:.0}",
            row.tier, row.final_score, row.pred_15m_pct, row.short_liq_usdt
        );
        let id = self.next_id;
        self.next_id += 1;
        self.cash_try = (self.cash_try - alloc_try).max(0.0);
        self.cooldowns.insert(norm, now_sec);
        self.open_positions.push(OpenOppPosition {
            id,
            symbol: row.symbol.clone(),
            entry_ts: now_sec,
            entry_wall: wall.to_string(),
            entry_price: fill_price,
            live_price: row.last_price,
            peak_price: row.last_price.max(fill_price),
            peak_ts: now_sec,
            qty,
            invested_try: alloc_try,
            entry_fee_try: entry_fee,
            initial_equity_pct: if equity > 0.0 { alloc_try / equity * 100.0 } else { 0.0 },
            entry_score: row.final_score,
            entry_tier: row.tier.clone(),
            short_liq_usdt: row.short_liq_usdt,
            hard_stop_pct,
            partial_tp_done: false,
            be_floor_price: 0.0,
            entry_reason,
            size_reason,
            last_exit_score: 0.0,
            last_exit_label: "● TUT".to_string(),
        });
        true
    }

    pub fn partial_close_half_idx(
        &mut self,
        idx: usize,
        now_sec: i64,
        wall: &str,
        reason: &str,
        exit_score: f64,
        spread_pct: f64,
    ) -> Option<ClosedOppTrade> {
        let pos = self.open_positions.get_mut(idx)?;
        if pos.partial_tp_done || pos.qty <= 0.0 {
            return None;
        }
        let sell_qty = pos.qty * 0.5;
        let half_inv = pos.invested_try * 0.5;
        let fill_px = pos.live_price * (1.0 - (spread_pct.clamp(0.0, 1.0) * 0.5) / 100.0);
        let gross = sell_qty * fill_px;
        let net_proceeds = (gross * (1.0 - COMMISSION_RATE)).max(0.0);
        let net_pnl_try = net_proceeds - half_inv;
        let net_pnl_pct = if half_inv > 0.0 { net_pnl_try / half_inv * 100.0 } else { 0.0 };

        pos.qty -= sell_qty;
        pos.invested_try -= half_inv;
        pos.entry_fee_try *= 0.5;
        pos.partial_tp_done = true;
        pos.be_floor_price = pos.entry_price * 1.0060; // +%0.60 komisyon + slipaj koruma tabanı
        self.cash_try += net_proceeds;

        let t = ClosedOppTrade {
            id: pos.id,
            symbol: pos.symbol.clone(),
            entry_wall: pos.entry_wall.clone(),
            exit_wall: wall.to_string(),
            exit_ts: now_sec,
            entry_price: pos.entry_price,
            exit_price: fill_px,
            qty_try: half_inv,
            net_pnl_try,
            net_pnl_pct,
            hold_sec: now_sec.saturating_sub(pos.entry_ts),
            is_partial: true,
            entry_reason: pos.entry_reason.clone(),
            size_reason: pos.size_reason.clone(),
            exit_reason: reason.to_string(),
            exit_score,
        };
        self.closed_trades.insert(0, t.clone());
        self.closed_trades.truncate(120);
        Some(t)
    }

    pub fn close_position_idx(
        &mut self,
        idx: usize,
        now_sec: i64,
        wall: &str,
        reason: &str,
        exit_score: f64,
        spread_pct: f64,
    ) -> Option<ClosedOppTrade> {
        if idx >= self.open_positions.len() {
            return None;
        }
        let pos = self.open_positions.remove(idx);
        let fill_px = pos.live_price * (1.0 - (spread_pct.clamp(0.0, 1.0) * 0.5) / 100.0);
        let gross = pos.qty * fill_px;
        let net_proceeds = (gross * (1.0 - COMMISSION_RATE)).max(0.0);
        let net_pnl_try = net_proceeds - pos.invested_try;
        let net_pnl_pct = if pos.invested_try > 0.0 {
            net_pnl_try / pos.invested_try * 100.0
        } else {
            0.0
        };
        self.cash_try += net_proceeds;
        let norm = pos.symbol.to_uppercase();
        let cd_ts = if net_pnl_try < 0.0 {
            now_sec + SYMBOL_COOLDOWN_SEC
        } else {
            now_sec
        };
        self.cooldowns.insert(norm, cd_ts);

        let t = ClosedOppTrade {
            id: pos.id,
            symbol: pos.symbol,
            entry_wall: pos.entry_wall,
            exit_wall: wall.to_string(),
            exit_ts: now_sec,
            entry_price: pos.entry_price,
            exit_price: fill_px,
            qty_try: pos.invested_try,
            net_pnl_try,
            net_pnl_pct,
            hold_sec: now_sec.saturating_sub(pos.entry_ts),
            is_partial: false,
            entry_reason: pos.entry_reason,
            size_reason: pos.size_reason,
            exit_reason: reason.to_string(),
            exit_score,
        };
        self.closed_trades.insert(0, t.clone());
        self.closed_trades.truncate(120);
        Some(t)
    }

    pub fn reset_10k(&mut self) {
        let enabled = self.enabled;
        *self = Self::default();
        self.enabled = enabled;
    }
}

enum ExitDecision {
    Full(String, f64, f64),
    PartialHalf(String, f64, f64),
}

pub fn qualifies_for_entry(row: &OpportunityRow) -> bool {
    qualifies_for_entry_with(row, &EntryGateConfig::default())
}

pub fn qualifies_for_entry_with(row: &OpportunityRow, raw_cfg: &EntryGateConfig) -> bool {
    let cfg = raw_cfg.sanitized();
    if !row.v6_allow
        || row.stop_risk_prob > cfg.max_stop_risk
        || row.spread_pct.unwrap_or(0.15) > cfg.max_spread_pct
        || row.last_price < 0.02
    {
        return false;
    }
    if row.short_liq_usdt > cfg.max_climax_liq_usdt {
        return false;
    }
    let round_trip_cost_pct = 0.20 + row.spread_pct.unwrap_or(0.15);
    let expected_edge_pct = row.pred_15m_pct.max(row.pred_15m_fast * 1.20 * row.pred_15m_up);
    if cfg.min_edge_cost_mult > 0.0 && expected_edge_pct < cfg.min_edge_cost_mult * round_trip_cost_pct {
        return false;
    }
    let dir_ok = !cfg.require_up_gt_dn || row.pred_15m_up > row.pred_15m_dn;
    let c1 = row.chg_1m.unwrap_or(0.0);
    let c5 = row.chg_5m.unwrap_or(0.0);
    let is_elite = row.tier == "ELİT"
        && row.final_score >= cfg.min_score
        && row.pred_15m_pct >= cfg.min_ml15_pct
        && dir_ok
        && (row.short_liq_usdt >= 250.0
            || (c5 >= 0.50 && c1 > 0.0 && row.pred_15m_fast >= 0.10));
    let is_liq_catalyst = row.short_liq_usdt >= 2_500.0
        && row.short_liq_usdt <= cfg.max_climax_liq_usdt
        && row.final_score >= cfg.min_score
        && c5 >= 0.20
        && row.pred_15m_pct >= (cfg.min_ml15_pct - 0.05)
        && (!cfg.require_up_gt_dn || (row.pred_15m_up + 0.04) >= row.pred_15m_dn);
    let is_fast_clean = row.tier == "HIZLI"
        && row.final_score >= cfg.min_score
        && row.stop_risk_prob <= cfg.max_stop_risk_fast
        && c5 >= 0.60
        && c1 >= 0.20
        && row.pred_15m_pct >= cfg.min_ml15_pct
        && dir_ok;
    is_elite || is_liq_catalyst || is_fast_clean
}

pub fn compute_position_size_try(
    equity_try: f64,
    free_cash_try: f64,
    row: &OpportunityRow,
) -> (f64, String) {
    if equity_try <= 0.0 || free_cash_try < MIN_ORDER_TRY {
        return (0.0, "Yetersiz nakit".to_string());
    }
    let mut mult = 1.0_f64;
    let mut tags: Vec<&str> = Vec::new();
    if row.short_liq_usdt >= 6_000.0 {
        mult *= 0.75;
        tags.push("ClimaxLiq(-%25)");
    } else if row.tier == "ELİT" && row.short_liq_usdt >= 1_000.0 && row.pred_15m_fast >= 0.50 {
        mult *= 1.35;
        tags.push("Elit+Liq+ML(1.35x)");
    } else if row.tier == "ELİT" && row.short_liq_usdt >= 400.0 {
        mult *= 1.25;
        tags.push("Elit+Liq(1.25x)");
    } else if row.tier != "ELİT" && row.short_liq_usdt < 2_500.0 {
        mult *= 0.75;
        tags.push("HızlıTemiz(0.75x)");
    } else if row.short_liq_usdt < 250.0 {
        mult *= 0.70;
        tags.push("LiqYok(-%30)");
    } else {
        tags.push("Baz(%25)");
    }
    if row.stop_risk_prob > 0.18 {
        mult *= 0.75;
        tags.push("StopRisk(-%25)");
    }
    if row.atr14_pct > 1.8 {
        mult *= 0.75;
        tags.push("YüksekATR(-%25)");
    }
    if row.spread_pct.unwrap_or(0.10) > 0.25 {
        mult *= 0.80;
        tags.push("GenişSpread(-%20)");
    }
    let mut target = (equity_try * 0.25 * mult).clamp(equity_try * 0.15, equity_try * 0.45);
    if row.quote_vol_try < 15_000_000.0 {
        target = target.min(equity_try * 0.20);
        tags.push("SığHacim(max%20)");
    }
    let alloc = target.min(free_cash_try);
    if alloc < MIN_ORDER_TRY {
        return (0.0, "Minimum 250 TL altı".to_string());
    }
    (alloc, tags.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_row(tier: &str, score: f64, liq: f64) -> OpportunityRow {
        OpportunityRow {
            symbol: "HOMETRY".into(),
            base: "HOME".into(),
            last_price: 0.45,
            chg_1m: Some(0.4),
            chg_5m: Some(1.1),
            ch24: 6.2,
            final_score: score,
            tier: tier.into(),
            short_liq_usdt: liq,
            short_liq_count: if liq > 0.0 { 2 } else { 0 },
            spread_pct: Some(0.12),
            quote_vol_try: 60_000_000.0,
            atr14_pct: 1.0,
            stop_risk_prob: 0.10,
            v6_allow: true,
            eta_label: "5-15 dk".into(),
            pred_15m_pct: 0.45,
            pred_15m_price: 0.452,
            pred_15m_up: 0.56,
            pred_15m_dn: 0.18,
            pred_15m_fast: 0.54,
            pred_15m_rev: 0.18,
            dna_hit1_rate: 0.35,
            dna_samples: 120,
        }
    }

    #[sqlx::test]
    #[ignore = "requires a disposable PostgreSQL instance with CREATE DATABASE"]
    async fn paper_rollback_after_delete(pool: PgPool) {
        let mut pf = PaperPortfolio::default();
        let mut next = pf.clone();
        assert!(next.try_open_from_row(&sample_row("ELİT", 64.0, 1500.0), 10_000, "10:00:00"));
        pf.commit_candidate(Some(&pool), next, &[], false).await.unwrap();
        let before = pf.cash_try;
        let mut broken = pf.clone();
        broken.cash_try = 1.0;
        // Duplicated primary key fails after DELETE and the first INSERT.
        broken.open_positions.push(broken.open_positions[0].clone());
        assert!(pf.commit_candidate(Some(&pool), broken, &[], false).await.is_err());
        let restored = PaperPortfolio::load_from_db(Some(&pool)).await;
        for state in [&pf, &restored] {
            assert_eq!(state.cash_try, before);
            assert_eq!(state.open_positions.len(), 1);
        }
        let mut next = pf.clone();
        let closed = next.close_position_idx(0, 10_300, "10:05:00", "Test", 70.0, 0.10).unwrap();
        pf.commit_candidate(Some(&pool), next, &[closed], false).await.unwrap();
        let restored = PaperPortfolio::load_from_db(Some(&pool)).await;
        assert_eq!(restored.closed_trades.len(), 1);
        assert!(restored.open_positions.is_empty());
        pf.commit_candidate(Some(&pool), PaperPortfolio::default(), &[], true).await.unwrap();
        assert!(PaperPortfolio::load_from_db(Some(&pool)).await.closed_trades.is_empty());
        sqlx::query("ALTER TABLE paper_open_positions RENAME TO unavailable").execute(&pool).await.unwrap();
        let mut offline = PaperPortfolio::load_from_db(Some(&pool)).await;
        assert!(offline.load_failed && !offline.enabled);
        assert!(offline.commit_candidate(Some(&pool), pf, &[], true).await.is_err());
    }

    #[test]
    fn paper_entry_and_lifecycle_work() {
        let mut pf = PaperPortfolio::default();
        let mut neg = sample_row("ELİT", 64.0, 1000.0);
        neg.pred_15m_pct = -0.05;
        assert!(!qualifies_for_entry(&neg));

        let mut climax = sample_row("ELİT", 64.0, 8_500.0);
        climax.chg_1m = Some(0.45);
        assert!(!qualifies_for_entry(&climax));

        let mut high_sr = sample_row("ELİT", 64.0, 1_500.0);
        high_sr.stop_risk_prob = 0.19;
        assert!(!qualifies_for_entry(&high_sr));

        let score_38 = sample_row("ELİT", 38.0, 1_500.0);
        assert!(qualifies_for_entry(&score_38));
        let score_37 = sample_row("ELİT", 37.9, 1_500.0);
        assert!(!qualifies_for_entry(&score_37));

        let custom = EntryGateConfig {
            min_score: 30.0,
            max_stop_risk: 0.25,
            ..EntryGateConfig::default()
        };
        let mut relaxed = sample_row("ELİT", 32.0, 1_500.0);
        relaxed.stop_risk_prob = 0.22;
        assert!(!qualifies_for_entry(&relaxed));
        assert!(qualifies_for_entry_with(&relaxed, &custom));

        let ok = sample_row("ELİT", 64.0, 1500.0);
        assert!(pf.try_open_from_row(&ok, 10_000, "10:00:00"));
        assert_eq!(pf.open_positions.len(), 1);
        pf.open_positions[0].live_price = 0.47;
        let closed = pf.close_position_idx(0, 10_300, "10:05:00", "Test", 70.0, 0.10);
        assert!(closed.unwrap().net_pnl_try > 0.0);
    }

    #[test]
    fn expected_net_edge_gate_blocks_low_edge() {
        let mut low_edge = sample_row("ELİT", 64.0, 1_500.0);
        low_edge.spread_pct = Some(0.20); // round_trip = 0.40, default min = 0.85 * 0.40 = 0.34
        low_edge.pred_15m_pct = 0.10;
        low_edge.pred_15m_fast = 0.20;
        low_edge.pred_15m_up = 0.55; // 0.20 * 1.20 * 0.55 = 0.132 < 0.34
        assert!(!qualifies_for_entry(&low_edge));

        let disabled = EntryGateConfig {
            min_edge_cost_mult: 0.0,
            ..EntryGateConfig::default()
        };
        assert!(qualifies_for_entry_with(&low_edge, &disabled));

        let strict = EntryGateConfig {
            min_edge_cost_mult: 1.5,
            ..EntryGateConfig::default()
        };
        let mut ok_default = sample_row("ELİT", 64.0, 1_500.0);
        ok_default.spread_pct = Some(0.12); // round_trip = 0.32 -> default 0.272, strict 0.48
        assert!(qualifies_for_entry(&ok_default));
        assert!(!qualifies_for_entry_with(&ok_default, &strict));

        let nan_cfg = EntryGateConfig {
            min_edge_cost_mult: f64::NAN,
            ..EntryGateConfig::default()
        }
        .sanitized();
        assert!((nan_cfg.min_edge_cost_mult - 0.85).abs() < 1e-9);
        assert_eq!(
            EntryGateConfig {
                min_edge_cost_mult: 9.0,
                ..EntryGateConfig::default()
            }
            .sanitized()
            .min_edge_cost_mult,
            3.0
        );
        assert_eq!(
            EntryGateConfig {
                min_edge_cost_mult: -1.0,
                ..EntryGateConfig::default()
            }
            .sanitized()
            .min_edge_cost_mult,
            0.0
        );
    }

    #[test]
    fn conditional_time_stop_respects_peak_gain() {
        // 1) peak_pnl_pct >= hard_stop_pct * 0.75 => skip both early weak and flat time-stops
        let mut pf = PaperPortfolio::default();
        let entry = sample_row("ELİT", 64.0, 1_500.0);
        assert!(pf.try_open_from_row(&entry, 10_000, "10:00:00"));
        pf.enabled = false;
        let entry_price = pf.open_positions[0].entry_price;
        pf.open_positions[0].hard_stop_pct = 2.0; // threshold = 1.5%
        pf.open_positions[0].peak_price = entry_price * 1.016; // peak_pnl_pct = 1.6% >= 1.5%

        let mut weak = entry.clone();
        weak.last_price = entry_price * (1.0 - 0.0085); // gross = -0.85%
        weak.chg_5m = Some(-0.15);
        weak.pred_15m_rev = 0.0;
        let closed_early = pf.tick(&[weak], 10_950, "10:15:50");
        assert!(closed_early.is_empty(), "early weak time-stop must be skipped after strong peak");
        assert_eq!(pf.open_positions.len(), 1);

        let mut flat = entry.clone();
        flat.last_price = entry_price * 1.001; // gross = +0.10%
        flat.chg_5m = Some(0.0);
        flat.pred_15m_rev = 0.0;
        let closed_flat = pf.tick(&[flat], 12_500, "10:41:40");
        assert!(closed_flat.is_empty(), "flat time-stop must be skipped after strong peak");
        assert_eq!(pf.open_positions.len(), 1);

        // 2) peak_pnl_pct < hard_stop_pct * 0.75 => early weak time-stop fires
        let mut pf_weak = PaperPortfolio::default();
        assert!(pf_weak.try_open_from_row(&entry, 10_000, "10:00:00"));
        pf_weak.enabled = false;
        pf_weak.open_positions[0].hard_stop_pct = 2.0;
        let mut weak_trigger = entry.clone();
        weak_trigger.last_price = entry_price * (1.0 - 0.0085);
        weak_trigger.chg_5m = Some(-0.15);
        weak_trigger.pred_15m_rev = 0.0;
        let closed = pf_weak.tick(&[weak_trigger], 10_950, "10:15:50");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].exit_reason, "Erken Zayıf Çıkış (15dk)");

        // 3) peak_pnl_pct < hard_stop_pct * 0.75 => flat time-stop fires
        let mut pf_flat = PaperPortfolio::default();
        assert!(pf_flat.try_open_from_row(&entry, 10_000, "10:00:00"));
        pf_flat.enabled = false;
        pf_flat.open_positions[0].hard_stop_pct = 2.0;
        let mut flat_trigger = entry.clone();
        flat_trigger.last_price = entry_price * 1.001;
        flat_trigger.chg_5m = Some(0.0);
        flat_trigger.pred_15m_rev = 0.0;
        let closed = pf_flat.tick(&[flat_trigger], 12_500, "10:41:40");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].exit_reason, "Zaman Çıkışı (yatay)");
    }
}
