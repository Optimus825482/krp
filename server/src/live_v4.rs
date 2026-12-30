//! Durable, account-scoped V4 positions. Never retry an ambiguous submission.
use crate::{
    binance_tr as tr,
    market::{AppRuntime, RealAutoState},
    paper::EntryGateConfig,
    v4::{self, Book, Watch},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{types::Json, PgPool};
use std::collections::HashMap;

pub async fn preferences(pool: Option<&PgPool>) -> RealAutoState {
    let mut a = RealAutoState::default();
    if let Some(p) = pool {
        match sqlx::query_as::<_, (f64, Json<EntryGateConfig>)>(
            "SELECT alloc_pct,entry_cfg FROM v4_preferences WHERE id=1",
        )
        .fetch_optional(p)
        .await
        {
            Ok(Some((pct, c))) => {
                a.alloc_pct = pct;
                a.entry_cfg = c.sanitized();
            }
            Err(e) => tracing::error!("V4 ayarları okunamadı {e}"),
            _ => {}
        }
    }
    a
}
pub async fn save_preferences(rt: &AppRuntime, a: &RealAutoState) -> Result<(), String> {
    let pool = rt.pool.as_ref().ok_or("V4 için veritabanı gerekli.")?;
    sqlx::query("INSERT INTO v4_preferences VALUES(1,$1,$2) ON CONFLICT(id) DO UPDATE SET alloc_pct=$1,entry_cfg=$2")
 .bind(a.alloc_pct).bind(Json(&a.entry_cfg)).execute(pool).await.map_err(|_|"V4 ayarları kaydedilemedi.")?;
    Ok(())
}
#[derive(Clone, Serialize, Deserialize)]
struct Intent {
    id: String,
    sell: bool,
    amount: f64,
    half: bool,
}
#[derive(Default, Serialize, Deserialize)]
struct Position {
    #[serde(skip)]
    version: i64,
    pending: Option<Intent>,
    opened: i64,
    qty: f64,
    cost: f64,
    sold: f64,
    realized: f64,
    day: i64,
    daily: f64,
    #[serde(skip)]
    mark: Option<(i64, f64)>,
    peak: f64,
    partial: bool,
    until: i64,
    #[serde(default)]
    aggressive: bool,
    #[serde(default)]
    peak_price: f64,
}
fn tr_day(ms: i64) -> i64 {
    (ms + 10_800_000).div_euclid(86_400_000)
}

fn risk_ok(equity: f64, pnl: f64) -> bool {
    let base = equity - pnl;
    equity.is_finite() && pnl.is_finite() && base > 0. && pnl > -0.04 * base
}

impl Position {
    async fn save(&mut self, pool: &PgPool, tag: &str, s: &str) -> Result<(), String> {
        let result = if self.version == 0 {
            sqlx::query("INSERT INTO v4_positions VALUES($1,$2,1,$3) ON CONFLICT DO NOTHING")
                .bind(tag)
                .bind(s)
                .bind(Json(&*self))
                .execute(pool)
                .await
        } else {
            sqlx::query("UPDATE v4_positions SET position=$3,version=version+1 WHERE account_tag=$1 AND symbol=$2 AND version=$4")
 .bind(tag).bind(s).bind(Json(&*self)).bind(self.version).execute(pool).await
        };
        if !result.is_ok_and(|x| x.rows_affected() == 1) {
            return Err(format!("{s} V4 kayıt çakışması veya bağlantı hatası."));
        }
        self.version += 1;
        Ok(())
    }
    fn apply(&mut self, s: &str, o: &serde_json::Value, now: i64) -> Result<(), String> {
        let i = self.pending.as_ref().ok_or("Bekleyen emir yok")?;
        let err = format!("{s} V4 emir sonucu doğrulanamadı. Yeni alımlar bekletiliyor.");
        if o["clientId"].as_str() != Some(&i.id)
            || o["symbol"].as_str().map(tr::to_tr_symbol) != Some(tr::to_tr_symbol(s))
            || tr::integer(&o["side"]) != Some(i.sell as i64)
            || !matches!(tr::integer(&o["status"]), Some(2 | 3 | 5 | 6))
        {
            return Err(err);
        }
        let qty = tr::number(&o["executedQty"]).ok_or(&err)?;
        let quote = tr::number(&o["cummulativeQuoteQty"])
            .or_else(|| tr::number(&o["cumulativeQuoteQty"]))
            .ok_or(&err)?;
        if qty < 0.
            || quote < 0.
            || (qty == 0.) != (quote == 0.)
            || qty == 0. && tr::integer(&o["status"]) == Some(2)
            || if i.sell {
                qty > i.amount || qty > self.qty
            } else {
                quote > i.amount + 0.000001
            }
        {
            return Err(err);
        }
        if qty > 0. {
            if i.sell {
                let basis = self.cost * qty / self.qty;
                let pnl = quote * 0.9985 - basis;
                let day = tr_day(
                    tr::integer(&o["updateTime"])
                        .filter(|t| *t > 0)
                        .unwrap_or(now),
                );
                if self.day != day {
                    self.day = day;
                    self.daily = 0.;
                }
                self.daily += pnl;
                self.realized += pnl;
                self.qty -= qty;
                self.cost -= basis;
                self.sold += qty;
                self.partial |= i.half;
                if self.qty * quote / qty < 15. {
                    self.qty = 0.;
                    self.until = now + if self.realized < 0. { 600000 } else { 300000 };
                }
            } else {
                self.qty = qty;
                self.cost = quote * 1.0015;
                self.peak = -100.;
            }
        }
        self.pending = None;
        Ok(())
    }
}

pub async fn with_account<F, Fut, G, Out, T>(
    rt: &AppRuntime,
    g: u64,
    fetch: F,
    action: G,
) -> Result<T, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = tr::TrAccountSummary>,
    G: FnOnce(tr::TrAccountSummary) -> Out,
    Out: std::future::Future<Output = Result<T, String>>,
{
    let acct = fetch().await;
    if let Some(e) = acct.error {
        return Err(e);
    }
    let auto = rt.real_auto.read().await;
    if !auto.enabled || auto.generation != g {
        return Err("V4 giriş iptal edildi.".into());
    }
    drop(auto);
    action(acct).await
}
struct Session<'a> {
    rt: &'a AppRuntime,
    pool: &'a PgPool,
    tag: String,
    key: &'a str,
    secret: &'a str,
}
impl Session<'_> {
    async fn submit(
        &self,
        p: &mut Position,
        s: &str,
        sell: bool,
        amount: f64,
        half: bool,
    ) -> Result<(), String> {
        let id = format!("v4{}{}", Utc::now().timestamp_micros(), p.version);
        p.pending = Some(Intent {
            id: id.clone(),
            sell,
            amount,
            half,
        });
        p.save(self.pool, &self.tag, s).await?;
        let result = if sell {
            tr::market_sell_with_client_id(
                &self.rt.client,
                self.key,
                self.secret,
                s,
                amount,
                Some(&id),
            )
            .await
        } else {
            tr::signed_request_with_outcome(
                &self.rt.client,
                self.key,
                self.secret,
                true,
                "/open/v1/orders",
                &[
                    ("symbol", tr::to_tr_symbol(s)),
                    ("side", "0".into()),
                    ("type", "2".into()),
                    ("quoteOrderQty", format!("{amount:.2}")),
                    ("clientId", id),
                ],
            )
            .await
        };
        if let Err(e) = result {
            if e.rejected {
                p.pending = None;
                p.save(self.pool, &self.tag, s).await?;
            }
            return Err(format!("{s} V4 {}", e.message));
        }
        Ok(())
    }
    async fn reconcile(&self, p: &mut Position, s: &str) -> Result<(), String> {
        let i = p.pending.as_ref().unwrap();
        let body = tr::signed_request(
            &self.rt.client,
            self.key,
            self.secret,
            false,
            "/open/v1/orders/detail",
            &[("clientId", i.id.clone())],
        )
        .await?;
        let buy = !i.sell;
        p.apply(s, &body["data"], Utc::now().timestamp_millis())?;
        p.save(self.pool, &self.tag, s).await?;
        let mut a = self.rt.real_auto.write().await;
        if buy && p.qty > 0. {
            a.last_opened = vec![s.to_owned()];
        }
        a.last_scan_msg = Some(format!("{s} V4 emir doğrulandı. Kalan miktar {:.8}", p.qty));
        Ok(())
    }
    async fn available(&self, s: &str) -> Result<bool, String> {
        Ok(
            tr::list_open_orders(&self.rt.client, self.key, self.secret, Some(s))
                .await?
                .is_empty(),
        )
    }
    async fn manage(&self, p: &mut Position, s: &str) -> Result<(), String> {
        if p.pending.is_some() {
            return self.reconcile(p, s).await;
        }
        if p.qty <= 0. {
            return Ok(());
        }
        let b = v4::quote(&self.rt.client, s)
            .await
            .ok_or_else(|| format!("{s} V4 defter alınamadı"))?;
        if b.bid_qty < p.qty {
            return Ok(());
        }
        p.mark = Some((b.ts, b.bid * p.qty * 0.9985 - p.cost));
        let net = (b.bid * p.qty * 0.9985 / p.cost - 1.) * 100.;
        if net > p.peak {
            p.peak = net;
            p.save(self.pool, &self.tag, s).await?;
        }
        if b.bid > p.peak_price {
            p.peak_price = b.bid;
            p.save(self.pool, &self.tag, s).await?;
        }
        let hold_sec = {
            let paper = self.rt.paper.read().await;
            paper.entry_cfg.aggressive_hold_sec
        };
        let exit_reason = if p.aggressive {
            v4::exit_aggressive(
                net,
                p.peak,
                b.bid,
                p.peak_price,
                (b.ts - p.opened) / 1000,
                hold_sec,
            )
        } else {
            v4::exit(net, p.peak)
        };
        if exit_reason.is_none() {
            return Ok(());
        }
        if !self.available(s).await? {
            return Err(format!("{s} açık emir var."));
        }
        let sold =
            tr::sold_quantity_since(&self.rt.client, self.key, self.secret, s, p.opened).await?;
        let held = tr::fetch_asset_quantity(&self.rt.client, self.key, self.secret, s).await?;
        if (sold - p.sold).abs() > 1e-8 || held.locked > 0. || held.free < p.qty * 0.995 {
            return Err(format!("{s} V4 miktar değişti, satış bekliyor."));
        }
        let amount = held.free.min(p.qty);
        if amount * b.bid < 15. || Utc::now().timestamp_millis() - b.ts > 12000 {
            return Ok(());
        }
        self.submit(p, s, true, amount, false).await
    }
}

pub async fn cycle(rt: &AppRuntime, entries: Vec<(Watch, Book)>) -> Result<(), String> {
    let Some(pool) = rt.pool.as_ref() else {
        return Ok(());
    };
    let settings = rt.settings.read().await.clone();
    let key = settings.binance_tr_api_key.trim();
    let secret = settings.binance_tr_api_secret.trim();
    if key.is_empty() || secret.is_empty() {
        return Ok(());
    }
    let ctx = Session {
        rt,
        pool,
        tag: crate::m1_events::account_key(key),
        key,
        secret,
    };
    let mut positions = HashMap::new();
    for (s, v, Json(mut p)) in sqlx::query_as::<_, (String, i64, Json<Position>)>(
        "SELECT symbol,version,position FROM v4_positions WHERE account_tag=$1",
    )
    .bind(&ctx.tag)
    .fetch_all(pool)
    .await
    .map_err(|_| "V4 pozisyonlar okunamadı.")?
    {
        p.version = v;
        positions.insert(s, p);
    }
    let mut failure = None;
    for (s, p) in &mut positions {
        if p.qty <= 0. && p.pending.is_none() {
            continue;
        }
        let _lock = rt.trade_lock.lock().await;
        if let Err(e) = ctx.manage(p, s).await {
            failure = Some(e);
        }
    }
    if let Some(e) = failure {
        return Err(e);
    }
    let slot_limit = {
        let paper = rt.paper.read().await;
        if paper.entry_cfg.aggressive {
            crate::paper::aggressive_slots(paper.entry_cfg.aggressive_alloc_pct)
        } else {
            3
        }
    };
    if positions.values().any(|p| p.pending.is_some())
        || positions.values().filter(|p| p.qty > 0.).count() >= slot_limit
    {
        return Ok(());
    }
    let now = Utc::now().timestamp_millis();
    let mut pnl = 0.;
    let mut oldest = now;
    for p in positions.values() {
        if p.day == tr_day(now) {
            pnl += p.daily;
        }
        if p.qty > 0. {
            let Some((ts, net)) = p.mark else {
                return Ok(());
            };
            oldest = oldest.min(ts);
            pnl += net;
        }
    }
    let (entry_cfg, alloc_pct) = {
        let paper = rt.paper.read().await;
        (paper.entry_cfg.sanitized(), paper.alloc_pct)
    };
    for (w, signal) in entries {
        let s = w.row.symbol.clone();
        // Dilim sayimi mutable borctan once alinir (kapanis icine kopyalanir).
        let open_aggressive = positions
            .values()
            .filter(|p| p.qty > 0. && p.aggressive)
            .count();
        let last_aggressive_opened = positions
            .values()
            .filter(|p| p.aggressive)
            .map(|p| p.opened)
            .max()
            .unwrap_or(0);
        let p = positions.entry(s.clone()).or_insert_with(Position::default);
        if p.qty > 0. || p.until > signal.ts || crate::scanner::is_banned_symbol(&s) {
            continue;
        }
        let _lock = rt.trade_lock.lock().await;
        let prices = rt.last_all_prices.read().await.clone();
        let ctx = &ctx;
        let cfg = entry_cfg.clone();
        let placed = with_account(
            rt,
            w.generation,
            || tr::fetch_account_summary(&rt.client, key, secret, &prices),
            |acct| async move {
                if !risk_ok(acct.total_try_estimate, pnl) {
                    return Err("V4 günlük zarar sınırı veya geçersiz hesap değeri.".to_string());
                }
                if acct
                    .balances
                    .iter()
                    .filter(|b| b.asset != "TRY" && b.try_value > 10.)
                    .count()
                    >= 3
                    || !ctx.available(&s).await?
                    || tr::fetch_asset_quantity(&rt.client, key, secret, &s)
                        .await?
                        .total()
                        > 0.
                {
                    return Ok(false);
                }
                let Some(book) = v4::quote(&rt.client, &s).await else {
                    return Ok(false);
                };
                let a = rt.real_auto.read().await;
                let amount = if w.aggressive {
                    crate::paper::aggressive_stake_try(
                        acct.free_try,
                        crate::paper::aggressive_pct(entry_cfg.aggressive_alloc_pct),
                        open_aggressive,
                    )
                } else {
                    v4::allocation(acct.free_try, alloc_pct)
                };
                // Agresif dilimler arasi bekleme (Paper ile ayni): %50 -> 10 sn, %25 -> 5 sn.
                let stagger = crate::paper::aggressive_stagger_sec(entry_cfg.aggressive_alloc_pct);
                let stagger_wait = w.aggressive
                    && stagger > 0
                    && last_aggressive_opened > 0
                    && (Utc::now().timestamp_millis() - last_aggressive_opened) / 1000 < stagger;
                if stagger_wait
                    || !a.enabled
                    || a.generation != w.generation
                    || !amount.is_finite()
                    || amount < 250.
                    || Utc::now().timestamp_millis() - oldest > 12000
                    || Utc::now().timestamp_millis() - signal.ts > 12000
                    || (!w.m1 && !w.aggressive && book.ask > signal.ask)
                    || (!w.aggressive && !book.liquid(amount, &cfg))
                    || !w.trigger(book, &cfg)
                    || !w.valid(Utc::now().timestamp_millis())
                {
                    return Ok(false);
                }
                *p = Position {
                    version: p.version,
                    day: p.day,
                    daily: p.daily,
                    opened: Utc::now().timestamp_millis(),
                    aggressive: w.aggressive,
                    peak_price: book.ask,
                    ..Position::default()
                };
                ctx.submit(p, &s, false, amount, false).await?;
                Ok(true)
            },
        )
        .await?;
        if placed {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn daily_loss_gate() {
        assert!(!risk_ok(960., -40.));
        assert!(risk_ok(961., -39.));
        assert!(!risk_ok(0., 0.));
        assert!(!risk_ok(f64::NAN, 0.));
    }
    #[test]
    fn fill_identity_and_partial() {
        let mut p = Position {
            pending: Some(Intent {
                id: "x".into(),
                sell: false,
                amount: 1000.,
                half: false,
            }),
            ..Default::default()
        };
        let mut o = serde_json::json!({"status":2,"clientId":"x","side":0,"symbol":"ETH_TRY","executedQty":"10","cummulativeQuoteQty":"1000"});
        assert!(p.apply("BTCTRY", &o, 0).is_err());
        assert!(p.pending.is_some());
        p.apply("ETHTRY", &o, 0).unwrap();
        assert_eq!(p.qty, 10.);
        assert!(p.apply("ETHTRY", &o, 0).is_err());
        p.pending = Some(Intent {
            id: "y".into(),
            sell: true,
            amount: 5.,
            half: true,
        });
        o["clientId"] = "y".into();
        o["side"] = 1.into();
        assert!(p.apply("ETHTRY", &o, 0).is_err());
        o["executedQty"] = 5.into();
        o["cummulativeQuoteQty"] = 510.into();
        p.apply("ETHTRY", &o, 0).unwrap();
        assert!(p.partial);
        assert_eq!(p.qty, 5.);
        assert!(p.realized > 0.);
        assert_eq!(p.daily, p.realized);
    }
    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn version_guard(pool: PgPool) {
        let mut p = Position::default();
        let mut stale = Position::default();
        p.save(&pool, "test", "ETHTRY").await.unwrap();
        assert!(stale.save(&pool, "test", "ETHTRY").await.is_err());
        stale.version = p.version;
        p.save(&pool, "test", "ETHTRY").await.unwrap();
        assert!(stale.save(&pool, "test", "ETHTRY").await.is_err());
    }
}
