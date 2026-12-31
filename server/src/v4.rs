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
/// Agresif piramit: bir islem kapandiginda acik islem bu net karin uzerindeyse
/// tum serbest bakiye ile ayni sembole ekleme yapilir (%50 / %25 dilimleri).
pub const AGGRESSIVE_PYRAMID_MIN_PCT: f64 = 1.5;

/// Piramit adayi: acik agresif pozisyonlardan net kari %1.5 ve uzeri olan
/// **en karli** olani dondurur -> (indeks, net %, ask). Tarama kullanilmaz.
pub fn pyramid_pick(
    positions: &[OpenOppPosition],
    quote: impl Fn(&str) -> Option<(f64, f64)>,
) -> Option<(usize, f64, f64)> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (idx, p) in positions.iter().enumerate() {
        if !p.is_aggressive() || p.invested_try <= 0. {
            continue;
        }
        let Some((bid, ask)) = quote(&p.symbol) else {
            continue;
        };
        if !bid.is_finite() || !ask.is_finite() || bid <= 0. || ask <= 0. {
            continue;
        }
        let net = (bid * p.qty * 0.999 / p.invested_try - 1.) * 100.;
        if !net.is_finite() || net < AGGRESSIVE_PYRAMID_MIN_PCT {
            continue;
        }
        if best.is_none_or(|b| net > b.1) {
            best = Some((idx, net, ask));
        }
    }
    best
}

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
pub fn exit(net: f64, peak: f64) -> Option<&'static str> {
    if net <= -2. {
        Some("V4 stop")
    } else if peak >= 2. && peak - net >= 0.90 {
        Some("V4 iz süren stop")
    } else {
        None
    }
}
pub fn exit_aggressive(
    net: f64,
    peak: f64,
    price: f64,
    peak_price: f64,
    age: i64,
    hold_sec: i64,
) -> Option<&'static str> {
    if net <= -2. {
        Some("V4 stop")
    } else if peak >= 1.5 && net <= 0.8 {
        // Net %1.5 kâra geçtiyse %0.8 kâr kilitlenir (break-even).
        Some("Agresif kâr kilidi")
    } else if peak >= 1.8 && peak_price > 0. && price <= peak_price * 0.99 {
        Some("Agresif iz süren")
    } else if age >= hold_sec.clamp(1, 3600) && net <= 0. {
        Some("Agresif süre sonu")
    } else {
        None
    }
}
/// Kârda olan pozisyon bu süre boyunca yatay kalırsa (2 M1 mumu) kapatılır.
pub const AGGRESSIVE_FLAT_WINDOW_SEC: i64 = 120;
/// Yataylık eşiği: 120 sn içindeki fiyat aralığı en düşük fiyatın bu yüzdesini aşmazsa sabit sayılır.
pub const AGGRESSIVE_FLAT_RANGE_PCT: f64 = 0.15;
/// Son 2 M1 mumu boyunca fiyat aşağı ya da yukarı hareket etmeyip sabit kaldı mı?
pub fn aggressive_flat(history: &std::collections::VecDeque<(i64, f64)>, now: i64) -> bool {
    let start = now - AGGRESSIVE_FLAT_WINDOW_SEC;
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut oldest = i64::MAX;
    for &(ts, px) in history.iter() {
        if ts >= start && px.is_finite() && px > 0.0 {
            lo = lo.min(px);
            hi = hi.max(px);
            oldest = oldest.min(ts);
        }
    }
    if !(lo.is_finite() && lo > 0.0) || oldest > start + 20 {
        return false;
    }
    (hi - lo) / lo * 100.0 <= AGGRESSIVE_FLAT_RANGE_PCT
}
/// Agresif geri sayımın başlangıcını günceller: fiyat açılış fiyatının
/// üstündeyken sayaç durur (başlangıç şimdiki zamana çekilir), altında
/// ilerler. Altına düşüldüğünde sayaç kaldığı yerden değil baştan başlar.
pub fn aggressive_hold_anchor(bid: f64, entry_price: f64, anchor_ts: i64, now_sec: i64) -> i64 {
    if bid.is_finite() && bid > entry_price {
        now_sec
    } else {
        anchor_ts
    }
}
#[derive(Clone)]
pub struct LastM1Burst {
    pub symbol: String,
    pub price: f64,
    /// Sinyalin görüldüğü an (UTC saniye). Kayıt bu süreden sonra düşer.
    pub ts: i64,
}

/// Son M1 PATLAMA kaydının yaşam süresi (saniye): koşul düşse bile kayıt bu
/// süre boyunca tutulur, fiyat sinyalin üstüne çıkarsa giriş öncelik kazanır.
pub const M1_BURST_RECORD_TTL_SEC: i64 = 60;
#[derive(Clone)]
pub struct Watch {
    pub row: OpportunityRow,
    pub generation: u64,
    pub real: bool,
    pub m1: bool,
    pub aggressive: bool,
    pub source: &'static str,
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
        if self.aggressive {
            // Agresif modda alici destegi (bid derinligi) ve tutar derinligi aranmaz.
            return b.ask > 0.
                && b.bid > 0.
                && b.ask >= b.bid
                && b.ask / b.bid <= 1. + c.max_spread_pct.min(0.25) / 100.;
        }
        if self.m1 {
            return b.liquid(500., c);
        }
        let edge = self.row.pred_15m_pct;
        b.liquid(500., c)
            && edge >= c.min_ml15_pct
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
fn aggressive_tradable(r: &OpportunityRow, c: &EntryGateConfig, open: &[String]) -> bool {
    r.symbol.ends_with("TRY")
        && !crate::scanner::is_banned_symbol(&r.symbol)
        && r.last_price >= 0.02
        && !open.iter().any(|s| s == &r.symbol)
        && r.spread_pct.is_some_and(|x| (0.0..=c.max_spread_pct).contains(&x))
}

fn aggressive_paper_pick<'a>(
    rows: &'a [OpportunityRow],
    ranking: &[usize],
    config: &EntryGateConfig,
    open: &[String],
    fresh: impl Fn(&OpportunityRow) -> bool,
) -> Option<&'a OpportunityRow> {
    ranking.iter().filter_map(|i| rows.get(*i)).find(|row| {
        aggressive_tradable(row, config, open)
            && row.spread_pct.is_some_and(|spread| spread <= 0.25)
            && row.ml30_score.is_none_or(|score| score >= config.aggressive_min_score)
            && fresh(row)
    })
}

/// En son M1 PATLAMA kaydindan sonra fiyat yukseldiyse o sembolu dogrudan secer.
fn aggressive_m1_first_pick<'a>(
    rows: &'a [OpportunityRow],
    last_m1: Option<&LastM1Burst>,
    config: &EntryGateConfig,
    open: &[String],
    fresh: impl Fn(&OpportunityRow) -> bool,
) -> Option<&'a OpportunityRow> {
    let last = last_m1?;
    let row = rows.iter().find(|r| r.symbol == last.symbol)?;
    if !(row.last_price.is_finite() && row.last_price > last.price && row.last_price > 0.0) {
        return None;
    }
    if !aggressive_tradable(row, config, open) {
        return None;
    }
    if !row.spread_pct.is_some_and(|spread| spread <= 0.25) {
        return None;
    }
    fresh(row).then_some(row)
}

/// Agresif Paper birlesik secimi: aday seti tum taranmis satirlardir; 30 sn
/// modeli derinlik kotasyonu olmayan satirlar icin skor uretmez, bu yuzden
/// 60 sn kar modeli (0-100) + M1 PATLAMA (pump) skoru (0-99) + varsa 30 sn
/// normalize skoru toplanir; en yuksek toplam kazanir.
fn aggressive_combined_pick<'a>(
    rows: &'a [OpportunityRow],
    scored: &[(usize, f64)],
    snapshots: &std::collections::HashMap<String, crate::scanner::TechSnapshot>,
    config: &EntryGateConfig,
    open: &[String],
    fresh: impl Fn(&OpportunityRow) -> bool,
) -> Option<&'a OpportunityRow> {
    let ml: std::collections::HashMap<usize, f64> = scored
        .iter()
        .map(|(index, raw)| (*index, 100.0 / (1.0 + (-raw).exp())))
        .collect();
    let sixty: std::collections::HashMap<usize, f64> =
        crate::opportunity_60s::scored(rows).into_iter().collect();
    let mut best: Option<(&OpportunityRow, f64)> = None;
    for (index, row) in rows.iter().enumerate() {
        // Fırsat Taraması panosu mantığı: VETO/RİSKLİ ("UZAK DUR") satırlar elenir.
        if !row.v6_allow {
            continue;
        }
        if !aggressive_tradable(row, config, open) {
            continue;
        }
        if !row.spread_pct.is_some_and(|spread| spread <= 0.25) {
            continue;
        }
        if !fresh(row) {
            continue;
        }
        if row
            .chg_1m
            .is_none_or(|v| !v.is_finite() || v < config.aggressive_m1_min_pct)
        {
            continue;
        }
        let pump = snapshots
            .get(&row.symbol)
            .and_then(crate::pump_model::predict_pump)
            .unwrap_or(0.0);
        let combined = ml.get(&index).copied().unwrap_or(0.0)
            + pump
            + sixty.get(&index).copied().unwrap_or(0.0) * 100.0;
        if combined <= 0.0 {
            continue;
        }
        if best.as_ref().is_none_or(|(_, score)| combined > *score) {
            best = Some((row, combined));
        }
    }
    best.map(|(row, _)| row)
}

fn aggressive_pick(
    rows: &[OpportunityRow],
    last_m1: Option<&LastM1Burst>,
    c: &EntryGateConfig,
    open: &[String],
) -> Option<(OpportunityRow, &'static str)> {
    // Acik sembol yeniden secilmez: dilim dolarsa siradaki firsata gecilir.
    let tradable = |r: &OpportunityRow| aggressive_tradable(r, c, open);
    if let Some(last) = last_m1 {
        if let Some(r) = rows.iter().find(|r| r.symbol == last.symbol) {
            if tradable(r) && m1_burst(r, c) && r.last_price > last.price {
                return Some((r.clone(), "M1 PATLAMA"));
            }
        }
    }
    rows.iter()
        .filter(|r| tradable(r) && r.chg_1m.is_some_and(|x| x.is_finite() && x > 0.))
        .max_by(|a, b| {
            a.chg_1m
                .unwrap_or(f64::NEG_INFINITY)
                .partial_cmp(&b.chg_1m.unwrap_or(f64::NEG_INFINITY))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|r| (r.clone(), "FIRSAT"))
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
    let last_m1 = {
        let mut slot = rt.last_m1_burst.write().await;
        // Kayıt süresi dolduysa düşür.
        if slot
            .as_ref()
            .is_some_and(|last| now.saturating_sub(last.ts) > M1_BURST_RECORD_TTL_SEC)
        {
            *slot = None;
        }
        // Yeni bir M1 PATLAMA satırı geldiyse kaydı tazele (fiyat sinyal anıdır).
        if let Some(row) = rows.iter().find(|r| m1_burst(r, &pf.entry_cfg)) {
            let same = slot.as_ref().is_some_and(|last| last.symbol == row.symbol);
            if !same {
                *slot = Some(LastM1Burst {
                    symbol: row.symbol.clone(),
                    price: row.last_price,
                    ts: now,
                });
            }
        }
        slot.clone()
    };
    let aggressive = pf.entry_cfg.aggressive;
    let open_symbols: Vec<String> = pf
        .open_positions
        .iter()
        .map(|p| p.symbol.clone())
        .collect();
    let real_pick = if aggressive && auto.enabled {
        aggressive_pick(rows, last_m1.as_ref(), &pf.entry_cfg, &open_symbols)
    } else {
        None
    };
    let snapshot_age = |row: &OpportunityRow| {
        times.get(&row.symbol)
            .or_else(|| times.get(&crate::binance_tr::to_tr_symbol(&row.symbol)))
            .map(|ts| now - ts)
    };
    let paper_pick = if aggressive && pf.enabled {
        let fresh = |row: &OpportunityRow| snapshot_age(row).is_some_and(|age| (0..=180).contains(&age));
        match aggressive_m1_first_pick(rows, last_m1.as_ref(), &pf.entry_cfg, &open_symbols, &fresh) {
            Some(row) => Some(row),
            None => {
                let scored = crate::aggressive_paper_ml::scored(rows, start);
                let snapshots_map = rt.last_all_snapshots.read().await;
                aggressive_combined_pick(rows, &scored, &snapshots_map, &pf.entry_cfg, &open_symbols, &fresh)
            }
        }
    } else {
        None
    };
    if aggressive {
        let keep = paper_pick.map(|r| r.symbol.as_str());
        watches.retain(|w| w.aggressive && keep == Some(w.row.symbol.as_str()));
    }
    let mut real_watches = Vec::new();
    for row in rows {
        let snapshot_age = snapshot_age(row);
        let paper_fresh = snapshot_age.is_some_and(|age| (0..=180).contains(&age));
        if aggressive {
            let picked = paper_pick.is_some_and(|p| p.symbol == row.symbol);
            let reason = if !pf.enabled {
                "DISABLED"
            } else if !paper_fresh {
                "STALE_SNAPSHOT"
            } else if picked {
                "AGRESIF_WATCH"
            } else {
                "AGRESIF_PASIF"
            };
            diagnostics.count(reason);
            if diagnostics.example.is_none() {
                diagnostics.example = Some((row.symbol.clone(), reason.to_owned()));
            }
            if picked && pf.enabled && paper_fresh {
                watches.push(Watch {
                    real: false,
                    m1: false,
                    aggressive: true,
                    source: crate::aggressive_paper_ml::SOURCE,
                    row: row.clone(),
                    generation: pf.generation,
                    start,
                });
            }
            if let Some((pick, source)) = &real_pick {
                if pick.symbol == row.symbol && snapshot_age.is_some_and(|age| (0..=60).contains(&age)) {
                    real_watches.push(Watch {
                        real: true,
                        m1: false,
                        aggressive: true,
                        source,
                        row: row.clone(),
                        generation: auto.generation,
                        start,
                    });
                }
            }
            continue;
        }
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
                    aggressive: false,
                    source: "",
                    row: row.clone(),
                    generation: pf.generation,
                    start,
                });
            }
            if m1_paper {
                watches.push(Watch {
                    real: false,
                    m1: true,
                    aggressive: false,
                    source: "",
                    row: row.clone(),
                    generation: pf.generation,
                    start,
                });
            }
        }
        if auto.enabled && snapshot_age.is_some_and(|age| (0..=60).contains(&age)) {
            if eligible(row, &pf.entry_cfg, real_panic) {
                real_watches.push(Watch {
                    real: true,
                    m1: false,
                    aggressive: false,
                    source: "",
                    row: row.clone(),
                    generation: auto.generation,
                    start,
                });
            }
            if m1_burst(row, &pf.entry_cfg) {
                real_watches.push(Watch {
                    real: true,
                    m1: true,
                    aggressive: false,
                    source: "",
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
    fn mark_v4(
        &mut self,
        books: &Books,
        now: i64,
        wall: &str,
        flat: &std::collections::HashSet<String>,
    ) -> Vec<ClosedOppTrade> {
        let mut closed = vec![];
        for i in (0..self.open_positions.len()).rev() {
            let p = &mut self.open_positions[i];
            if !crate::paper::is_v4_managed(&p.entry_reason) {
                continue;
            }
            // Çıkış fiyatı teklif edilen alış fiyatıdır; kâr kilidi ve trailing için
            // kademe miktarının pozisyonun tamamını karşılaması beklenmez.
            let Some(b) = books.get(&p.symbol) else {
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
            let peak_net = net(p.peak_price);
            // Fiyat açılış fiyatının üstündeyken geri sayım durur; altına
            // düşünce baştan başlar.
            p.hold_ts = Some(aggressive_hold_anchor(
                b.bid,
                p.entry_price,
                p.hold_anchor_ts(),
                now,
            ));
            let reason_opt = if p.entry_reason.starts_with("AGRESİF") {
                exit_aggressive(
                    pnl,
                    peak_net,
                    b.bid,
                    p.peak_price,
                    now - p.hold_anchor_ts(),
                    self.entry_cfg.aggressive_hold_sec,
                )
                // Kârda olan pozisyon 2 M1 mumu boyunca yatay kaldıysa kapatılır.
                .or_else(|| (pnl > 0.0 && flat.contains(&p.symbol)).then_some("Agresif yatay 2 M1"))
            } else {
                exit(pnl, peak_net)
            };
            let Some(reason) = reason_opt else {
                continue;
            };
            let reason = match reason {
                "V4 stop" => "V4 net stop",
                "V4 iz süren stop" => "V4 iz süren çıkış",
                _ => reason,
            };
            let trade = self.close_position_idx(i, now, wall, reason, 0., 0.);
            if let Some(t) = trade {
                closed.push(t);
            }
        }
        closed
    }
    /// Agresif modda acik tutulacak islem sayisi; degilse normal sinir.
    fn open_limit(&self) -> usize {
        if self.entry_cfg.aggressive {
            crate::paper::aggressive_slots(self.entry_cfg.aggressive_alloc_pct)
        } else {
            crate::paper::MAX_OPEN_POSITIONS
        }
    }

    /// Siradaki agresif dilim icin kalan bekleme (sn).
    fn aggressive_stagger_left(&self, now: i64) -> i64 {
        let stagger = crate::paper::aggressive_stagger_sec(self.entry_cfg.aggressive_alloc_pct);
        if stagger <= 0 {
            return 0;
        }
        self.open_positions
            .iter()
            .filter(|p| p.is_aggressive())
            .map(|p| p.entry_ts)
            .max()
            .map(|ts| (stagger - (now - ts)).max(0))
            .unwrap_or(0)
    }

    fn entry_block(&self, symbol: &str, now: i64) -> Option<&'static str> {
        if !self.enabled || self.load_failed {
            Some("DISABLED")
        } else if crate::scanner::is_banned_symbol(symbol) {
            Some("BANNED_SYMBOL")
        } else if self.open_positions.len() >= self.open_limit() {
            Some("OPEN_LIMIT")
        } else if self.open_positions.iter().any(|p| p.symbol == symbol) {
            Some("OPEN_POSITION")
        } else if self.entry_cfg.aggressive && self.aggressive_stagger_left(now) > 0 {
            Some("AGRESIF_STAGGER")
        } else if (if self.entry_cfg.aggressive {
            crate::paper::aggressive_stake_try(
                self.cash_try,
                self.entry_cfg.aggressive_alloc_pct,
                self.open_positions.iter().filter(|p| p.is_aggressive()).count(),
            )
        } else {
            allocation(self.cash_try, self.alloc_pct)
        }) < 250.
        {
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
        amount: f64,
        size_reason: String,
    ) -> bool {
        // Agresif modda alici destegi (bid derinligi) aranmaz; sadece spread siniri.
        let liquid = if self.entry_cfg.aggressive {
            b.ask > 0.
                && b.bid > 0.
                && b.ask >= b.bid
                && b.ask / b.bid <= 1. + self.entry_cfg.max_spread_pct.min(0.25) / 100.
        } else {
            b.liquid(amount, &self.entry_cfg)
        };
        if self.entry_block(&row.symbol, now).is_some() || !liquid {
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
            size_reason,
            last_exit_score: 0.,
            last_exit_label: format!(
                "V4 net {:+.2}%",
                (b.bid / b.ask * (1. - crate::paper::COMMISSION_RATE).powi(2) - 1.) * 100.
            ),
            hold_ts: None,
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
        let amount = allocation(self.cash_try, self.alloc_pct);
        let size = format!("Serbest TRY %{}", self.alloc_pct);
        self.open_pos(row, b, now, wall, entry_reason, amount, size)
    }

    fn open_m1(&mut self, row: &OpportunityRow, b: &Book, now: i64, wall: &str) -> bool {
        let entry_reason = format!(
            "M1 PATLAMA · 1dk {:+.2}% · ML15 {:+.2}%",
            row.chg_1m.unwrap_or(0.),
            row.pred_15m_pct
        );
        let amount = allocation(self.cash_try, self.alloc_pct);
        let size = format!("Serbest TRY %{}", self.alloc_pct);
        self.open_pos(row, b, now, wall, entry_reason, amount, size)
    }

    /// %50/%25 dilimlerde bir islem kapandiktan sonra: acik islemlerden net %1.5+
    /// karli olan varsa tarama beklemeden tum serbest bakiyeyle ayni sembole ekleme.
    fn pyramid(&mut self, books: &Books, now: i64, wall: &str) -> bool {
        if !self.entry_cfg.aggressive || !self.enabled {
            return false;
        }
        let pct = crate::paper::aggressive_pct(self.entry_cfg.aggressive_alloc_pct);
        if crate::paper::aggressive_slots(pct) < 2 {
            return false;
        }
        let amount = self.cash_try;
        if !amount.is_finite() || amount < 250. {
            return false;
        }
        if self.open_positions.len() >= crate::paper::MAX_OPEN_POSITIONS {
            return false;
        }
        let best = pyramid_pick(&self.open_positions, |sym| {
            books.get(sym).map(|b| (b.bid, b.ask))
        });
        let Some((idx, net, ask)) = best else {
            return false;
        };
        let fee = amount * crate::paper::COMMISSION_RATE;
        let qty = (amount - fee) / ask;
        if qty <= 0. || !qty.is_finite() {
            return false;
        }
        // Yeni pozisyon acilmaz: ilave alim mevcut pozisyonla birlesir, alis fiyati
        // miktar agirlikli ortalama ile yeniden hesaplanir.
        self.cash_try -= amount;
        let p = &mut self.open_positions[idx];
        let total_qty = p.qty + qty;
        p.entry_price = if total_qty > 0. {
            (p.entry_price * p.qty + ask * qty) / total_qty
        } else {
            ask
        };
        p.live_price = ask;
        p.qty = total_qty;
        p.invested_try += amount;
        p.entry_fee_try += fee;
        p.peak_price = p.peak_price.max(ask);
        // Yeni alim icin 60 sn geri sayim bastan baslar.
        p.hold_ts = Some(now);
        p.size_reason = "Agresif piramit · tüm serbest bakiye · agirlikli ortalama".to_string();
        p.last_exit_label = format!("V4 net {net:+.2}%");
        true
    }

    fn open_aggressive(
        &mut self,
        row: &OpportunityRow,
        b: &Book,
        now: i64,
        wall: &str,
        source: &str,
    ) -> bool {
        let entry_reason = format!(
            "AGRESİF {} · 1dk {:+.2}%",
            source,
            row.chg_1m.unwrap_or(0.)
        );
        let pct = crate::paper::aggressive_pct(self.entry_cfg.aggressive_alloc_pct);
        let open_aggressive = self
            .open_positions
            .iter()
            .filter(|p| p.is_aggressive())
            .count();
        let amount = crate::paper::aggressive_stake_try(self.cash_try, pct, open_aggressive)
            .min(self.cash_try);
        let size = format!(
            "Agresif mod · %{pct:.0} dilim · {} islem hedefi",
            crate::paper::aggressive_slots(pct)
        );
        self.open_pos(row, b, now, wall, entry_reason, amount, size)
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
    tokio::spawn(crate::aggressive_depth::run(rt.clone()));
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
        let mut trigger_scan = false;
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
            let flat: std::collections::HashSet<String> = {
                let mh = rt.mom_hist.read().await;
                next.open_positions
                    .iter()
                    .filter(|p| p.entry_reason.starts_with("AGRESİF"))
                    .filter(|p| {
                        mh.get(&p.symbol)
                            .or_else(|| mh.get(&p.symbol.replace('_', "")))
                            .is_some_and(|q| aggressive_flat(q, now.timestamp()))
                    })
                    .map(|p| p.symbol.clone())
                    .collect()
            };
            let closed = next.mark_v4(&books, now.timestamp(), &wall, &flat);
            // Bir islem kapandiysa: %50/%25 dilimlerde karli acik isleme piramit.
            if !closed.is_empty() {
                changed |= next.pyramid(&books, now.timestamp(), &wall);
            }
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
                let (enabled, g) = if w.real {
                    (auto.enabled, auto.generation)
                } else {
                    (next.enabled, next.generation)
                };
                let c = &next.entry_cfg;
                if !enabled || g != w.generation || !w.valid(now.timestamp_millis()) {
                    return false;
                }
                // Agresif modda derinlik kotasyonu beklenmez: tarama fiyatindan
                // hemen giris yapilir, kotasyon varsa ondan alinir.
                let quote = books.get(&w.row.symbol).copied().or_else(|| {
                    if !w.aggressive || w.real {
                        return None;
                    }
                    let px = w.row.last_price;
                    (px.is_finite() && px > 0.0).then(|| {
                        let spread = w.row.spread_pct.unwrap_or(0.12).clamp(0.0, 1.0);
                        Book {
                            ts: now.timestamp_millis(),
                            bid: px,
                            ask: px * (1.0 + (spread * 0.5) / 100.0),
                            bid_qty: f64::INFINITY,
                            ask_qty: f64::INFINITY,
                        }
                    })
                });
                let Some(b) = quote else {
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
                if !w.m1 && !w.aggressive {
                    changed |= next.shadow.observe(&w.row.symbol, &b, now.timestamp());
                }
                let opened = if w.aggressive {
                    next.open_aggressive(&w.row, &b, now.timestamp(), &wall, w.source)
                } else if w.m1 {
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
            // Agresif %50/%25: bir işlem açıldıkça slotlar dolana kadar tarama
            // tetiklenir; hepsi dolduktan sonra her kapanış yeni tarama açar.
            if next.entry_cfg.aggressive {
                let slots = crate::paper::aggressive_slots(next.entry_cfg.aggressive_alloc_pct);
                trigger_scan =
                    !closed.is_empty() || (slots > 1 && next.open_positions.len() < slots);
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
        if trigger_scan {
            rt.desk.state.write().await.trigger_now();
            rt.desk.wake.notify_one();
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

    #[test]
    fn aggressive_paper_uses_model_top_pick_without_changing_real_pick() {
        let rows: Vec<_> = [
            ("AAATRY", -0.35, -0.75, -0.8, 0.6, 0.15, 80.0),
            ("BBBTRY", 0.7, 0.2, 0.1, 0.12, 0.45, 60.0),
            ("CCCTRY", 0.1, 0.35, 0.7, 0.35, 0.2, 55.0),
        ].into_iter().map(|(symbol, m1, m3, m5, up, down, score)| {
            let mut r = row();
            r.symbol = symbol.into();
            r.last_price = 1.0;
            r.spread_pct = Some(0.12);
            r.chg_1m = Some(m1);
            r.chg_3m = Some(m3);
            r.chg_5m = Some(m5);
            r.quote_vol_try = 1_000_000.0;
            r.pred_15m_up = up;
            r.pred_15m_dn = down;
            r.final_score = score;
            r
        }).collect();
        let cfg = EntryGateConfig::v4();
        let book = [0.1001001, 2.0, 0.0500751, 0.66638866, 0.39917943, 7.60070244, 0.59991994, 3.33500083,
            1.00060036, 0.0666762, -2.00440729, -0.17750701, 0.32688878];
        let ranking = crate::aggressive_paper_ml::rank_with_quotes(&rows, &[Some(book); 3]);
        assert_eq!(aggressive_paper_pick(&rows, &ranking, &cfg, &[], |_| true).unwrap().symbol, "AAATRY");
        assert_eq!(aggressive_pick(&rows, None, &cfg, &[]).unwrap().0.symbol, "BBBTRY");
        assert_eq!(aggressive_paper_pick(&rows, &ranking, &cfg, &["AAATRY".into()], |_| true).unwrap().symbol, "CCCTRY");
        assert!(aggressive_paper_pick(&rows, &ranking, &cfg, &[], |_| false).is_none());
        let missing = crate::aggressive_paper_ml::rank_with_quotes(&rows, &[None; 3]);
        assert!(aggressive_paper_pick(&rows, &missing, &cfg, &[], |_| true).is_none());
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
    fn aggressive_flat_detects_sideways_two_m1() {
        let now = 1_700_000_000_i64;
        let flat: std::collections::VecDeque<(i64, f64)> = (0..25)
            .map(|i| (now - 120 + i * 5, 100.0 + i as f64 * 0.002))
            .collect();
        assert!(aggressive_flat(&flat, now));
        let rising: std::collections::VecDeque<(i64, f64)> = (0..25)
            .map(|i| (now - 120 + i * 5, 100.0 + i as f64 * 0.05))
            .collect();
        assert!(!aggressive_flat(&rising, now));
        let short: std::collections::VecDeque<(i64, f64)> =
            (0..5).map(|i| (now - 20 + i * 5, 100.0)).collect();
        assert!(!aggressive_flat(&short, now));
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
                aggressive: false,
                source: "",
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
            aggressive: false,
            source: "",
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
    fn aggressive_slots_stagger_and_stake() {
        // %100 -> 1 islem / bekleme yok, %50 -> 2 islem / 10 sn, %25 -> 4 islem / 5 sn.
        assert_eq!(crate::paper::aggressive_slots(100.), 1);
        assert_eq!(crate::paper::aggressive_slots(50.), 2);
        assert_eq!(crate::paper::aggressive_slots(25.), 4);
        assert_eq!(crate::paper::aggressive_stagger_sec(100.), 0);
        assert_eq!(crate::paper::aggressive_stagger_sec(50.), 10);
        assert_eq!(crate::paper::aggressive_stagger_sec(25.), 5);
        assert_eq!(crate::paper::aggressive_stake_try(10_000., 100., 0), 10_000.);
        assert_eq!(crate::paper::aggressive_stake_try(10_000., 50., 0), 5_000.);
        assert_eq!(crate::paper::aggressive_stake_try(5_000., 50., 1), 5_000.);
        assert_eq!(crate::paper::aggressive_stake_try(10_000., 25., 0), 2_500.);
        assert_eq!(crate::paper::aggressive_stake_try(7_500., 25., 1), 2_500.);
        // %50: ilk islem acildiktan sonra 10 sn yeni dilim acilmaz.
        let mut c = EntryGateConfig::v4();
        c.aggressive = true;
        c.aggressive_alloc_pct = 50.;
        let mut pf = PaperPortfolio::default();
        pf.entry_cfg = c;
        let mut r = row();
        assert!(pf.open_aggressive(&r, &book(0, 100.), 1_000, "", "FIRSAT"));
        assert_eq!(pf.open_positions[0].invested_try, 5_000.);
        assert_eq!(pf.entry_block("OTHERTRY", 1_005), Some("AGRESIF_STAGGER"));
        r.symbol = "OTHER_TRY".into();
        assert_eq!(pf.entry_block("OTHER_TRY", 1_005), Some("AGRESIF_STAGGER"));
        // 10 sn sonra ikinci dilim acilabilir ve yine %50 alir.
        assert_eq!(pf.entry_block("OTHER_TRY", 1_010), None);
        assert!(pf.open_positions[0].is_aggressive());
        // Ikinci dilim sonrasi ucuncu islem dilim sinirina takilir.
        r.symbol = "OTHER_TRY".into();
        assert!(pf.open_aggressive(&r, &book(0, 100.), 1_010, "", "FIRSAT"));
        assert_eq!(pf.open_positions.len(), 2);
        assert_eq!(pf.open_positions[1].invested_try, 5_000.);
        assert_eq!(pf.entry_block("THIRDTRY", 1_100), Some("OPEN_LIMIT"));
    }

    #[test]
    fn pyramid_picks_most_profitable_above_1_5() {
        let mut c = EntryGateConfig::v4();
        c.aggressive = true;
        c.aggressive_alloc_pct = 50.;
        let mut pf = PaperPortfolio::default();
        pf.entry_cfg = c;
        pf.alloc_pct = 50.;
        let mut a = row();
        a.symbol = "AAATRY".into();
        let mut b = row();
        b.symbol = "BBTTRY".into();
        // %50 dilim: 5.000 TL ile iki pozisyon.
        assert!(pf.open_aggressive(&a, &book(0, 100.), 1_000, "", "FIRSAT"));
        assert!(pf.open_aggressive(&b, &book(0, 100.), 1_010, "", "FIRSAT"));
        assert_eq!(pf.open_positions.len(), 2);
        pf.cash_try = 500.; // kapanan islemden gelen serbest bakiye
        // AAATRY +%2, BBTTRY +%0.5 -> yalnizca AAA piramit adayi.
        let books: Books = Books::from([
            ("AAATRY".to_string(), book(1_020, 102.)),
            ("BBTTRY".to_string(), Book { bid: 100.4, ..book(1_020, 100.4) }),
        ]);
        let (idx, net, ask) = pyramid_pick(&pf.open_positions, |s| books.get(s).map(|b| (b.bid, b.ask))).unwrap();
        assert_eq!(idx, 0);
        assert!(net >= AGGRESSIVE_PYRAMID_MIN_PCT);
        assert_eq!(ask, 102.);
        // Piramit: tum serbest bakiye ayni sembole eklenir ve tek pozisyonda birlesir.
        pf.cash_try = 5_000.;
        let before_qty = pf.open_positions[0].qty;
        let before_invested = pf.open_positions[0].invested_try;
        let before_price = pf.open_positions[0].entry_price;
        assert!(pf.pyramid(&books, 1_020, ""));
        assert_eq!(pf.open_positions.len(), 2, "ikinci alim yeni pozisyon acmaz");
        let merged = &pf.open_positions[0];
        assert_eq!(merged.symbol, "AAATRY");
        assert!((merged.invested_try - (before_invested + 5_000.)).abs() < 1e-6);
        let added_qty = merged.qty - before_qty;
        assert!(added_qty > 0.);
        // Alis fiyati miktar agirlikli ortalama.
        let expected = (before_price * before_qty + 102. * added_qty) / (before_qty + added_qty);
        assert!((merged.entry_price - expected).abs() < 1e-6);
        assert!(merged.entry_price > before_price && merged.entry_price < 102.);
        assert_eq!(merged.hold_ts, Some(1_020));
        assert!(pf.cash_try < 1.);
        // %100 dilimde (tek islem) piramit yok.
        let mut pf2 = PaperPortfolio::default();
        pf2.entry_cfg = paper_cfg(100.);
        pf2.alloc_pct = 50.;
        assert!(pf2.open_aggressive(&a, &book(0, 100.), 1_000, "", "FIRSAT"));
        pf2.cash_try = 5_000.;
        assert!(!pf2.pyramid(&books, 1_020, ""));
        // %1.5'in altindaki acik islem piramit tetiklemez.
        let mut pf3 = PaperPortfolio::default();
        pf3.entry_cfg = paper_cfg(50.);
        pf3.alloc_pct = 50.;
        assert!(pf3.open_aggressive(&b, &book(0, 100.), 1_000, "", "FIRSAT"));
        pf3.cash_try = 5_000.;
        let flat: Books = Books::from([("BBTTRY".to_string(), book(1_020, 100.5))]);
        assert!(!pf3.pyramid(&flat, 1_020, ""));
    }

    fn paper_cfg(pct: f64) -> EntryGateConfig {
        let mut c = EntryGateConfig::v4();
        c.aggressive = true;
        c.aggressive_alloc_pct = pct;
        c
    }

    #[test]
    fn aggressive_trigger_skips_buyer_support() {
        let mut c = EntryGateConfig::v4();
        c.aggressive = true;
        let w = Watch {
            row: row(),
            generation: 0,
            real: false,
            m1: false,
            aggressive: true,
            source: "FIRSAT",
            start: 1000,
        };
        // Alis ve satis derinligi 1 adet: normal modda bekler, agresif modda tetiklenir.
        let thin = Book {
            ts: 1001,
            bid: 100.,
            ask: 100.01,
            bid_qty: 1.,
            ask_qty: 1.,
        };
        assert!(w.trigger(thin, &c));
        let mut normal = Watch {
            aggressive: false,
            ..w
        };
        c.aggressive = false;
        assert!(!normal.trigger(thin, &c));
        // Spread siniri hala gecerli.
        let mut wide = thin;
        wide.ask = 130.;
        c.aggressive = true;
        assert!(!normal.trigger(wide, &c));
        normal.aggressive = true;
        assert!(!normal.trigger(wide, &c));
    }

    #[test]
    fn aggressive_mode_picks_m1_or_fastest_and_uses_full_cash() {
        let mut c = EntryGateConfig::v4();
        c.aggressive = true;
        let mut rising = row();
        rising.symbol = "BANTTRY".into();
        rising.chg_1m = Some(3.0);
        rising.last_price = 5.0;
        let mut fastest = row();
        fastest.symbol = "FASTTRY".into();
        fastest.chg_1m = Some(1.2);
        fastest.last_price = 2.0;
        let rows = vec![rising.clone(), fastest.clone()];
        let last = LastM1Burst {
            symbol: "BANTTRY".into(),
            price: 4.8,
            ts: 0,
        };
        let (pick, source) = aggressive_pick(&rows, Some(&last), &c, &[]).unwrap();
        assert_eq!(pick.symbol, "BANTTRY");
        assert_eq!(source, "M1 PATLAMA");
        let mut faded = rows.clone();
        faded[0].chg_1m = Some(0.3);
        let (pick, source) = aggressive_pick(&faded, Some(&last), &c, &[]).unwrap();
        assert_eq!(pick.symbol, "FASTTRY");
        assert_eq!(source, "FIRSAT");
        let mut pf = PaperPortfolio::default();
        pf.entry_cfg = c;
        pf.alloc_pct = 50.;
        assert!(pf.open_aggressive(&fastest, &book(0, 100.), 1000, "", "FIRSAT"));
        assert_eq!(pf.open_positions[0].invested_try, 10_000.);
        assert!(pf.open_positions[0]
            .entry_reason
            .starts_with("AGRESİF FIRSAT"));
        assert!(pf.cash_try < 1.);
    }
    #[test]
    fn aggressive_hold_seconds_are_configurable() {
        // Ayarlardan secilebilen sureler: 15 / 30 / 45 / 60 / 90 / 120.
        assert_eq!(crate::paper::AGGRESSIVE_HOLD_OPTIONS, [15, 30, 45, 60, 90, 120]);
        assert_eq!(crate::paper::aggressive_hold_sec(33), 30);
        assert_eq!(crate::paper::aggressive_hold_sec(200), 120);
        let mut c = EntryGateConfig::v4();
        assert_eq!(c.aggressive_hold_sec, 60);
        c.aggressive_hold_sec = 15;
        assert_eq!(c.sanitized().aggressive_hold_sec, 15);
        c.aggressive_hold_sec = 7;
        assert_eq!(c.sanitized().aggressive_hold_sec, 15);
        // 15 sn secilirse cikis 15. saniyede gelir; 120 sn secilirse 60'ta gelmez.
        assert_eq!(exit_aggressive(0.0, 0.0, 100., 101., 14, 15), None);
        assert_eq!(
            exit_aggressive(0.0, 0.0, 100., 101., 15, 15),
            Some("Agresif süre sonu")
        );
        assert_eq!(exit_aggressive(0.0, 0.0, 100., 101., 60, 120), None);
        assert_eq!(
            exit_aggressive(0.0, 0.0, 100., 101., 120, 120),
            Some("Agresif süre sonu")
        );
    }

    #[test]
    fn aggressive_exit_rules() {
        // Net %1.5'e ulasinca %0.8 kar kilitlenir (break-even).
        assert_eq!(exit_aggressive(0.8, 1.5, 100., 101., 10, 60), Some("Agresif kâr kilidi"));
        assert_eq!(exit_aggressive(0.85, 1.5, 100., 101., 10, 60), None);
        assert_eq!(exit_aggressive(1.6, 1.6, 100., 101., 10, 60), None);
        assert_eq!(exit_aggressive(0.5, 2.0, 100., 101., 10, 60), Some("Agresif kâr kilidi"));
        assert_eq!(exit_aggressive(0.5, 0.8, 100., 101., 59, 60), None);
        assert_eq!(exit_aggressive(0.5, 0.8, 100., 101., 60, 60), None);
        assert_eq!(
            exit_aggressive(-0.4, 0.8, 100., 101., 60, 60),
            Some("Agresif süre sonu")
        );
        assert_eq!(exit_aggressive(2.0, 2.0, 99.5, 100., 200, 60), None);
        assert_eq!(
            exit_aggressive(1.9, 1.9, 99., 100., 200, 60),
            Some("Agresif iz süren")
        );
        assert_eq!(exit_aggressive(-2.1, 1.9, 99., 100., 200, 60), Some("V4 stop"));
    }
    #[test]
    fn aggressive_countdown_pauses_above_entry_and_restarts_below() {
        let entry = 1_700_000_000_i64;
        // Açılışın altında: sayaç ilerler.
        assert_eq!(aggressive_hold_anchor(99.0, 100.0, entry, entry + 30), entry);
        // Açılışın üstünde: başlangıç şimdiki zamana çekilir, sayaç durur.
        assert_eq!(
            aggressive_hold_anchor(101.0, 100.0, entry, entry + 30),
            entry + 30
        );
        // Yeniden altına düşünce: başlangıç son durduğu an olur.
        assert_eq!(
            aggressive_hold_anchor(99.0, 100.0, entry + 30, entry + 45),
            entry + 30
        );
        // Tam açılış fiyatı (yukarı sayılmaz): sayaç ilerlemeye devam eder.
        assert_eq!(aggressive_hold_anchor(100.0, 100.0, entry, entry + 30), entry);
    }
    #[test]
    fn sizing_profit_and_exit() {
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
        assert!(pf.mark_v4(&Books::new(), 1002, "", &Default::default()).is_empty());
        assert_eq!(
            pf.open_positions[1].last_exit_label,
            "Satış kotasyonu bekleniyor"
        );
        assert!(pf.mark_v4(&mark(101.), 1002, "", &Default::default()).is_empty());
        assert!(pf.open_positions[1].last_exit_label.starts_with("V4 net +"));
        assert!(pf.mark_v4(&mark(101.5), 1003, "", &Default::default()).is_empty());
        assert!(pf.mark_v4(&mark(102.5), 1004, "", &Default::default()).is_empty());
        assert_eq!(
            pf.mark_v4(&mark(101.4), 1005, "", &Default::default())[0].exit_reason,
            "V4 iz süren çıkış"
        );
        assert_eq!(pf.summary().wins, 1);
        assert_eq!(exit(1., 1.), None);
        assert_eq!(exit(-2., 1.), Some("V4 stop"));
        assert_eq!(exit(0.5, 2.1), Some("V4 iz süren stop"));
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
