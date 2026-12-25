import { useEffect } from 'react';
import {
  Activity,
  BarChart3,
  Bot,
  Briefcase,
  CandlestickChart,
  LogOut,
  Wifi,
  WifiOff,
} from 'lucide-react';
import { useAppStore } from './store';
import type { MarketSnapshotDto, TabKey } from './types';
import { LoginGate } from './components/LoginGate';
import { PwaInstallBanner } from './components/PwaInstallBanner';
import { OpportunityView } from './components/OpportunityView';
import { ChartView } from './components/ChartView';
import { PaperView } from './components/PaperView';
import { ReportsMlView } from './components/ReportsMlView';
import { TrAiView } from './components/TrAiView';

const TABS: Array<{ key: TabKey; label: string; icon: typeof Activity }> = [
  { key: 'opp', label: 'Fırsatlar', icon: Activity },
  { key: 'chart', label: 'Grafik', icon: CandlestickChart },
  { key: 'paper', label: 'Paper 10K', icon: Briefcase },
  { key: 'ml', label: 'ML / Rapor', icon: BarChart3 },
  { key: 'tr_ai', label: 'TR & AI', icon: Bot },
];

export function App() {
  const {
    authenticated,
    wsConnected,
    offline,
    tab,
    snapshot,
    setAuthenticated,
    setWsConnected,
    setOffline,
    setTab,
    setSnapshot,
  } = useAppStore();

  useEffect(() => {
    const onOnline = () => setOffline(false);
    const onOffline = () => setOffline(true);
    window.addEventListener('online', onOnline);
    window.addEventListener('offline', onOffline);
    return () => {
      window.removeEventListener('online', onOnline);
      window.removeEventListener('offline', onOffline);
    };
  }, [setOffline]);

  useEffect(() => {
    fetch('/api/auth/status')
      .then((r) => r.json())
      .then((d) => setAuthenticated(Boolean(d.authenticated)))
      .catch(() => setAuthenticated(false));
  }, [setAuthenticated]);

  useEffect(() => {
    if (!authenticated) return;
    let ws: WebSocket | null = null;
    let timer: number | undefined;
    let closedByClean = false;

    fetch('/api/opportunities')
      .then((r) => (r.ok ? r.json() : null))
      .then((d: MarketSnapshotDto | null) => {
        if (d) setSnapshot(d);
      })
      .catch(() => {});

    function connect() {
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      ws = new WebSocket(`${proto}//${window.location.host}/ws`);
      ws.onopen = () => setWsConnected(true);
      ws.onmessage = (ev) => {
        try {
          const msg = JSON.parse(ev.data);
          if (msg.type === 'snapshot' && msg.snapshot) {
            setSnapshot(msg.snapshot);
          }
        } catch {
          // ignore malformed ws frame
        }
      };
      ws.onclose = () => {
        setWsConnected(false);
        if (!closedByClean) {
          timer = window.setTimeout(connect, 3000);
        }
      };
    }

    connect();
    return () => {
      closedByClean = true;
      if (timer) window.clearTimeout(timer);
      ws?.close();
    };
  }, [authenticated, setSnapshot, setWsConnected]);

  async function logout() {
    await fetch('/api/auth/logout', { method: 'POST' });
    setAuthenticated(false);
  }

  if (authenticated === null) {
    return (
      <div className="app-shell flex items-center justify-center bg-[#0B0E11] text-xs text-[#848E9C]">
        Bağlanıyor...
      </div>
    );
  }

  if (!authenticated) {
    return <LoginGate onSuccess={() => setAuthenticated(true)} />;
  }

  const equity = snapshot?.paper.total_equity_try ?? 10000;
  const pnl = snapshot?.paper.total_pnl_try ?? 0;

  return (
    <div className="app-shell flex flex-col bg-[#0B0E11] text-[#EAECEF]">
      {/* Üst Başlık */}
      <header className="sticky top-0 z-20 border-b border-[#232A35] bg-[#12161C]/95 backdrop-blur px-3 py-2">
        <div className="max-w-7xl mx-auto flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <img src="/icon-192.png" alt="Logo" className="w-7 h-7 rounded-md" />
            <div>
              <div className="text-xs font-bold tracking-wide text-[#EAECEF]">CRYPTO SCANNER PRO</div>
              <div className="text-[10px] text-[#848E9C]">
                {snapshot?.scanned_at_wall ?? '--:--:--'} · {snapshot?.total_symbols ?? 0} parite · Liq $
                {Math.round(snapshot?.total_short_liq_usdt ?? 0).toLocaleString('tr-TR')}
              </div>
            </div>
          </div>

          <div className="hidden md:flex items-center gap-1">
            {TABS.map(({ key, label, icon: Icon }) => (
              <button
                key={key}
                onClick={() => setTab(key)}
                className={`rounded-md px-3 py-1.5 text-xs font-medium flex items-center gap-1.5 ${
                  tab === key
                    ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                    : 'text-[#848E9C] hover:text-[#EAECEF]'
                }`}
              >
                <Icon className="w-3.5 h-3.5" />
                {label}
              </button>
            ))}
          </div>

          <div className="flex items-center gap-2">
            <div className="hidden sm:block text-right text-[11px] font-mono">
              <div className="text-[#EAECEF]">{equity.toFixed(0)} TL</div>
              <div className={pnl >= 0 ? 'text-[#0ECB81]' : 'text-[#F6465D]'}>
                {pnl >= 0 ? '+' : ''}
                {pnl.toFixed(2)} TL
              </div>
            </div>
            <span
              title={wsConnected ? 'Canlı WS bağlı' : 'Yeniden bağlanıyor'}
              className={`rounded-full p-1.5 ${
                wsConnected ? 'bg-[#0ECB81]/15 text-[#0ECB81]' : 'bg-[#F6465D]/15 text-[#F6465D]'
              }`}
            >
              {wsConnected ? <Wifi className="w-3.5 h-3.5" /> : <WifiOff className="w-3.5 h-3.5" />}
            </span>
            <button
              onClick={logout}
              title="Çıkış"
              className="rounded-md border border-[#232A35] bg-[#171C24] p-1.5 text-[#848E9C] hover:text-[#EAECEF]"
            >
              <LogOut className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      </header>

      {offline && (
        <div className="bg-[#F6465D] px-3 py-1.5 text-center text-xs font-semibold text-white">
          Çevrimdışı mod — internet bağlantısı bekleniyor
        </div>
      )}

      <PwaInstallBanner />

      {/* Ana İçerik */}
      <main className="flex-1 max-w-7xl w-full mx-auto p-3 pb-20 md:pb-4">
        {tab === 'opp' && <OpportunityView />}
        {tab === 'chart' && <ChartView />}
        {tab === 'paper' && <PaperView />}
        {tab === 'ml' && <ReportsMlView />}
        {tab === 'tr_ai' && <TrAiView />}
      </main>

      {/* Mobil Alt Navigasyon Barı */}
      <nav
        className="md:hidden fixed bottom-0 inset-x-0 z-30 border-t border-[#232A35] bg-[#12161C]/95 backdrop-blur grid grid-cols-5"
        style={{ paddingBottom: 'env(safe-area-inset-bottom, 0px)' }}
      >
        {TABS.map(({ key, label, icon: Icon }) => (
          <button
            key={key}
            onClick={() => setTab(key)}
            className={`touch-target flex flex-col items-center justify-center py-2 text-[10px] ${
              tab === key ? 'text-[#F0B90B] font-semibold' : 'text-[#848E9C]'
            }`}
          >
            <Icon className="w-4 h-4 mb-0.5" />
            <span>{label}</span>
          </button>
        ))}
      </nav>
    </div>
  );
}
export default App;
