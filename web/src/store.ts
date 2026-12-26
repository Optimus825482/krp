import { create } from 'zustand';
import { TAB_KEYS, type MarketSnapshotDto, type OpportunityRow, type TabKey } from './types';

export type ThemeMode = 'dark' | 'light';
export type FontScale = 'sm' | 'md' | 'lg' | 'xl';

const FONT_PX: Record<FontScale, string> = {
  sm: '14px',
  md: '16px',
  lg: '18px',
  xl: '20px',
};

export function getInitialFontScale(): FontScale {
  if (typeof window === 'undefined') return 'md';
  const v = window.localStorage.getItem('csp_font_scale');
  return v === 'sm' || v === 'md' || v === 'lg' || v === 'xl' ? v : 'md';
}

export function applyFontScale(scale: FontScale) {
  if (typeof document === 'undefined') return;
  document.documentElement.style.fontSize = FONT_PX[scale];
  window.localStorage.setItem('csp_font_scale', scale);
}

export function getInitialTheme(): ThemeMode {
  if (typeof window === 'undefined') return 'dark';
  return window.localStorage.getItem('csp_theme') === 'light' ? 'light' : 'dark';
}

function getInitialTab(): TabKey {
  if (typeof window === 'undefined') return 'opp';
  const tab = new URLSearchParams(window.location.search).get('tab');
  return TAB_KEYS.find((key) => key === tab) ?? 'opp';
}

export function applyTheme(theme: ThemeMode) {
  if (typeof document === 'undefined') return;
  document.documentElement.classList.toggle('light', theme === 'light');
  document.documentElement.classList.toggle('dark', theme === 'dark');
  document
    .querySelector('meta[name="theme-color"]')
    ?.setAttribute('content', theme === 'light' ? '#F5F7FA' : '#0B0E11');
  window.localStorage.setItem('csp_theme', theme);
}

interface AppStore {
  authenticated: boolean | null;
  wsConnected: boolean;
  offline: boolean;
  tab: TabKey;
  theme: ThemeMode;
  fontScale: FontScale;
  selectedSymbol: string;
  snapshot: MarketSnapshotDto | null;
  livePrices: Record<string, number>;
  eliteAlert: OpportunityRow | null;
  setAuthenticated: (v: boolean) => void;
  setWsConnected: (v: boolean) => void;
  setOffline: (v: boolean) => void;
  setTab: (t: TabKey) => void;
  setTheme: (t: ThemeMode) => void;
  setFontScale: (f: FontScale) => void;
  openChart: (symbol: string) => void;
  openTechnical: (symbol: string) => void;
  openAi: (symbol: string) => void;
  setSnapshot: (s: MarketSnapshotDto) => void;
  applyLivePrices: (prices: Record<string, number>) => void;
  setEliteAlert: (r: OpportunityRow | null) => void;
}

export const useAppStore = create<AppStore>((set) => ({
  authenticated: null,
  wsConnected: false,
  offline: typeof navigator !== 'undefined' ? !navigator.onLine : false,
  tab: getInitialTab(),
  theme: getInitialTheme(),
  fontScale: getInitialFontScale(),
  selectedSymbol: 'HOMETRY',
  snapshot: null,
  livePrices: {},
  eliteAlert: null,
  setAuthenticated: (authenticated) => set({ authenticated }),
  setWsConnected: (wsConnected) => set({ wsConnected }),
  setOffline: (offline) => set({ offline }),
  setTab: (tab) => set({ tab }),
  setTheme: (theme) => {
    applyTheme(theme);
    set({ theme });
  },
  setFontScale: (fontScale) => {
    applyFontScale(fontScale);
    set({ fontScale });
  },
  openChart: (symbol) => set({ selectedSymbol: symbol, tab: 'chart' }),
  openTechnical: (symbol) => set({ selectedSymbol: symbol, tab: 'technical' }),
  openAi: (symbol) => set({ selectedSymbol: symbol, tab: 'ai' }),
  setSnapshot: (snapshot) => set({ snapshot }),
  applyLivePrices: (prices) =>
    set((state) => {
      const merged = { ...state.livePrices, ...prices };
      if (!state.snapshot) return { livePrices: merged };
      const rows = state.snapshot.rows.map((r) => {
        const px = prices[r.symbol];
        return px && px > 0 ? { ...r, last_price: px } : r;
      });
      const paper = state.snapshot.paper;
      let openValueTry = 0;
      const openPositions = paper.open_positions.map((pos) => {
        const px = prices[pos.symbol] ?? pos.live_price;
        const peak = px > pos.peak_price ? px : pos.peak_price;
        openValueTry += pos.qty * px * 0.999;
        return px !== pos.live_price ? { ...pos, live_price: px, peak_price: peak } : pos;
      });
      const totalEquityTry = paper.cash_try + openValueTry;
      const totalPnlTry = totalEquityTry - paper.initial_capital_try;
      const totalPnlPct =
        paper.initial_capital_try > 0 ? (totalPnlTry / paper.initial_capital_try) * 100 : 0;
      return {
        livePrices: merged,
        snapshot: {
          ...state.snapshot,
          rows,
          paper: {
            ...paper,
            open_value_try: openValueTry,
            total_equity_try: totalEquityTry,
            total_pnl_try: totalPnlTry,
            total_pnl_pct: totalPnlPct,
            open_positions: openPositions,
          },
        },
      };
    }),
  setEliteAlert: (eliteAlert) => set({ eliteAlert }),
}));
