import assert from 'node:assert/strict';
import test from 'node:test';
import {
  AUTH_UNVERIFIED_TRADE_ERROR,
  OFFLINE_TRADE_ERROR,
  RECONCILE_FAILED_TRADE_ERROR,
  RECONCILING_TRADE_ERROR,
  clearPendingTradeRequest,
  getAccountPayloadError,
  loadPendingTradeRequest,
  postTrAction,
  queryTradeRequestStatus,
  sendRotation,
  sendTrade,
  setStatusQueryGuardChecker,
  setTradeGuardChecker,
  setTradeOnline,
} from '../src/tradeRequests.ts';

test('a second action cannot submit while a trade request is in flight', async (t) => {
  let finish;
  const fetchMock = t.mock.method(globalThis, 'fetch', () => new Promise((resolve) => {
    finish = resolve;
  }));

  const first = sendTrade('/api/tr/buy', { symbol: 'ETHTRY', try_amount: 250 }, 'Emir gönderildi.');
  assert.equal((await sendRotation('BTCTRY', 'server-issued-plan')).ok, false);
  assert.equal(fetchMock.mock.callCount(), 1);

  const [path, options] = fetchMock.mock.calls[0].arguments;
  const body = JSON.parse(options.body);
  assert.equal(path, '/api/tr/buy');
  assert.equal(body.symbol, 'ETHTRY');
  assert.match(body.request_id, /^[a-zA-Z0-9_-]{8,96}$/);

  finish(Response.json({ ok: true }));
  const res = await first;
  assert.equal(res.ok, true);
  assert.equal(res.text, 'Emir gönderildi.');
  assert.equal(res.requestId, body.request_id);
});

test('network errors and pending responses keep the request ID until confirmation', async (t) => {
  const replies = [
    () => { throw new TypeError('network error'); },
    () => new Response('Bad gateway', { status: 502 }),
    () => Response.json({ ok: false, pending: true }, { status: 409 }),
    () => Response.json({ ok: true, message: 'Alım tamamlandı.' }),
    () => Response.json({ ok: true }),
  ];
  const requestIds = [];
  t.mock.method(globalThis, 'fetch', (_path, options) => {
    requestIds.push(JSON.parse(options.body).request_id);
    return replies.shift()();
  });

  const submit = () => sendTrade('/api/tr/buy', { symbol: 'BTCTRY', try_amount: 500 }, 'Alım tamamlandı.');
  assert.equal((await submit()).ok, false);
  assert.equal((await submit()).ok, false);
  assert.equal((await submit()).ok, false);
  const r4 = await submit();
  assert.equal(r4.ok, true);
  assert.equal(r4.text, 'Alım tamamlandı.');
  assert.equal((await submit()).ok, true);
  assert.deepEqual(requestIds.slice(0, 4), Array(4).fill(requestIds[0]));
  assert.notEqual(requestIds[4], requestIds[0]);
});

test('an M1 buy with no verified response preserves its request ID for read-only status lookup', async (t) => {
  clearPendingTradeRequest();
  const calls = [];
  t.mock.method(globalThis, 'fetch', (path, options) => {
    calls.push({ path, options });
    if (calls.length === 1) throw new TypeError('network error');
    return Response.json({ ok: true, terminal: true, order_status: 'FILLED' });
  });

  try {
    const result = await sendTrade(
      '/api/tr/buy',
      { symbol: 'ETHTRY', try_amount: 500, event_id: 'ETHTRY:1780000020000' },
      'Alım tamamlandı.',
    );
    assert.equal(result.pending, true);
    assert.match(result.text, /m1 patlama alımı sonucu doğrulanamadı/i);
    assert.equal(calls.length, 1);
    const body = JSON.parse(calls[0].options.body);
    assert.equal(loadPendingTradeRequest()?.requestId, body.request_id);

    const status = await queryTradeRequestStatus(body.request_id);
    assert.equal(status.terminal, true);
    assert.equal(status.ok, true);
    assert.equal(calls.length, 2);
    assert.equal(calls[1].path, `/api/tr/requests/${body.request_id}`);
    assert.equal(calls[1].options.method, 'GET');
  } finally {
    clearPendingTradeRequest();
  }
});

test('HTTP error and business refusal cannot show a success message', async (t) => {
  const replies = [
    Response.json({ ok: true }, { status: 401 }),
    Response.json({ ok: false, error: 'Satış tamamlanamadı.' }),
  ];
  const fetchMock = t.mock.method(globalThis, 'fetch', () => replies.shift());
  const body = { symbol: 'HOMETRY', quantity: 2, price: 50 };

  assert.equal((await sendTrade('/api/tr/limit-sell', body, 'Emir gönderildi.')).ok, false);
  const r2 = await sendTrade('/api/tr/limit-sell', body, 'Emir gönderildi.');
  assert.equal(r2.ok, false);
  assert.equal(r2.text, 'Satış tamamlanamadı.');
  const ids = fetchMock.mock.calls.map(({ arguments: [, options] }) => JSON.parse(options.body).request_id);
  assert.notEqual(ids[0], ids[1]);
});

test('market sell routes through sendTrade with request_id idempotency', async (t) => {
  const fetchMock = t.mock.method(globalThis, 'fetch', () => Response.json({ ok: true }));
  const result = await sendTrade('/api/tr/sell', { symbol: 'BTC', quantity: 0.01 }, 'BTC piyasa satışı gönderildi.');
  assert.equal(result.ok, true);
  assert.equal(result.text, 'BTC piyasa satışı gönderildi.');
  const [path, options] = fetchMock.mock.calls[0].arguments;
  const body = JSON.parse(options.body);
  assert.equal(path, '/api/tr/sell');
  assert.equal(body.symbol, 'BTC');
  assert.equal(body.quantity, 0.01);
  assert.match(body.request_id, /^[a-zA-Z0-9_-]{8,96}$/);
  assert.equal(result.requestId, body.request_id);
});

test('offline state blocks sendTrade, sendRotation, and postTrAction with zero fetch calls', async (t) => {
  const fetchMock = t.mock.method(globalThis, 'fetch', () => Response.json({ ok: true }));
  setTradeOnline(false);
  try {
    assert.deepEqual(
      await sendTrade('/api/tr/buy', { symbol: 'BTCTRY', try_amount: 500 }, 'Emir gönderildi.'),
      { ok: false, text: OFFLINE_TRADE_ERROR },
    );
    assert.deepEqual(await sendRotation('ETHTRY', 'server-issued-plan'), { ok: false, text: OFFLINE_TRADE_ERROR });
    await assert.rejects(
      () => postTrAction('/api/tr/cancel', { symbol: 'BTCTRY', order_id: '1' }),
      { message: OFFLINE_TRADE_ERROR },
    );
    assert.equal(fetchMock.mock.callCount(), 0);
  } finally {
    setTradeOnline(true);
  }
});

test('HTTP 202 pending response reports bekliyor/işleniyor and preserves request_id', async (t) => {
  const replies = [
    () => Response.json({ ok: true, pending: true, data: { orderId: 23 } }, { status: 202 }),
    () => Response.json({ ok: true, message: 'Emir gerçekleşti.' }),
  ];
  const requestIds = [];
  t.mock.method(globalThis, 'fetch', (_path, options) => {
    requestIds.push(JSON.parse(options.body).request_id);
    return replies.shift()();
  });

  const payload = { symbol: 'SOLTRY', try_amount: 300 };
  const first = await sendTrade('/api/tr/buy', payload, 'Alım tamamlandı.');
  assert.equal(first.ok, false);
  assert.equal(first.pending, true);
  assert.match(first.text, /bekliyor\s*\/\s*işleniyor/i);
  assert.match(first.text, /23/);

  const second = await sendTrade('/api/tr/buy', payload, 'Alım tamamlandı.');
  assert.equal(second.ok, true);
  assert.equal(second.text, 'Emir gerçekleşti.');
  assert.equal(requestIds[0], requestIds[1]);
});

test('offline to online transition with reconciling or unverified auth blocks POSTs with zero fetch calls', async (t) => {
  const fetchMock = t.mock.method(globalThis, 'fetch', () => Response.json({ ok: true }));
  let state = { offline: true, reconciling: false, authVerified: false };
  setTradeGuardChecker(() => {
    if (state.offline) return OFFLINE_TRADE_ERROR;
    if (state.reconciling) return RECONCILING_TRADE_ERROR;
    if (!state.authVerified) return AUTH_UNVERIFIED_TRADE_ERROR;
    return null;
  });
  try {
    // 1. Offline
    assert.deepEqual(await sendRotation('BTCTRY', 'server-issued-plan'), { ok: false, text: OFFLINE_TRADE_ERROR });
    // 2. Back online but reconciling auth/account
    state = { offline: false, reconciling: true, authVerified: false };
    assert.deepEqual(
      await sendTrade('/api/tr/buy', { symbol: 'BTCTRY', try_amount: 500 }, 'Alım tamamlandı.'),
      { ok: false, text: RECONCILING_TRADE_ERROR },
    );
    await assert.rejects(
      () => postTrAction('/api/tr/sell', { symbol: 'BTC', quantity: 0.01 }),
      { message: RECONCILING_TRADE_ERROR },
    );
    // 3. Reconciling finished but auth still unverified
    state = { offline: false, reconciling: false, authVerified: false };
    assert.deepEqual(
      await sendTrade('/api/tr/sell', { symbol: 'BTC', quantity: 0.01 }, 'Satış tamamlandı.'),
      { ok: false, text: AUTH_UNVERIFIED_TRADE_ERROR },
    );
    assert.equal(fetchMock.mock.callCount(), 0);
  } finally {
    setTradeGuardChecker(null);
    setTradeOnline(true);
  }
});

test('partial fill details and read-only queryTradeRequestStatus GET work without POST retry', async (t) => {
  const fetchMock = t.mock.method(globalThis, 'fetch', (url, options) => {
    if (options?.method === 'POST') {
      return Response.json(
        {
          ok: true,
          pending: true,
          data: {
            orderId: 99,
            status: 'PARTIALLY_FILLED',
            executedQty: '4',
            origQty: '10',
          },
        },
        { status: 202 },
      );
    }
    return Response.json({
      ok: true,
      data: {
        orderId: 99,
        status: 'FILLED',
        executedQty: '10',
        origQty: '10',
      },
    });
  });

  const pending = await sendTrade('/api/tr/sell', { symbol: 'ETH', quantity: 10 }, 'Satış tamamlandı.');
  assert.equal(pending.ok, false);
  assert.equal(pending.pending, true);
  assert.equal(pending.orderId, 99);
  assert.equal(pending.orderStatus, 'PARTIALLY_FILLED');
  assert.equal(pending.executedQty, 4);
  assert.equal(pending.orderRemainingQty, 6);
  assert.equal(pending.remainingQty, 6);
  assert.ok(pending.requestId);
  assert.match(pending.text, /PARTIALLY_FILLED: 4 gerçekleşti, emirde kalan 6/);

  const queried = await queryTradeRequestStatus(pending.requestId);
  assert.equal(queried.ok, true);
  assert.equal(queried.terminal, true);
  assert.equal(queried.orderStatus, 'FILLED');
  assert.equal(queried.executedQty, 10);
  assert.equal(queried.orderRemainingQty, 0);
  assert.equal(queried.remainingQty, 0);
  assert.equal(fetchMock.mock.callCount(), 2);
  const [getUrl, getOpts] = fetchMock.mock.calls[1].arguments;
  assert.equal(getUrl, `/api/tr/requests/${encodeURIComponent(pending.requestId)}`);
  assert.equal(getOpts.method, 'GET');
});

test('terminal 200 FILLED formats executed/orderRemaining/positionRemaining and clears request_id', async (t) => {
  const sentIds = [];
  t.mock.method(globalThis, 'fetch', (_url, options) => {
    if (options?.method === 'POST') {
      sentIds.push(JSON.parse(options.body).request_id);
      if (sentIds.length === 1) {
        return Response.json(
          { ok: true, pending: true, data: { orderId: 101, status: 'NEW' } },
          { status: 202 },
        );
      }
      return Response.json({ ok: true, message: 'Yeni satış tamamlandı.' });
    }
    return Response.json({
      ok: true,
      data: {
        orderId: 101,
        status: 'FILLED',
        executedQty: '4',
        orderRemainingQty: '0',
        remainingQty: '6',
      },
    });
  });

  const payload = { symbol: 'AVAX', quantity: 4 };
  const pending = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(pending.pending, true);
  assert.ok(pending.requestId);

  const settled = await queryTradeRequestStatus(pending.requestId);
  assert.equal(settled.ok, true);
  assert.equal(settled.terminal, true);
  assert.equal(settled.executedQty, 4);
  assert.equal(settled.orderRemainingQty, 0);
  assert.equal(settled.remainingQty, 6);
  assert.ok(
    settled.text.includes('4 gerçekleşti, emirde kalan 0, pozisyonda kalan 6'),
    `Unexpected text: ${settled.text}`,
  );

  const second = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(second.ok, true);
  assert.equal(sentIds.length, 2);
  assert.notEqual(sentIds[1], sentIds[0]);
});

test('queryTradeRequestStatus keeps stored request_id on HTTP 503 and network error', async (t) => {
  const sentIds = [];
  let getAttempt = 0;
  t.mock.method(globalThis, 'fetch', (_url, options) => {
    if (options?.method === 'POST') {
      sentIds.push(JSON.parse(options.body).request_id);
      return Response.json({ ok: true, pending: true, data: { orderId: 202 } }, { status: 202 });
    }
    getAttempt += 1;
    if (getAttempt === 1) {
      return new Response('Service Unavailable', { status: 503 });
    }
    throw new TypeError('network error');
  });

  const payload = { symbol: 'DOT', quantity: 5 };
  const pending = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(pending.pending, true);

  const err503 = await queryTradeRequestStatus(pending.requestId);
  assert.equal(err503.ok, false);
  assert.equal(err503.terminal, false);
  assert.equal(err503.errorRetryable, true);

  const errNet = await queryTradeRequestStatus(pending.requestId);
  assert.equal(errNet.ok, false);
  assert.equal(errNet.terminal, false);
  assert.equal(errNet.errorRetryable, true);

  // Re-submitting the identical sale must still reuse the same request_id
  const retry = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(retry.pending, true);
  assert.equal(sentIds.length, 2);
  assert.equal(sentIds[1], sentIds[0]);
});

test('un-reconciled state blocks trade POSTs with zero fetch calls', async (t) => {
  const fetchMock = t.mock.method(globalThis, 'fetch', () => Response.json({ ok: true }));
  const state = { offline: false, reconciling: false, authVerified: true, reconciled: false };
  setTradeGuardChecker(() => {
    if (state.offline) return OFFLINE_TRADE_ERROR;
    if (state.reconciling) return RECONCILING_TRADE_ERROR;
    if (!state.authVerified) return AUTH_UNVERIFIED_TRADE_ERROR;
    if (!state.reconciled) return RECONCILE_FAILED_TRADE_ERROR;
    return null;
  });
  try {
    assert.deepEqual(
      await sendTrade('/api/tr/buy', { symbol: 'BTCTRY', try_amount: 100 }, 'Alım tamamlandı.'),
      { ok: false, text: RECONCILE_FAILED_TRADE_ERROR },
    );
    await assert.rejects(
      () => postTrAction('/api/tr/sell', { symbol: 'BTC', quantity: 0.01 }),
      { message: RECONCILE_FAILED_TRADE_ERROR },
    );
    assert.equal(fetchMock.mock.callCount(), 0);
  } finally {
    setTradeGuardChecker(null);
    setTradeOnline(true);
  }
});

test('queryTradeRequestStatus treats 401, 403, ambiguous 404, 408, 429, 503 as non-terminal and preserves request_id', async (t) => {
  const sentIds = [];
  let nextStatus = 401;
  t.mock.method(globalThis, 'fetch', (_url, options) => {
    if (options?.method === 'POST') {
      sentIds.push(JSON.parse(options.body).request_id);
      return Response.json({ ok: true, pending: true, data: { orderId: 303 } }, { status: 202 });
    }
    return Response.json({ ok: false, error: `HTTP ${nextStatus}` }, { status: nextStatus });
  });

  const payload = { symbol: 'SOL', quantity: 3 };
  const pending = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(pending.pending, true);
  assert.ok(pending.requestId);

  for (const status of [401, 403, 404, 408, 429, 503]) {
    nextStatus = status;
    const res = await queryTradeRequestStatus(pending.requestId);
    assert.equal(res.terminal, false, `Expected terminal=false for HTTP ${status}`);
    assert.equal(res.errorRetryable, true, `Expected errorRetryable=true for HTTP ${status}`);
  }

  const retry = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(retry.pending, true);
  assert.equal(sentIds.length, 2);
  assert.equal(sentIds[1], sentIds[0], 'request_id must be preserved across ambiguous HTTP errors');
});

test('getAccountPayloadError rejects HTTP 200 error/unconfigured payloads while allowing valid empty account', () => {
  assert.equal(
    getAccountPayloadError({ configured: true, balances: [], open_orders: [] }),
    null,
  );
  assert.equal(
    getAccountPayloadError({ configured: true, balances: [], open_orders: [], error: null }),
    null,
  );
  assert.ok(
    getAccountPayloadError({
      configured: true,
      balances: [],
      open_orders: [],
      error: 'Mock account unavailable',
    })?.includes('Mock account unavailable'),
  );
  assert.ok(getAccountPayloadError({ configured: false, balances: [], open_orders: [] }));
  assert.ok(getAccountPayloadError({ configured: true, balances: [] }));
  assert.ok(getAccountPayloadError(null));
});

test('queryTradeRequestStatus keeps NEW and PARTIALLY_FILLED non-terminal on HTTP 200 without terminal:true', async (t) => {
  const sentIds = [];
  let nextBody = { ok: true, data: { orderId: 404, status: 'NEW' } };
  t.mock.method(globalThis, 'fetch', (_url, options) => {
    if (options?.method === 'POST') {
      sentIds.push(JSON.parse(options.body).request_id);
      return Response.json({ ok: true, pending: true, data: { orderId: 404 } }, { status: 202 });
    }
    return Response.json(nextBody, { status: 200 });
  });

  const payload = { symbol: 'LINK', quantity: 2 };
  const pending = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(pending.pending, true);

  for (const status of ['NEW', 'PARTIALLY_FILLED']) {
    nextBody = { ok: true, data: { orderId: 404, status, executedQty: '1', remainingQty: '1' } };
    const res = await queryTradeRequestStatus(pending.requestId);
    assert.equal(res.terminal, false, `Expected terminal=false for HTTP 200 status=${status}`);
    assert.equal(res.pending, true, `Expected pending=true for HTTP 200 status=${status}`);
  }

  const retry = await sendTrade('/api/tr/sell', payload, 'Satış tamamlandı.');
  assert.equal(retry.pending, true);
  assert.equal(sentIds[1], sentIds[0], 'request_id must be preserved for non-terminal HTTP 200');
});

test('read-only queryTradeRequestStatus stays allowed when new orders are blocked by unverified/errored account', async (t) => {
  const fetchMock = t.mock.method(globalThis, 'fetch', () =>
    Response.json({
      ok: true,
      data: { orderId: 505, status: 'FILLED', executedQty: '1', orderRemainingQty: '0', remainingQty: '0' },
    }),
  );
  setTradeGuardChecker(() => 'Hesap henüz doğrulanmadı. Yeni işlem ve rotasyon kilitli.');
  setStatusQueryGuardChecker(() => null);
  try {
    const blocked = await sendTrade('/api/tr/buy', { symbol: 'BTCTRY', try_amount: 100 }, 'Alım tamam.');
    assert.equal(blocked.ok, false);
    assert.equal(fetchMock.mock.callCount(), 0);

    const status = await queryTradeRequestStatus('req-505');
    assert.equal(status.ok, true);
    assert.equal(status.terminal, true);
    assert.equal(fetchMock.mock.callCount(), 1);
  } finally {
    setTradeGuardChecker(null);
    setStatusQueryGuardChecker(null);
  }
});
