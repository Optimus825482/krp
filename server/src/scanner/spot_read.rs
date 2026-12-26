#![allow(dead_code, unused_variables, unused_imports)]
//! Fail over only unsigned spot market data. The caller owns rate limits and cache.
use super::{now_epoch_ms, spot_ban_remaining_ms, BINANCE_SPOT};
use reqwest::{Client, Response};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

const BACKUP: &str = "https://data-api.binance.vision";
static RETRY_PRIMARY_MS: AtomicI64 = AtomicI64::new(0);

pub(super) fn eligible(url: &str) -> bool {
    let Some(path) = url.strip_prefix(BINANCE_SPOT) else {
        return false;
    };
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let keys: &[&str] = match path {
        "/api/v3/klines" => &["symbol", "interval", "limit", "startTime", "endTime"],
        "/api/v3/ticker/price" => &["symbol", "symbols"],
        _ => return false,
    };
    query.is_empty()
        || query.split('&').all(|pair| {
            pair.split_once('=')
                .is_some_and(|(key, _)| keys.contains(&key))
        })
}

pub(super) async fn get(client: &Client, url: &str) -> Option<Response> {
    let alt = format!("{BACKUP}{}", url.strip_prefix(BINANCE_SPOT)?);
    request(client, url, &alt, &RETRY_PRIMARY_MS).await
}

async fn request(
    client: &Client,
    primary: &str,
    backup: &str,
    retry: &AtomicI64,
) -> Option<Response> {
    let prefer_backup = retry.load(Ordering::Relaxed) > now_epoch_ms();
    let routes = if prefer_backup {
        [backup, primary]
    } else {
        [primary, backup]
    };
    for url in routes {
        if spot_ban_remaining_ms() > 0 {
            return None;
        }
        let main = url == primary;
        let timeout = Duration::from_secs(if main { 3 } else { 7 });
        let reason = match client.get(url).timeout(timeout).send().await {
            // Return 4xx intact, especially 418/429, to the shared rate limiter.
            Ok(resp) if !resp.status().is_server_error() => {
                if main && resp.status().is_success() && retry.swap(0, Ordering::Relaxed) != 0 {
                    tracing::debug!("SPOT: api.binance.com yeniden erişilebilir.");
                }
                return Some(resp);
            }
            Ok(resp) => format!("HTTP {}", resp.status()),
            Err(e) if e.is_timeout() => "zaman aşımı".into(),
            Err(e) if e.is_connect() => "bağlantı hatası".into(),
            Err(_) => "istek hatası".into(),
        };
        if main {
            let now = now_epoch_ms();
            if retry.swap(now + 60_000, Ordering::Relaxed) <= now {
                tracing::debug!(
                    "SPOT: api.binance.com {reason}, 60 sn data-api.binance.vision öncelikli."
                );
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn spot_read_only_allows_public_queries() {
        for path in [
            "/api/v3/klines?symbol=ADATRY&interval=1m&limit=160",
            "/api/v3/ticker/price?symbols=%5B%22BTCTRY%22%5D",
            "/api/v3/ticker/price?symbol=BTCTRY",
        ] {
            assert!(eligible(&format!("{BINANCE_SPOT}{path}")));
        }
        for path in [
            "/api/v3/order",
            "/api/v3/account",
            "/api/v3/klines?signature=x",
            "/api/v3/ticker/price?symbol=X&timestamp=1",
            ".example/api/v3/klines",
        ] {
            assert!(!eligible(&format!("{BINANCE_SPOT}{path}")));
        }
        assert!(!eligible("https://www.binance.tr/open/v1/account/spot"));
    }

    fn endpoint(code: u16) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0; 1024];
            assert!(stream.read(&mut buf).unwrap() > 0);
            write!(
                stream,
                "HTTP/1.1 {code} Test\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]"
            )
            .unwrap();
        });
        format!("http://{addr}/api/v3/klines")
    }

    #[tokio::test]
    async fn spot_read_failover_cooldown_and_recovery() {
        let client = Client::builder().no_proxy().build().unwrap();
        let retry = AtomicI64::new(0);
        let failed = endpoint(503);
        let res = request(&client, &failed, &endpoint(200), &retry)
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        assert!(retry.load(Ordering::Relaxed) > now_epoch_ms());
        let primary = endpoint(200);
        let res = request(&client, &primary, &endpoint(201), &retry)
            .await
            .unwrap();
        assert_eq!(res.status(), 201);
        retry.store(1, Ordering::Relaxed);
        assert_eq!(
            request(&client, &primary, &failed, &retry)
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(retry.load(Ordering::Relaxed), 0);
        // The single-use primary listener is now closed.
        assert_eq!(
            request(&client, &primary, &endpoint(200), &retry)
                .await
                .unwrap()
                .status(),
            200
        );
    }

    #[tokio::test]
    async fn spot_read_never_retries_client_errors_or_bans() {
        let client = Client::builder().no_proxy().build().unwrap();
        for code in [400, 403, 418, 429] {
            let retry = AtomicI64::new(0);
            let res = request(&client, &endpoint(code), "http://127.0.0.1:0", &retry)
                .await
                .unwrap();
            assert_eq!(res.status().as_u16(), code);
            assert_eq!(retry.load(Ordering::Relaxed), 0);
        }
    }
}
