ALTER TABLE paper_portfolio_state
    ADD COLUMN alloc_pct double precision NOT NULL DEFAULT 50 CHECK (alloc_pct BETWEEN 5 AND 90),
    ADD COLUMN entry_cfg jsonb;

CREATE TABLE v4_preferences (
    id integer PRIMARY KEY CHECK (id = 1),
    alloc_pct double precision NOT NULL CHECK (alloc_pct BETWEEN 5 AND 90),
    entry_cfg jsonb NOT NULL
);

CREATE TABLE v4_positions (
    account_tag text NOT NULL,
    symbol text NOT NULL,
    version bigint NOT NULL,
    position jsonb NOT NULL,
    PRIMARY KEY (account_tag, symbol)
);
