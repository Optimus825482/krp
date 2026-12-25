use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize)]
pub struct TrAssetBalance {
    pub asset: String,
    pub free: f64,
    pub locked: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrAccountSummary {
    pub configured: bool,
    pub free_try: f64,
    pub balances: Vec<TrAssetBalance>,
    pub error: Option<String>,
}

pub async fn fetch_account_summary(
    client: &reqwest::Client,
    api_key: Option<&str>,
    api_secret: Option<&str>,
) -> TrAccountSummary {
    let (Some(key), Some(secret)) = (api_key, api_secret) else {
        return TrAccountSummary {
            configured: false,
            free_try: 0.0,
            balances: Vec::new(),
            error: Some("BINANCE_TR_API_KEY / SECRET tanımlı değil".to_string()),
        };
    };

    let ts = chrono::Utc::now().timestamp_millis();
    let qs = format!("timestamp={ts}&recvWindow=5000");
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac");
    mac.update(qs.as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    let url = format!("https://www.binance.tr/open/v1/account/spot?{qs}&signature={sig}");

    match client
        .get(&url)
        .header("X-MBX-APIKEY", key)
        .send()
        .await
    {
        Ok(resp) => {
            let Ok(v) = resp.json::<serde_json::Value>().await else {
                return TrAccountSummary {
                    configured: true,
                    free_try: 0.0,
                    balances: Vec::new(),
                    error: Some("Binance TR yanıtı parse edilemedi".to_string()),
                };
            };
            let mut free_try = 0.0;
            let mut balances = Vec::new();
            if let Some(arr) = v
                .pointer("/data/accountAssets")
                .and_then(|x| x.as_array())
            {
                for item in arr {
                    let asset = item
                        .get("asset")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let free: f64 = item
                        .get("free")
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0.0);
                    let locked: f64 = item
                        .get("locked")
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0.0);
                    if asset == "TRY" {
                        free_try = free;
                    }
                    if free + locked > 0.0 {
                        balances.push(TrAssetBalance {
                            asset,
                            free,
                            locked,
                        });
                    }
                }
            }
            balances.sort_by(|a, b| (b.free + b.locked).partial_cmp(&(a.free + a.locked)).unwrap());
            TrAccountSummary {
                configured: true,
                free_try,
                balances,
                error: None,
            }
        }
        Err(e) => TrAccountSummary {
            configured: true,
            free_try: 0.0,
            balances: Vec::new(),
            error: Some(format!("Binance TR bağlantı hatası: {e}")),
        },
    }
}
