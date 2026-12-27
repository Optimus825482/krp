import { useEffect, useRef, useState } from 'react';
import type { RotationPlan } from '../lib/rotationPlan';
import { useAppStore } from '../store';
import { fetchRotationPreview, getTradeBlockReason, sendRotation } from '../tradeRequests';

type RotationResultHandler = (res: { ok: boolean; text: string }, symbol: string) => void;
type PreviewResult = Awaited<ReturnType<typeof fetchRotationPreview>>;

const formatQty = new Intl.NumberFormat('tr-TR', { maximumSignificantDigits: 12 });
const listClass = 'max-h-28 overflow-y-auto rounded border border-[var(--border)] divide-y divide-[var(--border)] text-[11px]';
const rowClass = 'flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5 px-2 py-1 font-mono tabular-nums [overflow-wrap:anywhere]';

function RotationPlanDetails({ plan }: { plan: RotationPlan }) {
  return (
    <>
      <dl className="space-y-1.5 rounded border border-[var(--border)] bg-[var(--subbar)] p-2.5">
        <div className="flex flex-wrap justify-between gap-x-2 gap-y-0.5">
          <dt className="text-[var(--muted)]">Serbest TRY</dt>
          <dd className="font-mono tabular-nums">{plan.freeTry.toFixed(2)} TRY</dd>
        </div>
        {plan.lockedTry > 0 && (
          <div className="flex flex-wrap justify-between gap-x-2 gap-y-0.5">
            <dt className="text-[var(--muted)]">Kilitli TRY (iptalle açılır)</dt>
            <dd className="font-mono tabular-nums">{plan.lockedTry.toFixed(2)} TRY</dd>
          </div>
        )}
        <div className="flex flex-wrap justify-between gap-x-2 gap-y-0.5 border-t border-[var(--border)] pt-1.5">
          <dt className="text-[var(--muted)]">Tahmini alım tutarı</dt>
          <dd className="font-mono font-bold tabular-nums text-[var(--green)]">
            {plan.estimatedSpendTry.toFixed(2)} TRY
          </dd>
        </div>
      </dl>

      {plan.belowMinBuy && (
        <p role="status" className="text-[var(--gold)]">
          Tahmini alım tutarı asgari işlem tutarının altında.
        </p>
      )}

      {plan.excludedTargetAsset && (
        <p className="rounded border border-[#F0B90B]/40 bg-[#F0B90B]/10 px-2.5 py-2 text-[11px] [overflow-wrap:anywhere]">
          Hedef varlık <strong className="font-mono">{plan.excludedTargetAsset.asset}</strong>{' '}
          ({formatQty.format(plan.excludedTargetAsset.qty)} adet) satış dışı bırakılır.
        </p>
      )}

      <section className="space-y-1">
        <h3 className="font-semibold text-[var(--muted)]">
          İptal edilecek açık emirler ({plan.openOrders.length})
        </h3>
        {plan.openOrders.length === 0 ? (
          <p className="text-[11px] text-[var(--muted)]">Açık emir yok.</p>
        ) : (
          <ul className={listClass}>
            {plan.openOrders.map((order) => (
              <li key={`${order.symbol}:${order.order_id}`} className={rowClass}>
                <span>{order.symbol} {order.side === 'BUY' ? 'AL' : order.side === 'SELL' ? 'SAT' : order.side}</span>
                <span>Kalan {formatQty.format(order.remaining_qty)} @ {formatQty.format(order.price)}</span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="space-y-1">
        <h3 className="font-semibold text-[var(--muted)]">
          Satılacak varlıklar ({plan.sellAssets.length})
        </h3>
        {plan.sellAssets.length === 0 ? (
          <p className="text-[11px] text-[var(--muted)]">Satılacak varlık yok.</p>
        ) : (
          <ul className={listClass}>
            {plan.sellAssets.map((asset) => (
              <li key={asset.asset} className={rowClass}>
                <span>
                  {asset.asset} {formatQty.format(asset.qty)}
                  {asset.locked > 0 && ` (${formatQty.format(asset.locked)} kilitli)`}
                </span>
                <span>≈ {asset.tryValue.toFixed(2)} TRY</span>
              </li>
            ))}
          </ul>
        )}
      </section>

      {plan.skippedAssets.length > 0 && (
        <details>
          <summary className="touch-target cursor-pointer py-2 font-semibold text-[var(--muted)]">
            Satış dışı varlıklar ({plan.skippedAssets.length})
          </summary>
          <ul className={listClass}>
            {plan.skippedAssets.map((asset) => (
              <li key={asset.asset} className={rowClass}>
                <span>{asset.asset} {formatQty.format(asset.qty)}</span>
                <span>{asset.reason === 'unpriced' ? 'Fiyat yok' : 'Satış alt sınırının altında'}</span>
              </li>
            ))}
          </ul>
        </details>
      )}

      <p className="text-[11px] text-[var(--muted)]">
        Önce emirler iptal edilir, ardından listedeki varlıklar satılır. Bu adımlar tamamlanırsa hedef alım yapılır.
      </p>
    </>
  );
}

function RotationDialog({
  target,
  onResult,
}: {
  target: string;
  onResult?: RotationResultHandler;
}) {
  const clearRotationTarget = useAppStore((s) => s.clearRotationTarget);
  const dialogRef = useRef<HTMLDialogElement>(null);
  const submittingRef = useRef(false);
  const submittedFingerprint = useRef<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [previewResult, setPreviewResult] = useState<PreviewResult | null>(null);
  const [previewAttempt, setPreviewAttempt] = useState(0);
  const [planChanged, setPlanChanged] = useState(false);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
    return () => {
      if (dialog?.open) dialog.close();
    };
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    const unsubscribe = useAppStore.subscribe((state) => {
      if (state.rotationTarget !== target || getTradeBlockReason()) controller.abort();
    });
    void fetchRotationPreview(target, controller.signal).then((result) => {
      if (!controller.signal.aborted) setPreviewResult(result);
    });
    return () => {
      controller.abort();
      unsubscribe();
    };
  }, [target, previewAttempt]);

  const preview = previewResult?.ok ? previewResult.preview : null;
  const previewError = previewResult?.ok === false ? previewResult.text : null;

  function reloadPreview() {
    setPreviewResult(null);
    setPreviewAttempt((attempt) => attempt + 1);
  }

  function dismiss() {
    if (!submittingRef.current && useAppStore.getState().rotationTarget === target) {
      clearRotationTarget();
    }
  }

  async function handleConfirm() {
    if (!preview || preview.plan.belowMinBuy || submittingRef.current ||
        submittedFingerprint.current === preview.fingerprint ||
        useAppStore.getState().rotationTarget !== target || getTradeBlockReason()) {
      return;
    }
    submittedFingerprint.current = preview.fingerprint;
    submittingRef.current = true;
    setSubmitting(true);
    try {
      const result = await sendRotation(target, preview.fingerprint);
      const dialogStillOpen = dialogRef.current?.open && useAppStore.getState().rotationTarget === target;
      if (result.planChanged && !result.pending) {
        if (dialogStillOpen) {
          setPlanChanged(true);
          reloadPreview();
        }
        return;
      }
      onResult?.(result, target);
      if (dialogStillOpen) clearRotationTarget();
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  }

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby="rotation-dialog-title"
      className="tr-confirm-dialog shadow-2xl"
      onCancel={(event) => {
        event.preventDefault();
        dismiss();
      }}
      onClick={(event) => {
        if (event.target === dialogRef.current) dismiss();
      }}
    >
      <div className="flex max-h-[calc(88dvh-2px)] flex-col text-xs">
        <header className="shrink-0 border-b border-[var(--border)] px-4 py-3">
          <h2 id="rotation-dialog-title" className="text-sm font-bold text-[var(--gold)] [overflow-wrap:anywhere]">
            Rotasyon Onayı · {preview?.plan.symbol ?? target}
          </h2>
          <p className="mt-0.5 text-[11px] text-[var(--muted)]">Binance TR Gerçek Hesap</p>
        </header>

        <div className="min-h-0 space-y-3 overflow-y-auto overscroll-contain px-4 py-3">
          {planChanged && (
            <p role="status" className="rounded border border-[#F0B90B]/40 bg-[#F0B90B]/10 px-2.5 py-2">
              Rotasyon planı değişti veya süresi doldu. Güncel planı inceleyip yeniden onaylayın.
            </p>
          )}
          {preview ? <RotationPlanDetails plan={preview.plan} /> :
            previewError ? (
              <p role="alert" className="rounded border border-[#F6465D]/40 bg-[#F6465D]/10 px-2.5 py-2 text-[var(--red)] [overflow-wrap:anywhere]">
                {previewError}
              </p>
            ) : (
              <p role="status" className="text-[var(--muted)]">Sunucudan rotasyon planı alınıyor…</p>
            )}
        </div>

        <footer className="flex shrink-0 flex-wrap justify-end gap-2 border-t border-[var(--border)] px-4 py-3">
          <button
            type="button"
            disabled={submitting}
            onClick={dismiss}
            className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs font-semibold"
          >
            Vazgeç
          </button>
          {previewError && (
            <button
              type="button"
              onClick={reloadPreview}
              className="touch-target rounded border border-[var(--gold)] px-3 py-2 text-xs font-semibold text-[var(--gold)]"
            >
              Önizlemeyi Yenile
            </button>
          )}
          {!previewError && (
            <button
              type="button"
              disabled={submitting || !preview || preview.plan.belowMinBuy}
              onClick={() => void handleConfirm()}
              className="touch-target rounded bg-[#F0B90B] px-3 py-2 text-xs font-bold text-[#0B0E11] active:bg-[#D9A609] disabled:opacity-50"
            >
              {submitting ? 'Gönderiliyor…' : planChanged ? 'Yeni Planı Onayla' : 'Onayla ve Gönder'}
            </button>
          )}
        </footer>
      </div>
    </dialog>
  );
}

export function RotationConfirmDialog({ onResult }: { onResult?: RotationResultHandler }) {
  const target = useAppStore((s) => s.rotationTarget);
  const clearRotationTarget = useAppStore((s) => s.clearRotationTarget);
  const blocked = useAppStore((s) =>
    s.offline || !s.authVerified || s.reconciling || !s.reconciled || !s.accountVerified || Boolean(s.accountError),
  );

  useEffect(() => {
    if (target && blocked && getTradeBlockReason()) clearRotationTarget();
  }, [target, blocked, clearRotationTarget]);

  if (!target || blocked) return null;
  return <RotationDialog key={target} target={target} onResult={onResult} />;
}
