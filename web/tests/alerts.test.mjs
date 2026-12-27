import assert from 'node:assert/strict';
import test from 'node:test';
import {
  DEFAULT_M1_BURST_SETTINGS,
  M1_BURST_STORAGE_KEY,
  calculateBurstBuyAmount,
  clampM1BurstSettings,
  clearExitRadarMemoryCache,
  clearM1BurstMemoryCache,
  detectM1BurstEvents,
  evaluateExitRadarWarnings,
  getBurstBuyBlockReason,
  getConsumedM1BurstEventIds,
  isBurstExpired,
  loadExitRadarState,
  loadM1BurstRecords,
  loadM1BurstSettings,
  makeBurstEventId,
  markM1BurstEventDismissed,
  remainingBurstSec,
  saveExitRadarState,
  saveM1BurstSettings,
  tryConsumeM1BurstEvent,
} from '../src/components/alertsCore.ts';

function makeMemoryStorage() {
  const map = new Map();
  return {
    getItem(k) {
      return map.has(k) ? map.get(k) : null;
    },
    setItem(k, v) {
      map.set(k, String(v));
    },
  };
}

test('M1 burst settings clamp and persist cleanly in storage', () => {
  const storage = makeMemoryStorage();
  assert.deepEqual(loadM1BurstSettings(storage), DEFAULT_M1_BURST_SETTINGS);

  const saved = saveM1BurstSettings(
    {
      enabled: true,
      sound: false,
      browserNotification: true,
      durationSec: 999,
      minChg1mPct: 0.1,
    },
    storage,
  );
  assert.equal(saved.durationSec, 300);
  assert.equal(saved.minChg1mPct, 0.5);
  assert.equal(saved.sound, false);
  assert.equal(saved.browserNotification, true);

  const reloaded = loadM1BurstSettings(storage);
  assert.deepEqual(reloaded, saved);

  storage.setItem(M1_BURST_STORAGE_KEY, '{invalid json');
  assert.deepEqual(loadM1BurstSettings(storage), DEFAULT_M1_BURST_SETTINGS);

  assert.equal(clampM1BurstSettings({ durationSec: 2, minChg1mPct: 99 }).durationSec, 10);
  assert.equal(clampM1BurstSettings({ durationSec: 2, minChg1mPct: 99 }).minChg1mPct, 20);
});

test('M1 burst detection is deterministic across time and survives remount via sessionStorage', () => {
  const sessionStorage = makeMemoryStorage();
  clearM1BurstMemoryCache();
  const now = 1_700_000_000_000;
  const settings = {
    enabled: true,
    sound: false,
    browserNotification: false,
    durationSec: 30,
    minChg1mPct: 2.5,
  };
  const rows = [
    { symbol: 'BTCTRY', last_price: 3_000_000, chg_1m: 1.2 },
    { symbol: 'AVAXTRY', last_price: 1200, chg_1m: 3.4, pred_15m_pct: 1.8 },
    { symbol: 'SOLUSDT', last_price: 180, chg_1m: 9.0 }, // non-TRY ignored
  ];

  // Without timestamp, ID is stable by (symbol, chg_1m rounded 0.1), NEVER last_price or Date.now()
  const aliases = ['avax_try', 'AVAXTRY', 'AVAX__TRY'].map(symbol => ({
    ...rows[1], symbol, candle_ts: 1699999980000,
  }));
  const same = detectM1BurstEvents(aliases, settings, new Set(), now);
  assert.deepEqual(same.map(e => [e.symbol, e.eventId]), [['AVAXTRY', 'AVAXTRY:ts:1699999980000']]);
  assert.equal(makeBurstEventId('AVAXTRY', rows[1]), 'AVAXTRY:no-ts:3.4');
  assert.equal(
    makeBurstEventId('AVAXTRY', { ...rows[1], last_price: 1200.01 }),
    'AVAXTRY:no-ts:3.4',
  );
  assert.equal(
    makeBurstEventId('AVAXTRY', { ...rows[1], candle_ts: 1_700_000_120_000 }),
    'AVAXTRY:ts:1700000100000',
  );

  const records1 = loadM1BurstRecords(sessionStorage, now);
  const first = detectM1BurstEvents(rows, settings, new Set(records1.keys()), now, {
    eventRecords: records1,
    storage: sessionStorage,
  });
  assert.equal(first.length, 1);
  assert.equal(first[0].symbol, 'AVAXTRY');
  assert.equal(isBurstExpired(first[0], now + 29_000), false);
  assert.equal(remainingBurstSec(first[0], now + 29_100), 1);
  assert.equal(isBurstExpired(first[0], now + 30_000), true);

  // Consume the event (first 500 TRY buy)
  assert.equal(tryConsumeM1BurstEvent(first[0], sessionStorage, now + 5_000), true);
  // Immediate second consume fails
  assert.equal(tryConsumeM1BurstEvent(first[0], sessionStorage, now + 6_000), false);

  // Simulate tab switch / remount / page reload even 5 minutes later with the SAME snapshot
  clearM1BurstMemoryCache();
  const later = now + 5 * 60_000;
  const records2 = loadM1BurstRecords(sessionStorage, later);
  const afterRemount = detectM1BurstEvents(rows, settings, new Set(records2.keys()), later, {
    eventRecords: records2,
    storage: sessionStorage,
  });
  assert.equal(afterRemount.length, 0);
  assert.equal(getConsumedM1BurstEventIds(sessionStorage, later).has(first[0].eventId), true);
  assert.equal(tryConsumeM1BurstEvent(first[0], sessionStorage, later), false);
});

test('M1 burst fires a new alert for a genuinely new candle timestamp and blocks dismissed/expired events', () => {
  const sessionStorage = makeMemoryStorage();
  clearM1BurstMemoryCache();
  const now = 1_700_000_000_000;
  const settings = {
    enabled: true,
    sound: false,
    browserNotification: false,
    durationSec: 30,
    minChg1mPct: 2.5,
  };

  const candle1 = [{ symbol: 'AVAXTRY', last_price: 1200, chg_1m: 3.4, candle_ts: 1_700_000_000_000 }];
  const candle2 = [{ symbol: 'AVAXTRY', last_price: 1200, chg_1m: 3.4, candle_ts: 1_700_000_060_000 }];

  const records1 = loadM1BurstRecords(sessionStorage, now);
  const first = detectM1BurstEvents(candle1, settings, new Set(records1.keys()), now, {
    eventRecords: records1,
    storage: sessionStorage,
  });
  assert.equal(first.length, 1);
  markM1BurstEventDismissed(first[0], sessionStorage, now + 2_000);

  // Remount with same candle1 -> still suppressed
  clearM1BurstMemoryCache();
  const records2 = loadM1BurstRecords(sessionStorage, now + 10_000);
  const replay = detectM1BurstEvents(candle1, settings, new Set(records2.keys()), now + 10_000, {
    eventRecords: records2,
    storage: sessionStorage,
  });
  assert.equal(replay.length, 0);
  assert.equal(tryConsumeM1BurstEvent(first[0], sessionStorage, now + 10_000), false);

  // New candle timestamp -> DOES fire a new alert with a different eventId
  const next = detectM1BurstEvents(candle2, settings, new Set(records2.keys()), now + 60_000, {
    eventRecords: records2,
    storage: sessionStorage,
  });
  assert.equal(next.length, 1);
  assert.notEqual(next[0].eventId, first[0].eventId);

  // Expired event cannot be consumed at submit time
  assert.equal(tryConsumeM1BurstEvent(next[0], sessionStorage, now + 91_000), false);
});

test('M1 burst ignores live price tick (100 -> 100.01) with no new candle and fires for new candle_ts at same price', () => {
  const sessionStorage = makeMemoryStorage();
  clearM1BurstMemoryCache();
  const now = 1_700_000_000_000;
  const settings = {
    enabled: true,
    sound: false,
    browserNotification: false,
    durationSec: 45,
    minChg1mPct: 2.5,
  };

  const initialRows = [{ symbol: 'ETHTRY', last_price: 100.0, chg_1m: 5.0 }];
  const tickedRows = [{ symbol: 'ETHTRY', last_price: 100.01, chg_1m: 5.0 }];

  const id1 = makeBurstEventId('ETHTRY', initialRows[0]);
  const id2 = makeBurstEventId('ETHTRY', tickedRows[0]);
  assert.equal(id1, id2);
  assert.equal(id1, 'ETHTRY:no-ts:5.0');

  const records1 = loadM1BurstRecords(sessionStorage, now);
  const first = detectM1BurstEvents(initialRows, settings, new Set(records1.keys()), now, {
    eventRecords: records1,
    storage: sessionStorage,
  });
  assert.equal(first.length, 1);
  assert.equal(tryConsumeM1BurstEvent(first[0], sessionStorage, now + 2_000), true);

  // Switch tab / remount after live price tick 100 -> 100.01 with NO new candle
  clearM1BurstMemoryCache();
  const records2 = loadM1BurstRecords(sessionStorage, now + 15_000);
  const afterTick = detectM1BurstEvents(tickedRows, settings, new Set(records2.keys()), now + 15_000, {
    eventRecords: records2,
    storage: sessionStorage,
  });
  assert.equal(afterTick.length, 0);

  // Genuinely new candle_ts with the EXACT same price (100.00) DOES emit a new alert
  const candleA = [{ symbol: 'ETHTRY', last_price: 100.0, chg_1m: 5.0, candle_ts: 1_700_000_000_000 }];
  const candleB = [{ symbol: 'ETHTRY', last_price: 100.0, chg_1m: 5.0, candle_ts: 1_700_000_060_000 }];
  const firstCandle = detectM1BurstEvents(candleA, settings, new Set(records2.keys()), now + 20_000, {
    eventRecords: records2,
    storage: sessionStorage,
  });
  assert.equal(firstCandle.length, 1);
  const secondCandle = detectM1BurstEvents(candleB, settings, new Set(records2.keys()), now + 80_000, {
    eventRecords: records2,
    storage: sessionStorage,
  });
  assert.equal(secondCandle.length, 1);
  assert.notEqual(secondCandle[0].eventId, firstCandle[0].eventId);
});

test('M1 burst buy amount and safety block rules', () => {
  assert.equal(calculateBurstBuyAmount(1001.559, 0.5), 500.77);
  assert.equal(calculateBurstBuyAmount(1001.559, 1), 1001.55);
  assert.equal(calculateBurstBuyAmount(-10, 0.5), 0);

  const now = 1_700_000_000_000;
  const event = {
    eventId: 'ETHTRY:ts:1699999980000',
    candleTs: 1699999980000,
    symbol: 'ETHTRY',
    chg1mPct: 3.2,
    price: 110_000,
    mlScorePct: 1.1,
    detectedAtMs: now,
    detectedAtWall: '12:00:00',
    expiresAtMs: now + 30_000,
  };
  const base = {
    event,
    nowMs: now + 5_000,
    amountTry: 500,
    freeTry: 1000,
    isOffline: false,
    authVerified: true,
    reconciling: false,
    reconciled: true,
    accountVerified: true,
    accountError: null,
    submittedEventIds: new Set(),
    allowedSymbols: new Set(['BTCTRY', 'ETHTRY']),
  };

  assert.equal(getBurstBuyBlockReason(base), null);
  assert.match(getBurstBuyBlockReason({ ...base, amountTry: 14.99 }), /15 TRY/);
  assert.equal(getBurstBuyBlockReason({ ...base, amountTry: 15 }), null);
  for (const candleTs of [null, now, 1699999620000, 1700000040000]) {
    assert.match(getBurstBuyBlockReason({ ...base, event: {
      ...event, candleTs, eventId: `ETHTRY:ts:${candleTs}`,
    } }), /M1 mumu/);
  }
  assert.match(getBurstBuyBlockReason({ ...base, event: { ...event, eventId: 'ETHTRY:no-ts:3.2' } }), /M1 mumu/);
  assert.match(getBurstBuyBlockReason({ ...base, isOffline: true }), /Çevrimdışı/);
  assert.match(getBurstBuyBlockReason({ ...base, authVerified: false }), /Oturum/);
  assert.match(getBurstBuyBlockReason({ ...base, accountError: 'HTTP 500' }), /Hesap hatası/);
  assert.match(getBurstBuyBlockReason({ ...base, nowMs: now + 31_000 }), /süresi doldu/);
  assert.match(getBurstBuyBlockReason({ ...base, submittedEventIds: new Set([event.eventId]) }), /zaten emir/);
  assert.match(getBurstBuyBlockReason({ ...base, event: { ...event, symbol: 'ETHUSDT' } }), /TRY/);
  assert.match(getBurstBuyBlockReason({ ...base, event: { ...event, symbol: 'FOOBARTRY' } }), /listesinde/);
  assert.match(getBurstBuyBlockReason({ ...base, amountTry: 5 }), /minimum/);
  assert.match(getBurstBuyBlockReason({ ...base, amountTry: 1500 }), /aşıyor/);
});

test('ExitRadarPanel evaluator tracks real positions only and clears closed ones automatically', () => {
  const marketRows = new Map([
    ['ETHTRY', { symbol: 'ETHTRY', last_price: 102, pred_15m_rev: 0.7 }],
    ['SOLTRY', { symbol: 'SOLTRY', last_price: 90, pred_15m_rev: 0.2 }],
  ]);
  const stops = new Map([
    ['ETHTRY', { symbol: 'ETHTRY', stop_price: 99, needs_rearm: true }],
  ]);

  const first = evaluateExitRadarWarnings({
    positions: [
      { asset: 'ETH', free: 1, locked: 0, try_value: 102, live_price: 102, avg_cost: 100 },
      { asset: 'SOL', free: 1, locked: 0, try_value: 90, live_price: 90, avg_cost: 100 },
    ],
    livePrices: { ETHTRY: 102, SOLTRY: 90 },
    marketRows,
    stops,
    peakMap: { ETHTRY: 105 },
    nowWall: '12:01:00',
  });

  assert.equal(first.warnings.some((w) => w.symbol === 'ETHTRY' && w.severity === 'critical'), true);
  assert.equal(first.warnings.some((w) => w.symbol === 'ETHTRY' && w.reason.includes('Tepeden geri çekilme')), true);
  assert.equal(first.warnings.some((w) => w.symbol === 'ETHTRY' && w.reason.includes('yeniden kurulmalı')), true);
  assert.equal(first.warnings.some((w) => w.symbol === 'SOLTRY' && w.reason.includes('Zarar eşiği')), true);

  // When ETH position closes, both its warning and tracked peak are cleared automatically
  const second = evaluateExitRadarWarnings({
    positions: [{ asset: 'SOL', free: 1, locked: 0, try_value: 90, live_price: 90, avg_cost: 100 }],
    livePrices: { ETHTRY: 102, SOLTRY: 90 },
    marketRows,
    stops,
    peakMap: first.nextPeakMap,
    alertTimes: first.nextAlertTimes,
    alertTimestamps: first.nextAlertTimestamps,
    nowWall: '12:02:00',
  });
  assert.equal(second.warnings.some((w) => w.symbol === 'ETHTRY'), false);
  assert.equal('ETHTRY' in second.nextPeakMap, false);
  assert.equal(Object.keys(second.nextAlertTimes).some((k) => k.startsWith('ETHTRY:')), false);
  assert.equal(Object.keys(second.nextAlertTimestamps).some((k) => k.startsWith('ETHTRY:')), false);
});

test('ExitRadar peak and alert history survives simulated remount and clears when position closes', () => {
  const sessionStorage = makeMemoryStorage();
  clearExitRadarMemoryCache();
  const marketRows = new Map([
    ['ETHTRY', { symbol: 'ETHTRY', last_price: 110, pred_15m_rev: 0.7 }],
  ]);
  const stops = new Map();

  // First mount records peak 110 and emits alert at 12:00:00
  const initial = loadExitRadarState(sessionStorage);
  const run1 = evaluateExitRadarWarnings({
    positions: [{ asset: 'ETH', free: 1, locked: 0, try_value: 110, live_price: 110, avg_cost: 100 }],
    livePrices: { ETHTRY: 110 },
    marketRows,
    stops,
    peakMap: initial.peaks,
    alertTimes: initial.alertTimes,
    alertTimestamps: initial.alertTimestamps,
    nowWall: '12:00:00',
    nowMs: 1_700_000_000_000,
  });
  saveExitRadarState(
    {
      peaks: run1.nextPeakMap,
      alertTimes: run1.nextAlertTimes,
      alertTimestamps: run1.nextAlertTimestamps,
    },
    sessionStorage,
  );

  // Simulate tab switch / remount (wipe in-memory cache, reload from sessionStorage)
  clearExitRadarMemoryCache();
  const reloaded = loadExitRadarState(sessionStorage);
  assert.equal(reloaded.peaks.ETHTRY, 110);

  // Price pulls back from 110 -> 106 (-3.64% from remembered peak)
  const run2 = evaluateExitRadarWarnings({
    positions: [{ asset: 'ETH', free: 1, locked: 0, try_value: 106, live_price: 106, avg_cost: 100 }],
    livePrices: { ETHTRY: 106 },
    marketRows,
    stops,
    peakMap: reloaded.peaks,
    alertTimes: reloaded.alertTimes,
    alertTimestamps: reloaded.alertTimestamps,
    nowWall: '12:05:00',
    nowMs: 1_700_000_300_000,
  });
  assert.equal(run2.nextPeakMap.ETHTRY, 110);
  const revWarn = run2.warnings.find((w) => w.id === 'ETHTRY:rev_critical');
  assert.ok(revWarn);
  // Original alert time preserved across remount
  assert.equal(revWarn.timeWall, '12:00:00');
  assert.equal(run2.warnings.some((w) => w.id === 'ETHTRY:peak_fade'), true);

  saveExitRadarState(
    {
      peaks: run2.nextPeakMap,
      alertTimes: run2.nextAlertTimes,
      alertTimestamps: run2.nextAlertTimestamps,
    },
    sessionStorage,
  );

  // Real position closes -> peak and alert history wiped from both memory and sessionStorage
  const run3 = evaluateExitRadarWarnings({
    positions: [],
    livePrices: { ETHTRY: 106 },
    marketRows,
    stops,
    peakMap: run2.nextPeakMap,
    alertTimes: run2.nextAlertTimes,
    alertTimestamps: run2.nextAlertTimestamps,
    nowWall: '12:06:00',
    nowMs: 1_700_000_360_000,
  });
  saveExitRadarState(
    {
      peaks: run3.nextPeakMap,
      alertTimes: run3.nextAlertTimes,
      alertTimestamps: run3.nextAlertTimestamps,
    },
    sessionStorage,
  );
  clearExitRadarMemoryCache();
  const afterClose = loadExitRadarState(sessionStorage);
  assert.deepEqual(afterClose.peaks, {});
  assert.deepEqual(afterClose.alertTimes, {});
  assert.deepEqual(afterClose.alertTimestamps, {});
});
