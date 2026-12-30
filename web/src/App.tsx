import { Suspense, lazy, useCallback, useEffect, useState } from 'react';
import { Flame, X } from 'lucide-react';
import { DeskHeader, useDesk } from './Desk';
import { useAppStore } from './store';
import { M1BurstAlert } from './components/M1BurstAlert';
import { getAccountPayloadError, sendTrade } from './tradeRequests';
import type { MarketSnapshotDto, OpportunityRow } from './types';
import { LoginGate } from './components/LoginGate';
import { PwaInstallBanner } from './components/PwaInstallBanner';
import { RotationConfirmDialog } from './components/RotationConfirmDialog';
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
    authVerified,
    reconciling,
    reconciled,
    accountData,
    snapshot,
    accountVerified,
    accountError,
    offline,
    tab,
    eliteAlert,
    setAuthenticated,
    setAuthVerified,
    setReconciling,
    setReconciled,
    setWsConnected,
    setOffline,
    setTab,
    openChart,
    setSnapshot,
    applyLivePrices,
    setEliteAlert,
  } = useAppStore();

  const desk = useDesk(Boolean(authenticated));
  const [authError, setAuthError] = useState<string | null>(null);
  const [reconcileError, setReconcileError] = useState<string | null>(null);

  const checkAuthStatus = useCallback(async (): Promise<boolean> => {
    try {
      const res = await fetch('/api/auth/status', { cache: 'no-store' });
      if (res.status === 401) {
        setAuthError(null);
        setAuthenticated(false);
        setAuthVerified(false);
        return false;
      }
      if (!res.ok) {
        setAuthVerified(false);
        setAuthError(`Oturum durumu doğrulanamadı (HTTP ${res.status}).`);
        return false;
      }
      const d = await res.json();
      const ok = Boolean(d.authenticated);
      setAuthError(null);
      setAuthenticated(ok);
      setAuthVerified(ok);
      return ok;
    } catch {
      setAuthVerified(false);
      setAuthError('Sunucuya ulaşılamadı. Bağlantınızı kontrol edip tekrar deneyin.');
      return false;
    }
  }, [setAuthenticated, setAuthVerified]);

  const reconcileAfterOnline = useCallback(async () => {
    setReconciling(true);
    setAuthVerified(false);
    setReconciled(false);
    setReconcileError(null);
    try {
      const authed = await checkAuthStatus();
      if (!authed) {
        setReconciled(false);
        setReconcileError('Oturum doğrulanamadı. İşlemler kilitli; tekrar doğrulayın.');
        return;
      }
      window.dispatchEvent(new Event('desk-refresh'));
      const acctSeq = useAppStore.getState().nextAccountSeq();
      const [oppRes, acctRes] = await Promise.allSettled([
        fetch('/api/opportunities', { cache: 'no-store' }).then(async (r) => {
          if (!r.ok) return { ok: false as const, error: `fırsatlar (HTTP ${r.status})` };
          const d: unknown = await r.json().catch(() => null);
          if (!d || typeof d !== 'object' || Array.isArray(d)) {
            return { ok: false as const, error: 'fırsatlar (geçersiz JSON)' };
          }
          return { ok: true as const, data: d as MarketSnapshotDto };
        }),
        fetch('/api/tr/account', { cache: 'no-store' }).then(async (r) => {
          if (!r.ok) return { ok: false as const, error: `hesap (HTTP ${r.status})` };
          const d: unknown = await r.json().catch(() => null);
          const err = getAccountPayloadError(d);
          if (err) {
            return { ok: false as const, error: err };
          }
          return { ok: true as const, data: d as Record<string, unknown> };
        }),
      ]);

      const failures: string[] = [];
      if (oppRes.status !== 'fulfilled') {
        failures.push('fırsatlar (ağ hatası)');
      } else if (!oppRes.value.ok) {
        failures.push(oppRes.value.error);
      } else {
        setSnapshot(oppRes.value.data);
      }

      const applyAcct = useAppStore.getState().applyAccountResult;
      let acctApplied = false;
      if (acctRes.status !== 'fulfilled') {
        const msg = 'hesap (ağ hatası)';
        failures.push(msg);
        acctApplied = applyAcct(acctSeq, false, msg);
      } else if (!acctRes.value.ok) {
        failures.push(acctRes.value.error);
        acctApplied = applyAcct(acctSeq, false, acctRes.value.error);
      } else {
        acctApplied = applyAcct(acctSeq, true, null, acctRes.value.data);
      }

      const latestState = useAppStore.getState();
      if (!acctApplied && (!latestState.accountVerified || Boolean(latestState.accountError))) {
        setReconciled(false);
        setReconcileError(
          `Hesap doğrulaması güncel hata nedeniyle kilitli (${latestState.accountError || 'doğrulanmadı'}). Tekrar doğrulayın.`,
        );
      } else if (failures.length === 0) {
        setReconciled(true);
        setReconcileError(null);
      } else {
        setReconciled(false);
        setReconcileError(`Bağlantı sonrası doğrulama başarısız: ${failures.join(', ')}. İşlemler kilitli.`);
      }
    } finally {
      setReconciling(false);
    }
  }, [checkAuthStatus, setAuthVerified, setReconciling, setReconciled, setSnapshot]);

  useEffect(() => {
    const onOnline = () => {
      setOffline(false);
      void reconcileAfterOnline();
    };
    const onOffline = () => {
      setOffline(true);
      setAuthVerified(false);
      setReconciling(false);
      setReconciled(false);
      setReconcileError(null);
    };
    window.addEventListener('online', onOnline);
    window.addEventListener('offline', onOffline);
    return () => {
      window.removeEventListener('online', onOnline);
      window.removeEventListener('offline', onOffline);
    };
  }, [setOffline, setAuthVerified, setReconciling, setReconciled, reconcileAfterOnline]);

  useEffect(() => {
    void checkAuthStatus();
  }, [checkAuthStatus]);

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

  const [burstSubmitting, setBurstSubmitting] = useState(false);
  const [tradeBanner, setTradeBanner] = useState<{ ok: boolean; text: string } | null>(null);
  const requestRotation = useAppStore((s) => s.requestRotation);

  async function logout() {
    await fetch('/api/auth/logout', { method: 'POST' });
    setAuthenticated(false);
  }

  function quickRotateFromAlert(symbol: string) {
    if (offline || !authVerified || reconciling || !reconciled || !accountVerified || Boolean(accountError)) return;
    setEliteAlert(null);
    requestRotation(symbol);
  }

  if (authenticated === null) {
    return (
      <div className="app-shell flex flex-col items-center justify-center gap-3 bg-[var(--bg)] px-4 text-center text-xs text-[var(--muted)]">
        {authError ? (
          <>
            <p role="alert" className="max-w-sm text-[var(--red)]">{authError}</p>
            <button
              type="button"
              onClick={() => {
                setAuthError(null);
                void checkAuthStatus();
              }}
              className="touch-target rounded-md border border-[var(--border)] bg-[var(--surface)] px-4 py-2 font-semibold text-[var(--text)]"
            >
              Tekrar Dene
            </button>
          </>
        ) : (
          'Bağlanıyor...'
        )}
      </div>
    );
  }

  if (!authenticated) {
    return (
      <LoginGate
        onSuccess={() => {
          setAuthError(null);
          setReconcileError(null);
          setAuthenticated(true);
          setAuthVerified(true);
          setReconciling(false);
          setReconciled(true);
        }}
      />
    );
  }

  return (
    <div className="app-shell flex flex-col bg-[var(--bg)] text-[var(--text)]">
      <DeskHeader control={desk} logout={logout} />

      {offline && (
        <div role="status" className="bg-[#F6465D] px-3 py-1.5 text-center text-xs font-semibold text-white">
          Çevrimdışı mod — internet bağlantısı bekleniyor (işlemler kilitli)
        </div>
      )}

      {!offline && (reconciling || !authVerified || !reconciled) && (
        <div
          role="status"
          className={`px-3 py-1.5 text-center text-xs font-semibold border-b flex flex-wrap items-center justify-center gap-2 ${
            !reconciling && !reconciled
              ? 'bg-[#F6465D]/15 text-[var(--red)] border-[#F6465D]/40'
              : 'bg-[#F0B90B]/20 text-[var(--gold)] border-[#F0B90B]/40'
          }`}
        >
          <span>
            {reconciling
              ? 'Bağlantı yenilendi — oturum ve hesap verileri doğrulanıyor (işlemler geçici kilitli)'
              : reconcileError
                ? reconcileError
                : !authVerified
                  ? 'Oturum henüz doğrulanmadı (işlemler kilitli)'
                  : 'Bağlantı sonrası hesap/fırsat verileri doğrulanamadı (işlemler kilitli)'}
          </span>
          {!reconciling && (
            <button
              type="button"
              onClick={() => void reconcileAfterOnline()}
              className="touch-target shrink-0 rounded border border-current px-2.5 py-0.5 text-xs font-semibold"
            >
              Tekrar Doğrula
            </button>
          )}
        </div>
      )}

      {!offline && authError && (
        <div role="alert" className="mx-3 mt-2 rounded-lg border border-[#F6465D]/45 bg-[#F6465D]/12 px-3 py-2 text-xs text-[var(--red)] flex flex-wrap items-center justify-between gap-2">
          <span className="min-w-0 [overflow-wrap:anywhere]">{authError}</span>
          <button
            type="button"
            onClick={() => void checkAuthStatus()}
            className="touch-target shrink-0 rounded border border-current px-2.5 py-1 text-xs font-semibold"
          >
            Tekrar Dene
          </button>
        </div>
      )}

      {tradeBanner && (
        <div
          className={`mx-3 mt-2 rounded-lg border px-3 py-2 text-xs flex items-center justify-between gap-2 ${
            tradeBanner.ok
              ? 'border-[#0ECB81]/40 bg-[#0ECB81]/15 text-[var(--green)]'
              : 'border-[#F6465D]/40 bg-[#F6465D]/15 text-[var(--red)]'
          }`}
        >
          <span role="status" className="min-w-0 [overflow-wrap:anywhere]">{tradeBanner.text}</span>
          <button type="button" onClick={() => setTradeBanner(null)} className="shrink-0">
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
              disabled={offline || !authVerified || reconciling || !reconciled || !accountVerified || Boolean(accountError)}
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

      {accountData?.configured === true && (
        <M1BurstAlert
          rows={snapshot?.rows ?? []}
          freeTry={typeof accountData.free_try === 'number' ? accountData.free_try : 0}
          isOffline={offline}
          authVerified={authVerified}
          reconciling={reconciling}
          reconciled={reconciled}
          accountVerified={accountVerified}
          accountError={accountError}
          submitting={burstSubmitting}
          onInspectSymbol={openChart}
          onConfirmBuy={async ({ symbol, tryAmount, eventId }) => {
            setBurstSubmitting(true);
            try {
              const result = await sendTrade(
                '/api/tr/buy',
                { symbol, try_amount: tryAmount, event_id: eventId },
                `${symbol} M1 Patlama piyasa alımı borsaya iletildi.`,
              );
              setTradeBanner(result);
              if (result.pending) setTab('tr');
              window.dispatchEvent(new Event('desk-refresh'));
            } finally {
              setBurstSubmitting(false);
            }
          }}
        />
      )}
      <main
        className={`flex-1 w-full min-w-0 mx-auto p-3 pb-24 lg:pb-12 ${
          tab === 'paper' || tab === 'opp' || tab === 'symbols' ? 'max-w-none lg:px-4' :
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
      <RotationConfirmDialog
        onResult={(res) => {
          setTradeBanner(res);
          window.dispatchEvent(new Event('desk-refresh'));
          setTab('tr');
        }}
      />
    </div>
  );
}
export default App;
