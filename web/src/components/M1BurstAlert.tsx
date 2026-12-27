import { useEffect, useMemo, useRef, useState } from 'react';
import { BellRing, ShieldAlert, X, Zap } from 'lucide-react';
import {
  calculateBurstBuyAmount,
  detectM1BurstEvents,
  getBurstBuyBlockReason,
  getConsumedM1BurstEventIds,
  getNotificationAvailability,
  isBurstExpired,
  loadM1BurstRecords,
  loadM1BurstSettings,
  markM1BurstEventDismissed,
  remainingBurstSec,
  saveM1BurstSettings,
  tryConsumeM1BurstEvent,
  type M1BurstEvent,
  type M1BurstRowInput,
  type M1BurstSettings,
} from './alertsCore';

interface M1BurstAlertProps {
  rows: ReadonlyArray<M1BurstRowInput>;
  freeTry: number;
  allowedSymbols?: ReadonlySet<string> | null;
  isOffline: boolean;
  authVerified: boolean;
  reconciling: boolean;
  reconciled: boolean;
  accountVerified: boolean;
  accountError: string | null;
  submitting: boolean;
  onConfirmBuy: (params: { symbol: string; tryAmount: number; eventId: string }) => Promise<void> | void;
  onInspectSymbol?: (symbol: string) => void;
}

function fmtPx(px: number): string {
  if (!(px > 0)) return '—';
  if (px < 0.1) return px.toFixed(6);
  if (px < 1) return px.toFixed(5);
  if (px < 100) return px.toFixed(4);
  return px.toFixed(2);
}

function playBurstTone() {
  try {
    const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return;
    const ctx = new AudioCtx();
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = 'triangle';
    osc.frequency.setValueAtTime(880, ctx.currentTime);
    osc.frequency.exponentialRampToValueAtTime(1320, ctx.currentTime + 0.12);
    gain.gain.setValueAtTime(0.08, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.28);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.28);
  } catch {
    // audio autoplay policy fallback
  }
}

function sendBrowserNotification(event: M1BurstEvent) {
  const status = getNotificationAvailability();
  if (!status.supported || status.permission !== 'granted') return;
  try {
    new Notification(`⚡ M1 PATLAMA • ${event.symbol} (+%${event.chg1mPct.toFixed(2)})`, {
      body: `Fiyat ${fmtPx(event.price)} TRY · ${event.detectedAtWall}`,
      tag: event.eventId,
    });
  } catch {
    // ignore browser notification failure
  }
}

/**
 * M1 Patlama Hızlı Uyarı ve Tek-Emir Önizleme/Onay Bileşeni.
 * - Olay bazlı dedupe ve geri sayımlı süre sonu kontrolü yapar.
 * - Yalnızca serbest TRY bakiyesinin %50 veya %100'üyle tekil `POST /api/tr/buy` için onay açar.
 * - Portföy rotasyonu YAPMAZ.
 */
export function M1BurstAlert({
  rows,
  freeTry,
  allowedSymbols = null,
  isOffline,
  authVerified,
  reconciling,
  reconciled,
  accountVerified,
  accountError,
  submitting,
  onConfirmBuy,
  onInspectSymbol,
}: M1BurstAlertProps) {
  const [settings, setSettings] = useState<M1BurstSettings>(() => loadM1BurstSettings());
  const [activeEvent, setActiveEvent] = useState<M1BurstEvent | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [selectedRatio, setSelectedRatio] = useState<0.5 | 1 | null>(null);
  const [customTryInput, setCustomTryInput] = useState<string>('');
  const previewDialogRef = useRef<HTMLDialogElement | null>(null);

  // Sync settings changes from SettingsView (same-tab event or cross-tab storage)
  useEffect(() => {
    const sync = () => setSettings(loadM1BurstSettings());
    window.addEventListener('storage', sync);
    window.addEventListener('m1-burst-settings-changed', sync);
    return () => {
      window.removeEventListener('storage', sync);
      window.removeEventListener('m1-burst-settings-changed', sync);
    };
  }, []);

  // Countdown tick while an alert is active
  useEffect(() => {
    if (!activeEvent) return;
    const t = window.setInterval(() => {
      const now = Date.now();
      setNowMs(now);
      if (isBurstExpired(activeEvent, now)) {
        setSelectedRatio(null);
        setActiveEvent(null);
      }
    }, 500);
    return () => window.clearInterval(t);
  }, [activeEvent]);

  // Detect new M1 burst events from live snapshot rows (persisted in module Map + sessionStorage)
  useEffect(() => {
    if (!settings.enabled || rows.length === 0) return;
    const now = Date.now();
    const records = loadM1BurstRecords(undefined, now);
    const seenIds = new Set<string>(records.keys());
    const detected = detectM1BurstEvents(rows, settings, seenIds, now, {
      allowedSymbols,
      maxEvents: 1,
      eventRecords: records,
    });
    if (detected.length === 0) return;
    const next = detected[0];
    setNowMs(now);
    setActiveEvent((curr) => {
      if (curr && !isBurstExpired(curr, now)) {
        if (curr.eventId === next.eventId || curr.chg1mPct >= next.chg1mPct) {
          return curr;
        }
      }
      setSelectedRatio(null);
      setCustomTryInput('');
      return next;
    });
    if (settings.sound) playBurstTone();
    if (settings.browserNotification) sendBrowserNotification(next);
  }, [rows, settings, allowedSymbols]);

  useEffect(() => {
    const dlg = previewDialogRef.current;
    if (!dlg) return;
    if (selectedRatio !== null && activeEvent) {
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [selectedRatio, activeEvent]);

  const notifInfo = useMemo(() => getNotificationAvailability(), []);
  const halfTry = useMemo(() => calculateBurstBuyAmount(freeTry, 0.5), [freeTry]);
  const fullTry = useMemo(() => calculateBurstBuyAmount(freeTry, 1), [freeTry]);

  const previewAmountTry = useMemo(() => {
    if (selectedRatio === null) return 0;
    const parsed = Number(customTryInput);
    if (customTryInput.trim() !== '' && Number.isFinite(parsed)) return Math.floor(parsed * 100) / 100;
    return calculateBurstBuyAmount(freeTry, selectedRatio);
  }, [selectedRatio, customTryInput, freeTry]);

  const blockReason = useMemo(
    () =>
      getBurstBuyBlockReason({
        event: activeEvent,
        nowMs,
        amountTry: selectedRatio !== null ? previewAmountTry : fullTry,
        freeTry,
        isOffline,
        authVerified,
        reconciling,
        reconciled,
        accountVerified,
        accountError,
        submittedEventIds: getConsumedM1BurstEventIds(undefined, nowMs),
        allowedSymbols,
      }),
    [
      activeEvent,
      nowMs,
      selectedRatio,
      previewAmountTry,
      fullTry,
      freeTry,
      isOffline,
      authVerified,
      reconciling,
      reconciled,
      accountVerified,
      accountError,
      allowedSymbols,
    ],
  );

  if (!settings.enabled || !activeEvent) return null;

  const leftSec = remainingBurstSec(activeEvent, nowMs);
  const ratioPct = Math.max(0, Math.min(100, (leftSec / Math.max(1, settings.durationSec)) * 100));

  function openPreview(ratio: 0.5 | 1) {
    const amount = calculateBurstBuyAmount(freeTry, ratio);
    setSelectedRatio(ratio);
    setCustomTryInput(amount > 0 ? amount.toFixed(2) : '');
  }

  async function confirmSingleBuy() {
    if (!activeEvent || selectedRatio === null || submitting) return;
    const submitNow = Date.now();
    setNowMs(submitNow);
    const liveBlockReason = getBurstBuyBlockReason({
      event: activeEvent,
      nowMs: submitNow,
      amountTry: previewAmountTry,
      freeTry,
      isOffline,
      authVerified,
      reconciling,
      reconciled,
      accountVerified,
      accountError,
      submittedEventIds: getConsumedM1BurstEventIds(undefined, submitNow),
      allowedSymbols,
    });
    if (liveBlockReason) {
      if (isBurstExpired(activeEvent, submitNow)) {
        markM1BurstEventDismissed(activeEvent, undefined, submitNow);
        setSelectedRatio(null);
        setActiveEvent(null);
      }
      return;
    }
    if (!tryConsumeM1BurstEvent(activeEvent, undefined, submitNow)) {
      setSelectedRatio(null);
      setActiveEvent(null);
      return;
    }
    const payload = {
      symbol: activeEvent.symbol,
      tryAmount: previewAmountTry,
      eventId: activeEvent.eventId,
    };
    setSelectedRatio(null);
    await onConfirmBuy(payload);
    setActiveEvent(null);
  }

  function disableAlerts() {
    if (activeEvent) {
      markM1BurstEventDismissed(activeEvent);
    }
    const next = saveM1BurstSettings({ ...settings, enabled: false });
    setSettings(next);
    setSelectedRatio(null);
    setActiveEvent(null);
    window.dispatchEvent(new Event('m1-burst-settings-changed'));
  }

  return (
    <>
      <div
        role="alert"
        className="relative overflow-hidden rounded-lg border border-[#F0B90B]/70 bg-[#F0B90B]/10 px-3 py-2.5 text-xs transition-[opacity,transform] duration-200 ease-out"
      >
        <div
          className="absolute bottom-0 left-0 h-0.5 bg-[#F0B90B] transition-[width] duration-500 ease-linear"
          style={{ width: `${ratioPct}%` }}
        />

        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="min-w-0 flex items-start gap-2">
            <Zap className="w-4 h-4 text-[var(--gold)] shrink-0 mt-0.5" />
            <div className="min-w-0 space-y-0.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-bold text-[var(--gold)]">M1 PATLAMA</span>
                <span className="font-mono font-bold text-[var(--text)]">{activeEvent.symbol}</span>
                <span className="rounded bg-[#0ECB81]/20 px-1.5 py-0.5 font-mono font-bold text-[var(--green)]">
                  +{activeEvent.chg1mPct.toFixed(2)}%
                </span>
                <span className="font-mono text-[var(--text)]">{fmtPx(activeEvent.price)}</span>
                <span className="font-mono text-[10px] text-[var(--muted)]">
                  {activeEvent.detectedAtWall} · {leftSec}sn
                </span>
                {activeEvent.mlScorePct != null && (
                  <span className="rounded bg-[var(--bg)] border border-[var(--border)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--muted)]">
                    ML15 {activeEvent.mlScorePct >= 0 ? '+' : ''}{activeEvent.mlScorePct.toFixed(2)}%
                  </span>
                )}
              </div>
              <p className="text-[11px] text-[var(--muted)]">
                Serbest TRY: <strong className="font-mono text-[var(--text)]">{freeTry.toFixed(2)} TRY</strong> ·
                Tekil piyasa alımı (portföy rotasyonu yapılmaz).
              </p>
              {settings.browserNotification && notifInfo.fallbackMessage && (
                <p className="flex items-center gap-1 text-[11px] text-[var(--gold)]">
                  <BellRing className="w-3 h-3 shrink-0" />
                  <span>{notifInfo.fallbackMessage}</span>
                </p>
              )}
              {blockReason && (
                <p className="flex items-center gap-1 text-[11px] font-medium text-[var(--red)]">
                  <ShieldAlert className="w-3 h-3 shrink-0" />
                  <span>{blockReason}</span>
                </p>
              )}
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {onInspectSymbol && (
              <button
                type="button"
                onClick={() => onInspectSymbol(activeEvent.symbol)}
                className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-[11px] font-semibold text-[var(--text)] transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
              >
                Grafik
              </button>
            )}
            <button
              type="button"
              disabled={submitting || halfTry < 10 || isOffline || !authVerified || reconciling || !reconciled || !accountVerified || Boolean(accountError)}
              onClick={() => openPreview(0.5)}
              className="touch-target rounded-md bg-[#F0B90B] px-3 py-1.5 text-[11px] font-bold text-[#0B0E11] transition-[transform,opacity] duration-150 ease-out active:scale-[0.97] disabled:opacity-50"
            >
              %50 ({halfTry.toFixed(0)} TL)
            </button>
            <button
              type="button"
              disabled={submitting || fullTry < 10 || isOffline || !authVerified || reconciling || !reconciled || !accountVerified || Boolean(accountError)}
              onClick={() => openPreview(1)}
              className="touch-target rounded-md bg-[#0ECB81] px-3 py-1.5 text-[11px] font-bold text-[#0B0E11] transition-[transform,opacity] duration-150 ease-out active:scale-[0.97] disabled:opacity-50"
            >
              %100 ({fullTry.toFixed(0)} TL)
            </button>
            <button
              type="button"
              onClick={disableAlerts}
              className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-[11px] text-[var(--muted)]"
              title="M1 Patlama uyarılarını Ayarlar'dan tekrar açabilirsiniz"
            >
              Sustur
            </button>
            <button
              type="button"
              onClick={() => {
                if (activeEvent) markM1BurstEventDismissed(activeEvent);
                setSelectedRatio(null);
                setActiveEvent(null);
              }}
              aria-label="M1 Patlama uyarısını kapat"
              className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] p-1.5 text-[var(--muted)] inline-flex items-center justify-center"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      </div>

      <dialog
        ref={previewDialogRef}
        className="tr-confirm-dialog"
        aria-labelledby="m1-burst-confirm-title"
        onCancel={(e) => {
          e.preventDefault();
          setSelectedRatio(null);
        }}
        onClick={(e) => {
          if (e.target === previewDialogRef.current) setSelectedRatio(null);
        }}
      >
        {selectedRatio !== null && activeEvent && (
          <div className="p-4 space-y-3">
            <div className="flex items-start justify-between gap-2 border-b border-[var(--border)] pb-2.5">
              <div>
                <h2 id="m1-burst-confirm-title" className="text-sm font-bold text-[var(--text)]">
                  M1 Patlama — Tekil Piyasa Alım Onayı
                </h2>
                <p className="text-[11px] font-semibold text-[var(--gold)]">
                  Binance TR Gerçek Hesap · Rotasyon Yok (POST /api/tr/buy)
                </p>
              </div>
              <button
                type="button"
                aria-label="Onay penceresini kapat"
                onClick={() => setSelectedRatio(null)}
                className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] p-1.5 text-[var(--muted)]"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <dl className="space-y-1.5 text-xs">
              <div className="flex items-center justify-between gap-2 rounded bg-[var(--bg)] px-2.5 py-1.5">
                <dt className="text-[var(--muted)]">Sembol</dt>
                <dd className="font-mono font-bold text-[var(--text)]">{activeEvent.symbol}</dd>
              </div>
              <div className="flex items-center justify-between gap-2 rounded bg-[var(--bg)] px-2.5 py-1.5">
                <dt className="text-[var(--muted)]">1dk Değişim / Fiyat</dt>
                <dd className="font-mono font-semibold text-[var(--green)]">
                  +{activeEvent.chg1mPct.toFixed(2)}% · {fmtPx(activeEvent.price)}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2 rounded bg-[var(--bg)] px-2.5 py-1.5">
                <dt className="text-[var(--muted)]">Oran / Kalan Süre</dt>
                <dd className="font-mono text-[var(--text)]">
                  {selectedRatio === 0.5 ? '%50 Serbest TRY' : '%100 Serbest TRY'} · {leftSec}sn
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2 rounded bg-[var(--bg)] px-2.5 py-1.5">
                <dt className="text-[var(--muted)]">Serbest TRY Bakiyesi</dt>
                <dd className="font-mono font-semibold text-[var(--text)]">{freeTry.toFixed(2)} TRY</dd>
              </div>
            </dl>

            <label className="block space-y-1 text-xs">
              <span className="text-[var(--muted)]">Alım Tutarı (TRY)</span>
              <input
                type="number"
                step="any"
                inputMode="decimal"
                value={customTryInput}
                onChange={(e) => setCustomTryInput(e.target.value)}
                className="w-full rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-base sm:text-sm font-mono text-[var(--text)] outline-none focus:border-[#F0B90B]"
              />
            </label>

            {blockReason && (
              <p role="alert" className="rounded border border-[#F6465D]/50 bg-[#F6465D]/15 px-2.5 py-1.5 text-xs font-semibold text-[var(--red)]">
                {blockReason}
              </p>
            )}

            <div className="flex items-center justify-end gap-2 pt-2 border-t border-[var(--border)]">
              <button
                type="button"
                onClick={() => setSelectedRatio(null)}
                className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3.5 py-2 text-xs font-semibold text-[var(--text)]"
              >
                Vazgeç
              </button>
              <button
                type="button"
                disabled={submitting || Boolean(blockReason)}
                onClick={() => void confirmSingleBuy()}
                className="touch-target rounded-md bg-[#0ECB81] px-4 py-2 text-xs font-bold text-[#0B0E11] transition-[transform,opacity] duration-150 ease-out active:scale-[0.97] disabled:opacity-50"
              >
                Onayla ve Alım Gönder
              </button>
            </div>
          </div>
        )}
      </dialog>
    </>
  );
}
