import { create } from 'zustand';
import {
  ACCOUNT_UNVERIFIED_TRADE_ERROR,
  AUTH_UNVERIFIED_TRADE_ERROR,
  OFFLINE_TRADE_ERROR,
  RECONCILE_FAILED_TRADE_ERROR,
  RECONCILING_TRADE_ERROR,
  setStatusQueryGuardChecker,
  setTradeGuardChecker,
  setTradeOnline,
  setTradeOnlineChecker,
} from './tradeRequests';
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
  authVerified: boolean;
  reconciling: boolean;
  reconciled: boolean;
  accountVerified: boolean;
  accountError: string | null;
  accountData: Record<string, unknown> | null;
  accountSeq: number;
  wsConnected: boolean;
  offline: boolean;
  lastDataAt: number | null;
  tab: TabKey;
  theme: ThemeMode;
  fontScale: FontScale;
  selectedSymbol: string;
  snapshot: MarketSnapshotDto | null;
  livePrices: Record<string, number>;
  eliteAlert: OpportunityRow | null;
  rotationTarget: string | null;
  setAuthenticated: (v: boolean) => void;
  setAuthVerified: (v: boolean) => void;
  setReconciling: (v: boolean) => void;
  setReconciled: (v: boolean) => void;
  setAccountError: (err: string | null) => void;
  nextAccountSeq: () => number;
  applyAccountResult: (
    seq: number,
    verified: boolean,
    error: string | null,
    data?: Record<string, unknown> | null,
  ) => boolean;
  setWsConnected: (v: boolean) => void;
  setOffline: (v: boolean) => void;
  setLastDataAt: (ts: number) => void;
  setTab: (t: TabKey) => void;
  setTheme: (t: ThemeMode) => void;
  setFontScale: (f: FontScale) => void;
  openChart: (symbol: string) => void;
  openTechnical: (symbol: string) => void;
  openAi: (symbol: string) => void;
  setSnapshot: (s: MarketSnapshotDto) => void;
  applyLivePrices: (prices: Record<string, number>) => void;
  setEliteAlert: (r: OpportunityRow | null) => void;
  requestRotation: (symbol: string) => void;
  clearRotationTarget: () => void;
}

export const useAppStore = create<AppStore>((set) => ({
  authenticated: null,
  authVerified: false,
  reconciling: false,
  reconciled: true,
  accountVerified: false,
  accountError: null,
  accountData: null,
  accountSeq: 0,
  wsConnected: false,
  offline: typeof navigator !== 'undefined' ? !navigator.onLine : false,
  lastDataAt: null,
  tab: getInitialTab(),
  theme: getInitialTheme(),
  fontScale: getInitialFontScale(),
  selectedSymbol: 'HOMETRY',
  snapshot: null,
  livePrices: {},
  eliteAlert: null,
  rotationTarget: null,
  setAuthenticated: (authenticated) =>
    set((state) => ({
      authenticated,
      authVerified: authenticated ? state.authVerified : false,
      accountVerified: authenticated ? state.accountVerified : false,
      accountError: authenticated ? state.accountError : null,
      accountData: authenticated ? state.accountData : null,
      accountSeq: authenticated ? state.accountSeq : state.accountSeq + 1,
      rotationTarget: authenticated ? state.rotationTarget : null,
    })),
  setAuthVerified: (authVerified) => set({ authVerified }),
  setReconciling: (reconciling) => set({ reconciling }),
  setReconciled: (reconciled) => set({ reconciled }),
  setAccountError: (accountError) =>
    set({
      accountError,
      accountVerified: accountError === null,
    }),
  nextAccountSeq: () => {
    let next = 0;
    set((state) => {
      next = state.accountSeq + 1;
      return { accountSeq: next };
    });
    return next;
  },
  applyAccountResult: (seq, verified, error, data) => {
    let applied = false;
    set((state) => {
      if (state.offline || state.authenticated === false || seq < state.accountSeq) {
        return state;
      }
      applied = true;
      return {
        accountVerified: verified && error === null,
        accountError: error,
        accountData:
          verified && error === null && data && typeof data === 'object' && !Array.isArray(data)
            ? data
            : state.accountData,
      };
    });
    return applied;
  },
  setWsConnected: (wsConnected) => set({ wsConnected }),
  setOffline: (offline) => {
    setTradeOnline(!offline);
    set((state) =>
      offline
        ? {
            offline,
            authVerified: false,
            reconciling: false,
            reconciled: false,
            accountVerified: false,
            accountError: null,
            accountData: null,
            accountSeq: state.accountSeq + 1,
            rotationTarget: null,
          }
        : { offline },
    );
  },
  setLastDataAt: (lastDataAt) => set({ lastDataAt }),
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
  setSnapshot: (snapshot) => set({ snapshot, lastDataAt: Date.now() }),
  applyLivePrices: (prices) =>
    set((state) => {
      const merged = { ...state.livePrices, ...prices };
      const now = Object.keys(prices).length > 0 ? Date.now() : state.lastDataAt;
      if (!state.snapshot) return { livePrices: merged, lastDataAt: now };
      const rows = state.snapshot.rows.map((r) => {
        const px = prices[r.symbol];
        return px && px > 0 ? { ...r, last_price: px } : r;
      });
      const paper = state.snapshot.paper;
      let openValueTry = 0;
      const openPositions = paper.open_positions.map((pos) => {
        const px = pos.entry_reason?.startsWith('V4 ') ? pos.live_price : prices[pos.symbol] ?? pos.live_price;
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
        lastDataAt: now,
        snapshot: {
          ...state.snapshot,
          rows,
          paper: {
            ...paper,
            open_value_try: openValueTry,
            total_equity_try: totalEquityTry,
            total_pnl_try: totalPnlTry,
            total_pnl_pct: totalPnlPct,
            unrealized_pnl_try: paper.unrealized_pnl_try == null
              ? undefined
              : paper.unrealized_pnl_try + (openValueTry - paper.open_value_try),
            open_positions: openPositions,
          },
        },
      };
    }),
  setEliteAlert: (eliteAlert) => set({ eliteAlert }),
  requestRotation: (symbol) => {
    const clean = symbol.trim().toUpperCase();
    if (!clean) return;
    set({ rotationTarget: clean });
  },
  clearRotationTarget: () => set({ rotationTarget: null }),
}));

setTradeOnlineChecker(() => {
  const s = useAppStore.getState();
  return !s.offline && s.authVerified && !s.reconciling && s.reconciled && s.accountVerified && !s.accountError;
});

setTradeGuardChecker(() => {
  const s = useAppStore.getState();
  if (s.offline) return OFFLINE_TRADE_ERROR;
  if (s.reconciling) return RECONCILING_TRADE_ERROR;
  if (!s.authVerified) return AUTH_UNVERIFIED_TRADE_ERROR;
  if (!s.reconciled) return RECONCILE_FAILED_TRADE_ERROR;
  if (s.accountError) {
    return `Hesap verisi geçersiz (${s.accountError}). Yeni işlem ve rotasyon kilitli.`;
  }
  if (!s.accountVerified) return ACCOUNT_UNVERIFIED_TRADE_ERROR;
  return null;
});

setStatusQueryGuardChecker(() => {
  const s = useAppStore.getState();
  if (s.offline) return OFFLINE_TRADE_ERROR;
  if (s.reconciling) return RECONCILING_TRADE_ERROR;
  if (!s.authVerified) return AUTH_UNVERIFIED_TRADE_ERROR;
  return null;
});
