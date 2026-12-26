use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::HashMap;
use tokio::sync::RwLock;

const EMBED_DIM: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: i64,
    pub created_at: String,
    pub layer: String,
    pub kind: String,
    pub symbol: Option<String>,
    pub content: String,
    pub importance: f64,
    #[serde(skip_serializing)]
    pub embedding: Vec<f64>,
    pub hits: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PredictionItem {
    pub id: i64,
    pub created_at: String,
    pub symbol: String,
    pub horizon_min: i32,
    pub entry_price: f64,
    pub pred_price: f64,
    pub pred_pct: f64,
    pub direction: String,
    pub actual_price: Option<f64>,
    pub actual_pct: Option<f64>,
    pub hit: Option<bool>,
    pub note: Option<String>,
}

pub fn embed_text(text: &str) -> Vec<f64> {
    let mut vec = vec![0.0_f64; EMBED_DIM];
    let norm_txt = text.to_lowercase();

    for word in norm_txt.split(|c: char| !c.is_alphanumeric()) {
        if word.len() < 2 {
            continue;
        }
        let h = fnv1a_64(word.as_bytes());
        let idx = (h as usize) % EMBED_DIM;
        let sign = if (h >> 63) == 1 { 1.0 } else { -1.0 };
        vec[idx] += sign * 1.6;
    }

    let chars: Vec<char> = norm_txt.chars().collect();
    if chars.len() >= 3 {
        for win in chars.windows(3) {
            let s: String = win.iter().collect();
            let h = fnv1a_64(s.as_bytes());
            let idx = (h as usize) % EMBED_DIM;
            let sign = if ((h >> 62) & 1) == 1 { 1.0 } else { -1.0 };
            vec[idx] += sign * 0.5;
        }
    }

    let norm: f64 = vec.iter().map(|v| v * v).sum::<f64>().sqrt();
    if norm > 1e-9 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    vec
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn cosine_sim(a: &[f64], b: &[f64]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum::<f64>()
}

pub async fn load_cache_from_db(pool: Option<&PgPool>) -> Vec<MemoryItem> {
    let Some(p) = pool else { return Vec::new() };
    let Ok(rows) = sqlx::query_as::<_, (
        i64,
        chrono::DateTime<chrono::Utc>,
        String,
        String,
        Option<String>,
        String,
        f64,
        Vec<f64>,
        i32,
    )>(
        "SELECT id, created_at, layer, kind, symbol, content, importance, embedding, hits FROM ai_memory_items ORDER BY id DESC LIMIT 400",
    )
    .fetch_all(p)
    .await
    else {
        return Vec::new();
    };
    rows.into_iter()
        .map(|r| MemoryItem {
            id: r.0,
            created_at: r
                .1
                .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
                .format("%m-%d %H:%M")
                .to_string(),
            layer: r.2,
            kind: r.3,
            symbol: r.4,
            content: r.5,
            importance: r.6,
            embedding: r.7,
            hits: r.8,
        })
        .collect()
}

pub async fn remember(
    pool: Option<&PgPool>,
    cache: &RwLock<Vec<MemoryItem>>,
    layer: &str,
    kind: &str,
    symbol: Option<&str>,
    content: &str,
    importance: f64,
) -> Option<MemoryItem> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    let emb = embed_text(trimmed);
    let sym_norm = symbol.map(|s| s.replace('_', "").to_uppercase());

    // Dedup: aynı katman + sembolde >0.92 benzerlik varsa ekleme
    {
        let g = cache.read().await;
        for item in g.iter().take(120) {
            if item.layer == layer
                && item.symbol == sym_norm
                && cosine_sim(&item.embedding, &emb) > 0.92
            {
                return None;
            }
        }
    }

    let now_wall = chrono::Utc::now().format("%m-%d %H:%M").to_string();
    let new_id = if let Some(p) = pool {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO ai_memory_items (layer, kind, symbol, content, importance, embedding)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
        )
        .bind(layer)
        .bind(kind)
        .bind(sym_norm.as_deref())
        .bind(trimmed)
        .bind(importance)
        .bind(&emb)
        .fetch_one(p)
        .await
        .unwrap_or_else(|_| chrono::Utc::now().timestamp_millis())
    } else {
        chrono::Utc::now().timestamp_millis()
    };

    let item = MemoryItem {
        id: new_id,
        created_at: now_wall,
        layer: layer.to_string(),
        kind: kind.to_string(),
        symbol: sym_norm,
        content: trimmed.to_string(),
        importance,
        embedding: emb,
        hits: 0,
    };

    let mut g = cache.write().await;
    g.insert(0, item.clone());
    g.truncate(400);
    Some(item)
}

pub async fn recall_layered(
    cache: &RwLock<Vec<MemoryItem>>,
    query: &str,
    symbol: Option<&str>,
    limit: usize,
) -> Vec<MemoryItem> {
    let q_emb = embed_text(query);
    let sym_norm = symbol.map(|s| s.replace('_', "").to_uppercase());
    let g = cache.read().await;

    let mut scored: Vec<(f64, &MemoryItem)> = g
        .iter()
        .map(|item| {
            let sim = cosine_sim(&q_emb, &item.embedding);
            let layer_bonus = match item.layer.as_str() {
                "self_rule" => 0.45,
                "semantic" => 0.25,
                _ => 0.05,
            };
            let sym_bonus = match (&sym_norm, &item.symbol) {
                (Some(a), Some(b)) if a == b => 0.35,
                _ => 0.0,
            };
            let score = sim + layer_bonus + sym_bonus + item.importance * 0.2;
            (score, item)
        })
        .collect();

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, item)| item.clone())
        .collect()
}

pub async fn delete_memory(
    pool: Option<&PgPool>,
    cache: &RwLock<Vec<MemoryItem>>,
    id: i64,
) {
    if let Some(p) = pool {
        let _ = sqlx::query("DELETE FROM ai_memory_items WHERE id = $1")
            .bind(id)
            .execute(p)
            .await;
    }
    let mut g = cache.write().await;
    g.retain(|m| m.id != id);
}

pub async fn record_prediction(
    pool: Option<&PgPool>,
    symbol: &str,
    horizon_min: i32,
    entry_price: f64,
    pred_pct: f64,
    note: &str,
) {
    let Some(p) = pool else { return };
    if entry_price <= 0.0 {
        return;
    }
    let pred_price = entry_price * (1.0 + pred_pct / 100.0);
    let dir = if pred_pct >= 0.15 {
        "YÜKSELİR"
    } else if pred_pct <= -0.15 {
        "DÜŞER"
    } else {
        "YATAY"
    };
    let _ = sqlx::query(
        "INSERT INTO ai_predictions (symbol, horizon_min, entry_price, pred_price, pred_pct, direction, target_at, note)
         VALUES ($1, $2, $3, $4, $5, $6, NOW() + ($2 || ' minutes')::interval, $7)",
    )
    .bind(symbol)
    .bind(horizon_min)
    .bind(entry_price)
    .bind(pred_price)
    .bind(pred_pct)
    .bind(dir)
    .bind(note)
    .execute(p)
    .await;
}

pub async fn evaluate_due_predictions(
    pool: Option<&PgPool>,
    price_map: &HashMap<String, f64>,
) {
    let Some(p) = pool else { return };
    let Ok(due) = sqlx::query_as::<_, (i64, String, f64, f64, String)>(
        "SELECT id, symbol, entry_price, pred_pct, direction FROM ai_predictions WHERE actual_price IS NULL AND target_at <= NOW() LIMIT 40",
    )
    .fetch_all(p)
    .await
    else {
        return;
    };

    for (id, sym, ep, _pred_pct, dir) in due {
        let Some(&ap) = price_map.get(&sym) else {
            continue;
        };
        if ep <= 0.0 {
            continue;
        }
        let actual_pct = (ap - ep) / ep * 100.0;
        let hit = match dir.as_str() {
            "YÜKSELİR" => actual_pct > 0.05,
            "DÜŞER" => actual_pct < -0.05,
            _ => actual_pct.abs() <= 0.35,
        };
        let _ = sqlx::query(
            "UPDATE ai_predictions SET actual_price = $1, actual_pct = $2, hit = $3 WHERE id = $4",
        )
        .bind(ap)
        .bind(actual_pct)
        .bind(hit)
        .bind(id)
        .execute(p)
        .await;
    }
}

pub async fn list_predictions(pool: Option<&PgPool>) -> Vec<PredictionItem> {
    let Some(p) = pool else { return Vec::new() };
    let Ok(rows) = sqlx::query_as::<_, (
        i64,
        chrono::DateTime<chrono::Utc>,
        String,
        i32,
        f64,
        f64,
        f64,
        String,
        Option<f64>,
        Option<f64>,
        Option<bool>,
        Option<String>,
    )>(
        "SELECT id, created_at, symbol, horizon_min, entry_price, pred_price, pred_pct, direction, actual_price, actual_pct, hit, note FROM ai_predictions ORDER BY id DESC LIMIT 40",
    )
    .fetch_all(p)
    .await
    else {
        return Vec::new();
    };
    rows.into_iter()
        .map(|r| PredictionItem {
            id: r.0,
            created_at: r
                .1
                .with_timezone(&chrono::FixedOffset::east_opt(3 * 3600).unwrap())
                .format("%m-%d %H:%M")
                .to_string(),
            symbol: r.2,
            horizon_min: r.3,
            entry_price: r.4,
            pred_price: r.5,
            pred_pct: r.6,
            direction: r.7,
            actual_price: r.8,
            actual_pct: r.9,
            hit: r.10,
            note: r.11,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn layered_memory_dedup_and_recall() {
        let cache = RwLock::new(Vec::new());
        remember(
            None,
            &cache,
            "self_rule",
            "rule",
            None,
            "Short likidasyonu olmayan işlemlerde erken çıkış yap.",
            0.9,
        )
        .await;
        // Birebir tekrar dedup edilmeli
        let dup = remember(
            None,
            &cache,
            "self_rule",
            "rule",
            None,
            "Short likidasyonu olmayan işlemlerde erken çıkış yap.",
            0.9,
        )
        .await;
        assert!(dup.is_none());

        remember(
            None,
            &cache,
            "semantic",
            "lesson",
            Some("HOMETRY"),
            "HOMETRY 0.46 direncinde satış duvarı yoğun.",
            0.8,
        )
        .await;

        let recalled = recall_layered(&cache, "HOMETRY direnç analizi", Some("HOMETRY"), 5).await;
        assert_eq!(recalled.len(), 2);
    }
}
