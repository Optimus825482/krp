use crate::binance_tr::TrRequestError;
use crate::paper::OpportunityRow;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::future::Future;

pub const MIN_CHANGE_PCT: f64 = 0.5;
const MINUTE_MS: i64 = 60_000;
const MAX_CANDLE_AGE_MS: i64 = MINUTE_MS + 300_000;

#[derive(Debug, PartialEq, Eq)]
pub struct M1Event {
    symbol: String,
    candle_open_ms: i64,
}

impl M1Event {
    pub fn parse(symbol: &str, event_id: &str) -> Option<Self> {
        let symbol = canonical_symbol(symbol)?;
        let (event_symbol, candle) = event_id.split_once(":ts:")?;
        let candle_open_ms = candle.parse::<i64>().ok()?;
        if event_symbol != symbol
            || candle_open_ms <= 0
            || candle_open_ms % MINUTE_MS != 0
            || candle_open_ms.to_string() != candle
        {
            return None;
        }
        Some(Self {
            symbol,
            candle_open_ms,
        })
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    pub fn matches_signal(&self, row: &OpportunityRow, now_ms: i64) -> bool {
        let age_ms = now_ms.saturating_sub(self.candle_open_ms);
        (0..MAX_CANDLE_AGE_MS).contains(&age_ms)
            && row.candle_ts == Some(self.candle_open_ms)
            && canonical_symbol(&row.symbol).as_deref() == Some(self.symbol())
            && row.chg_1m.is_some_and(triggers)
            && row.last_price.is_finite()
            && row.last_price > 0.0
    }
}

pub fn canonical_symbol(symbol: &str) -> Option<String> {
    let symbol = symbol.trim().to_ascii_uppercase();
    let base = symbol
        .strip_suffix("_TRY")
        .or_else(|| symbol.strip_suffix("TRY"))?;
    if base.is_empty() || base.len() > 32 || !base.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(format!("{base}TRY"))
}

pub fn triggers(change_pct: f64) -> bool {
    change_pct.is_finite() && change_pct >= MIN_CHANGE_PCT
}

pub fn account_key(api_key: &str) -> String {
    hex::encode(Sha256::digest(api_key.trim().as_bytes()))
}

pub enum BuyError {
    StoreUnavailable,
    Duplicate,
    Order(TrRequestError),
}

async fn reserve(pool: &PgPool, account: &str, event: &M1Event) -> Result<bool, sqlx::Error> {
    let inserted = sqlx::query(
        "INSERT INTO m1_events (account_key, symbol, candle_open_ms, state)
         VALUES ($1, $2, $3, 'reserved')
         ON CONFLICT (account_key, symbol, candle_open_ms) DO NOTHING",
    )
    .bind(account)
    .bind(&event.symbol)
    .bind(event.candle_open_ms)
    .execute(pool)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

pub async fn buy<T>(
    pool: Option<&PgPool>,
    account: &str,
    event: &M1Event,
    place_order: impl Future<Output = Result<T, TrRequestError>>,
) -> Result<T, BuyError> {
    let pool = pool.ok_or(BuyError::StoreUnavailable)?;
    match reserve(pool, account, event).await {
        Ok(true) => {}
        Ok(false) => return Err(BuyError::Duplicate),
        Err(error) => {
            tracing::error!(%error, symbol = %event.symbol, "M1 reservation failed");
            return Err(BuyError::StoreUnavailable);
        }
    }

    // The reservation is committed before the external request. A crash or a
    // failed status update leaves the same key blocked by the primary key.
    let result = place_order.await;
    let state = match &result {
        Ok(_) => "consumed",
        Err(error) if error.rejected => "rejected",
        Err(_) => "ambiguous",
    };
    let saved = sqlx::query(
        "UPDATE m1_events SET state = $4, finished_at = now()
         WHERE account_key = $1 AND symbol = $2 AND candle_open_ms = $3 AND state = 'reserved'",
    )
    .bind(account)
    .bind(&event.symbol)
    .bind(event.candle_open_ms)
    .bind(state)
    .execute(pool)
    .await;
    if let Err(error) = saved {
        tracing::error!(%error, symbol = %event.symbol, state, "M1 outcome could not be saved");
    }
    result.map_err(BuyError::Order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const CANDLE: i64 = 1_700_000_040_000;

    fn event(candle: i64) -> M1Event {
        M1Event::parse("ETHTRY", &format!("ETHTRY:ts:{candle}")).unwrap()
    }

    #[test]
    fn m1_event_requires_canonical_symbol_and_minute_identity() {
        let canonical = format!("ETHTRY:ts:{CANDLE}");
        assert_eq!(M1Event::parse("eth_try", &canonical), Some(event(CANDLE)));
        assert_eq!(M1Event::parse("BTCTRY", &canonical), None);
        assert_eq!(M1Event::parse("ETHTRY", "ETHTRY:no-ts:4.2"), None);
        assert_eq!(M1Event::parse("ETHTRY", ""), None);
        assert_eq!(
            M1Event::parse("ETHTRY", &format!("ETHTRY:ts:+{CANDLE}")),
            None
        );
        assert_eq!(
            M1Event::parse("ETHTRY", &format!("ETHTRY:ts:{}", CANDLE + 1)),
            None
        );
        assert_ne!(account_key("account-1"), account_key("account-2"));
        assert_eq!(account_key(" account-1 "), account_key("account-1"));
    }

    #[tokio::test]
    async fn m1_order_is_never_polled_without_durable_storage() {
        let result = buy(None, "account", &event(CANDLE), async {
            panic!("database unavailable must stop the order");
            #[allow(unreachable_code)]
            Ok(())
        })
        .await;
        assert!(matches!(result, Err(BuyError::StoreUnavailable)));
    }

    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn m1_durable_reservation_serializes_clients_and_survives_reconnection(pool: PgPool) {
        let second_pool = sqlx::postgres::PgPoolOptions::new()
            .connect_with(pool.connect_options().as_ref().clone())
            .await
            .unwrap();
        let current = event(CANDLE);
        let calls = AtomicUsize::new(0);
        let order = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        };
        let (tab_one, tab_two) = tokio::join!(
            buy(Some(&pool), "account", &current, order()),
            buy(Some(&second_pool), "account", &current, order()),
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            (tab_one, tab_two),
            (Ok(()), Err(BuyError::Duplicate)) | (Err(BuyError::Duplicate), Ok(()))
        ));
        assert!(reserve(&pool, "stopped-after-reserve", &current)
            .await
            .unwrap());
        second_pool.close().await;

        let restarted_pool = sqlx::postgres::PgPoolOptions::new()
            .connect_with(pool.connect_options().as_ref().clone())
            .await
            .unwrap();
        assert!(matches!(
            buy(Some(&restarted_pool), "account", &current, order()).await,
            Err(BuyError::Duplicate)
        ));
        assert!(matches!(
            buy(
                Some(&restarted_pool),
                "stopped-after-reserve",
                &current,
                order()
            )
            .await,
            Err(BuyError::Duplicate)
        ));
        assert!(buy(
            Some(&restarted_pool),
            "different-account",
            &current,
            order()
        )
        .await
        .is_ok());
        assert!(buy(
            Some(&restarted_pool),
            "account",
            &event(CANDLE + MINUTE_MS),
            order()
        )
        .await
        .is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[sqlx::test]
    #[ignore = "requires disposable PostgreSQL"]
    async fn m1_ambiguous_and_rejected_outcomes_remain_blocked_over_2000_records(pool: PgPool) {
        let first = event(CANDLE);
        let second = event(CANDLE + MINUTE_MS);
        for (rejected, event) in [(false, &first), (true, &second)] {
            let result = buy(Some(&pool), "account", event, async {
                Err::<(), _>(TrRequestError {
                    message: String::new(),
                    rejected,
                })
            })
            .await;
            assert!(matches!(result, Err(BuyError::Order(_))));
        }
        sqlx::query(
            "INSERT INTO m1_events (account_key, symbol, candle_open_ms, state)
             SELECT 'account', 'ETHTRY', $1 + i * 60000, 'consumed' FROM generate_series(2::bigint, 1999) AS i",
        )
        .bind(CANDLE)
        .execute(&pool)
        .await
        .unwrap();

        // The 2,001st event is independent. Old events survive even when the
        // former in-memory eviction threshold is exceeded.
        assert!(
            reserve(&pool, "account", &event(CANDLE + 2_000 * MINUTE_MS))
                .await
                .unwrap()
        );
        assert!(!reserve(&pool, "account", &first).await.unwrap());
        assert!(!reserve(&pool, "account", &second).await.unwrap());
        let states = sqlx::query_scalar::<_, String>(
            "SELECT state FROM m1_events ORDER BY candle_open_ms LIMIT 2",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(states, ["ambiguous", "rejected"]);
        let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_events")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 2001);
    }
}
