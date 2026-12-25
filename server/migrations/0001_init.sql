-- Crypto Scanner Pro Web & PWA — PostgreSQL Şeması

CREATE TABLE IF NOT EXISTS opportunity_scans (
    id BIGSERIAL PRIMARY KEY,
    scanned_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    symbol TEXT NOT NULL,
    last_price DOUBLE PRECISION NOT NULL,
    chg_1m DOUBLE PRECISION,
    chg_5m DOUBLE PRECISION,
    final_score DOUBLE PRECISION NOT NULL,
    tier TEXT NOT NULL,
    short_liq_usdt DOUBLE PRECISION NOT NULL DEFAULT 0,
    spread_pct DOUBLE PRECISION,
    pred_15m_pct DOUBLE PRECISION NOT NULL DEFAULT 0,
    pred_15m_up DOUBLE PRECISION NOT NULL DEFAULT 0,
    pred_15m_dn DOUBLE PRECISION NOT NULL DEFAULT 0,
    pred_15m_fast DOUBLE PRECISION NOT NULL DEFAULT 0,
    pred_15m_rev DOUBLE PRECISION NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_opp_scans_time_sym
    ON opportunity_scans (scanned_at DESC, symbol);

CREATE TABLE IF NOT EXISTS paper_portfolio_state (
    id SMALLINT PRIMARY KEY DEFAULT 1,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    initial_capital_try DOUBLE PRECISION NOT NULL DEFAULT 10000.0,
    cash_try DOUBLE PRECISION NOT NULL DEFAULT 10000.0,
    day_str TEXT NOT NULL,
    day_start_equity_try DOUBLE PRECISION NOT NULL DEFAULT 10000.0,
    next_pos_id BIGINT NOT NULL DEFAULT 1,
    cooldowns JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS paper_open_positions (
    id BIGINT PRIMARY KEY,
    symbol TEXT NOT NULL,
    entry_ts BIGINT NOT NULL,
    entry_wall TEXT NOT NULL,
    entry_price DOUBLE PRECISION NOT NULL,
    live_price DOUBLE PRECISION NOT NULL,
    peak_price DOUBLE PRECISION NOT NULL,
    peak_ts BIGINT NOT NULL,
    qty DOUBLE PRECISION NOT NULL,
    invested_try DOUBLE PRECISION NOT NULL,
    entry_fee_try DOUBLE PRECISION NOT NULL,
    initial_equity_pct DOUBLE PRECISION NOT NULL,
    entry_score DOUBLE PRECISION NOT NULL,
    entry_tier TEXT NOT NULL,
    short_liq_usdt DOUBLE PRECISION NOT NULL DEFAULT 0,
    hard_stop_pct DOUBLE PRECISION NOT NULL,
    partial_tp_done BOOLEAN NOT NULL DEFAULT FALSE,
    be_floor_price DOUBLE PRECISION NOT NULL DEFAULT 0,
    entry_reason TEXT NOT NULL,
    size_reason TEXT NOT NULL,
    last_exit_score DOUBLE PRECISION NOT NULL DEFAULT 0,
    last_exit_label TEXT NOT NULL DEFAULT '● TUT'
);

CREATE TABLE IF NOT EXISTS paper_closed_trades (
    seq BIGSERIAL PRIMARY KEY,
    pos_id BIGINT NOT NULL,
    symbol TEXT NOT NULL,
    entry_wall TEXT NOT NULL,
    exit_wall TEXT NOT NULL,
    exit_ts BIGINT NOT NULL,
    entry_price DOUBLE PRECISION NOT NULL,
    exit_price DOUBLE PRECISION NOT NULL,
    qty_try DOUBLE PRECISION NOT NULL,
    net_pnl_try DOUBLE PRECISION NOT NULL,
    net_pnl_pct DOUBLE PRECISION NOT NULL,
    hold_sec BIGINT NOT NULL,
    is_partial BOOLEAN NOT NULL DEFAULT FALSE,
    entry_reason TEXT NOT NULL,
    size_reason TEXT NOT NULL,
    exit_reason TEXT NOT NULL,
    exit_score DOUBLE PRECISION NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_paper_closed_exit_ts
    ON paper_closed_trades (exit_ts DESC);

CREATE TABLE IF NOT EXISTS ml_forecasts_15m (
    id BIGSERIAL PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    symbol TEXT NOT NULL,
    entry_price DOUBLE PRECISION NOT NULL,
    pred_15m_pct DOUBLE PRECISION NOT NULL,
    pred_up DOUBLE PRECISION NOT NULL,
    pred_dn DOUBLE PRECISION NOT NULL,
    target_at TIMESTAMPTZ NOT NULL,
    actual_price DOUBLE PRECISION,
    actual_pct DOUBLE PRECISION,
    hit BOOLEAN
);

CREATE INDEX IF NOT EXISTS idx_ml_forecasts_target
    ON ml_forecasts_15m (target_at DESC, symbol);

CREATE TABLE IF NOT EXISTS ai_messages (
    id BIGSERIAL PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    role TEXT NOT NULL,
    symbol TEXT,
    content TEXT NOT NULL
);
