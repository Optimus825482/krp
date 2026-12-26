use crate::config::AppConfig;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeSettings {
    pub binance_tr_api_key: String,
    pub binance_tr_api_secret: String,
    pub llm_provider: String,
    pub llm_base_url: String,
    pub llm_api_key: String,
    pub llm_model: String,
    pub llm_models: Vec<String>,
    pub elite_alerts_enabled: bool,
}

pub async fn resolve_master_key(pool: Option<&PgPool>, fallback_secret: &str) -> String {
    let Some(p) = pool else {
        return fallback_secret.to_string();
    };
    if let Ok(Some(existing)) = sqlx::query_scalar::<_, String>(
        "SELECT value FROM app_meta WHERE key = 'settings_enc_key'",
    )
    .fetch_optional(p)
    .await
    {
        if existing.len() >= 16 {
            return existing;
        }
    }
    let _ = sqlx::query(
        "INSERT INTO app_meta (key, value) VALUES ('settings_enc_key', $1) ON CONFLICT (key) DO NOTHING",
    )
    .bind(fallback_secret)
    .execute(p)
    .await;

    sqlx::query_scalar::<_, String>("SELECT value FROM app_meta WHERE key = 'settings_enc_key'")
        .fetch_optional(p)
        .await
        .ok()
        .flatten()
        .filter(|v| v.len() >= 16)
        .unwrap_or_else(|| fallback_secret.to_string())
}

impl RuntimeSettings {
    pub fn from_config(cfg: &AppConfig) -> Self {
        Self {
            binance_tr_api_key: cfg.binance_tr_api_key.clone().unwrap_or_default(),
            binance_tr_api_secret: cfg.binance_tr_api_secret.clone().unwrap_or_default(),
            llm_provider: "openai".to_string(),
            llm_base_url: cfg
                .llm_api_url
                .clone()
                .unwrap_or_else(|| "https://api.openai.com/v1".to_string()),
            llm_api_key: cfg.llm_api_key.clone().unwrap_or_default(),
            llm_model: cfg.llm_model.clone(),
            llm_models: vec![cfg.llm_model.clone()],
            elite_alerts_enabled: true,
        }
    }

    pub async fn load_from_db(pool: Option<&PgPool>, cfg: &AppConfig, enc_key: &str) -> Self {
        let mut s = Self::from_config(cfg);
        let Some(p) = pool else { return s };
        let Ok(rows) = sqlx::query_as::<_, (String, String)>(
            "SELECT key, value_enc FROM app_settings",
        )
        .fetch_all(p)
        .await
        else {
            return s;
        };

        for (k, enc) in rows {
            let val = decrypt_value(enc_key, &enc)
                .or_else(|_| decrypt_value(&cfg.session_secret, &enc))
                .ok();
            let Some(val) = val else {
                continue;
            };
            match k.as_str() {
                "binance_tr_api_key" => s.binance_tr_api_key = val,
                "binance_tr_api_secret" => s.binance_tr_api_secret = val,
                "llm_provider" => s.llm_provider = val,
                "llm_base_url" => s.llm_base_url = val,
                "llm_api_key" => s.llm_api_key = val,
                "llm_model" => s.llm_model = val,
                "llm_models" => {
                    if let Ok(list) = serde_json::from_str::<Vec<String>>(&val) {
                        s.llm_models = list;
                    }
                }
                "elite_alerts_enabled" => s.elite_alerts_enabled = val != "false",
                _ => {}
            }
        }
        if !s.llm_model.trim().is_empty() && !s.llm_models.iter().any(|m| m == &s.llm_model) {
            s.llm_models.insert(0, s.llm_model.clone());
        }
        s
    }

    pub async fn save_to_db(&self, pool: Option<&PgPool>, enc_key: &str) -> Result<(), String> {
        let Some(p) = pool else {
            return Err("PostgreSQL veritabanı bağlı değil; ayarlar kalıcı kaydedilemedi.".to_string());
        };
        let models_json = serde_json::to_string(&self.llm_models).unwrap_or_else(|_| "[]".to_string());
        let pairs = [
            ("binance_tr_api_key", self.binance_tr_api_key.as_str()),
            ("binance_tr_api_secret", self.binance_tr_api_secret.as_str()),
            ("llm_provider", self.llm_provider.as_str()),
            ("llm_base_url", self.llm_base_url.as_str()),
            ("llm_api_key", self.llm_api_key.as_str()),
            ("llm_model", self.llm_model.as_str()),
            ("llm_models", models_json.as_str()),
            (
                "elite_alerts_enabled",
                if self.elite_alerts_enabled { "true" } else { "false" },
            ),
        ];
        for (k, v) in pairs {
            let enc = encrypt_value(enc_key, v);
            sqlx::query(
                "INSERT INTO app_settings (key, value_enc, updated_at)
                 VALUES ($1, $2, NOW())
                 ON CONFLICT (key) DO UPDATE SET value_enc = EXCLUDED.value_enc, updated_at = NOW()",
            )
            .bind(k)
            .bind(enc)
            .execute(p)
            .await
            .map_err(|e| format!("Ayar kayıt hatası: {e}"))?;
        }
        Ok(())
    }

    pub fn to_public_dto(&self, db_connected: bool, db_error: Option<String>) -> SettingsPublicDto {
        SettingsPublicDto {
            db_connected,
            db_error,
            binance_tr_configured: !self.binance_tr_api_key.trim().is_empty()
                && !self.binance_tr_api_secret.trim().is_empty(),
            binance_tr_api_key_masked: mask_secret(&self.binance_tr_api_key),
            binance_tr_api_secret_masked: mask_secret(&self.binance_tr_api_secret),
            llm_provider: self.llm_provider.clone(),
            llm_base_url: self.llm_base_url.clone(),
            llm_api_key_configured: !self.llm_api_key.trim().is_empty(),
            llm_api_key_masked: mask_secret(&self.llm_api_key),
            llm_model: self.llm_model.clone(),
            llm_models: self.llm_models.clone(),
            elite_alerts_enabled: self.elite_alerts_enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingsPublicDto {
    pub db_connected: bool,
    pub db_error: Option<String>,
    pub binance_tr_configured: bool,
    pub binance_tr_api_key_masked: String,
    pub binance_tr_api_secret_masked: String,
    pub llm_provider: String,
    pub llm_base_url: String,
    pub llm_api_key_configured: bool,
    pub llm_api_key_masked: String,
    pub llm_model: String,
    pub llm_models: Vec<String>,
    pub elite_alerts_enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct SettingsUpdateReq {
    pub binance_tr_api_key: Option<String>,
    pub binance_tr_api_secret: Option<String>,
    pub llm_provider: Option<String>,
    pub llm_base_url: Option<String>,
    pub llm_api_key: Option<String>,
    pub llm_model: Option<String>,
    pub llm_models: Option<Vec<String>>,
    pub elite_alerts_enabled: Option<bool>,
    pub clear_binance_tr: Option<bool>,
    pub clear_llm_key: Option<bool>,
}

fn mask_secret(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.len() <= 6 {
        return "••••••".to_string();
    }
    format!("••••{}", &t[t.len() - 4..])
}

fn derive_keystream(secret: &str, nonce: &[u8], len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut counter: u32 = 0;
    while out.len() < len {
        let mut hasher = Sha256::new();
        hasher.update(secret.as_bytes());
        hasher.update(nonce);
        hasher.update(counter.to_le_bytes());
        out.extend_from_slice(&hasher.finalize());
        counter += 1;
    }
    out.truncate(len);
    out
}

pub fn encrypt_value(secret: &str, plain: &str) -> String {
    let nonce_bytes = chrono::Utc::now()
        .timestamp_nanos_opt()
        .unwrap_or(0)
        .to_le_bytes();
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(&nonce_bytes);
    let keystream = derive_keystream(secret, &nonce, plain.len());
    let cipher: Vec<u8> = plain
        .as_bytes()
        .iter()
        .zip(keystream.iter())
        .map(|(a, b)| a ^ b)
        .collect();
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac");
    mac.update(&nonce);
    mac.update(&cipher);
    let tag = mac.finalize().into_bytes();
    format!(
        "v1.{}.{}.{}",
        hex::encode(nonce),
        hex::encode(cipher),
        hex::encode(tag)
    )
}

pub fn decrypt_value(secret: &str, enc: &str) -> Result<String, String> {
    let parts: Vec<&str> = enc.split('.').collect();
    if parts.len() != 4 || parts[0] != "v1" {
        return Err("Geçersiz şifreli değer".to_string());
    }
    let nonce = hex::decode(parts[1]).map_err(|e| e.to_string())?;
    let cipher = hex::decode(parts[2]).map_err(|e| e.to_string())?;
    let tag = hex::decode(parts[3]).map_err(|e| e.to_string())?;

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac");
    mac.update(&nonce);
    mac.update(&cipher);
    mac.verify_slice(&tag)
        .map_err(|_| "HMAC doğrulama hatası".to_string())?;

    let keystream = derive_keystream(secret, &nonce, cipher.len());
    let plain: Vec<u8> = cipher
        .iter()
        .zip(keystream.iter())
        .map(|(a, b)| a ^ b)
        .collect();
    String::from_utf8(plain).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let secret = "super-secret-session-key-123456";
        let plain = "tr_api_key_abc123456789";
        let enc = encrypt_value(secret, plain);
        assert_ne!(enc, plain);
        let dec = decrypt_value(secret, &enc).expect("decrypt");
        assert_eq!(dec, plain);
        assert!(decrypt_value("wrong-secret", &enc).is_err());
    }
}
