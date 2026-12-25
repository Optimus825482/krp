-- Ayarlar (şifreli API anahtarları), Katmanlı Vektörel Hafıza ve AI Tahmin Karnesi

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value_enc TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS ai_memory_items (
    id BIGSERIAL PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    layer TEXT NOT NULL,
    kind TEXT NOT NULL,
    symbol TEXT,
    content TEXT NOT NULL,
    importance DOUBLE PRECISION NOT NULL DEFAULT 0.6,
    embedding DOUBLE PRECISION[] NOT NULL,
    hits INT NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_ai_mem_layer_sym
    ON ai_memory_items (layer, kind, symbol);

CREATE TABLE IF NOT EXISTS ai_predictions (
    id BIGSERIAL PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    symbol TEXT NOT NULL,
    horizon_min INT NOT NULL,
    entry_price DOUBLE PRECISION NOT NULL,
    pred_price DOUBLE PRECISION NOT NULL,
    pred_pct DOUBLE PRECISION NOT NULL,
    direction TEXT NOT NULL,
    target_at TIMESTAMPTZ NOT NULL,
    actual_price DOUBLE PRECISION,
    actual_pct DOUBLE PRECISION,
    hit BOOLEAN,
    note TEXT
);

CREATE INDEX IF NOT EXISTS idx_ai_pred_target
    ON ai_predictions (target_at DESC, symbol);
