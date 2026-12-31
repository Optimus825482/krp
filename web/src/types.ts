export interface OpportunityRow {
  symbol: string;
  base: string;
  last_price: number;
  chg_1m: number | null;
  candle_ts?: number | null;
  chg_5m: number | null;
  ch24: number;
  final_score: number;
  tier: string;
  short_liq_usdt: number;
  short_liq_count: number;
  spread_pct: number | null;
  quote_vol_try: number;
  atr14_pct: number;
  stop_risk_prob: number;
  v6_allow: boolean;
  eta_label: string;
  pred_15m_pct: number;
  pred_15m_price: number;
  pred_15m_up: number;
  pred_15m_dn: number;
  pred_15m_fast: number;
  pred_15m_rev: number;
  /** Canlı 15 dk "+%1'e ulaşma" modeli (fast_rise_live, 148 özellik). */
  pred_rise15?: number;
  dna_hit1_rate: number;
  dna_samples: number;
  /** 30 saniyelik modelin normalize skoru (0-100); model karar veremediyse null. */
  ml30_score?: number | null;
}

export interface OpenOppPosition {
  id: number;
  symbol: string;
  entry_ts: number;
  entry_wall: string;
  entry_price: number;
  live_price: number;
  peak_price: number;
  peak_ts: number;
  qty: number;
  invested_try: number;
  entry_fee_try: number;
  initial_equity_pct: number;
  entry_score: number;
  entry_tier: string;
  short_liq_usdt: number;
  hard_stop_pct: number;
  partial_tp_done: boolean;
  be_floor_price: number;
  entry_reason: string;
  size_reason: string;
  last_exit_score: number;
  last_exit_label: string;
  /** Agresif geri sayımın başlangıcı; "Süre Uzat" ile şimdiki zamana çekilir. */
  hold_ts?: number | null;
}

export interface ClosedOppTrade {
  id: number;
  symbol: string;
  entry_wall: string;
  exit_wall: string;
  exit_ts: number;
  entry_price: number;
  exit_price: number;
  qty_try: number;
  net_pnl_try: number;
  net_pnl_pct: number;
  hold_sec: number;
  is_partial: boolean;
  entry_reason: string;
  size_reason: string;
  exit_reason: string;
  exit_score: number;
}

export interface EntryGateConfig {
  min_score: number;
  max_stop_risk: number;
  max_stop_risk_fast: number;
  min_ml15_pct: number;
  /** Canlı 15 dk +%1 modeli için alt sınır; 0 = kapalı. */
  min_rise15_prob?: number;
  max_spread_pct: number;
  require_up_gt_dn: boolean;
  aggressive: boolean;
  /** Agresif dilim: 100 = tek işlem, 50 = iki işlem, 25 = dört işlem. */
  aggressive_alloc_pct?: number;
  /** Agresif modda kâra geçme süresi (sn): 15/30/45/60/90/120. */
  aggressive_hold_sec?: number;
  /** 30 saniye modelinin normalize skoru (0-100) için giriş alt sınırı. */
  aggressive_min_score?: number;
  /** Önceki 1 dakikalık değişim (chg_1m) için alt sınır (%). */
  aggressive_m1_min_pct?: number;
  /** Paper: tepe kâr bu yüzdeye ulaşınca breakeven (BE) kurulur. */
  paper_be_trigger_pct?: number;
  /** Paper: BE taban katsayısı (giriş fiyatı × katsayı). */
  paper_be_floor_mult?: number;
  /** Paper: tepe kâr bu yüzdeye ulaşınca iz süren stop kurulur. */
  paper_trail_trigger_pct?: number;
  /** Paper: iz süren stopun zirveden geri çekilme mesafesi (%). */
  paper_trail_dist_pct?: number;
}

export interface PaperDiagnostics {
  scan_ts: number;
  candidates: number;
  opened: number;
  pending_v4: number;
  regime: string;
  first_reasons: Record<string, number>;
  example: [string, string] | null;
}

export interface PaperSummaryDto {
  enabled: boolean;
  initial_capital_try: number;
  cash_try: number;
  open_value_try: number;
  total_equity_try: number;
  total_pnl_try: number;
  total_pnl_pct: number;
  daily_pnl_pct: number;
  wins: number;
  losses: number;
  win_rate_pct: number;
  profit_factor: number;
  open_positions: OpenOppPosition[];
  closed_trades: ClosedOppTrade[];
  closed_total?: number;
  statistics_count?: number;
  realized_pnl_try?: number;
  unrealized_pnl_try?: number;
  shadow?: { open: number; closed: number; censored: number; last_net_pct: number | null };
  diagnostics?: PaperDiagnostics | null;
  alloc_pct?: number;
  entry_cfg?: EntryGateConfig;
}

export interface MarketSnapshotDto {
  scanned_at_wall: string;
  total_symbols: number;
  elite_count: number;
  fast_count: number;
  total_short_liq_usdt: number;
  total_short_liq_count: number;
  rows: OpportunityRow[];
  paper: PaperSummaryDto;
}

export interface KlineCandleDto {
  time: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}

export interface OrderbookWall {
  price: number;
  qty: number;
  notional_try: number;
}

export interface OrderbookSummaryDto {
  spread_pct: number;
  bid_total_try: number;
  ask_total_try: number;
  imbalance_pct: number;
  microprice_dev_bps: number;
  book_slope_ratio: number;
  top_bids: OrderbookWall[];
  top_asks: OrderbookWall[];
}

export type DriftStatus = 'OK' | 'WARN' | 'DRIFT';

export interface MlStatusResponse {
  meta: {
    trained_at: string;
    raw_rows: number;
    episodes: number;
    symbols: number;
    oos_auc_fast_riser: number;
    oos_auc_exit_reversal: number;
    oos_auc_15m_up: number;
    oos_auc_15m_dn: number;
    oos_rmse_15m_ret: number;
  };
  matured_total: number;
  matured_hits: number;
  pending_total: number;
  hit_rate_pct: number;
  avg_actual_pct: number;
  mae_pct: number;
  brier_score: number | null;
  brier_skill_score: number | null;
  drift_status: DriftStatus;
  brier_samples?: number;
  recent_forecasts: Array<{
    symbol: string;
    entry_price: number;
    actual_price: number | null;
    pred_15m_pct: number;
    actual_pct: number | null;
    hit: boolean | null;
    created_at: string;
  }>;
}

export const TAB_KEYS = ['opp', 'chart', 'technical', 'ai', 'symbols', 'paper', 'tr', 'reports', 'ml', 'settings'] as const;
export type TabKey = (typeof TAB_KEYS)[number];
