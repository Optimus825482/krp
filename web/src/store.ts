import { create } from 'zustand';
import type { MarketSnapshotDto, TabKey } from './types';

interface AppStore {
  authenticated: boolean | null;
  wsConnected: boolean;
  offline: boolean;
  tab: TabKey;
  selectedSymbol: string;
  snapshot: MarketSnapshotDto | null;
  setAuthenticated: (v: boolean) => void;
  setWsConnected: (v: boolean) => void;
  setOffline: (v: boolean) => void;
  setTab: (t: TabKey) => void;
  openChart: (symbol: string) => void;
  setSnapshot: (s: MarketSnapshotDto) => void;
}

export const useAppStore = create<AppStore>((set) => ({
  authenticated: null,
  wsConnected: false,
  offline: typeof navigator !== 'undefined' ? !navigator.onLine : false,
  tab: 'opp',
  selectedSymbol: 'HOMETRY',
  snapshot: null,
  setAuthenticated: (authenticated) => set({ authenticated }),
  setWsConnected: (wsConnected) => set({ wsConnected }),
  setOffline: (offline) => set({ offline }),
  setTab: (tab) => set({ tab }),
  openChart: (symbol) => set({ selectedSymbol: symbol, tab: 'chart' }),
  setSnapshot: (snapshot) => set({ snapshot }),
}));
