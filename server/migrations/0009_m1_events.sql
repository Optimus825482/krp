CREATE TABLE m1_events (
    account_key TEXT NOT NULL,
    symbol TEXT NOT NULL,
    candle_open_ms BIGINT NOT NULL CHECK (candle_open_ms > 0 AND candle_open_ms % 60000 = 0),
    state TEXT NOT NULL CHECK (state IN ('reserved', 'consumed', 'rejected', 'ambiguous')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    PRIMARY KEY (account_key, symbol, candle_open_ms)
);
