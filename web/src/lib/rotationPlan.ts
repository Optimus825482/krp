export const ROTATION_MIN_SELL_TRY = 10;
export const ROTATION_SPEND_MULTIPLIER = 0.992;
export const ROTATION_MIN_BUY_TRY = 15;

export interface RotationOpenOrderLike {
  order_id?: string | number;
  symbol?: string;
  side?: string;
  price?: number;
  orig_qty?: number;
  executed_qty?: number;
}

export interface RotationBalanceLike {
  asset?: string;
  free?: number;
  locked?: number;
  try_value?: number;
  live_price?: number;
}

export interface RotationAccountLike {
  configured?: boolean;
  free_try?: number;
  balances?: RotationBalanceLike[];
  open_orders?: RotationOpenOrderLike[];
}

export interface RotationSellAsset {
  asset: string;
  free: number;
  locked: number;
  qty: number;
  price: number;
  tryValue: number;
}

export interface RotationExcludedAsset {
  asset: string;
  free: number;
  locked: number;
  qty: number;
  tryValue: number;
  reason: 'target' | 'below_min' | 'unpriced';
}

export interface RotationPlan {
  symbol: string;
  trSymbol: string;
  targetBase: string;
  openOrders: RotationOpenOrderLike[];
  sellAssets: RotationSellAsset[];
  excludedTargetAsset: RotationExcludedAsset | null;
  skippedAssets: RotationExcludedAsset[];
  freeTry: number;
  lockedTry: number;
  sellTryEstimate: number;
  estimatedTotalTry: number;
  estimatedSpendTry: number;
  belowMinBuy: boolean;
}

function nonNeg(value: unknown): number {
  const n = typeof value === 'number' ? value : Number(value);
  return Number.isFinite(n) && n > 0 ? n : 0;
}

export function toTrSymbol(sym: string): string {
  const up = sym.trim().toUpperCase();
  if (up.includes('_')) return up;
  if (up.endsWith('TRY')) return `${up.slice(0, -3)}_TRY`;
  return `${up}_TRY`;
}

export function normalizeRotationBaseAsset(targetSymbol: string): string {
  const trSymbol = toTrSymbol(targetSymbol);
  return trSymbol.endsWith('_TRY') ? trSymbol.slice(0, -4) : trSymbol;
}

export function computeRotationAccountFingerprint(acct: RotationAccountLike | null | undefined): string {
  if (!acct) return 'none';
  const orders = (Array.isArray(acct.open_orders) ? acct.open_orders : [])
    .map((o) => `${o.order_id ?? ''}:${o.symbol ?? ''}:${o.side ?? ''}:${o.price ?? ''}:${o.orig_qty ?? ''}:${o.executed_qty ?? ''}`)
    .sort()
    .join(',');
  const bals = (Array.isArray(acct.balances) ? acct.balances : [])
    .filter((b) => nonNeg(b.free) > 0 || nonNeg(b.locked) > 0)
    .map((b) => `${(b.asset ?? '').trim().toUpperCase()}:${nonNeg(b.free).toFixed(8)}:${nonNeg(b.locked).toFixed(8)}`)
    .sort()
    .join(',');
  const configured = acct.configured === undefined ? '' : acct.configured ? '1|' : '0|';
  return `${configured}${nonNeg(acct.free_try).toFixed(2)}|${orders}|${bals}`;
}

export function computeRotationPlan(
  accountData: RotationAccountLike | null | undefined,
  targetSymbol: string,
): RotationPlan | null {
  if (!accountData || !targetSymbol.trim()) return null;

  const trSymbol = toTrSymbol(targetSymbol);
  const targetBase = normalizeRotationBaseAsset(targetSymbol);
  const displaySymbol = trSymbol.endsWith('_TRY') ? `${targetBase}TRY` : targetSymbol.trim().toUpperCase();
  const balances = Array.isArray(accountData.balances) ? accountData.balances : [];
  const openOrders = Array.isArray(accountData.open_orders) ? accountData.open_orders : [];

  const tryRow = balances.find((b) => (b.asset ?? '').trim().toUpperCase() === 'TRY');
  const freeTry = accountData.free_try !== undefined ? nonNeg(accountData.free_try) : nonNeg(tryRow?.free);
  const lockedTry = nonNeg(tryRow?.locked);

  const sellAssets: RotationSellAsset[] = [];
  const skippedAssets: RotationExcludedAsset[] = [];
  let excludedTargetAsset: RotationExcludedAsset | null = null;

  for (const row of balances) {
    const asset = (row.asset ?? '').trim().toUpperCase();
    if (!asset || asset === 'TRY') continue;

    const free = nonNeg(row.free);
    const locked = nonNeg(row.locked);
    const qty = free + locked;
    if (qty <= 0) continue;

    const livePrice = nonNeg(row.live_price);
    const rawTryValue = nonNeg(row.try_value);
    const price = livePrice > 0 ? livePrice : rawTryValue > 0 ? rawTryValue / qty : 0;
    const tryValue = livePrice > 0 ? qty * livePrice : rawTryValue;

    if (asset === targetBase) {
      excludedTargetAsset = {
        asset,
        free,
        locked,
        qty,
        tryValue,
        reason: 'target',
      };
      continue;
    }

    if (!(price > 0) || !Number.isFinite(tryValue)) {
      skippedAssets.push({ asset, free, locked, qty, tryValue: 0, reason: 'unpriced' });
      continue;
    }

    if (tryValue < ROTATION_MIN_SELL_TRY) {
      skippedAssets.push({ asset, free, locked, qty, tryValue, reason: 'below_min' });
      continue;
    }

    sellAssets.push({ asset, free, locked, qty, price, tryValue });
  }

  const sellTryEstimate = sellAssets.reduce((acc, item) => acc + item.tryValue, 0);
  const estimatedTotalTry = freeTry + lockedTry + sellTryEstimate;
  const estimatedSpendTry = Math.floor(estimatedTotalTry * ROTATION_SPEND_MULTIPLIER * 100) / 100;

  return {
    symbol: displaySymbol,
    trSymbol,
    targetBase,
    openOrders,
    sellAssets,
    excludedTargetAsset,
    skippedAssets,
    freeTry,
    lockedTry,
    sellTryEstimate,
    estimatedTotalTry,
    estimatedSpendTry,
    belowMinBuy: estimatedSpendTry < ROTATION_MIN_BUY_TRY,
  };
}
