import { create } from 'zustand';
import type { MarketSnapshotDto, OpportunityRow, TabKey } from './types';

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
  eliteAlert: OpportunityRow | null;
  setAuthenticated: (v: boolean) => void;
  setWsConnected: (v: boolean) => void;
  setOffline: (v: boolean) => void;
  setTab: (t: TabKey) => void;
  setTheme: (t: ThemeMode) => void;
  setFontScale: (f: FontScale) => void;
  openChart: (symbol: string) => void;
  openAi: (symbol: string) => void;
  setSnapshot: (s: MarketSnapshotDto) => void;
  setEliteAlert: (r: OpportunityRow | null) => void;
}

export const useAppStore = create<AppStore>((set) => ({
  authenticated: null,
  wsConnected: false,
  offline: typeof navigator !== 'undefined' ? !navigator.onLine : false,
  tab: 'opp',
  theme: getInitialTheme(),
  fontScale: getInitialFontScale(),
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
  setFontScale: (fontScale) => {
    applyFontScale(fontScale);
    set({ fontScale });
  },
  openChart: (symbol) => set({ selectedSymbol: symbol, tab: 'chart' }),
  openAi: (symbol) => set({ selectedSymbol: symbol, tab: 'ai' }),
  setSnapshot: (snapshot) => set({ snapshot }),
  setEliteAlert: (eliteAlert) => set({ eliteAlert }),
}));
