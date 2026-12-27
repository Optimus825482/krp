export interface RotationOpenOrder {
  order_id: string | number;
  symbol: string;
  side: string;
  price: number;
  orig_qty: number;
  executed_qty: number;
  remaining_qty: number;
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
  openOrders: RotationOpenOrder[];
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

export interface RotationPreview {
  fingerprint: string;
  plan: RotationPlan;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value));
}

function isAmount(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0;
}

function hasAssetAmounts(value: unknown): value is Record<string, unknown> {
  return isRecord(value) && typeof value.asset === 'string' && value.asset.trim().length > 0 &&
    [value.free, value.locked, value.qty, value.tryValue].every(isAmount);
}

function isExcluded(value: unknown): boolean {
  return hasAssetAmounts(value) && ['target', 'below_min', 'unpriced'].includes(String(value.reason));
}

function isOpenOrder(value: unknown): boolean {
  return isRecord(value) &&
    (typeof value.order_id === 'string' || typeof value.order_id === 'number') &&
    typeof value.symbol === 'string' && typeof value.side === 'string' &&
    [value.price, value.orig_qty, value.executed_qty, value.remaining_qty].every(isAmount);
}

function isRotationPlan(value: unknown, targetSymbol: string): value is RotationPlan {
  const targetBase = targetSymbol.trim().toUpperCase().replace(/_?TRY$/, '');
  return isRecord(value) && targetBase.length > 0 &&
    value.targetBase === targetBase && value.symbol === `${targetBase}TRY` &&
    value.trSymbol === `${targetBase}_TRY` &&
    typeof value.belowMinBuy === 'boolean' &&
    [value.freeTry, value.lockedTry, value.sellTryEstimate, value.estimatedTotalTry, value.estimatedSpendTry]
      .every(isAmount) &&
    Array.isArray(value.openOrders) && value.openOrders.every(isOpenOrder) &&
    Array.isArray(value.sellAssets) &&
    value.sellAssets.every((asset) => hasAssetAmounts(asset) && isAmount(asset.price)) &&
    (value.excludedTargetAsset === null || isExcluded(value.excludedTargetAsset)) &&
    Array.isArray(value.skippedAssets) && value.skippedAssets.every(isExcluded);
}

export function parseRotationPreview(value: unknown, targetSymbol: string): RotationPreview | null {
  if (!isRecord(value) || value.ok !== true ||
      typeof value.plan_fingerprint !== 'string' || !value.plan_fingerprint.trim() ||
      !isRotationPlan(value.plan, targetSymbol)) {
    return null;
  }

  return { fingerprint: value.plan_fingerprint, plan: value.plan };
}
