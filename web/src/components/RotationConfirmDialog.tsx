import { useEffect, useMemo, useRef, useState } from 'react';
import {
  ROTATION_MIN_SELL_TRY,
  ROTATION_SPEND_MULTIPLIER,
  computeRotationAccountFingerprint,
  computeRotationPlan,
  type RotationAccountLike,
} from '../lib/rotationPlan';
import { useAppStore } from '../store';
import { getTradeBlockReason, sendRotation } from '../tradeRequests';

function fmtQty(q: number): string {
  if (q === 0) return '0';
  if (q >= 100) return q.toFixed(2);
  if (q >= 1) return q.toFixed(4);
  return q.toFixed(6);
}

export function RotationConfirmDialog({
  onResult,
}: {
  onResult?: (res: { ok: boolean; text: string }, symbol: string) => void;
}) {
  const rotationTarget = useAppStore((s) => s.rotationTarget);
  const clearRotationTarget = useAppStore((s) => s.clearRotationTarget);
  const accountData = useAppStore((s) => s.accountData) as RotationAccountLike | null;
  const offline = useAppStore((s) => s.offline);
  const authVerified = useAppStore((s) => s.authVerified);
  const reconciling = useAppStore((s) => s.reconciling);
  const reconciled = useAppStore((s) => s.reconciled);
  const accountVerified = useAppStore((s) => s.accountVerified);
  const accountError = useAppStore((s) => s.accountError);

  const dialogRef = useRef<HTMLDialogElement>(null);
  const submittingRef = useRef(false);
  const [submitting, setSubmitting] = useState(false);
  const [frozenFp, setFrozenFp] = useState<string | null>(null);
  const [localMsg, setLocalMsg] = useState<string | null>(null);

  const currentFp = useMemo(() => computeRotationAccountFingerprint(accountData), [accountData]);
  const blocked =
    offline || !authVerified || reconciling || !reconciled || !accountVerified || Boolean(accountError);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!rotationTarget) {
      setFrozenFp(null);
      setLocalMsg(null);
      if (dlg?.open) dlg.close();
      return;
    }
    if (blocked) {
      clearRotationTarget();
      if (dlg?.open) dlg.close();
      return;
    }
    if (!frozenFp) {
      setFrozenFp(currentFp);
    } else if (frozenFp !== currentFp && !submittingRef.current) {
      setLocalMsg('Hesap veya açık emir listesi değişti. Lütfen güncel değerleri yeniden onaylayın.');
      setFrozenFp(currentFp);
    }
    if (dlg && !dlg.open) {
      dlg.showModal();
    }
  }, [rotationTarget, blocked, currentFp, frozenFp, clearRotationTarget]);

  const preview = useMemo(
    () => (rotationTarget ? computeRotationPlan(accountData, rotationTarget) : null),
    [rotationTarget, accountData],
  );

  async function handleConfirm() {
    if (!rotationTarget || submittingRef.current) return;
    const blockReason = getTradeBlockReason();
    if (blockReason) {
      setLocalMsg(blockReason);
      return;
    }
    if (frozenFp && frozenFp !== currentFp) {
      setLocalMsg('Hesap verisi değiştiği için onay geçersiz kılındı. Lütfen tekrar kontrol edin.');
      setFrozenFp(currentFp);
      return;
    }
    const target = rotationTarget;
    submittingRef.current = true;
    setSubmitting(true);
    try {
      const res = await sendRotation(target);
      onResult?.(res, target);
      clearRotationTarget();
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  }

  return (
    <dialog
      ref={dialogRef}
      aria-label="Rotasyon önizleme ve onay"
      className="tr-confirm-dialog rounded-lg border border-[#F0B90B]/60 bg-[var(--surface)] text-[var(--text)] p-4 w-[min(94vw,460px)] shadow-2xl"
      onCancel={(e) => {
        e.preventDefault();
        if (!submittingRef.current) clearRotationTarget();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current && !submittingRef.current) {
          clearRotationTarget();
        }
      }}
    >
      {preview && (
        <div className="space-y-3 text-xs">
          <div className="flex items-start justify-between gap-2">
            <div>
              <h2 className="text-sm font-bold text-[var(--gold)]">Rotasyon Onayı</h2>
              <p className="text-[11px] text-[var(--muted)]">
                Hesap: <strong>Binance TR Gerçek Hesap</strong>
              </p>
            </div>
            <button
              type="button"
              disabled={submitting}
              onClick={clearRotationTarget}
              className="touch-target rounded border border-[var(--border)] px-2.5 py-1 text-xs"
            >
              Vazgeç
            </button>
          </div>

          {localMsg && (
            <div role="alert" className="rounded border border-[#F6465D]/40 bg-[#F6465D]/10 px-2.5 py-2 text-[var(--red)]">
              {localMsg}
            </div>
          )}

          <div className="rounded border border-[var(--border)] bg-[var(--subbar)] p-2.5 space-y-1.5">
            <div className="flex justify-between gap-2">
              <span className="text-[var(--muted)]">Hedef Sembol</span>
              <strong className="font-mono text-[var(--gold)]">{preview.symbol}</strong>
            </div>
            <div className="flex justify-between gap-2">
              <span className="text-[var(--muted)]">Serbest TRY</span>
              <span className="font-mono tabular-nums">{preview.freeTry.toFixed(2)} TRY</span>
            </div>
            {preview.lockedTry > 0 && (
              <div className="flex justify-between gap-2">
                <span className="text-[var(--muted)]">Kilitli TRY (iptalle açılır)</span>
                <span className="font-mono tabular-nums">{preview.lockedTry.toFixed(2)} TRY</span>
              </div>
            )}
            <div className="flex justify-between gap-2 border-t border-[var(--border)] pt-1.5">
              <span className="text-[var(--muted)]">
                Tahmini Alım Tutarı (×{ROTATION_SPEND_MULTIPLIER})
              </span>
              <strong className="font-mono tabular-nums text-[var(--green)]">
                {preview.estimatedSpendTry.toFixed(2)} TRY
              </strong>
            </div>
          </div>

          {preview.excludedTargetAsset && (
            <div className="rounded border border-[#F0B90B]/40 bg-[#F0B90B]/10 px-2.5 py-2 text-[11px] text-[var(--text)]">
              Hedef varlık <strong className="font-mono">{preview.excludedTargetAsset.asset}</strong>{' '}
              ({fmtQty(preview.excludedTargetAsset.qty)} adet
              {preview.excludedTargetAsset.tryValue > 0
                ? `, ≈ ${preview.excludedTargetAsset.tryValue.toFixed(2)} TRY`
                : ''}
              ) satış dışı bırakılır.
            </div>
          )}

          <div className="space-y-1">
            <div className="font-semibold text-[var(--muted)]">
              İptal Edilecek Açık Emirler ({preview.openOrders.length})
            </div>
            {preview.openOrders.length === 0 ? (
              <div className="text-[11px] text-[var(--muted)]">Açık emir yok.</div>
            ) : (
              <ul className="max-h-28 overflow-y-auto rounded border border-[var(--border)] divide-y divide-[var(--border)] text-[11px]">
                {preview.openOrders.map((o, i) => (
                  <li key={String(o.order_id ?? i)} className="px-2 py-1 flex justify-between gap-2 font-mono">
                    <span>{o.symbol} {o.side}</span>
                    <span>{o.orig_qty ?? '–'} @ {o.price ?? '–'}</span>
                  </li>
                ))}
              </ul>
            )}
          </div>

          <div className="space-y-1">
            <div className="font-semibold text-[var(--muted)]">
              Satılacak Varlıklar ({preview.sellAssets.length}) · ≥ {ROTATION_MIN_SELL_TRY} TRY
            </div>
            {preview.sellAssets.length === 0 ? (
              <div className="text-[11px] text-[var(--muted)]">
                Satılacak {ROTATION_MIN_SELL_TRY} TRY üzeri hedef dışı varlık yok.
              </div>
            ) : (
              <ul className="max-h-28 overflow-y-auto rounded border border-[var(--border)] divide-y divide-[var(--border)] text-[11px]">
                {preview.sellAssets.map((b, i) => (
                  <li key={`${b.asset}-${i}`} className="px-2 py-1 flex justify-between gap-2 font-mono">
                    <span>
                      {b.asset}: {fmtQty(b.qty)}
                      {b.locked > 0 ? ` (${fmtQty(b.locked)} kilitli)` : ''}
                    </span>
                    <span>≈ {b.tryValue.toFixed(2)} TRY</span>
                  </li>
                ))}
              </ul>
            )}
          </div>

          <p className="text-[11px] text-[var(--muted)]">
            Açık emirler iptal edilince kilitli miktarlar serbest kalır ve birlikte satılır.
            İptal veya satış başarısız olursa hedef alıma geçilmez.
          </p>

          <div className="flex flex-wrap justify-end gap-2 pt-1">
            <button
              type="button"
              disabled={submitting}
              onClick={clearRotationTarget}
              className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs font-semibold"
            >
              Vazgeç
            </button>
            <button
              type="button"
              disabled={submitting || blocked || preview.belowMinBuy}
              onClick={() => void handleConfirm()}
              className="touch-target rounded bg-[#F0B90B] px-3 py-2 text-xs font-bold text-[#0B0E11] disabled:opacity-50"
            >
              {submitting ? 'Gönderiliyor…' : 'Onayla ve Gönder'}
            </button>
          </div>
        </div>
      )}
    </dialog>
  );
}
