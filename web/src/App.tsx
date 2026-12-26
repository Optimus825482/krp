import { Suspense, lazy, useEffect, useState } from 'react';
import { Flame, X } from 'lucide-react';
import { DeskHeader, useDesk } from './Desk';
import { useAppStore } from './store';
import { confirmRotation, sendRotation } from './tradeRequests';
import type { MarketSnapshotDto, OpportunityRow } from './types';
import { LoginGate } from './components/LoginGate';
import { PwaInstallBanner } from './components/PwaInstallBanner';
import { OpportunityView } from './components/OpportunityView';
import { BinanceTrView } from './components/BinanceTrView';
import { PaperView } from './components/PaperView';
import { ScannerAiView } from './components/ScannerAiView';
import { SettingsView } from './components/SettingsView';

const ChartView = lazy(() => import('./components/ChartView').then((m) => ({ default: m.ChartView })));
const ReportsMlView = lazy(() => import('./components/ReportsMlView').then((m) => ({ default: m.ReportsMlView })));
const SymbolsView = lazy(() => import('./components/SymbolsView'));
const TechnicalView = lazy(() => import('./components/TechnicalView'));

export function App() {
  const {
    authenticated,
    offline,
    tab,
    eliteAlert,
    setAuthenticated,
    setWsConnected,
    setOffline,
    setTab,
    openChart,
    setSnapshot,
    applyLivePrices,
    setEliteAlert,
  } = useAppStore();

  const desk = useDesk(Boolean(authenticated));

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

    const loadOpportunities = () => {
      fetch('/api/opportunities', { cache: 'no-store' })
        .then((r) => (r.ok ? r.json() : null))
        .then((d: MarketSnapshotDto | null) => {
          if (d) setSnapshot(d);
        })
        .catch(() => {});
    };

    loadOpportunities();
    window.addEventListener('desk-refresh', loadOpportunities);

    function connect() {
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      ws = new WebSocket(`${proto}//${window.location.host}/ws`);
      ws.onopen = () => setWsConnected(true);
      ws.onmessage = (ev) => {
        try {
          const msg = JSON.parse(ev.data);
          if (msg.type === 'snapshot' && msg.snapshot) {
            setSnapshot(msg.snapshot);
          } else if (msg.type === 'prices' && msg.prices) {
            applyLivePrices(msg.prices as Record<string, number>);
          } else if (msg.type === 'elite_alert' && msg.row) {
            const row = msg.row as OpportunityRow;
            setEliteAlert(row);
            if (typeof Notification !== 'undefined' && Notification.permission === 'granted') {
              new Notification(`ELİT FIRSAT: ${row.symbol}`, {
                body: `Skor ${row.final_score.toFixed(0)} · ML15 ${row.pred_15m_pct >= 0 ? '+' : ''}${row.pred_15m_pct.toFixed(2)}% · Liq $${Math.round(row.short_liq_usdt)}`,
                icon: '/icon-192.png',
              });
            }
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
      window.removeEventListener('desk-refresh', loadOpportunities);
      if (timer) window.clearTimeout(timer);
      ws?.close();
    };
  }, [authenticated, setSnapshot, applyLivePrices, setWsConnected, setEliteAlert]);

  const [rotateBanner, setRotateBanner] = useState<{ ok: boolean; text: string } | null>(null);
  const [rotating, setRotating] = useState(false);

  async function logout() {
    await fetch('/api/auth/logout', { method: 'POST' });
    setAuthenticated(false);
  }

  async function quickRotateFromAlert(symbol: string) {
    if (rotating || !confirmRotation(symbol)) return;
    setEliteAlert(null);
    setRotating(true);
    setRotateBanner({
      ok: true,
      text: `${symbol} rotasyonu yürütülüyor…`,
    });
    try {
      setRotateBanner(await sendRotation(symbol));
    } finally {
      setRotating(false);
    }
    setTab('tr');
  }

  if (authenticated === null) {
    return (
      <div className="app-shell flex items-center justify-center bg-[var(--bg)] text-xs text-[var(--muted)]">
        Bağlanıyor...
      </div>
    );
  }

  if (!authenticated) {
    return <LoginGate onSuccess={() => setAuthenticated(true)} />;
  }

  return (
    <div className="app-shell flex flex-col bg-[var(--bg)] text-[var(--text)]">
      <DeskHeader control={desk} logout={logout} />

      {offline && (
        <div className="bg-[#F6465D] px-3 py-1.5 text-center text-xs font-semibold text-white">
          Çevrimdışı mod — internet bağlantısı bekleniyor
        </div>
      )}

      {rotateBanner && (
        <div
          className={`mx-3 mt-2 rounded-lg border px-3 py-2 text-xs flex items-center justify-between gap-2 ${
            rotateBanner.ok
              ? 'border-[#0ECB81]/40 bg-[#0ECB81]/15 text-[var(--green)]'
              : 'border-[#F6465D]/40 bg-[#F6465D]/15 text-[var(--red)]'
          }`}
        >
          <span role="status" className="min-w-0 [overflow-wrap:anywhere]">{rotateBanner.text}</span>
          <button type="button" onClick={() => setRotateBanner(null)} className="shrink-0">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {eliteAlert && (
        <div className="mx-3 mt-2 rounded-lg border border-[#F0B90B] bg-[#F0B90B]/15 px-3 py-2 flex flex-wrap items-center justify-between gap-2 text-xs">
          <div className="flex items-center gap-2 text-[var(--text)]">
            <Flame className="w-4 h-4 text-[var(--gold)] shrink-0" />
            <span>
              <strong>ELİT FIRSAT: {eliteAlert.symbol}</strong> · Skor {eliteAlert.final_score.toFixed(0)} · ML15{' '}
              {eliteAlert.pred_15m_pct >= 0 ? '+' : ''}
              {eliteAlert.pred_15m_pct.toFixed(2)}% · Liq ${Math.round(eliteAlert.short_liq_usdt)}
            </span>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => {
                openChart(eliteAlert.symbol);
                setEliteAlert(null);
              }}
              className="touch-target rounded bg-[var(--subbar)] border border-[var(--border)] px-2.5 py-1 text-xs text-[var(--text)]"
            >
              Grafik
            </button>
            <button
              type="button"
              onClick={() => quickRotateFromAlert(eliteAlert.symbol)}
              disabled={rotating}
              className="touch-target rounded bg-[#0ECB81] px-2.5 py-1 text-xs font-semibold text-[#0B0E11] disabled:opacity-50"
            >
              Hızlı Al
            </button>
            <button type="button" onClick={() => setEliteAlert(null)} className="touch-target p-1 text-[var(--muted)]">
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>
      )}

      <PwaInstallBanner />

      <main
        className={`flex-1 w-full mx-auto p-3 pb-24 lg:pb-12 ${
          tab === 'tr' ? 'max-w-[1600px]' : 'max-w-7xl'
        }`}
      >
        <Suspense
          fallback={
            <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-6 text-center text-xs text-[var(--muted)]">
              Görünüm yükleniyor...
            </div>
          }
        >
          {tab === 'opp' && <OpportunityView />}
          {tab === 'tr' && <BinanceTrView />}
          {tab === 'paper' && <PaperView />}
          {tab === 'chart' && <ChartView />}
          {tab === 'technical' && <TechnicalView />}
          {tab === 'symbols' && <SymbolsView />}
          {tab === 'ai' && <ScannerAiView />}
          {tab === 'reports' && <ReportsMlView mode="reports" />}
          {tab === 'ml' && <ReportsMlView mode="ml" />}
          {tab === 'settings' && <SettingsView control={desk} />}
        </Suspense>
      </main>
    </div>
  );
}
export default App;
