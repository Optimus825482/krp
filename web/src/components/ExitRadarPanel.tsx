import { useEffect, useMemo } from 'react';
import { AlertTriangle, CheckCircle2, Flame, ShieldAlert } from 'lucide-react';
import {
  evaluateExitRadarWarnings,
  loadExitRadarState,
  saveExitRadarState,
  type ExitRadarMarketRow,
  type ExitRadarStopInput,
  type RealAccountPositionInput,
} from './alertsCore';

interface ExitRadarPanelProps {
  positions: ReadonlyArray<RealAccountPositionInput>;
  livePrices: Record<string, number>;
  marketRows: ReadonlyMap<string, ExitRadarMarketRow>;
  stops: ReadonlyMap<string, ExitRadarStopInput>;
  updatedAtWall?: string;
  onInspectSymbol?: (symbol: string) => void;
}

function fmtPx(px: number): string {
  if (!(px > 0)) return '—';
  if (px < 0.1) return px.toFixed(6);
  if (px < 1) return px.toFixed(5);
  if (px < 100) return px.toFixed(4);
  return px.toFixed(2);
}

/**
 * Gerçek Binance TR hesabı için Çıkış Radarı.
 * Yalnızca `positions` (gerçek hesap bakiyeleri) ve canlı fiyatları kullanır; paper pozisyonları almaz.
 * Pozisyon kapandığında ilgili tepe ve uyarı kayıtları otomatik temizlenir.
 */
export function ExitRadarPanel({
  positions,
  livePrices,
  marketRows,
  stops,
  updatedAtWall,
  onInspectSymbol,
}: ExitRadarPanelProps) {
  const nowWall =
    updatedAtWall && updatedAtWall.trim().length > 0
      ? updatedAtWall
      : new Date().toLocaleTimeString('tr-TR', { hour: '2-digit', minute: '2-digit', second: '2-digit' });

  const { warnings, nextPeakMap, nextAlertTimes, nextAlertTimestamps } = useMemo(() => {
    const persisted = loadExitRadarState();
    return evaluateExitRadarWarnings({
      positions,
      livePrices,
      marketRows,
      stops,
      peakMap: persisted.peaks,
      alertTimes: persisted.alertTimes,
      alertTimestamps: persisted.alertTimestamps,
      nowWall,
      nowMs: Date.now(),
    });
  }, [positions, livePrices, marketRows, stops, nowWall]);

  useEffect(() => {
    saveExitRadarState({
      peaks: nextPeakMap,
      alertTimes: nextAlertTimes,
      alertTimestamps: nextAlertTimestamps,
    });
  }, [nextPeakMap, nextAlertTimes, nextAlertTimestamps]);

  const criticalCount = warnings.filter((w) => w.severity === 'critical').length;
  const openCount = positions.filter((p) => p.asset !== 'TRY' && p.free + p.locked > 0).length;

  return (
    <section
      aria-label="Gerçek hesap çıkış radarı"
      className="rounded-lg border border-[var(--border)] bg-[var(--surface)] overflow-hidden"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2">
        <div className="flex items-center gap-2 text-xs font-bold text-[var(--text)]">
          <ShieldAlert className={`w-4 h-4 shrink-0 ${criticalCount > 0 ? 'text-[var(--red)]' : 'text-[var(--gold)]'}`} />
          <span>ÇIKIŞ RADARI (Gerçek Hesap)</span>
          <span className="rounded bg-[var(--bg)] border border-[var(--border)] px-1.5 py-0.5 text-[10px] font-mono text-[var(--muted)]">
            {openCount} pozisyon
          </span>
        </div>
        <div className="flex items-center gap-2 text-[11px]">
          {criticalCount > 0 ? (
            <span className="rounded bg-[#F6465D]/15 border border-[#F6465D]/40 px-2 py-0.5 font-semibold text-[var(--red)]">
              {criticalCount} Kritik Uyarı
            </span>
          ) : warnings.length > 0 ? (
            <span className="rounded bg-[#F0B90B]/15 border border-[#F0B90B]/40 px-2 py-0.5 font-semibold text-[var(--gold)]">
              {warnings.length} İzleme Uyarısı
            </span>
          ) : (
            <span className="inline-flex items-center gap-1 rounded bg-[#0ECB81]/15 px-2 py-0.5 font-semibold text-[var(--green)]">
              <CheckCircle2 className="w-3 h-3" />
              Temiz
            </span>
          )}
        </div>
      </div>

      {warnings.length === 0 ? (
        <div className="px-3 py-2.5 text-xs text-[var(--muted)]">
          {openCount === 0
            ? 'Açık gerçek pozisyon yok. Kapanan pozisyonların uyarıları otomatik temizlenir.'
            : 'Gerçek hesap pozisyonlarında aktif çıkış veya stop uyarısı yok.'}
        </div>
      ) : (
        <ul className="divide-y divide-[var(--border)]/60">
          {warnings.map((w) => {
            const isCrit = w.severity === 'critical';
            return (
              <li
                key={w.id}
                className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-xs transition-[background-color] duration-150 hover:bg-[var(--subbar)]/60"
              >
                <div className="min-w-0 flex items-start gap-2">
                  {isCrit ? (
                    <Flame className="w-4 h-4 text-[var(--red)] shrink-0 mt-0.5" />
                  ) : (
                    <AlertTriangle className="w-4 h-4 text-[var(--gold)] shrink-0 mt-0.5" />
                  )}
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="font-mono font-bold text-[var(--text)]">{w.symbol}</span>
                      <span
                        className={`rounded px-1.5 py-0.5 text-[10px] font-bold ${
                          isCrit
                            ? 'bg-[#F6465D]/15 text-[var(--red)]'
                            : 'bg-[#F0B90B]/15 text-[var(--gold)]'
                        }`}
                      >
                        {w.reason}
                      </span>
                      <span className="font-mono text-[10px] text-[var(--muted)]">
                        {w.timeWall}
                      </span>
                    </div>
                    <p className="text-[11px] text-[var(--muted)] [overflow-wrap:anywhere]">
                      {w.detail}
                      {w.livePrice > 0 ? ` · Fiyat ${fmtPx(w.livePrice)}` : ''}
                      {w.pnlPct != null ? ` · K/Z ${w.pnlPct >= 0 ? '+' : ''}${w.pnlPct.toFixed(2)}%` : ''}
                    </p>
                  </div>
                </div>
                {onInspectSymbol && (
                  <button
                    type="button"
                    onClick={() => onInspectSymbol(w.symbol)}
                    className="touch-target shrink-0 rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-[11px] font-semibold text-[var(--text)] transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
                  >
                    Grafik
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
