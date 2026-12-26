-- 7/24 Sunucu Taraflı Akıllı Stop (Breakeven + Trailing) ve Tetikleme Günlüğü

CREATE TABLE IF NOT EXISTS smart_stops (
    symbol TEXT PRIMARY KEY,
    entry_price DOUBLE PRECISION NOT NULL,
    qty DOUBLE PRECISION NOT NULL,
    be_armed BOOLEAN NOT NULL DEFAULT FALSE,
    trail_armed BOOLEAN NOT NULL DEFAULT FALSE,
    be_active BOOLEAN NOT NULL DEFAULT FALSE,
    trail_active BOOLEAN NOT NULL DEFAULT FALSE,
    be_trigger_pct DOUBLE PRECISION NOT NULL DEFAULT 1.0,
    trail_trigger_pct DOUBLE PRECISION NOT NULL DEFAULT 2.5,
    trail_dist_pct DOUBLE PRECISION NOT NULL DEFAULT 1.0,
    peak_price DOUBLE PRECISION NOT NULL DEFAULT 0,
    stop_price DOUBLE PRECISION NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS smart_stop_logs (
    id BIGSERIAL PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    symbol TEXT NOT NULL,
    event TEXT NOT NULL,
    detail TEXT NOT NULL
);
