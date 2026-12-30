//! Shared causal V4 decisions. Quotes come only from the TR spot book.
use crate::{
    market::AppRuntime,
    paper::{
        ClosedOppTrade, EntryGateConfig, MarketRegime, OpenOppPosition, OpportunityRow,
        PaperPortfolio,
    },
};
use chrono::Utc;
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

pub type Books = HashMap<String, Book>;
#[derive(Clone, Copy)]
pub struct Book {
    pub ts: i64,
    pub bid: f64,
    pub ask: f64,
    pub bid_qty: f64,
    pub ask_qty: f64,
}
impl Book {
    pub fn liquid(&self, amount: f64, c: &EntryGateConfig) -> bool {
        self.ask / self.bid <= 1. + c.max_spread_pct.min(0.25) / 100.
            && (self.bid * self.bid_qty).min(self.ask * self.ask_qty) >= amount.max(500.)
    }
}
pub fn allocation(free: f64, pct: f64) -> f64 {
    (free * pct).floor() / 100.
}
pub fn exit(net: f64, peak: f64, age: i64, partial: bool) -> Option<(bool, &'static str)> {
    if net <= -2. {
        Some((false, "V4 stop"))
    } else if peak >= 2. && peak - net >= 0.90 {
        Some((false, "V4 iz süren stop"))
    } else if age >= 3600 {
        Some((false, "V4 süre"))
    } else if !partial && net >= 1. {
        Some((true, "V4 yarım satış"))
    } else {
        None
    }
}
#[derive(Clone)]
pub struct Watch {
    pub row: OpportunityRow,
    pub generation: u64,
    pub real: bool,
    start: i64,
    anchor: Option<(i64, f64)>,
}
impl Watch {
    pub fn valid(&self, now: i64) -> bool {
        (0..=if self.anchor.is_some() { 180000 } else { 30000 }).contains(&(now - self.start))
    }
    pub fn trigger(&mut self, b: Book, c: &EntryGateConfig) -> bool {
        if !self.valid(b.ts) || b.ts <= self.start {
            return false;
        }
        let Some((t, a)) = self.anchor else {
            self.anchor = Some((b.ts, b.ask));
            return false;
        };
        let edge = ((1. + self.row.pred_15m_pct / 100.) * a / b.ask - 1.) * 100.;
        b.ts > t
            && b.ask <= a * 0.994
            && b.liquid(500., c)
            && edge >= c.min_ml15_pct
            && edge >= c.min_edge_cost_mult * (0.20 + 100. * (b.ask / b.bid - 1.))
    }
}
fn eligible(r: &OpportunityRow, c: &EntryGateConfig, panic: bool) -> bool {
    let risk = if r.tier == "HIZLI" || r.tier.eq_ignore_ascii_case("fast") {
        c.max_stop_risk_fast
    } else {
        c.max_stop_risk
    };
    r.v6_allow
        && r.last_price >= 0.02
        && r.final_score >= c.min_score + if panic { 8. } else { 0. }
        && (0.0..=risk.min(0.10)).contains(&r.stop_risk_prob)
        && (0.0..=c.max_climax_liq_usdt).contains(&r.short_liq_usdt)
        && r.spread_pct
            .is_some_and(|x| (0.0..=c.max_spread_pct).contains(&x))
        && r.chg_1m.is_some_and(|x| x.is_finite() && x < 0.)
        && r.pred_15m_pct.is_finite()
        && (!c.require_up_gt_dn || r.pred_15m_up > r.pred_15m_dn)
        && r.symbol.ends_with("TRY")
        && !crate::scanner::is_banned_symbol(&r.symbol)
}
pub async fn arm(rt: &AppRuntime, rows: &[OpportunityRow]) {
    let panic = matches!(
        crate::paper::infer_market_regime(rows).0,
        MarketRegime::Panic
    );
    let times = rt.last_all_snapshots_at.read().await;
    let pf = rt.paper.read().await;
    let auto = rt.real_auto.read().await;
    let mut watches = rt.watches.lock().await;
    let start = Utc::now().timestamp_millis();
    for (real, on, generation, c) in [
        (false, pf.enabled, pf.generation, &pf.entry_cfg),
        (true, auto.enabled, auto.generation, &auto.entry_cfg),
    ] {
        if on {
            for row in rows.iter().filter(|r| {
                eligible(r, c, panic)
                    && times
                        .get(&r.symbol)
                        .or_else(|| times.get(&crate::binance_tr::to_tr_symbol(&r.symbol)))
                        .is_some_and(|ts| (0..=60).contains(&(start / 1000 - ts)))
            }) {
                watches.push(Watch {
                    real,
                    row: row.clone(),
                    generation,
                    start,
                    anchor: None,
                });
            }
        }
    }
}

impl PaperPortfolio {
    fn mark_v4(&mut self, books: &Books, now: i64, wall: &str) -> Vec<ClosedOppTrade> {
        let mut closed = vec![];
        for i in (0..self.open_positions.len()).rev() {
            let p = &mut self.open_positions[i];
            if !p.entry_reason.starts_with("V4 ") {
                continue;
            }
            let Some(b) = books.get(&p.symbol) else {
                continue;
            };
            if b.bid_qty < p.qty {
                continue;
            }
            p.live_price = b.bid;
            if b.bid > p.peak_price {
                p.peak_price = b.bid;
                p.peak_ts = now;
            }
            let net = |price: f64| (price * p.qty * 0.999 / p.invested_try - 1.) * 100.;
            let Some((half, reason)) = exit(
                net(b.bid),
                net(p.peak_price),
                now - p.entry_ts,
                p.partial_tp_done,
            ) else {
                continue;
            };
            let trade = if half {
                self.partial_close_half_idx(i, now, wall, reason, 0., 0.)
            } else {
                self.close_position_idx(i, now, wall, reason, 0., 0.)
            };
            if let Some(t) = trade {
                closed.push(t);
            }
        }
        closed
    }
    fn open_v4(&mut self, row: &OpportunityRow, b: &Book, now: i64, wall: &str) -> bool {
        let amount = allocation(self.cash_try, self.alloc_pct);
        if !self.enabled
            || crate::scanner::is_banned_symbol(&row.symbol)
            || self.load_failed
            || self.open_positions.len() >= crate::paper::MAX_OPEN_POSITIONS
            || self.daily_pnl_pct() <= crate::paper::DAILY_DRAWDOWN_LIMIT_PCT
            || amount < 250.
            || !b.liquid(amount, &self.entry_cfg)
            || self.open_positions.iter().any(|p| p.symbol == row.symbol)
            || self
                .cooldowns
                .get(&row.symbol)
                .is_some_and(|t| now - *t < crate::paper::SYMBOL_COOLDOWN_SEC)
        {
            return false;
        }
        let fee = amount * 0.001;
        let pos = OpenOppPosition {
            id: self.next_id,
            symbol: row.symbol.clone(),
            entry_ts: now,
            entry_wall: wall.into(),
            entry_price: b.ask,
            live_price: b.bid,
            peak_price: b.bid,
            peak_ts: now,
            qty: (amount - fee) / b.ask,
            invested_try: amount,
            entry_fee_try: fee,
            initial_equity_pct: amount / self.total_equity() * 100.,
            entry_score: row.final_score,
            entry_tier: row.tier.clone(),
            short_liq_usdt: row.short_liq_usdt,
            hard_stop_pct: 2.,
            partial_tp_done: false,
            be_floor_price: 0.,
            entry_reason: "V4 geri çekilme".into(),
            size_reason: format!("Serbest TRY %{}", self.alloc_pct),
            last_exit_score: 0.,
            last_exit_label: "V4".into(),
        };
        self.next_id += 1;
        self.cash_try -= amount;
        self.open_positions.push(pos);
        true
    }
}

pub async fn quote(client: &reqwest::Client, s: &str) -> Option<Book> {
    let symbol = crate::binance_tr::to_tr_symbol(s);
    let ts = Utc::now().timestamp_millis();
    let body: serde_json::Value = client
        .get(format!(
            "https://www.binance.tr/open/v1/market/depth?symbol={symbol}&limit=5"
        ))
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let level = |side: &str, i: usize| {
        crate::binance_tr::number(&body["data"][side][0][i]).filter(|v| *v > 0.)
    };
    let b = Book {
        ts,
        bid: level("bids", 0)?,
        ask: level("asks", 0)?,
        bid_qty: level("bids", 1)?,
        ask_qty: level("asks", 1)?,
    };
    (b.ask >= b.bid).then_some(b)
}
pub async fn run(rt: Arc<AppRuntime>) {
    // Slow account requests must never block Paper quotes or its exits.
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let live = rt.clone();
    tokio::spawn(async move {
        while let Some(entries) = rx.recv().await {
            if let Err(e) = crate::live_v4::cycle(&live, entries).await {
                live.real_auto.write().await.last_scan_msg = Some(e);
            }
        }
    });
    loop {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let mut symbols: BTreeSet<_> = rt
            .paper
            .read()
            .await
            .open_positions
            .iter()
            .filter(|p| p.entry_reason.starts_with("V4 "))
            .map(|p| p.symbol.clone())
            .collect();
        let mut watches = std::mem::take(&mut *rt.watches.lock().await);
        let start = Utc::now().timestamp_millis();
        watches.retain(|w| w.valid(start));
        for w in &watches {
            if symbols.len() < 24 {
                symbols.insert(w.row.symbol.clone());
            }
        }
        let mut jobs = tokio::task::JoinSet::new();
        for s in symbols {
            let client = rt.client.clone();
            jobs.spawn(async move { quote(&client, &s).await.map(|b| (s, b)) });
        }
        let mut books = Books::new();
        while let Some(res) = jobs.join_next().await {
            if let Ok(Some((s, b))) = res {
                books.insert(s, b);
            }
        }
        let mut entries = vec![];
        {
            let mut pf = rt.paper.write().await;
            let auto = rt.real_auto.read().await.clone();
            let now = Utc::now();
            let wall = now
                .with_timezone(&chrono::FixedOffset::east_opt(10800).unwrap())
                .format("%H:%M:%S")
                .to_string();
            books.retain(|_, b| (0..=12000).contains(&(now.timestamp_millis() - b.ts)));
            let mut next = pf.clone();
            let closed = next.mark_v4(&books, now.timestamp(), &wall);
            let mut changed = !closed.is_empty()
                || next
                    .open_positions
                    .iter()
                    .any(|p| p.entry_reason.starts_with("V4 ") && books.contains_key(&p.symbol));
            watches.retain_mut(|w| {
                let (enabled, g, c) = if w.real {
                    (auto.enabled, auto.generation, &auto.entry_cfg)
                } else {
                    (next.enabled, next.generation, &next.entry_cfg)
                };
                if !enabled || g != w.generation || !w.valid(now.timestamp_millis()) {
                    return false;
                }
                let Some(&b) = books.get(&w.row.symbol) else {
                    return true;
                };
                if !w.trigger(b, c) {
                    return true;
                }
                if w.real {
                    entries.push((w.clone(), b));
                    return false;
                }
                let opened = next.open_v4(&w.row, &b, now.timestamp(), &wall);
                changed |= opened;
                !opened
            });
            rt.watches.lock().await.extend(watches);
            if changed {
                match pf
                    .commit_candidate(rt.pool.as_ref(), next, &closed, false)
                    .await
                {
                    Ok(()) => {
                        let mut snapshot = rt.latest.write().await;
                        snapshot.paper = pf.summary();
                        if let Ok(msg) = serde_json::to_string(&crate::market::WsBroadcastMsg {
                            kind: "snapshot".into(),
                            snapshot: snapshot.clone(),
                        }) {
                            let _ = rt.tx.send(msg);
                        }
                    }
                    Err(e) => tracing::error!("V4 Paper kayıt hatası {e}"),
                }
            }
        }
        let _ = tx.try_send(entries);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> OpportunityRow {
        let mut r = crate::paper::tests::sample_row("FAST", 38., 1200.);
        r.chg_1m = Some(-0.2);
        r
    }
    fn book(ts: i64, ask: f64) -> Book {
        Book {
            ts,
            ask,
            bid: ask - 0.01,
            ask_qty: 500.,
            bid_qty: 500.,
        }
    }
    #[test]
    fn causal_quotes_and_filters() {
        let c = EntryGateConfig::v4();
        let mut fast = row();
        fast.tier = "HIZLI".into();
        assert!(!eligible(
            &fast,
            &EntryGateConfig {
                max_stop_risk_fast: 0.09,
                ..c.clone()
            },
            false
        ));
        let mut w = Watch {
            row: row(),
            generation: 0,
            real: false,
            start: 1000,
            anchor: None,
        };
        assert!(eligible(&w.row, &c, false));
        assert!(!eligible(&w.row, &c, true));
        assert!(!w.trigger(book(1000, 110.), &c));
        assert!(!w.trigger(book(1001, 100.), &c));
        assert!(!w.trigger(book(1001, 99.), &c));
        assert!(!w.trigger(book(1002, 99.5), &c));
        assert!(!w.trigger(
            Book {
                bid_qty: 1.,
                ..book(1003, 99.)
            },
            &c
        ));
        assert!(!w.trigger(
            Book {
                bid: 97.,
                ..book(1004, 99.)
            },
            &c
        ));
        assert!(w.trigger(book(181000, 99.39), &c));
        assert!(!w.trigger(book(181001, 99.), &c));
        w.anchor = None;
        assert!(!w.trigger(book(31001, 100.), &c));
        assert!(w.anchor.is_none());
        w.row.chg_1m = Some(0.);
        assert!(!eligible(&w.row, &c, false));
    }
    #[test]
    fn sizing_profit_and_cooldown() {
        let mut pf = PaperPortfolio::default();
        let mut r = row();
        assert_eq!(allocation(1000.03, 50.), 500.01);
        assert!(!pf.open_v4(
            &r,
            &Book {
                ask_qty: 10.,
                ..book(0, 100.)
            },
            1000,
            ""
        ));
        assert!(pf.open_v4(&r, &book(0, 100.), 1000, ""));
        assert_eq!(pf.cash_try, 5000.);
        assert!(!pf.open_v4(&r, &book(0, 100.), 1001, ""));
        r.symbol = "ETHTRY".into();
        assert!(pf.open_v4(&r, &book(0, 100.), 1001, ""));
        assert_eq!(pf.cash_try, 2500.);
        let mark = |x| Books::from([(r.symbol.clone(), book(0, x))]);
        assert!(pf.mark_v4(&mark(101.), 1002, "").is_empty());
        assert!(pf.mark_v4(&mark(101.5), 1003, "")[0].is_partial);
        assert_eq!(pf.summary().wins, 0);
        assert!(pf.mark_v4(&mark(102.5), 1004, "").is_empty());
        assert!(!pf.mark_v4(&mark(101.4), 1005, "")[0].is_partial);
        assert_eq!(pf.summary().wins, 1);
        assert!(!pf.open_v4(&r, &book(0, 100.), 1304, ""));
        assert!(pf.open_v4(&r, &book(0, 100.), 1305, ""));
        assert_eq!(exit(1., 1., 3600, false), Some((false, "V4 süre")));
        assert_eq!(exit(-2., 1., 1, false), Some((false, "V4 stop")));
    }
    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn allocation_restart(pool: sqlx::PgPool) {
        let mut p = PaperPortfolio::default();
        let mut next = p.clone();
        next.alloc_pct = 33.5;
        next.entry_cfg.min_score = 43.;
        assert!(next.open_v4(&row(), &book(0, 100.), 1000, ""));
        p.commit_candidate(Some(&pool), next, &[], false)
            .await
            .unwrap();
        let mut q = PaperPortfolio::load_from_db(Some(&pool)).await;
        assert_eq!(q.open_positions[0].invested_try, 3350.);
        q.reset_10k();
        assert_eq!(q.alloc_pct, 33.5);
        assert_eq!(q.entry_cfg.min_score, 43.);
        assert_eq!(
            crate::live_v4::preferences(Some(&pool)).await.alloc_pct,
            50.
        );
    }
}
