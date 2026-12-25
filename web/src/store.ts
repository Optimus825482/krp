import { create } from 'zustand';
import type { MarketSnapshotDto, OpportunityRow, TabKey } from './types';

export type ThemeMode = 'dark' | 'light';

export function getInitialTheme(): ThemeMode {
  if (typeof window === 'undefined') return 'dark';
  return window.localStorage.getItem('csp_theme') === 'light' ? 'light' : 'dark';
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
  selectedSymbol: string;
  snapshot: MarketSnapshotDto | null;
  eliteAlert: OpportunityRow | null;
  setAuthenticated: (v: boolean) => void;
  setWsConnected: (v: boolean) => void;
  setOffline: (v: boolean) => void;
  setTab: (t: TabKey) => void;
  setTheme: (t: ThemeMode) => void;
  openChart: (symbol: string) => void;
  setSnapshot: (s: MarketSnapshotDto) => void;
  setEliteAlert: (r: OpportunityRow | null) => void;
}

export const useAppStore = create<AppStore>((set) => ({
  authenticated: null,
  wsConnected: false,
  offline: typeof navigator !== 'undefined' ? !navigator.onLine : false,
  tab: 'opp',
  theme: getInitialTheme(),
  selectedSymbol: 'HOMETRY',
  snapshot: null,
  eliteAlert: null,
  setAuthenticated: (authenticated) => set({ authenticated }),
  setWsConnected: (wsConnected) => set({ wsConnected }),
  setOffline: (offline) => set({ offline }),
  setTab: (tab) => set({ tab }),
  setTheme: (theme) => {
    applyTheme(theme);
    set({ theme });
  },
  openChart: (symbol) => set({ selectedSymbol: symbol, tab: 'chart' }),
  setSnapshot: (snapshot) => set({ snapshot }),
  setEliteAlert: (eliteAlert) => set({ eliteAlert }),
}));
