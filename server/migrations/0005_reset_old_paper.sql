DELETE FROM paper_open_positions;
DELETE FROM paper_closed_trades;
UPDATE paper_portfolio_state
SET cash_try = initial_capital_try,
    day_start_equity_try = initial_capital_try,
    next_pos_id = 1,
    cooldowns = '{}'::jsonb,
    updated_at = NOW()
WHERE id = 1;
