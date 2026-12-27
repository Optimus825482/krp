import assert from 'node:assert/strict';
import test from 'node:test';
import {
  ROTATION_MIN_BUY_TRY,
  ROTATION_MIN_SELL_TRY,
  ROTATION_SPEND_MULTIPLIER,
  computeRotationAccountFingerprint,
  computeRotationPlan,
  normalizeRotationBaseAsset,
  toTrSymbol,
} from '../src/lib/rotationPlan.ts';

test('normalizes target symbols identically to server to_tr_symbol', () => {
  assert.equal(toTrSymbol('HOMETRY'), 'HOME_TRY');
  assert.equal(toTrSymbol('home_try'), 'HOME_TRY');
  assert.equal(toTrSymbol('HOME'), 'HOME_TRY');
  assert.equal(normalizeRotationBaseAsset('HOMETRY'), 'HOME');
  assert.equal(normalizeRotationBaseAsset('home_try'), 'HOME');
  assert.equal(normalizeRotationBaseAsset('HOME'), 'HOME');
});

test('excludes target base asset from sales and applies exact 0.992 spend multiplier', () => {
  const account = {
    configured: true,
    free_try: 1000,
    balances: [
      { asset: 'TRY', free: 1000, locked: 0, live_price: 1, try_value: 1000 },
      { asset: 'HOME', free: 10, locked: 0, live_price: 60, try_value: 600 },
    ],
    open_orders: [],
  };

  const plan = computeRotationPlan(account, 'HOMETRY');
  assert.ok(plan);
  assert.equal(plan.targetBase, 'HOME');
  assert.equal(plan.sellAssets.length, 0);
  assert.ok(plan.excludedTargetAsset);
  assert.equal(plan.excludedTargetAsset.asset, 'HOME');
  assert.equal(plan.excludedTargetAsset.qty, 10);
  assert.equal(plan.excludedTargetAsset.tryValue, 600);
  assert.equal(ROTATION_SPEND_MULTIPLIER, 0.992);
  assert.equal(plan.estimatedSpendTry, 992);
  assert.equal(plan.belowMinBuy, false);
});

test('applies 10 TRY minimum threshold accurately across 5, 10, 20, and 50 TRY balances', () => {
  assert.equal(ROTATION_MIN_SELL_TRY, 10);
  const account = {
    configured: true,
    free_try: 100,
    balances: [
      { asset: 'TRY', free: 100, locked: 0, live_price: 1, try_value: 100 },
      { asset: 'DUST', free: 1, locked: 0, live_price: 5, try_value: 5 },
      { asset: 'TEN', free: 1, locked: 0, live_price: 10, try_value: 10 },
      { asset: 'TWENTY', free: 2, locked: 0, live_price: 10, try_value: 20 },
      { asset: 'FIFTY', free: 5, locked: 0, live_price: 10, try_value: 50 },
    ],
    open_orders: [],
  };

  const plan = computeRotationPlan(account, 'BTCTRY');
  assert.ok(plan);
  assert.deepEqual(
    plan.sellAssets.map((a) => a.asset),
    ['TEN', 'TWENTY', 'FIFTY'],
  );
  assert.deepEqual(
    plan.skippedAssets.map((a) => a.asset),
    ['DUST'],
  );
  // (100 + 10 + 20 + 50) * 0.992 = 178.56
  assert.equal(plan.estimatedTotalTry, 180);
  assert.equal(plan.estimatedSpendTry, 178.56);
});

test('includes locked quantity (free + locked) freed after order cancellation', () => {
  const account = {
    configured: true,
    free_try: 0,
    balances: [
      { asset: 'TRY', free: 0, locked: 200, live_price: 1, try_value: 200 },
      { asset: 'AVAX', free: 2, locked: 8, live_price: 100, try_value: 1000 },
    ],
    open_orders: [{ order_id: '101', symbol: 'AVAX_TRY', side: 'SELL', price: 110, orig_qty: 8 }],
  };

  const plan = computeRotationPlan(account, 'BTCTRY');
  assert.ok(plan);
  assert.equal(plan.sellAssets.length, 1);
  assert.equal(plan.sellAssets[0].asset, 'AVAX');
  assert.equal(plan.sellAssets[0].free, 2);
  assert.equal(plan.sellAssets[0].locked, 8);
  assert.equal(plan.sellAssets[0].qty, 10);
  assert.equal(plan.sellAssets[0].tryValue, 1000);
  assert.equal(plan.lockedTry, 200);
  assert.equal(plan.openOrders.length, 1);
  // (0 + 200 + 1000) * 0.992 = 1190.4
  assert.equal(plan.estimatedSpendTry, 1190.4);
});

test('flags below-minimum buy threshold matching server 15 TRY floor', () => {
  assert.equal(ROTATION_MIN_BUY_TRY, 15);
  const plan = computeRotationPlan(
    { configured: true, free_try: 15.1, balances: [], open_orders: [] },
    'BTCTRY',
  );
  assert.ok(plan);
  // floor(15.1 * 0.992 * 100) / 100 = 14.97 < 15
  assert.equal(plan.estimatedSpendTry, 14.97);
  assert.equal(plan.belowMinBuy, true);
});

test('account fingerprint invalidates when balances, locked amounts, or open orders change', () => {
  const base = {
    configured: true,
    free_try: 500,
    balances: [{ asset: 'AVAX', free: 2, locked: 8, live_price: 100, try_value: 1000 }],
    open_orders: [{ order_id: '1', symbol: 'AVAX_TRY', side: 'SELL', price: 110, orig_qty: 8, executed_qty: 0 }],
  };
  const fp1 = computeRotationAccountFingerprint(base);
  const fpSameReordered = computeRotationAccountFingerprint({
    ...base,
    balances: [{ asset: 'avax', free: 2, locked: 8, live_price: 100, try_value: 1000 }],
  });
  const fpTryChanged = computeRotationAccountFingerprint({ ...base, free_try: 499 });
  const fpLockedChanged = computeRotationAccountFingerprint({
    ...base,
    balances: [{ asset: 'AVAX', free: 3, locked: 7, live_price: 100, try_value: 1000 }],
  });
  const fpOrdersChanged = computeRotationAccountFingerprint({ ...base, open_orders: [] });

  assert.equal(fp1, fpSameReordered);
  assert.notEqual(fp1, fpTryChanged);
  assert.notEqual(fp1, fpLockedChanged);
  assert.notEqual(fp1, fpOrdersChanged);
  assert.equal(computeRotationAccountFingerprint(null), 'none');
});
