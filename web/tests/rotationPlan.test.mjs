import assert from 'node:assert/strict';
import test from 'node:test';
import { parseRotationPreview } from '../src/lib/rotationPlan.ts';
import {
  OFFLINE_TRADE_ERROR,
  clearPendingTradeRequest,
  fetchRotationPreview,
  loadPendingTradeRequest,
  queryTradeRequestStatus,
  sendRotation,
  setTradeOnline,
} from '../src/tradeRequests.ts';

function planReply(fingerprint, changes = {}) {
  return {
    ok: true,
    plan_fingerprint: fingerprint,
    plan: {
      symbol: 'ETHTRY',
      trSymbol: 'ETH_TRY',
      targetBase: 'ETH',
      openOrders: [{
        order_id: '101',
        symbol: 'HOME_TRY',
        side: 'SELL',
        price: 60,
        orig_qty: 8,
        executed_qty: 2,
        remaining_qty: 6,
      }],
      sellAssets: [{ asset: 'HOME', free: 4, locked: 6, qty: 10, price: 60, tryValue: 600 }],
      excludedTargetAsset: null,
      skippedAssets: [{ asset: 'DUST', free: 1, locked: 0, qty: 1, tryValue: 5, reason: 'below_min' }],
      freeTry: 1000,
      lockedTry: 0,
      sellTryEstimate: 600,
      estimatedTotalTry: 1600,
      estimatedSpendTry: 1587.20,
      belowMinBuy: false,
      ...changes,
    },
  };
}

test('only accepts a complete server preview for the requested target', () => {
  const reply = planReply('opaque-server-id');
  for (const target of ['ETHTRY', ' eth_try ', 'ETH']) {
    const preview = parseRotationPreview(reply, target);
    assert.equal(preview?.fingerprint, reply.plan_fingerprint);
    assert.equal(preview?.plan.openOrders[0].remaining_qty, 6);
    assert.equal(preview?.plan.estimatedSpendTry, 1587.20);
  }
  assert.equal(parseRotationPreview(reply, 'BTCTRY'), null);
  assert.equal(parseRotationPreview(planReply(' '), 'ETHTRY'), null);
  assert.equal(parseRotationPreview(planReply('id', { openOrders: [{}] }), 'ETHTRY'), null);
  assert.equal(parseRotationPreview(planReply('id', { estimatedSpendTry: null }), 'ETHTRY'), null);
  assert.equal(parseRotationPreview(planReply('id', { belowMinBuy: undefined }), 'ETHTRY'), null);
});

test('sends the server fingerprint exactly once with a request ID after explicit confirmation', async (t) => {
  const controller = new AbortController();
  const token = 'kJy3.opaque-server-plan';
  const mock = t.mock.method(globalThis, 'fetch', (path, options) => {
    if (options.method === 'GET') return Response.json(planReply(token));
    return Response.json({ ok: true, message: 'Rotasyon tamamlandı.', terminal: true });
  });
  const result = await fetchRotationPreview('ETHTRY', controller.signal);
  assert.equal(result.ok, true);
  assert.equal(mock.mock.callCount(), 1);
  assert.deepEqual(mock.mock.calls[0].arguments, [
    '/api/tr/rotate/preview?symbol=ETHTRY',
    { method: 'GET', cache: 'no-store', signal: controller.signal },
  ]);

  const confirmed = await sendRotation('ETHTRY', result.preview.fingerprint);
  assert.equal(confirmed.ok, true);
  assert.equal(mock.mock.callCount(), 2);
  const [path, options] = mock.mock.calls[1].arguments;
  assert.equal(path, '/api/tr/rotate');
  const body = JSON.parse(options.body);
  assert.deepEqual(body, { symbol: 'ETHTRY', expected_plan_fingerprint: token, request_id: confirmed.requestId });
  assert.match(body.request_id, /^[a-zA-Z0-9_-]{8,96}$/);
});

test('a changed plan requires a fresh preview and yields a new request ID for the next confirmation', async (t) => {
  const calls = [];
  const replies = [
    Response.json(planReply('before')),
    Response.json({ ok: false, plan_changed: true, error: 'Rotasyon planı değişti.' }, { status: 409 }),
    Response.json(planReply('after', { lockedTry: 100, estimatedTotalTry: 1700, estimatedSpendTry: 1686.4 })),
    Response.json({ ok: true, message: 'Rotasyon tamamlandı.', terminal: true }),
  ];
  t.mock.method(globalThis, 'fetch', (path, options) => {
    calls.push({ path, body: options.body ? JSON.parse(options.body) : null });
    return replies.shift();
  });

  const first = await fetchRotationPreview('ETHTRY');
  const changed = await sendRotation('ETHTRY', first.preview.fingerprint);
  assert.equal(changed.ok, false);
  assert.equal(changed.planChanged, true);
  assert.equal(changed.httpStatus, 409);
  assert.equal(calls.length, 2);

  const latest = await fetchRotationPreview('ETHTRY');
  assert.equal(latest.preview.plan.estimatedSpendTry, 1686.4);
  assert.equal(calls.length, 3);
  const confirmed = await sendRotation('ETHTRY', latest.preview.fingerprint);
  assert.equal(confirmed.ok, true);
  assert.equal(calls.length, 4);
  assert.equal(calls[1].body.expected_plan_fingerprint, 'before');
  assert.equal(calls[3].body.expected_plan_fingerprint, 'after');
  assert.notEqual(calls[1].body.request_id, calls[3].body.request_id);
});

test('rotations without a plan or while offline make no request', async (t) => {
  const mock = t.mock.method(globalThis, 'fetch', () => Response.json({ ok: true }));
  assert.equal((await sendRotation('ETHTRY')).ok, false);
  assert.equal((await sendRotation('ETHTRY', ' ')).ok, false);
  setTradeOnline(false);
  try {
    assert.deepEqual(await fetchRotationPreview('ETHTRY'), { ok: false, text: OFFLINE_TRADE_ERROR });
    assert.deepEqual(await sendRotation('ETHTRY', 'issued'), { ok: false, text: OFFLINE_TRADE_ERROR });
    assert.equal(mock.mock.callCount(), 0);
  } finally {
    setTradeOnline(true);
  }
});

test('preview returns recovery text for HTTP, network and invalid plan failures', async (t) => {
  const replies = [
    () => Response.json({ ok: false, error: 'Hesap doğrulanamadı.' }, { status: 502 }),
    () => { throw new TypeError('network error'); },
    () => Response.json(planReply('token', { symbol: 'SOLTRY' })),
  ];
  t.mock.method(globalThis, 'fetch', () => replies.shift()());
  assert.deepEqual(await fetchRotationPreview('ETHTRY'), { ok: false, text: 'Hesap doğrulanamadı.' });
  assert.match((await fetchRotationPreview('ETHTRY')).text, /bağlantınızı kontrol/i);
  assert.deepEqual(await fetchRotationPreview('ETHTRY'), { ok: false, text: 'Rotasyon önizlemesi doğrulanamadı.' });
});

test('another 409 surfaces the refusal without requesting another plan', async (t) => {
  const mock = t.mock.method(globalThis, 'fetch', () => Response.json(
    { ok: false, error: 'Başka bir işlem sürüyor.' }, { status: 409 },
  ));
  const result = await sendRotation('ETHTRY', 'issued');
  assert.equal(result.ok, false);
  assert.equal(result.httpStatus, 409);
  assert.equal(result.planChanged, undefined);
  assert.equal(mock.mock.callCount(), 1);
});

test('a lost POST response preserves the request ID and blocks further rotations until status resolves', async (t) => {
  clearPendingTradeRequest();
  const calls = [];
  t.mock.method(globalThis, 'fetch', (path, options) => {
    calls.push({ path, options });
    if (calls.length === 1) {
      setTradeOnline(false);
      throw new TypeError('network went offline while submitting');
    }
    return Response.json({ ok: true, terminal: true, message: 'Rotasyon tamamlandı.' });
  });

  try {
    const result = await sendRotation('ETHTRY', 'existing-plan');
    assert.equal(result.pending, true);
    assert.match(result.text, /rotasyon sonucu doğrulanamadı/i);
    const requestId = JSON.parse(calls[0].options.body).request_id;
    assert.equal(result.requestId, requestId);
    assert.equal(loadPendingTradeRequest()?.requestId, requestId);
    setTradeOnline(true);

    const retry = await sendRotation('ETHTRY', 'different-plan');
    assert.equal(retry.ok, false);
    assert.equal(calls.length, 1);
    const status = await queryTradeRequestStatus(requestId);
    assert.equal(status.terminal, true);
    assert.equal(status.ok, true);
    assert.equal(calls[1].path, `/api/tr/requests/${requestId}`);
    assert.equal(calls[1].options.method, 'GET');
    assert.equal(loadPendingTradeRequest(), null);
  } finally {
    setTradeOnline(true);
    clearPendingTradeRequest();
  }
});
