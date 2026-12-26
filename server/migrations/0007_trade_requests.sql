CREATE TABLE trade_requests (
    request_id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    response JSONB,
    http_status INTEGER,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
