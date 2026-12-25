use serde::Serialize;
use sqlx::PgPool;

#[derive(Debug, Clone, Serialize)]
pub struct AiMessageItem {
    pub role: String,
    pub symbol: Option<String>,
    pub content: String,
    pub created_at: String,
}

pub async fn ask_scanner_ai(
    client: &reqwest::Client,
    pool: Option<&PgPool>,
    llm_url: Option<&str>,
    llm_key: Option<&str>,
    llm_model: &str,
    symbol: Option<&str>,
    question: &str,
    context_summary: &str,
) -> String {
    let user_msg = if let Some(sym) = symbol {
        format!("[{sym}] {question}")
    } else {
        question.to_string()
    };

    if let Some(p) = pool {
        let _ = sqlx::query(
            "INSERT INTO ai_messages (role, symbol, content) VALUES ('user', $1, $2)",
        )
        .bind(symbol)
        .bind(&user_msg)
        .execute(p)
        .await;
    }

    let reply = if let (Some(url), Some(key)) = (llm_url, llm_key) {
        let sys = "Sen Crypto Scanner Pro'nun kısa ve net Türkçe piyasa analistisin. Ham indikatör listesi dökme; 4-5 kısa maddede yön, likidite/baraj, çıkış riski ve net eylem yaz.";
        let prompt = format!("Piyasa Özeti:\n{context_summary}\n\nSoru: {user_msg}");
        let body = serde_json::json!({
            "model": llm_model,
            "messages": [
                {"role": "system", "content": sys},
                {"role": "user", "content": prompt}
            ],
            "temperature": 0.3,
            "max_tokens": 350
        });
        match client
            .post(url)
            .bearer_auth(key)
            .json(&body)
            .send()
            .await
        {
            Ok(resp) => match resp.json::<serde_json::Value>().await {
                Ok(v) => v
                    .pointer("/choices/0/message/content")
                    .and_then(|x| x.as_str())
                    .unwrap_or("Yanıt alınamadı.")
                    .to_string(),
                Err(e) => format!("AI yanıt parse hatası: {e}"),
            },
            Err(e) => format!("AI bağlantı hatası: {e}"),
        }
    } else {
        format!(
            "Harici LLM anahtarı tanımlı değil. Anlık yerel özet:\n{context_summary}"
        )
    };

    if let Some(p) = pool {
        let _ = sqlx::query(
            "INSERT INTO ai_messages (role, symbol, content) VALUES ('assistant', $1, $2)",
        )
        .bind(symbol)
        .bind(&reply)
        .execute(p)
        .await;
    }

    reply
}

pub async fn load_recent_messages(pool: Option<&PgPool>) -> Vec<AiMessageItem> {
    let Some(p) = pool else {
        return Vec::new();
    };
    let rows = sqlx::query_as::<_, (String, Option<String>, String, chrono::DateTime<chrono::Utc>)>(
        "SELECT role, symbol, content, created_at FROM ai_messages ORDER BY id DESC LIMIT 40",
    )
    .fetch_all(p)
    .await
    .unwrap_or_default();

    rows.into_iter()
        .rev()
        .map(|(role, symbol, content, created_at)| AiMessageItem {
            role,
            symbol,
            content,
            created_at: created_at.format("%H:%M:%S").to_string(),
        })
        .collect()
}
