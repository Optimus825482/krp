import { AllocationControl } from './AllocationControl';
import { useState } from 'react';
import { Power, RefreshCw, RotateCcw, SlidersHorizontal, X } from 'lucide-react';
import { useAppStore } from '../store';
import type { EntryGateConfig } from '../types';
import { EntryGateSettings } from './EntryGateSettings';

export function PaperView() {
  const snapshot = useAppStore((s) => s.snapshot);
  const setSnapshot = useAppStore((s) => s.setSnapshot);
  const openChart = useAppStore((s) => s.openChart);
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [showCfg, setShowCfg] = useState(false);
  const [scanMsg, setScanMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const [error, setError] = useState<string | null>(null);
  const paper = snapshot?.paper;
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

  return (
    <div className="space-y-3">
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
      {/* 4 KPI Kartı */}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">TOPLAM PORTFÖY BAKİYESİ</div>
          <div className="mt-1 font-mono text-lg font-bold text-[var(--text)]">
            {paper.total_equity_try.toFixed(2)} TL
          </div>
          <div className="mt-1 text-[11px] text-[var(--muted)]">
            Serbest: {paper.cash_try.toFixed(2)} TL · Açık: {paper.open_value_try.toFixed(2)} TL (
            {paper.open_positions.length}/5)
          </div>
        </div>

        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">NET KÂR / ZARAR</div>
          <div
            className={`mt-1 font-mono text-lg font-bold ${
              paper.total_pnl_try >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
            }`}
          >
            {paper.total_pnl_try >= 0 ? '+' : ''}
            {paper.total_pnl_try.toFixed(2)} TL ({paper.total_pnl_pct >= 0 ? '+' : ''}
            {paper.total_pnl_pct.toFixed(2)}%)
          </div>
          <div className="mt-1 text-[11px] text-[var(--muted)]">
            Günlük: {paper.daily_pnl_pct >= 0 ? '+' : ''}
            {paper.daily_pnl_pct.toFixed(2)}%
          </div>
        </div>

        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">BAŞARI & PROFIT FACTOR</div>
          <div className="mt-1 font-mono text-lg font-bold text-[var(--gold)]">
            %{paper.win_rate_pct.toFixed(1)} · PF {paper.profit_factor.toFixed(2)}
          </div>
          <div className="mt-1 text-[11px] text-[var(--muted)]">
            Başarılı: {paper.wins} · Başarısız: {paper.losses}
          </div>
        </div>

        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 flex flex-col justify-between">
          <div className="text-[10px] font-semibold text-[var(--muted)]">OTONOM YÖNETİCİ</div>
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() => postAction('/api/paper/toggle')}
              disabled={busy || scanning}
              className={`touch-target flex-1 rounded-md px-3 py-1.5 text-xs font-semibold flex items-center justify-center gap-1.5 ${
                paper.enabled
                  ? 'bg-[#0ECB81] text-[#0B0E11]'
                  : 'bg-[var(--subbar)] text-[var(--text)] border border-[var(--border)]'
              }`}
            >
              <Power className="w-3.5 h-3.5" />
              {paper.enabled ? 'AÇIK' : 'DURAKLATILDI'}
            </button>
            <button
              type="button"
              onClick={() => void runAutoScan()}
              disabled={busy || scanning || !paper.enabled}
              title={paper.enabled ? 'Fırsat taraması yap ve uygun sembole işlem aç' : 'Önce otonom paper sistemini AÇIK yapın'}
              className="touch-target rounded-md bg-[#F0B90B] px-3 py-1.5 text-xs font-bold text-[#0B0E11] flex items-center gap-1.5 disabled:opacity-45"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${scanning ? 'animate-spin' : ''}`} />
              Tarama Yap
            </button>
            <button
              type="button"
              onClick={() => {
                if (
                  window.confirm(
                    '10K Paper portföyü sıfırlansın mı? Tüm açık pozisyonlar ve işlem geçmişi silinecek.'
                  )
                ) {
                  void postAction('/api/paper/reset');
                }
              }}
              disabled={busy || scanning}
              className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs text-[var(--text)] flex items-center gap-1"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              10K Sıfırla
            </button>
            <button
              type="button"
              onClick={() => setShowCfg((v) => !v)}
              aria-expanded={showCfg}
              className={`touch-target rounded-md border px-2.5 py-1.5 text-xs flex items-center gap-1 ${
                showCfg
                  ? 'border-[#F0B90B] bg-[#F0B90B]/15 text-[var(--gold)]'
                  : 'border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
              }`}
            >
              <SlidersHorizontal className="w-3.5 h-3.5" />
              Eşikler
            </button>
          </div>
        </div>
      </div>

      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <AllocationControl mode="Paper" value={paper.alloc_pct ?? 50} free={paper.cash_try} disabled={busy}
          save={alloc_pct => postAction('/api/paper/allocation', { alloc_pct })} />
      </div>

      {showCfg && (
        <EntryGateSettings
          title="OTONOM PAPER GİRİŞ EŞİKLERİ"
          value={paper.entry_cfg}
          saving={busy}
          onSave={async (cfg: EntryGateConfig) => {
            const ok = await postAction('/api/paper/config', cfg);
            setScanMsg(
              ok
                ? { ok: true, text: 'Otonom paper giriş eşikleri güncellendi.' }
                : { ok: false, text: 'Otonom paper giriş eşikleri kaydedilemedi.' }
            );
          }}
        />
      )}

      {/* Açık Pozisyonlar (Binance TR Tablosu) */}
      <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <div className="border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs font-semibold text-[var(--text)]">
          AÇIK POZİSYONLAR ({paper.open_positions.length}/5)
        </div>
        {paper.open_positions.length === 0 ? (
          <div className="p-4 text-xs text-[var(--muted)]">
            Açık pozisyon yok. V4, uygun fırsatlarda Binance TR alış ve satış kademelerini izler.
          </div>
        ) : (
          <table className="w-full text-left border-collapse text-xs">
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
              </tr>
            </thead>
            <tbody>
              {paper.open_positions.map((pos) => {
                const valNet = pos.qty * pos.live_price * 0.999;
                const pnl = valNet - pos.invested_try;
                const pnlPct = pos.invested_try > 0 ? (pnl / pos.invested_try) * 100 : 0;
                return (
                  <tr key={pos.id} className="hover-row border-b border-[var(--border)]/60 last:border-0">
                    <td
                      onClick={() => openChart(pos.symbol)}
                      className="py-2.5 px-3 font-semibold text-[var(--text)] cursor-pointer"
                    >
                      {pos.symbol}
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
                        {pos.last_exit_label}
                      </span>
                    </td>
                    <td className="py-2.5 px-3 text-right">
                      <button
                        onClick={() => postAction('/api/paper/close', { id: pos.id })}
                        disabled={busy}
                        className="rounded bg-[#F6465D] px-2.5 py-1 text-[11px] font-semibold text-white"
                      >
                        SAT
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </div>

      {/* Kapanan İşlemler */}
      <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <div className="border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs font-semibold text-[var(--text)]">
          KAPANAN İŞLEMLER ({paper.closed_trades.length})
        </div>
        {paper.closed_trades.length === 0 ? (
          <div className="p-4 text-xs text-[var(--muted)]">Henüz kapanan işlem yok.</div>
        ) : (
          <table className="w-full text-left border-collapse text-xs">
            <thead>
              <tr className="border-b border-[var(--border)] text-[var(--muted)]">
                <th className="py-2 px-3">Saat</th>
                <th className="py-2 px-2">Sembol</th>
                <th className="py-2 px-2 text-right">Tutar</th>
                <th className="py-2 px-2 text-right">Net Kâr/Zarar</th>
                <th className="py-2 px-3">Çıkış Nedeni</th>
              </tr>
            </thead>
            <tbody>
              {paper.closed_trades.slice(0, 40).map((t, i) => (
                <tr key={`${t.id}-${t.exit_ts}-${i}`} className="border-b border-[var(--border)]/60 last:border-0">
                  <td className="py-2 px-3 font-mono text-[var(--muted)]">
                    {t.entry_wall}→{t.exit_wall}
                  </td>
                  <td
                    onClick={() => openChart(t.symbol)}
                    className="py-2 px-2 font-semibold text-[var(--text)] cursor-pointer"
                  >
                    {t.symbol}
                  </td>
                  <td className="py-2 px-2 text-right font-mono text-[var(--muted)]">
                    {t.qty_try.toFixed(0)} TL
                  </td>
                  <td
                    className={`py-2 px-2 text-right font-mono font-semibold ${
                      t.net_pnl_try >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                    }`}
                  >
                    {t.net_pnl_try >= 0 ? '+' : ''}
                    {t.net_pnl_try.toFixed(2)} TL ({t.net_pnl_pct >= 0 ? '+' : ''}
                    {t.net_pnl_pct.toFixed(2)}%)
                  </td>
                  <td className="py-2 px-3 text-[var(--muted)]">{t.exit_reason}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
