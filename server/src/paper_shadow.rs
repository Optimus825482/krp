//! Independent, fee-adjusted outcomes for executable V4 candidates.
use crate::paper::COMMISSION_RATE;
use crate::v4::{self, Book, Books};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

const STAKE_TRY: f64 = 1_000.;
const MAX_PROBES: usize = 32;
const MAX_LABELS: usize = 2_000;
const MAX_PROBE_AGE_SEC: i64 = 86_400;
const COOLDOWN_SEC: i64 = 300;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShadowSummary {
    pub open: usize,
    pub closed: usize,
    pub censored: u64,
    pub last_net_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Probe {
    symbol: String,
    started_sec: i64,
    observed_ms: i64,
    qty: f64,
    cost: f64,
    peak_bid: f64,
    realized: f64,
    partial: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ShadowBook {
    probes: Vec<Probe>,
    labels: VecDeque<f64>,
    last_event: HashMap<String, i64>,
    censored: u64,
}

impl ShadowBook {
    pub(crate) fn summary(&self) -> ShadowSummary {
        ShadowSummary {
            open: self.probes.len(),
            closed: self.labels.len(),
            censored: self.censored,
            last_net_pct: self.labels.back().copied(),
        }
    }

    pub(crate) fn symbols(&self) -> impl Iterator<Item = &str> {
        self.probes.iter().map(|probe| probe.symbol.as_str())
    }

    pub(crate) fn observe(&mut self, symbol: &str, book: &Book, now: i64) -> bool {
        if self.probes.len() >= MAX_PROBES
            || self
                .last_event
                .get(symbol)
                .is_some_and(|ts| now.saturating_sub(*ts) < COOLDOWN_SEC)
            || self.probes.iter().any(|probe| probe.symbol == symbol)
            || (book.ask * book.ask_qty).min(book.bid * book.bid_qty) < STAKE_TRY
        {
            return false;
        }
        self.last_event
            .retain(|_, ts| now.saturating_sub(*ts) < MAX_PROBE_AGE_SEC);
        self.last_event.insert(symbol.to_owned(), now);
        self.probes.push(Probe {
            symbol: symbol.to_owned(),
            started_sec: now,
            observed_ms: book.ts,
            qty: STAKE_TRY * (1. - COMMISSION_RATE) / book.ask,
            cost: STAKE_TRY,
            peak_bid: book.bid,
            realized: 0.,
            partial: false,
        });
        true
    }

    pub(crate) fn advance(&mut self, books: &Books, now: i64) -> bool {
        let mut changed = false;
        self.probes.retain_mut(|probe| {
            let age = now.saturating_sub(probe.started_sec);
            if age > MAX_PROBE_AGE_SEC {
                self.censored = self.censored.saturating_add(1);
                changed = true;
                return false;
            }
            let Some(book) = books
                .get(&probe.symbol)
                .filter(|b| b.ts > probe.observed_ms && b.bid_qty >= probe.qty)
            else {
                return true;
            };
            probe.observed_ms = book.ts;
            if book.bid > probe.peak_bid {
                probe.peak_bid = book.bid;
                changed = true;
            }
            let proceeds = |bid| probe.qty * bid * (1. - COMMISSION_RATE);
            let leg_pnl = proceeds(book.bid) - probe.cost;
            let net = 100. * leg_pnl / probe.cost;
            let peak = 100. * (proceeds(probe.peak_bid) / probe.cost - 1.);
            if let Some((half, _)) = v4::exit(net, peak, age, probe.partial) {
                changed = true;
                if half {
                    probe.realized += leg_pnl / 2.;
                    probe.qty /= 2.;
                    probe.cost /= 2.;
                    probe.partial = true;
                } else {
                    self.labels
                        .push_back(100. * (probe.realized + leg_pnl) / STAKE_TRY);
                    if self.labels.len() > MAX_LABELS {
                        self.labels.pop_front();
                    }
                    return false;
                }
            }
            true
        });
        changed
    }
}
