import assert from 'node:assert/strict';
import test from 'node:test';
import {
  intervalsForLayout,
  isFiniteNum,
  fmtPriceOrDash,
  fmtNumOrDash,
  fmtSignedPctOrDash,
  computeEffectiveStopPrice,
  deriveSignalCommentary,
} from '../src/lib/technicalAnalysis.ts';
import { calcEma, calcSma, calcBollinger, calcVwap } from '../src/lib/indicators.ts';

test('intervalsForLayout matches Windows 1/2/4 pane distribution', () => {
  assert.deepEqual(intervalsForLayout(1), ['1m']);
  assert.deepEqual(intervalsForLayout(2), ['1m', '5m']);
  assert.deepEqual(intervalsForLayout(4), ['1m', '5m', '15m', '1h']);
});

test('missing or non-finite numeric values render as dash, never zero', () => {
  assert.equal(isFiniteNum(null), false);
  assert.equal(isFiniteNum(undefined), false);
  assert.equal(isFiniteNum(Number.NaN), false);
  assert.equal(isFiniteNum(Number.POSITIVE_INFINITY), false);
  assert.equal(isFiniteNum(0), true);

  assert.equal(fmtPriceOrDash(null), '—');
  assert.equal(fmtPriceOrDash(undefined), '—');
  assert.equal(fmtPriceOrDash(0), '—');
  assert.equal(fmtPriceOrDash(-5), '—');
  assert.equal(fmtPriceOrDash(12.34567), '12.3457');
  assert.equal(fmtPriceOrDash(0.1234567), '0.123457');

  assert.equal(fmtNumOrDash(null, 2, ' bps'), '—');
  assert.equal(fmtNumOrDash(undefined, 2, 'x'), '—');
  assert.equal(fmtNumOrDash(Number.NaN, 1), '—');
  assert.equal(fmtNumOrDash(1.234, 2, 'x'), '1.23x');

  assert.equal(fmtSignedPctOrDash(null), '—');
  assert.equal(fmtSignedPctOrDash(undefined), '—');
  assert.equal(fmtSignedPctOrDash(2.5), '+2.50%');
  assert.equal(fmtSignedPctOrDash(-1.25), '-1.25%');
});

test('computeEffectiveStopPrice prioritizes be_floor_price over hard_stop_pct', () => {
  assert.equal(computeEffectiveStopPrice(100, 3, 101.5), 101.5);
  assert.equal(computeEffectiveStopPrice(100, 3, 0), 97);
  assert.equal(computeEffectiveStopPrice(100, 0, null), null);
  assert.equal(computeEffectiveStopPrice(null, 3, null), null);
});

test('deriveSignalCommentary classifies bull, bear, sideways, and empty states', () => {
  assert.equal(deriveSignalCommentary(null, null), null);

  const bull = deriveSignalCommentary(
    { ribbon: 'BULL', rsi14: 60, adx14: 30, macd_hist: 0.002, dist_vwap_pct: 0.8, vol_zscore_20: 2.1 },
    { imbalance_pct: 18, microprice_dev_bps: 1.5, spread_pct: 0.1 }
  );
  assert.equal(bull?.bias, 'UP');
  assert.equal(bull?.label, 'YUKARI');
  assert.ok((bull?.reasons.length ?? 0) >= 3);

  const bear = deriveSignalCommentary(
    { ribbon: 'BEAR', rsi14: 40, adx14: 28, macd_hist: -0.002, dist_vwap_pct: -0.9 },
    { imbalance_pct: -20, spread_pct: 0.45 }
  );
  assert.equal(bear?.bias, 'DOWN');
  assert.equal(bear?.label, 'AŞAĞI');

  const flat = deriveSignalCommentary({ ribbon: 'NEUTRAL', rsi14: 50, macd_hist: 0 }, null);
  assert.equal(flat?.bias, 'SIDEWAYS');
  assert.equal(flat?.label, 'YATAY');
});

test('indicator calculations stay isolated per pane candle series', () => {
  const makeCandles = (base, step) =>
    Array.from({ length: 30 }, (_, i) => ({
      time: 1700000000 + i * 60,
      open: base + i * step,
      high: base + i * step + 1,
      low: base + i * step - 1,
      close: base + i * step + 0.5,
      volume: 100 + i * 5,
    }));

  const pane1m = makeCandles(100, 0.5);
  const pane5m = makeCandles(200, 2);

  const ema1 = calcEma(pane1m, 9);
  const ema5 = calcEma(pane5m, 9);
  assert.notEqual(ema1.at(-1)?.value, ema5.at(-1)?.value);

  const sma1 = calcSma(pane1m, 10);
  const sma5 = calcSma(pane5m, 10);
  assert.notEqual(sma1.at(-1)?.value, sma5.at(-1)?.value);

  const bb1 = calcBollinger(pane1m, 20, 2);
  const bb5 = calcBollinger(pane5m, 20, 2);
  assert.ok((bb1.upper.at(-1)?.value ?? 0) < (bb5.lower.at(-1)?.value ?? 0));

  const vwap1 = calcVwap(pane1m);
  const vwap5 = calcVwap(pane5m);
  assert.ok((vwap1.at(-1)?.value ?? 0) < (vwap5.at(-1)?.value ?? 0));
});
