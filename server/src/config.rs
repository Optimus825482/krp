use std::env;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub port: u16,
    pub web_dist_dir: String,
    pub database_url: Option<String>,
    pub app_pin: String,
    pub session_secret: String,
    pub binance_tr_api_key: Option<String>,
    pub binance_tr_api_secret: Option<String>,
    pub llm_api_url: Option<String>,
    pub llm_api_key: Option<String>,
    pub llm_model: String,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let port = env::var("PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);
        let web_dist_dir =
            env::var("WEB_DIST_DIR").unwrap_or_else(|_| "../web/dist".to_string());
        let database_url = env::var("DATABASE_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let app_pin = env::var("APP_PIN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "2468".to_string());
        let session_secret = env::var("SESSION_SECRET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() >= 16)
            .unwrap_or_else(|| "dev-secret-change-in-production-32chars".to_string());
        let binance_tr_api_key = env::var("BINANCE_TR_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let binance_tr_api_secret = env::var("BINANCE_TR_API_SECRET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let llm_api_url = env::var("LLM_API_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let llm_api_key = env::var("LLM_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let llm_model = env::var("LLM_MODEL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "gpt-4o-mini".to_string());

        Self {
            port,
            web_dist_dir,
            database_url,
            app_pin,
            session_secret,
            binance_tr_api_key,
            binance_tr_api_secret,
            llm_api_url,
            llm_api_key,
            llm_model,
        }
    }
}
