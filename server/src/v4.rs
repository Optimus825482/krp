//! Shared causal V4 decisions. Quotes come only from the TR spot book.
use crate::{
    market::AppRuntime,
    paper::{
        ClosedOppTrade, EntryGateConfig, MarketRegime, OpenOppPosition, OpportunityRow,
        PaperDiagnostics, PaperPortfolio,
    },
};
use chrono::Utc;
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

pub const M1_BURST_MIN_CHG_PCT: f64 = 2.5;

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
    pub m1: bool,
    start: i64,
}
impl Watch {
    pub fn valid(&self, now: i64) -> bool {
        (0..=30000).contains(&(now - self.start))
    }
    pub fn trigger(&self, b: Book, c: &EntryGateConfig) -> bool {
        if !self.valid(b.ts) || b.ts <= self.start {
            return false;
        }
        if self.m1 {
            return b.liquid(500., c);
        }
        let edge = self.row.pred_15m_pct;
        b.liquid(500., c)
            && edge >= c.min_ml15_pct
            && edge >= c.min_edge_cost_mult * (0.20 + 100. * (b.ask / b.bid - 1.))
            && (edge >= 0.10 || b.bid * b.bid_qty >= 2. * b.ask * b.ask_qty)
    }
}
fn m1_burst(r: &OpportunityRow, c: &EntryGateConfig) -> bool {
    r.symbol.ends_with("TRY")
        && !crate::scanner::is_banned_symbol(&r.symbol)
        && r.last_price >= 0.02
        && r.chg_1m
            .is_some_and(|x| x.is_finite() && x >= M1_BURST_MIN_CHG_PCT)
        && r.spread_pct
            .is_some_and(|x| (0.0..=c.max_spread_pct).contains(&x))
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
        && (0.0..=risk.min(0.16)).contains(&r.stop_risk_prob)
        && (0.0..=c.max_climax_liq_usdt).contains(&r.short_liq_usdt)
        && r.spread_pct
            .is_some_and(|x| (0.0..=c.max_spread_pct).contains(&x))
        && r.pred_15m_pct >= c.min_ml15_pct.max(0.)
        && r.pred_15m_pct.is_finite()
        && (!c.require_up_gt_dn || r.pred_15m_up > r.pred_15m_dn)
        && r.symbol.ends_with("TRY")
        && !crate::scanner::is_banned_symbol(&r.symbol)
}
pub async fn arm(rt: &AppRuntime, rows: &[OpportunityRow]) -> MarketRegime {
    let real_panic = matches!(
        crate::paper::infer_market_regime(rows).0,
        MarketRegime::Panic
    );
    let regime = {
        let snapshots = rt.last_all_snapshots.read().await;
        crate::paper::infer_paper_market_regime(rows, &snapshots).0
    };
    let panic = matches!(regime, MarketRegime::Panic);
    let times = rt.last_all_snapshots_at.read().await;
    let mut pf = rt.paper.write().await;
    let auto = rt.real_auto.read().await;
    let mut watches = rt.watches.lock().await;
    let start = Utc::now().timestamp_millis();
    let now = start / 1000;
    let mut diagnostics = PaperDiagnostics {
        scan_ts: now,
        candidates: rows.len(),
        opened: 0,
        pending_v4: 0,
        regime: regime.label_tr().to_owned(),
        first_reasons: Default::default(),
        example: None,
    };
    if rows.is_empty() {
        diagnostics.count("EMPTY_SCAN");
    }
    let mut real_watches = Vec::new();
    for row in rows {
        let snapshot_age = times
            .get(&row.symbol)
            .or_else(|| times.get(&crate::binance_tr::to_tr_symbol(&row.symbol)))
            .map(|ts| now - ts);
        let paper_fresh = snapshot_age.is_some_and(|age| (0..=180).contains(&age));
        let paper_rejected = paper_filter_reason(row, &pf.entry_cfg, panic);
        let m1_paper = pf.enabled && paper_fresh && m1_burst(row, &pf.entry_cfg);
        let reason = if !pf.enabled {
            "DISABLED"
        } else if !paper_fresh {
            "STALE_SNAPSHOT"
        } else if m1_paper && paper_rejected.is_some() {
            "M1_WATCH"
        } else {
            paper_rejected
                .or_else(|| pf.entry_block(&row.symbol, now))
                .unwrap_or("V4_WATCH")
        };
        diagnostics.count(reason);
        if diagnostics.example.is_none() {
            diagnostics.example = Some((row.symbol.clone(), reason.to_owned()));
        }
        if pf.enabled && paper_fresh {
            if paper_rejected.is_none() {
                watches.push(Watch {
                    real: false,
                    m1: false,
                    row: row.clone(),
                    generation: pf.generation,
                    start,
                });
            }
            if m1_paper {
                watches.push(Watch {
                    real: false,
                    m1: true,
                    row: row.clone(),
                    generation: pf.generation,
                    start,
                });
            }
        }
        if auto.enabled && snapshot_age.is_some_and(|age| (0..=60).contains(&age)) {
            if eligible(row, &auto.entry_cfg, real_panic) {
                real_watches.push(Watch {
                    real: true,
                    m1: false,
                    row: row.clone(),
                    generation: auto.generation,
                    start,
                });
            }
            if m1_burst(row, &auto.entry_cfg) {
                real_watches.push(Watch {
                    real: true,
                    m1: true,
                    row: row.clone(),
                    generation: auto.generation,
                    start,
                });
            }
        }
    }
    diagnostics.pending_v4 = watches
        .iter()
        .filter(|w| !w.real && w.generation == pf.generation && w.valid(start))
        .count();
    watches.extend(real_watches);
    pf.diagnostics = Some(diagnostics);
    regime
}

fn paper_filter_reason(
    row: &OpportunityRow,
    config: &EntryGateConfig,
    panic: bool,
) -> Option<&'static str> {
    if eligible(row, config, panic) {
        return None;
    }
    if crate::scanner::is_banned_symbol(&row.symbol) {
        Some("BANNED_SYMBOL")
    } else if !row.v6_allow {
        Some("NOT_ALLOWED")
    } else if row.last_price < 0.02 || !row.last_price.is_finite() {
        Some("PRICE")
    } else if panic && row.final_score < config.min_score + 8. {
        Some("PANIC_SCORE_MARGIN")
    } else if row.stop_risk_prob > 0.16 || row.stop_risk_prob > config.max_stop_risk {
        Some("STOP_RISK")
    } else if row.short_liq_usdt > config.max_climax_liq_usdt {
        Some("CLIMAX_LIQ")
    } else if row
        .spread_pct
        .is_none_or(|spread| !(0.0..=config.max_spread_pct).contains(&spread))
    {
        Some("SPREAD")
    } else {
        Some("V4_FILTER")
    }
}

impl PaperPortfolio {
    fn mark_v4(&mut self, books: &Books, now: i64, wall: &str) -> Vec<ClosedOppTrade> {
        let mut closed = vec![];
        for i in (0..self.open_positions.len()).rev() {
            let p = &mut self.open_positions[i];
            if !crate::paper::is_v4_managed(&p.entry_reason) {
                continue;
            }
            let Some(b) = books.get(&p.symbol).filter(|b| b.bid_qty >= p.qty) else {
                "Satış kotasyonu bekleniyor".clone_into(&mut p.last_exit_label);
                continue;
            };
            p.live_price = b.bid;
            if b.bid > p.peak_price {
                p.peak_price = b.bid;
                p.peak_ts = now;
            }
            let net = |price: f64| (price * p.qty * 0.999 / p.invested_try - 1.) * 100.;
            let pnl = net(b.bid);
            p.last_exit_label = format!("V4 net {pnl:+.2}%");
            let Some((half, reason)) =
                exit(pnl, net(p.peak_price), now - p.entry_ts, p.partial_tp_done)
            else {
                continue;
            };
            let reason = match reason {
                "V4 stop" => "V4 net stop",
                "V4 iz süren stop" => "V4 iz süren çıkış",
                "V4 yarım satış" => "V4 net %1 · yarım satış",
                _ => reason,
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
    fn entry_block(&self, symbol: &str, now: i64) -> Option<&'static str> {
        if !self.enabled || self.load_failed {
            Some("DISABLED")
        } else if crate::scanner::is_banned_symbol(symbol) {
            Some("BANNED_SYMBOL")
        } else if self.daily_pnl_pct() <= crate::paper::DAILY_DRAWDOWN_LIMIT_PCT {
            Some("DAILY_LIMIT")
        } else if self.open_positions.len() >= crate::paper::MAX_OPEN_POSITIONS {
            Some("OPEN_LIMIT")
        } else if self.open_positions.iter().any(|p| p.symbol == symbol) {
            Some("OPEN_POSITION")
        } else if self
            .cooldowns
            .get(symbol)
            .is_some_and(|t| now.saturating_sub(*t) < crate::paper::SYMBOL_COOLDOWN_SEC)
        {
            Some("COOLDOWN")
        } else if allocation(self.cash_try, self.alloc_pct) < 250. {
            Some("BELOW_MIN_SIZE")
        } else {
            None
        }
    }

    fn open_pos(
        &mut self,
        row: &OpportunityRow,
        b: &Book,
        now: i64,
        wall: &str,
        entry_reason: String,
    ) -> bool {
        let amount = allocation(self.cash_try, self.alloc_pct);
        if self.entry_block(&row.symbol, now).is_some() || !b.liquid(amount, &self.entry_cfg) {
            return false;
        }
        let fee = amount * crate::paper::COMMISSION_RATE;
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
            entry_reason,
            size_reason: format!("Serbest TRY %{}", self.alloc_pct),
            last_exit_score: 0.,
            last_exit_label: format!(
                "V4 net {:+.2}%",
                (b.bid / b.ask * (1. - crate::paper::COMMISSION_RATE).powi(2) - 1.) * 100.
            ),
        };
        self.next_id += 1;
        self.cash_try -= amount;
        self.open_positions.push(pos);
        true
    }

    fn open_v4(&mut self, row: &OpportunityRow, b: &Book, now: i64, wall: &str) -> bool {
        let entry_reason = format!(
            "V4 tarama ve derinlik · Skor {:.0} · ML15 {:+.2}%",
            row.final_score, row.pred_15m_pct
        );
        self.open_pos(row, b, now, wall, entry_reason)
    }

    fn open_m1(&mut self, row: &OpportunityRow, b: &Book, now: i64, wall: &str) -> bool {
        let entry_reason = format!(
            "M1 PATLAMA · 1dk {:+.2}% · ML15 {:+.2}%",
            row.chg_1m.unwrap_or(0.),
            row.pred_15m_pct
        );
        self.open_pos(row, b, now, wall, entry_reason)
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
            .filter(|p| crate::paper::is_v4_managed(&p.entry_reason))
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
        {
            let paper = rt.paper.read().await;
            symbols.extend(
                paper
                    .shadow
                    .symbols()
                    .take(24usize.saturating_sub(symbols.len()))
                    .map(str::to_owned),
            );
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
            let mut changed = next.roll_day(now.timestamp());
            let closed = next.mark_v4(&books, now.timestamp(), &wall);
            changed |= !closed.is_empty()
                || next
                    .open_positions
                    .iter()
                    .zip(&pf.open_positions)
                    .any(|(p, old)| {
                        p.live_price != old.live_price || p.last_exit_label != old.last_exit_label
                    });
            changed |= next.shadow.advance(&books, now.timestamp());
            let mut opened_count = 0;
            let mut paper_reasons = std::collections::BTreeMap::new();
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
                    if !w.real {
                        paper_reasons.insert(w.row.symbol.clone(), "QUOTE_WAIT");
                    }
                    return true;
                };
                if !w.trigger(b, c) {
                    if !w.real {
                        paper_reasons.insert(w.row.symbol.clone(), "DEPTH_OR_EDGE_WAIT");
                    }
                    return true;
                }
                if w.real {
                    entries.push((w.clone(), b));
                    return false;
                }
                if !w.m1 {
                    changed |= next.shadow.observe(&w.row.symbol, &b, now.timestamp());
                }
                let opened = if w.m1 {
                    next.open_m1(&w.row, &b, now.timestamp(), &wall)
                } else {
                    next.open_v4(&w.row, &b, now.timestamp(), &wall)
                };
                changed |= opened;
                opened_count += usize::from(opened);
                let reason = if opened {
                    "OPENED"
                } else {
                    next.entry_block(&w.row.symbol, now.timestamp())
                        .unwrap_or("DEPTH_OR_EDGE_WAIT")
                };
                paper_reasons.insert(w.row.symbol.clone(), reason);
                !opened
            });
            let pending_v4 = {
                let mut queue = rt.watches.lock().await;
                queue.extend(watches);
                queue
                    .iter()
                    .filter(|w| !w.real && w.generation == next.generation)
                    .count()
            };
            if let Some(diagnostics) = &mut next.diagnostics {
                diagnostics.opened += opened_count;
                diagnostics.pending_v4 = pending_v4;
                if let Some((symbol, reason)) = paper_reasons.into_iter().next() {
                    diagnostics.example = Some((symbol, reason.to_owned()));
                }
            }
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
            } else {
                pf.diagnostics = next.diagnostics;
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
    fn rising_first_quote_and_support_in_both_modes() {
        let c = EntryGateConfig::v4();
        for real in [false, true] {
            let mut w = Watch {
                row: row(),
                generation: 0,
                real,
                m1: false,
                start: 1000,
            };
            w.row.chg_1m = Some(0.8);
            w.row.stop_risk_prob = 0.15;
            assert!(eligible(&w.row, &c, false));
            assert!(!eligible(&w.row, &c, true));
            assert!(!w.trigger(book(1000, 100.), &c));
            assert!(w.trigger(book(1001, 101.), &c));
            assert!(!w.trigger(book(31001, 101.), &c));
            assert!(!w.trigger(
                Book {
                    bid_qty: 1.,
                    ..book(1002, 101.)
                },
                &c
            ));
            assert!(!w.trigger(
                Book {
                    bid: 97.,
                    ..book(1003, 101.)
                },
                &c
            ));
            w.row.pred_15m_pct = 0.02;
            assert!(!w.trigger(book(1002, 102.), &c));
            assert!(w.trigger(
                Book {
                    bid_qty: 1100.,
                    ..book(1002, 102.)
                },
                &c
            ));
            w.row.tier = "HIZLI".into();
            assert!(!eligible(
                &w.row,
                &EntryGateConfig {
                    max_stop_risk_fast: 0.09,
                    ..c.clone()
                },
                false
            ));
            w.row.stop_risk_prob = 0.17;
            assert!(!eligible(&w.row, &c, false));
        }
    }
    #[test]
    fn m1_burst_opens_paper_without_ml15_or_score() {
        let c = EntryGateConfig::v4();
        let mut r = row();
        r.pred_15m_pct = -0.37;
        r.chg_1m = Some(3.0);
        r.final_score = 5.;
        r.v6_allow = false;
        r.stop_risk_prob = 0.30;
        assert!(!eligible(&r, &c, false));
        assert!(m1_burst(&r, &c));
        let mut pf = PaperPortfolio::default();
        assert!(pf.open_m1(&r, &book(0, 100.), 1000, ""));
        assert!(pf.open_positions[0]
            .entry_reason
            .starts_with("M1 PATLAMA"));
        let mut w = Watch {
            row: r,
            generation: 0,
            real: false,
            m1: true,
            start: 1000,
        };
        assert!(w.trigger(book(1001, 101.), &c));
        assert!(!w.trigger(book(1000, 101.), &c));
        let mut thin = book(1002, 101.);
        thin.bid_qty = 1.;
        assert!(!w.trigger(thin, &c));
        w.row.chg_1m = Some(M1_BURST_MIN_CHG_PCT - 0.1);
        assert!(!m1_burst(&w.row, &c));
        w.row.chg_1m = Some(M1_BURST_MIN_CHG_PCT);
        assert!(m1_burst(&w.row, &c));
        w.row.spread_pct = Some(2.0);
        assert!(!m1_burst(&w.row, &c));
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
        assert!(pf.mark_v4(&Books::new(), 1002, "").is_empty());
        assert_eq!(
            pf.open_positions[1].last_exit_label,
            "Satış kotasyonu bekleniyor"
        );
        assert!(pf.mark_v4(&mark(101.), 1002, "").is_empty());
        assert!(pf.open_positions[1].last_exit_label.starts_with("V4 net +"));
        assert!(pf.mark_v4(&mark(101.5), 1003, "")[0].is_partial);
        assert_eq!(pf.summary().wins, 1);
        assert!(pf.mark_v4(&mark(102.5), 1004, "").is_empty());
        assert!(!pf.mark_v4(&mark(101.4), 1005, "")[0].is_partial);
        assert_eq!(pf.summary().wins, 2);
        assert!(!pf.open_v4(&r, &book(0, 100.), 1304, ""));
        assert!(pf.open_v4(&r, &book(0, 100.), 1305, ""));
        assert_eq!(exit(1., 1., 3600, false), Some((false, "V4 süre")));
        assert_eq!(exit(-2., 1., 1, false), Some((false, "V4 stop")));
    }

    #[test]
    fn shadow_observes_rejected_size_and_closes_without_touching_paper() {
        let mut pf = PaperPortfolio::default();
        let r = row();
        let first = Book {
            bid_qty: 20.,
            ask_qty: 20.,
            ..book(1_000_001, 100.)
        };
        assert!(!pf.open_v4(&r, &first, 1000, ""));
        assert!(pf.shadow.observe(&r.symbol, &first, 1000));
        assert!(!pf.shadow.observe(&r.symbol, &first, 1000));
        assert!(pf.shadow.advance(
            &Books::from([(r.symbol.clone(), book(1_001_001, 101.5))]),
            1001
        ));
        assert_eq!(pf.shadow.summary().open, 1);
        assert_eq!(pf.shadow.summary().closed, 0);
        assert!(pf.shadow.advance(
            &Books::from([(r.symbol.clone(), book(1_002_001, 97.))]),
            1002
        ));
        assert_eq!(pf.shadow.summary().open, 0);
        assert_eq!(pf.shadow.summary().closed, 1);
        assert!(pf.shadow.summary().last_net_pct.unwrap() < 0.);
        assert_eq!(pf.cash_try, 10_000.);
        assert_eq!(pf.summary().statistics_count, 0);
        assert!(pf.closed_trades.is_empty());
    }
    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn allocation_restart(pool: sqlx::PgPool) {
        let mut p = PaperPortfolio::default();
        let mut next = p.clone();
        assert!(next.shadow.observe("BTCTRY", &book(1000, 100.), 1));
        next.alloc_pct = 33.5;
        next.entry_cfg.min_score = 43.;
        assert!(next.open_v4(&row(), &book(0, 100.), 1000, ""));
        p.commit_candidate(Some(&pool), next, &[], false)
            .await
            .unwrap();
        let mut q = PaperPortfolio::load_from_db(Some(&pool)).await;
        assert_eq!(q.shadow.summary().open, 1);
        assert_eq!(q.open_positions[0].invested_try, 3350.);
        q.reset_10k();
        assert_eq!(q.shadow.summary().open, 0);
        assert_eq!(q.alloc_pct, 33.5);
        assert_eq!(q.entry_cfg.min_score, 43.);
        assert_eq!(
            crate::live_v4::preferences(Some(&pool)).await.alloc_pct,
            50.
        );
    }
}
