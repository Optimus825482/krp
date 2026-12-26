import { useEffect, useState } from 'react';
import {
  Activity,
  BarChart3,
  Bot,
  Briefcase,
  CandlestickChart,
  Flame,
  LogOut,
  Settings,
  Wallet,
  Wifi,
  WifiOff,
  X,
} from 'lucide-react';
import { useAppStore } from './store';
import type { MarketSnapshotDto, OpportunityRow, TabKey } from './types';
import { LoginGate } from './components/LoginGate';
import { PwaInstallBanner } from './components/PwaInstallBanner';
import { OpportunityView } from './components/OpportunityView';
import { BinanceTrView } from './components/BinanceTrView';
import { ChartView } from './components/ChartView';
import { PaperView } from './components/PaperView';
import { ReportsMlView } from './components/ReportsMlView';
import { ScannerAiView } from './components/ScannerAiView';
import { SettingsView } from './components/SettingsView';

const DESKTOP_TABS: Array<{ key: TabKey; label: string; icon: typeof Activity }> = [
  { key: 'opp', label: 'Fırsatlar', icon: Activity },
  { key: 'tr', label: 'Binance TR', icon: Wallet },
  { key: 'paper', label: 'Paper 10K', icon: Briefcase },
  { key: 'chart', label: 'Grafik', icon: CandlestickChart },
  { key: 'ai', label: 'Scanner AI', icon: Bot },
  { key: 'ml', label: 'ML / Rapor', icon: BarChart3 },
  { key: 'settings', label: 'Ayarlar', icon: Settings },
];

const MOBILE_BOTTOM_TABS: Array<{ key: TabKey; label: string; icon: typeof Activity }> = [
  { key: 'opp', label: 'Fırsatlar', icon: Activity },
  { key: 'tr', label: 'Binance TR', icon: Wallet },
  { key: 'paper', label: 'Paper', icon: Briefcase },
  { key: 'chart', label: 'Grafik', icon: CandlestickChart },
  { key: 'ai', label: 'AI', icon: Bot },
];

export function App() {
  const {
    authenticated,
    wsConnected,
    offline,
    tab,
    snapshot,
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
      if (timer) window.clearTimeout(timer);
      ws?.close();
    };
  }, [authenticated, setSnapshot, applyLivePrices, setWsConnected, setEliteAlert]);

  const [rotateBanner, setRotateBanner] = useState<{ ok: boolean; text: string } | null>(null);

  async function logout() {
    await fetch('/api/auth/logout', { method: 'POST' });
    setAuthenticated(false);
  }

  async function quickRotateFromAlert(symbol: string) {
    setEliteAlert(null);
    setRotateBanner({
      ok: true,
      text: `${symbol}: açık emirler iptal ediliyor, limit+piyasa satış sonrası alım yapılıyor...`,
    });
    try {
      const res = await fetch('/api/tr/rotate', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ symbol }),
      });
      const d = await res.json().catch(() => ({}));
      setRotateBanner({
        ok: Boolean(d.ok),
        text: d.ok ? d.message : d.error || 'İşlem başarısız',
      });
    } catch {
      setRotateBanner({ ok: false, text: 'Sunucu bağlantı hatası' });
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

  const equity = snapshot?.paper.total_equity_try ?? 10000;
  const pnl = snapshot?.paper.total_pnl_try ?? 0;

  return (
    <div className="app-shell flex flex-col bg-[var(--bg)] text-[var(--text)]">
      {/* Üst Başlık */}
      <header className="sticky top-0 z-20 border-b border-[var(--border)] bg-[var(--header-bg)] backdrop-blur px-3 py-2">
        <div className="max-w-7xl mx-auto flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <img src="/icon-192.png" alt="Logo" className="w-7 h-7 rounded-md" />
            <div>
              <div className="text-xs font-bold tracking-wide text-[var(--text)]">CRYPTO SCANNER PRO</div>
              <div className="text-[10px] text-[var(--muted)]">
                {snapshot?.scanned_at_wall ?? '--:--:--'} · {snapshot?.total_symbols ?? 0} parite · Liq $
                {Math.round(snapshot?.total_short_liq_usdt ?? 0).toLocaleString('tr-TR')}
              </div>
            </div>
          </div>

          <div className="hidden lg:flex items-center gap-1">
            {DESKTOP_TABS.map(({ key, label, icon: Icon }) => (
              <button
                key={key}
                onClick={() => setTab(key)}
                className={`rounded-md px-2.5 py-1.5 text-xs font-medium flex items-center gap-1.5 ${
                  tab === key
                    ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                    : 'text-[var(--muted)] hover:text-[var(--text)]'
                }`}
              >
                <Icon className="w-3.5 h-3.5" />
                {label}
              </button>
            ))}
          </div>

          <div className="flex items-center gap-1.5">
            <div className="hidden sm:block text-right text-[11px] font-mono mr-1">
              <div className="text-[var(--text)]">{equity.toFixed(0)} TL</div>
              <div className={pnl >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                {pnl >= 0 ? '+' : ''}
                {pnl.toFixed(2)} TL
              </div>
            </div>
            <button
              onClick={() => setTab('ml')}
              title="ML / Rapor"
              className={`lg:hidden rounded-md border p-1.5 ${
                tab === 'ml'
                  ? 'border-[#F0B90B] bg-[#F0B90B]/15 text-[var(--gold)]'
                  : 'border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
              }`}
            >
              <BarChart3 className="w-3.5 h-3.5" />
            </button>
            <button
              onClick={() => setTab('settings')}
              title="Ayarlar"
              className={`lg:hidden rounded-md border p-1.5 ${
                tab === 'settings'
                  ? 'border-[#F0B90B] bg-[#F0B90B]/15 text-[var(--gold)]'
                  : 'border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
              }`}
            >
              <Settings className="w-3.5 h-3.5" />
            </button>
            <span
              title={wsConnected ? 'Canlı WS bağlı' : 'Yeniden bağlanıyor'}
              className={`rounded-full p-1.5 ${
                wsConnected ? 'bg-[#0ECB81]/15 text-[var(--green)]' : 'bg-[#F6465D]/15 text-[var(--red)]'
              }`}
            >
              {wsConnected ? <Wifi className="w-3.5 h-3.5" /> : <WifiOff className="w-3.5 h-3.5" />}
            </span>
            <button
              onClick={logout}
              title="Çıkış"
              className="rounded-md border border-[var(--border)] bg-[var(--subbar)] p-1.5 text-[var(--muted)] hover:text-[var(--text)]"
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

      {rotateBanner && (
        <div
          className={`mx-3 mt-2 rounded-lg border px-3 py-2 text-xs flex items-center justify-between gap-2 ${
            rotateBanner.ok
              ? 'border-[#0ECB81]/40 bg-[#0ECB81]/15 text-[var(--green)]'
              : 'border-[#F6465D]/40 bg-[#F6465D]/15 text-[var(--red)]'
          }`}
        >
          <span>{rotateBanner.text}</span>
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
              onClick={() => {
                openChart(eliteAlert.symbol);
                setEliteAlert(null);
              }}
              className="rounded bg-[var(--subbar)] border border-[var(--border)] px-2.5 py-1 text-xs text-[var(--text)]"
            >
              Grafik
            </button>
            <button
              onClick={() => quickRotateFromAlert(eliteAlert.symbol)}
              className="rounded bg-[#0ECB81] px-2.5 py-1 text-xs font-semibold text-[#0B0E11]"
            >
              Hızlı Al
            </button>
            <button onClick={() => setEliteAlert(null)} className="p-1 text-[var(--muted)]">
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>
      )}

      <PwaInstallBanner />

      {/* Ana İçerik */}
      <main
        className={`flex-1 w-full mx-auto p-3 pb-20 lg:pb-4 ${
          tab === 'tr' ? 'max-w-[1600px]' : 'max-w-7xl'
        }`}
      >
        {tab === 'opp' && <OpportunityView />}
        {tab === 'tr' && <BinanceTrView />}
        {tab === 'paper' && <PaperView />}
        {tab === 'chart' && <ChartView />}
        {tab === 'ai' && <ScannerAiView />}
        {tab === 'ml' && <ReportsMlView />}
        {tab === 'settings' && <SettingsView />}
      </main>

      {/* Mobil Alt Navigasyon Barı */}
      <nav
        className="lg:hidden fixed bottom-0 inset-x-0 z-30 border-t border-[var(--border)] bg-[var(--header-bg)] backdrop-blur grid grid-cols-5"
        style={{ paddingBottom: 'env(safe-area-inset-bottom, 0px)' }}
      >
        {MOBILE_BOTTOM_TABS.map(({ key, label, icon: Icon }) => (
          <button
            key={key}
            onClick={() => setTab(key)}
            className={`touch-target flex flex-col items-center justify-center py-2 text-[10px] ${
              tab === key ? 'text-[var(--gold)] font-semibold' : 'text-[var(--muted)]'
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
