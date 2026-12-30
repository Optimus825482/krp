ALTER TABLE paper_portfolio_state
    ADD COLUMN IF NOT EXISTS shadow jsonb NOT NULL DEFAULT '{}';
