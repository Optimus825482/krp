import assert from 'node:assert/strict';
import test from 'node:test';
import { sendRotation, sendTrade } from '../src/tradeRequests.ts';

test('a second action cannot submit while a trade request is in flight', async (t) => {
  let finish;
  const fetchMock = t.mock.method(globalThis, 'fetch', () => new Promise((resolve) => {
    finish = resolve;
  }));

  const first = sendTrade('/api/tr/buy', { symbol: 'ETHTRY', try_amount: 250 }, 'Emir gönderildi.');
  assert.equal((await sendRotation('BTCTRY')).ok, false);
  assert.equal(fetchMock.mock.callCount(), 1);

  const [path, options] = fetchMock.mock.calls[0].arguments;
  const body = JSON.parse(options.body);
  assert.equal(path, '/api/tr/buy');
  assert.equal(body.symbol, 'ETHTRY');
  assert.match(body.request_id, /^[a-zA-Z0-9_-]{8,96}$/);

  finish(Response.json({ ok: true }));
  assert.deepEqual(await first, { ok: true, text: 'Emir gönderildi.' });
});

test('network errors and pending responses keep the request ID until confirmation', async (t) => {
  const replies = [
    () => { throw new TypeError('network error'); },
    () => new Response('Bad gateway', { status: 502 }),
    () => Response.json({ ok: false, pending: true }, { status: 409 }),
    () => Response.json({ ok: true, message: 'Rotasyon tamamlandı.' }),
    () => Response.json({ ok: true }),
  ];
  const requestIds = [];
  t.mock.method(globalThis, 'fetch', (_path, options) => {
    requestIds.push(JSON.parse(options.body).request_id);
    return replies.shift()();
  });

  assert.equal((await sendRotation('BTCTRY')).ok, false);
  assert.equal((await sendRotation('BTCTRY')).ok, false);
  assert.equal((await sendRotation('BTCTRY')).ok, false);
  assert.deepEqual(await sendRotation('BTCTRY'), { ok: true, text: 'Rotasyon tamamlandı.' });
  assert.equal((await sendRotation('BTCTRY')).ok, true);
  assert.deepEqual(requestIds.slice(0, 4), Array(4).fill(requestIds[0]));
  assert.notEqual(requestIds[4], requestIds[0]);
});

test('HTTP error and business refusal cannot show a success message', async (t) => {
  const replies = [
    Response.json({ ok: true }, { status: 401 }),
    Response.json({ ok: false, error: 'Satış tamamlanamadı.' }),
  ];
  const fetchMock = t.mock.method(globalThis, 'fetch', () => replies.shift());
  const body = { symbol: 'HOMETRY', quantity: 2, price: 50 };

  assert.equal((await sendTrade('/api/tr/limit-sell', body, 'Emir gönderildi.')).ok, false);
  assert.deepEqual(await sendTrade('/api/tr/limit-sell', body, 'Emir gönderildi.'), {
    ok: false,
    text: 'Satış tamamlanamadı.',
  });
  const ids = fetchMock.mock.calls.map(({ arguments: [, options] }) => JSON.parse(options.body).request_id);
  assert.notEqual(ids[0], ids[1]);
});
