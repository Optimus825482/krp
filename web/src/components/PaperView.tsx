import { AllocationControl } from './AllocationControl';
import { useEffect, useRef, useState } from 'react';
import { Settings, X } from 'lucide-react';
import { useAppStore } from '../store';
import type { PaperDiagnostics } from '../types';
import { EntryGateSettings } from './EntryGateSettings';

const signed = (amount: number, digits = 2) => `${amount >= 0 ? '+' : ''}${amount.toFixed(digits)}`;
/** Agresif mod geri sayım süresi (sn) ayarlardan gelir; varsayılan 60. */
const AGGRESSIVE_HOLD_DEFAULT = 60;
/** Agresif kalan saniye: "Süre Uzat" ile hold_ts sıfırlanır. */
const aggressiveLeftSec = (
  entryTs: number,
  holdTs: number | null | undefined,
  nowSec: number,
  holdSec: number,
) => Math.max(0, holdSec - (nowSec - (holdTs ?? entryTs)));
const pnlColor = (amount: number) => amount >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]';

const decisionLabels: Record<string, string> = {
  V4_WATCH: 'Fiyat ve derinlik bekleniyor',
  AGRESIF_WATCH: 'Agresif aday · anlık fiyat bekleniyor (alıcı desteği aranmaz)',
  AGRESIF_PASIF: 'Agresif modda seçilmedi',
  AGRESIF_STAGGER: 'Agresif dilim · sıradaki giriş için kısa bekleme',
  QUOTE_WAIT: 'Güncel defter verisi bekleniyor',
  DEPTH_OR_EDGE_WAIT: 'Derinlik veya tahmin eşiği bekleniyor',
  V4_FILTER: 'Giriş filtresi',
  OPEN_LIMIT: 'Pozisyon sınırı',
  OPEN_POSITION: 'Pozisyon zaten açık',
  COOLDOWN: 'Bekleme süresi',
  DUPLICATE_EVENT: 'Sinyal daha önce işlendi',
  INSUFFICIENT_CASH: 'Yetersiz bakiye',
  BELOW_MIN_SIZE: 'Minimum tutarın altında',
  STALE_SCAN: 'Tarama güncel değil',
  STALE_SNAPSHOT: 'Fiyat güncel değil',
  EDGE_BELOW_COST: 'Maliyet eşiğinin altında',
  DISABLED: 'Otonom işlem kapalı',
};

const decisionLabel = (reason: string) => decisionLabels[reason] ?? reason.replaceAll('_', ' ');

function DecisionSummary({ details }: { details: PaperDiagnostics }) {
  const reasons = Object.entries(details.first_reasons).sort((a, b) => b[1] - a[1]);
  return (
    <div className="space-y-2 border-t border-[var(--border)] p-3 text-sm text-[var(--muted)]">
      <p>{details.regime} · {details.candidates} aday · {details.pending_v4} takipte · {details.opened} giriş</p>
      {reasons.length > 0 && (
        <dl className="grid w-fit grid-cols-[minmax(0,1fr)_auto] gap-x-5 gap-y-1">
          {reasons.map(([key, count]) => (
            <div key={key} className="contents">
              <dt>{decisionLabel(key)}</dt>
              <dd className="text-right tabular-nums">{count}</dd>
            </div>
          ))}
        </dl>
      )}
      {details.example && <p className="whitespace-pre-line"><strong>{details.example[0]}</strong> · {decisionLabel(details.example[1])}</p>}
    </div>
  );
}

export function PaperView() {
  const snapshot = useAppStore((s) => s.snapshot);
  const setSnapshot = useAppStore((s) => s.setSnapshot);
  const openChart = useAppStore((s) => s.openChart);
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [showAllocation, setShowAllocation] = useState(false);
  const offline = useAppStore((s) => s.offline);
  const [scanMsg, setScanMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const [error, setError] = useState<string | null>(null);
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));
  const [menu, setMenu] = useState<{ id: number; x: number; y: number } | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const paper = snapshot?.paper;
  const aggressiveOn = Boolean(paper?.entry_cfg?.aggressive);
  const aggressiveHoldSec = paper?.entry_cfg?.aggressive_hold_sec ?? AGGRESSIVE_HOLD_DEFAULT;

  // Agresif geri sayım sayacı saniyede bir yenilenir (açık pozisyon varken).
  useEffect(() => {
    if (!aggressiveOn || !paper?.open_positions.length) return;
    setNowSec(Math.floor(Date.now() / 1000));
    const t = window.setInterval(() => setNowSec(Math.floor(Date.now() / 1000)), 500);
    return () => window.clearInterval(t);
  }, [aggressiveOn, paper?.open_positions.length]);

  useEffect(() => {
    if (!menu) return;
    const close = (e: Event) => {
      if (menuRef.current && e.target instanceof Node && menuRef.current.contains(e.target)) return;
      setMenu(null);
    };
    window.addEventListener('pointerdown', close);
    window.addEventListener('keydown', close);
    return () => {
      window.removeEventListener('pointerdown', close);
      window.removeEventListener('keydown', close);
    };
  }, [menu]);
  if (!paper) {
    return (
      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 text-xs text-[var(--muted)]">
        Paper portföy verisi bekleniyor...
      </div>
    );
  }

  async function postAction(path: string, body?: unknown): Promise<boolean> {
    if (useAppStore.getState().offline || (typeof navigator !== 'undefined' && navigator.onLine === false)) {
      setError('Çevrimdışı: İnternet bağlantısı yok. Paper işlem gönderilmedi.');
      return false;
    }
    if (busy) return false;
    setBusy(true);
    setError(null);
    try {
      const res = await fetch(path, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: body ? JSON.stringify(body) : undefined,
      });
      if (!res.ok) {
        const errData = await res.json().catch(() => null);
        setError(errData?.error || `İşlem başarısız oldu (HTTP ${res.status}).`);
        return false;
      }
      const nextPaper = await res.json();
      const latest = useAppStore.getState().snapshot;
      if (latest) {
        setSnapshot({ ...latest, paper: nextPaper });
      }
      return true;
    } catch {
      setError('İşlem doğrulanamadı. Tekrar denemeden önce portföyü kontrol edin.');
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function runAutoScan() {
    if (useAppStore.getState().offline || (typeof navigator !== 'undefined' && navigator.onLine === false)) {
      setError('Çevrimdışı: İnternet bağlantısı yok. Paper taraması gönderilmedi.');
      return;
    }
    if (busy || scanning || !paper?.enabled) return;
    setScanning(true);
    setError(null);
    setScanMsg(null);
    try {
      const res = await fetch('/api/paper/scan', { method: 'POST' });
      const data = await res.json().catch(() => ({}));
      if (!res.ok || data.ok === false) {
        setScanMsg({ ok: false, text: data.error || 'Otonom paper taraması başarısız oldu.' });
        return;
      }
      const latest = useAppStore.getState().snapshot;
      if (latest && data.paper) {
        setSnapshot({ ...latest, paper: data.paper });
      }
      setScanMsg({ ok: true, text: data.message || 'Tarama tamamlandı.' });
    } catch {
      setScanMsg({ ok: false, text: 'Tarama sunucusuna ulaşılamadı.' });
    } finally {
      setScanning(false);
    }
  }

  const recentTrades = paper.closed_trades.slice(0, 200);
  const lastClose = recentTrades[0];
  const unrealized = paper.unrealized_pnl_try
    ?? (paper.open_value_try - paper.open_positions.reduce((sum, pos) => sum + pos.invested_try, 0));
  const realized = paper.realized_pnl_try ?? (paper.total_pnl_try - unrealized);

  return (
    <div className="paper-desk space-y-4">
      {error && <p role="alert" className="text-sm text-red-400">{error}</p>}
      {scanMsg && (
        <div
          className={`rounded-lg border px-3 py-2 text-xs flex items-center justify-between gap-2 ${
            scanMsg.ok
              ? 'border-[#0ECB81]/40 bg-[#0ECB81]/15 text-[var(--green)]'
              : 'border-[#F6465D]/40 bg-[#F6465D]/15 text-[var(--red)]'
          }`}
        >
          <span role="status">{scanMsg.text}</span>
          <button type="button" onClick={() => setScanMsg(null)} aria-label="Kapat">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}
      <div className="paper-summary">
        <div className="paper-kpi">
          <h2>Toplam portföy bakiyesi</h2>
          <p className="paper-kpi-value">{paper.total_equity_try.toFixed(2)} TL</p>
          <p>Serbest: {paper.cash_try.toFixed(2)} TL · Açık: {paper.open_value_try.toFixed(2)} TL ({paper.open_positions.length}/5)</p>
        </div>
        <div className="paper-kpi">
          <h2>Anlık toplam kâr / zarar (net)</h2>
          <p className={`paper-kpi-value ${pnlColor(paper.total_pnl_try)}`}>{signed(paper.total_pnl_try)} TL ({signed(paper.total_pnl_pct)}%)</p>
          <p>Kapalı: {signed(realized)} TL · Açık: {signed(unrealized)} TL</p>
        </div>
        <div className="paper-kpi">
          <h2>Başarı oranı &amp; işlem sayısı</h2>
          <p className={`paper-kpi-value ${paper.win_rate_pct >= 50 ? 'text-[var(--green)]' : 'text-[var(--gold)]'}`}>
            %{paper.win_rate_pct.toFixed(1)} Başarı · PF {paper.profit_factor.toFixed(2)}
          </p>
          <p>Başarılı: {paper.wins} · Başarısız: {paper.losses} · Toplam: {paper.statistics_count ?? recentTrades.length}</p>
        </div>
        <div className="paper-kpi paper-manager" data-running={paper.enabled}>
          <h2>Otonom yönetici</h2>
          <div className="paper-actions">
            <button
              type="button"
              aria-pressed={paper.enabled}
              onClick={() => void postAction('/api/paper/toggle')}
              disabled={busy || scanning || offline}
              className="touch-target"
            >
              OTONOM: {paper.enabled ? 'AÇIK' : 'KAPALI'}
            </button>
            <button
              type="button"
              onClick={() => void runAutoScan()}
              disabled={busy || scanning || offline || !paper.enabled}
              className="touch-target paper-scan"
            >
              {scanning ? 'Taranıyor…' : 'Tarama Yap'}
            </button>
            <button
              type="button"
              onClick={() => {
                if (window.confirm('10K Paper portföyü sıfırlansın mı? Tüm açık pozisyonlar ve işlem geçmişi silinecek.')) {
                  void postAction('/api/paper/reset');
                }
              }}
              disabled={busy || scanning || offline}
              className="touch-target"
            >
              10K Sıfırla
            </button>
          </div>
          <div className="paper-actions">
            <button
              type="button"
              aria-expanded={showAllocation}
              aria-controls="paper-allocation"
              onClick={() => setShowAllocation(value => !value)}
              className="touch-target"
            >
              <Settings size={13} aria-hidden="true" /> Paper Ayarları
            </button>
          </div>
          <p className="text-[var(--muted)]">
            Günlük: {signed(paper.daily_pnl_pct)}%
            {lastClose && ` · Kapatıldı: ${lastClose.symbol} (${signed(lastClose.net_pnl_try)} TL / ${signed(lastClose.net_pnl_pct)}%)`}
          </p>
        </div>
      </div>

      {showAllocation && (
        <div id="paper-allocation" className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <AllocationControl mode="Paper" value={paper.alloc_pct ?? 50} free={paper.cash_try}
            disabled={busy || scanning || offline}
            save={alloc_pct => postAction('/api/paper/allocation', { alloc_pct })} />
        </div>
      )}

      <div className="paper-context space-y-2">
        {paper.shadow && !aggressiveOn && (
          <p className="text-sm">
            Gölge · {paper.shadow.open} açık gözlem · {paper.shadow.closed} kapanmış etiket · {paper.shadow.censored} takip süresi aşımı
            {paper.shadow.last_net_pct != null && ` · son net %${signed(paper.shadow.last_net_pct, 3)}`}
          </p>
        )}
        <details>
          <summary className="touch-target cursor-pointer content-center px-2 py-1">
            {aggressiveOn ? 'Son Paper kararı' : 'Son Paper kararı ve gölge deney'}
          </summary>
          {paper.diagnostics ? <DecisionSummary details={paper.diagnostics} /> : (
            <p className="p-2 text-sm text-[var(--muted)]">Tanılama verisi tarama sonrası görünür.</p>
          )}
        </details>
        <details className="paper-settings">
          <summary className="touch-target cursor-pointer content-center px-3 py-2 text-sm text-[var(--gold)]">Otonom Paper Giriş Eşikleri</summary>
          <EntryGateSettings
            title="OTONOM PAPER GİRİŞ EŞİKLERİ"
            value={paper.entry_cfg}
            saving={busy || scanning || offline}
            onSave={async cfg => {
              const ok = await postAction('/api/paper/config', cfg);
              setScanMsg(
                ok
                  ? { ok: true, text: 'Otonom Paper giriş eşikleri güncellendi.' }
                  : { ok: false, text: 'Otonom Paper giriş eşikleri kaydedilemedi.' }
              );
            }}
          />
        </details>
      </div>

      <section aria-label="Açık Paper pozisyonları" className="paper-table">
        <h2 className="sr-only">Açık pozisyonlar ({paper.open_positions.length}/5)</h2>
        {paper.open_positions.length === 0 ? (
          <div className="p-4 text-xs text-[var(--muted)]">
            Açık pozisyon yok. V4, uygun fırsatlarda Binance TR alış ve satış kademelerini izler.
          </div>
        ) : (
          <div className="paper-table-scroll" tabIndex={0} role="region" aria-label="Açık pozisyonlar">
            <table className="paper-open-table text-left">
              <thead>
                <tr className="border-b border-[var(--border)] text-[var(--muted)]">
                  <th className="py-2 px-3">VARLIK</th>
                  <th className="py-2 px-2 text-right">MİKTAR</th>
                  <th className="py-2 px-2 text-right">ORT. MALİYET</th>
                  <th className="py-2 px-2 text-right">ANLIK</th>
                  <th className="py-2 px-2 text-right">DEĞER (TRY)</th>
                  <th className="py-2 px-2 text-right">KÂR / ZARAR</th>
                  <th className="py-2 px-2">ÇIKIŞ SİNYALİ</th>
                  <th className="py-2 px-3 text-right">İŞLEM</th>
                  {aggressiveOn && <th className="py-2 px-3 text-right">KALAN</th>}
                </tr>
              </thead>
              <tbody>
                {paper.open_positions.map((pos) => {
                  const valNet = pos.qty * pos.live_price * 0.999;
                  const pnl = valNet - pos.invested_try;
                  const pnlPct = pos.invested_try > 0 ? (pnl / pos.invested_try) * 100 : 0;
                  return (
                    <tr
                      key={pos.id}
                      className="hover-row border-b border-[var(--border)]/60 last:border-0"
                      onContextMenu={(e) => {
                        if (!aggressiveOn) return;
                        e.preventDefault();
                        setMenu({ id: pos.id, x: e.clientX, y: e.clientY });
                      }}
                    >
                      <td className="py-2 px-3">
                        <button className="touch-target font-medium" type="button" onClick={() => openChart(pos.symbol)}>
                          {pos.symbol.replace(/_?TRY$/, '')}
                        </button>
                        {(() => {
                          const marks: string[] = [];
                          if (pos.entry_reason?.startsWith('AGRESİF')) {
                            const peakNet =
                              pos.invested_try > 0
                                ? (pos.qty * pos.peak_price * 0.999 / pos.invested_try - 1) * 100
                                : 0;
                            if (peakNet >= 1.5) marks.push('BE');
                            if (peakNet >= 1.8) marks.push('TRAIL');
                          } else {
                            const peakGross =
                              pos.entry_price > 0 ? (pos.peak_price / pos.entry_price - 1) * 100 : 0;
                            const beTrigger = paper?.entry_cfg?.paper_be_trigger_pct ?? 1.8;
                            const trailTrigger =
                              paper?.entry_cfg?.paper_trail_trigger_pct ?? 1.9;
                            if (pos.be_floor_price > 0 || peakGross >= beTrigger) marks.push('BE');
                            if (peakGross >= trailTrigger) marks.push('TRAIL');
                          }
                          return marks.map((mark) => (
                            <span
                              key={mark}
                              className={`ml-1 inline-block rounded px-1.5 py-0.5 text-[9px] font-semibold ${
                                mark === 'BE'
                                  ? 'bg-[#0ECB81]/15 text-[var(--green)]'
                                  : 'bg-[#F0B90B]/15 text-[var(--gold)]'
                              }`}
                            >
                              {mark}
                            </span>
                          ));
                        })()}
                      </td>
                      <td className="py-2.5 px-2 text-right font-mono text-[var(--muted)]">
                        {pos.qty.toFixed(2)}
                      </td>
                      <td className="py-2.5 px-2 text-right font-mono text-[var(--muted)]">
                        {pos.entry_price.toFixed(4)}
                      </td>
                      <td className="py-2.5 px-2 text-right font-mono text-[var(--text)]">
                        {pos.live_price.toFixed(4)}
                      </td>
                      <td className="py-2.5 px-2 text-right font-mono text-[var(--text)]">
                        {valNet.toFixed(2)}
                      </td>
                      <td
                        className={`py-2.5 px-2 text-right font-mono font-semibold ${
                          pnl >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                        }`}
                      >
                        {pnl >= 0 ? '+' : ''}
                        {pnl.toFixed(2)} ({pnlPct >= 0 ? '+' : ''}
                        {pnlPct.toFixed(2)}%)
                      </td>
                      <td className="py-2.5 px-2">
                        <span
                          className={`inline-block rounded px-2 py-0.5 text-[11px] font-medium ${
                            pos.last_exit_score >= 64
                              ? 'bg-[#F6465D]/15 text-[var(--red)]'
                              : pos.last_exit_score >= 45
                                ? 'bg-[#F0B90B]/15 text-[var(--gold)]'
                                : 'bg-[#0ECB81]/15 text-[var(--green)]'
                          }`}
                        >
                          {pos.entry_reason?.startsWith('V4 ') || pos.entry_reason?.startsWith('Fırsat V4')
                            ? `V4 net ${signed(pnlPct)}%`
                            : pos.last_exit_label || '—'}
                        </span>
                      </td>
                      <td className="py-2.5 px-3 text-right">
                        <button
                          type="button"
                          onClick={() => postAction('/api/paper/close', { id: pos.id })}
                          aria-label={`${pos.symbol} Paper pozisyonunu sat`}
                          disabled={busy || scanning || offline}
                          className="touch-target rounded bg-[#ce3150] px-2.5 py-1 text-[11px] text-white disabled:opacity-55"
                        >
                          SAT
                        </button>
                      </td>
                      {aggressiveOn && (
                        <td className="py-2.5 px-3 text-right">
                          {pos.entry_reason?.startsWith('AGRESİF') ? (
                            (() => {
                              const left = aggressiveLeftSec(
                                pos.entry_ts,
                                pos.hold_ts,
                                nowSec,
                                aggressiveHoldSec,
                              );
                              return (
                                <span
                                  title={`Agresif ${aggressiveHoldSec} sn geri sayım · satıra sağ tıkla: Süre Uzat`}
                                  className={`inline-block min-w-[46px] rounded px-2 py-0.5 text-right font-mono text-[11px] ${
                                    left <= 10
                                      ? 'bg-[#F6465D]/15 text-[var(--red)]'
                                      : 'bg-[#F0B90B]/15 text-[var(--gold)]'
                                  }`}
                                >
                                  {left}s
                                </span>
                              );
                            })()
                          ) : (
                            <span className="font-mono text-[11px] text-[var(--muted)]">—</span>
                          )}
                        </td>
                      )}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {menu && (
        <div
          ref={menuRef}
          role="menu"
          aria-label="Açık pozisyon işlemleri"
          style={{ position: 'fixed', left: menu.x, top: menu.y, zIndex: 60 }}
          className="min-w-[190px] overflow-hidden rounded-lg border border-[var(--border)] bg-[var(--surface)] py-1 text-xs shadow-lg"
        >
          <button
            type="button"
            role="menuitem"
            disabled={busy || scanning || offline}
            className="block w-full px-3 py-2 text-left hover:bg-[var(--subbar)] disabled:opacity-50"
            onClick={async () => {
              const id = menu.id;
              setMenu(null);
              await postAction('/api/paper/extend', { id });
            }}
          >
            ⏱ Süre Uzat (60 sn)
          </button>
          <button
            type="button"
            role="menuitem"
            disabled={busy || scanning || offline}
            className="block w-full px-3 py-2 text-left text-[var(--red)] hover:bg-[var(--subbar)] disabled:opacity-50"
            onClick={async () => {
              const id = menu.id;
              setMenu(null);
              await postAction('/api/paper/close', { id });
            }}
          >
            SAT (elle kapat)
          </button>
          <button
            type="button"
            role="menuitem"
            className="block w-full px-3 py-2 text-left hover:bg-[var(--subbar)]"
            onClick={() => {
              const id = menu.id;
              const pos = paper.open_positions.find((x) => x.id === id);
              setMenu(null);
              if (pos) openChart(pos.symbol);
            }}
          >
            Grafiği Aç
          </button>
        </div>
      )}

      <section aria-labelledby="paper-closed-title" className="paper-table">
        <h2 id="paper-closed-title" className="px-3 pt-3 text-sm">
          KAPANAN İŞLEMLER ({paper.statistics_count ?? recentTrades.length}) · Net komisyon düşülmüş
        </h2>
        {recentTrades.length === 0 ? (
          <div className="p-4 text-sm text-[var(--muted)]">Henüz kapanan işlem yok.</div>
        ) : (
          <div className="paper-table-scroll" tabIndex={0} role="region" aria-labelledby="paper-closed-title">
            <table className="paper-closed-table text-left">
              <thead>
                <tr className="border-b border-[var(--border)] text-[var(--muted)]">
                  <th className="py-2 px-3">Saat</th>
                  <th className="py-2 px-2">Sembol</th>
                  <th className="py-2 px-2">Tutar</th>
                  <th className="py-2 px-2">Giriş → Çıkış</th>
                  <th className="py-2 px-2">Net Kâr/Zarar</th>
                  <th className="py-2 px-2">Süre</th>
                  <th className="py-2 px-3">Çıkış Nedeni</th>
                </tr>
              </thead>
              <tbody>
                {recentTrades.map((t, i) => (
                  <tr key={`${t.id}-${t.exit_ts}-${i}`} className="border-b border-[var(--border)]/60 last:border-0">
                    <td className="py-2 px-3 font-mono text-[var(--muted)]">
                      {t.entry_wall}→{t.exit_wall}
                    </td>
                    <td className="py-1 px-2">
                      <button className="touch-target font-medium" type="button" onClick={() => openChart(t.symbol)}>{t.symbol}</button>
                    </td>
                    <td className="py-1 px-2 font-mono text-[var(--muted)]">
                      {t.qty_try.toFixed(0)} TL
                    </td>
                    <td className="py-1 px-2 font-mono text-[var(--muted)]">
                      {t.entry_price.toFixed(4)} → {t.exit_price.toFixed(4)}
                    </td>
                    <td
                      className={`py-1 px-2 font-mono ${
                        t.net_pnl_try >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                      }`}
                    >
                      {t.net_pnl_try >= 0 ? '+' : ''}
                      {t.net_pnl_try.toFixed(2)} TL ({t.net_pnl_pct >= 0 ? '+' : ''}
                      {t.net_pnl_pct.toFixed(2)}%)
                    </td>
                    <td className="py-1 px-2 text-[var(--muted)]">{Math.floor(t.hold_sec / 60)} dk</td>
                    <td className="py-1 px-3 text-[var(--muted)]">{t.exit_reason}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
