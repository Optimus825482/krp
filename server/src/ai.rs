use crate::settings::RuntimeSettings;
use crate::vector_memory::{self, MemoryItem};
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::RwLock;

#[derive(Debug, Clone, Serialize)]
pub struct AiMessageItem {
    pub role: String,
    pub symbol: Option<String>,
    pub content: String,
    pub created_at: String,
}

pub fn normalize_chat_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.openai.com/v1/chat/completions".to_string();
    }
    if trimmed.ends_with("/chat/completions") {
        return trimmed.to_string();
    }
    if trimmed.ends_with("/v1") || trimmed.ends_with("/v4") {
        return format!("{trimmed}/chat/completions");
    }
    format!("{trimmed}/v1/chat/completions")
}

pub async fn test_llm_connection(
    client: &reqwest::Client,
    settings: &RuntimeSettings,
) -> Result<String, String> {
    if settings.llm_api_key.trim().is_empty() {
        return Err("LLM API Key boş.".to_string());
    }
    let url = normalize_chat_url(&settings.llm_base_url);
    let body = serde_json::json!({
        "model": settings.llm_model,
        "messages": [
            {"role": "user", "content": "Sadece 'OK' yaz."}
        ],
        "max_tokens": 12,
        "temperature": 0.0
    });
    let resp = client
        .post(&url)
        .bearer_auth(settings.llm_api_key.trim())
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Bağlantı hatası: {e}"))?;
    let status = resp.status();
    let v: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Yanıt JSON hatası: {e}"))?;
    if !status.is_success() {
        return Err(format!("HTTP {status}: {v}"));
    }
    let txt = v
        .pointer("/choices/0/message/content")
        .and_then(|x| x.as_str())
        .unwrap_or("OK");
    Ok(format!("Bağlantı başarılı ({}) → {}", settings.llm_model, txt.trim()))
}

pub async fn ask_scanner_ai(
    client: &reqwest::Client,
    pool: Option<&PgPool>,
    mem_cache: &RwLock<Vec<MemoryItem>>,
    settings: &RuntimeSettings,
    symbol: Option<&str>,
    entry_price: f64,
    pred_15m_pct: f64,
    question: &str,
    context_summary: &str,
) -> String {
    let clean_sym = symbol.map(str::trim).filter(|s| !s.is_empty());
    let user_msg = if let Some(sym) = clean_sym {
        format!("[{sym}] {question}")
    } else {
        question.to_string()
    };

    if let Some(p) = pool {
        let _ = sqlx::query(
            "INSERT INTO ai_messages (role, symbol, content) VALUES ('user', $1, $2)",
        )
        .bind(clean_sym)
        .bind(&user_msg)
        .execute(p)
        .await;
    }

    let recalled = vector_memory::recall_layered(mem_cache, question, clean_sym, 5).await;
    let mem_block = if recalled.is_empty() {
        "Kayıtlı vektörel ders yok.".to_string()
    } else {
        recalled
            .iter()
            .map(|m| format!("[{}/{}] {}", m.layer, m.kind, m.content))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let reply = if !settings.llm_api_key.trim().is_empty() {
        let url = normalize_chat_url(&settings.llm_base_url);
        const FIRSAT_SKILL: &str = include_str!("../assets/firsat-taramasi-skill.md");
        let sys = format!("{}{}", "Sen Crypto Scanner Pro'nun kısa ve net Türkçe piyasa analistisin. Her madde en fazla 1-2 kısa cümle olsun, yanıtı asla yarım bırakma. Eğer soru genel piyasa/fırsat taraması ise başlıkta 'GENEL PİYASA — ...' yaz. Yanıtını tam ve kesilmeden şu yapılandırılmış formatta ver:\nBaşlık satırı (Sembol veya GENEL PİYASA — Kısa Durum)\n- Yön: ...\n- Likidite/Duvar: ...\n- Risk/Çıkış: ...\n- ML & Hafıza: ...\n- Net Karar: ...",
            FIRSAT_SKILL
        );
        let prompt = format!(
            "Katmanlı Vektörel Hafıza:\n{mem_block}\n\nCanlı Piyasa & TA & ML Özeti:\n{context_summary}\n\nSoru: {user_msg}"
        );
        let body = serde_json::json!({
            "model": settings.llm_model,
            "messages": [
                {"role": "system", "content": sys},
                {"role": "user", "content": prompt}
            ],
            "temperature": 0.3,
            "max_tokens": 2400
        });
        match client
            .post(&url)
            .bearer_auth(settings.llm_api_key.trim())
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
            "LLM API Key tanımlı değil (Ayarlar'dan ekleyebilirsiniz). Anlık özet:\n{context_summary}"
        )
    };

    if let Some(p) = pool {
        let _ = sqlx::query(
            "INSERT INTO ai_messages (role, symbol, content) VALUES ('assistant', $1, $2)",
        )
        .bind(clean_sym)
        .bind(&reply)
        .execute(p)
        .await;
    }

    if let Some(sym) = clean_sym {
        if entry_price > 0.0 {
            vector_memory::record_prediction(
                pool,
                sym,
                15,
                entry_price,
                pred_15m_pct,
                "Scanner AI analiz anı",
            )
            .await;
        }
    }

    let first_line = reply.lines().next().unwrap_or(&reply);
    let ep_note = format!("Soru: {question} → {first_line}");
    vector_memory::remember(pool, mem_cache, "episodic", "analysis", symbol, &ep_note, 0.55).await;

    reply
}

pub async fn run_self_reflection(
    client: &reqwest::Client,
    pool: Option<&PgPool>,
    mem_cache: &RwLock<Vec<MemoryItem>>,
    settings: &RuntimeSettings,
) -> String {
    let preds = vector_memory::list_predictions(pool).await;
    let matured: Vec<_> = preds.iter().filter(|p| p.hit.is_some()).take(20).collect();
    if matured.is_empty() {
        let rule = "Yeterli olgunlaşmış tahmin yok; ancak Short Liq > $250 ve ML15 > +0.02% şartı korunmalı.";
        vector_memory::remember(pool, mem_cache, "self_rule", "rule", None, rule, 0.75).await;
        return rule.to_string();
    }

    let hits = matured.iter().filter(|p| p.hit == Some(true)).count();
    let summary_lines: Vec<String> = matured
        .iter()
        .map(|p| {
            format!(
                "{} {} pred:{:+.2}% gerçek:{:+.2}% => {}",
                p.symbol,
                p.direction,
                p.pred_pct,
                p.actual_pct.unwrap_or(0.0),
                if p.hit == Some(true) { "İSABET" } else { "KAÇTI" }
            )
        })
        .collect();

    let rule_text = if !settings.llm_api_key.trim().is_empty() {
        let url = normalize_chat_url(&settings.llm_base_url);
        let body = serde_json::json!({
            "model": settings.llm_model,
            "messages": [
                {"role": "system", "content": "Son tahmin karnesinden gelecek analizlerde uygulanacak TEK cümlelik somut bir Türkçe işlem/uyarı kuralı çıkar."},
                {"role": "user", "content": format!("İsabet {}/{}\n{}", hits, matured.len(), summary_lines.join("\n"))}
            ],
            "temperature": 0.2,
            "max_tokens": 350
        });
        match client
            .post(&url)
            .bearer_auth(settings.llm_api_key.trim())
            .json(&body)
            .send()
            .await
        {
            Ok(r) => r
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v.pointer("/choices/0/message/content").and_then(|x| x.as_str()).map(|s| s.trim().to_string()))
                .unwrap_or_else(|| format!("Son {} tahminde %{} isabet.", matured.len(), hits * 100 / matured.len())),
            Err(_) => format!("Son {} tahminde %{} isabet.", matured.len(), hits * 100 / matured.len()),
        }
    } else {
        format!(
            "Son {} olgunlaşan tahminde {} isabet (%{}).",
            matured.len(),
            hits,
            hits * 100 / matured.len()
        )
    };

    vector_memory::remember(pool, mem_cache, "self_rule", "rule", None, &rule_text, 0.90).await;
    rule_text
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
            created_at: created_at
                .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
                .format("%H:%M:%S")
                .to_string(),
        })
        .collect()
}

pub async fn clear_messages(pool: Option<&PgPool>) {
    let Some(p) = pool else {
        return;
    };
    let _ = sqlx::query("DELETE FROM ai_messages").execute(p).await;
}
