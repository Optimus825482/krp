ALTER TABLE smart_stops
    ADD COLUMN position_id TEXT,
    ADD COLUMN account_tag TEXT,
    ADD COLUMN opened_at_ms BIGINT,
    ADD COLUMN initial_qty DOUBLE PRECISION,
    ADD COLUMN exit_reason TEXT,
    ADD COLUMN sale_client_id TEXT,
    ADD COLUMN sale_accounted_qty DOUBLE PRECISION NOT NULL DEFAULT 0;

-- Existing rows have no verified account/position binding. Keep them visible so
-- the operator can re-arm them against the current exchange position.
