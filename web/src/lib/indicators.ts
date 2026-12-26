import type { UTCTimestamp } from 'lightweight-charts';
import type { KlineCandleDto } from '../types';

export type IndicatorKind =
  | 'ema'
  | 'sma'
  | 'bb'
  | 'vwap'
  | 'rsi'
  | 'macd'
  | 'stoch'
  | 'adx'
  | 'atr';

export type IndicatorPlacement = 'overlay' | 'pane';

export interface ChartIndicator {
  id: string;
  kind: IndicatorKind;
  placement: IndicatorPlacement;
  visible: boolean;
  color: string;
  color2?: string;
  period: number;
  period2?: number;
  period3?: number;
  mult?: number;
  lineWidth?: 1 | 2 | 3 | 4;
}

export interface LinePoint {
  time: UTCTimestamp;
  value: number;
}

export const INDICATOR_CATALOG: Array<{
  kind: IndicatorKind;
  label: string;
  placement: IndicatorPlacement;
  defaults: Omit<ChartIndicator, 'id'>;
}> = [
  {
    kind: 'ema',
    label: 'EMA (Üssel Ort.)',
    placement: 'overlay',
    defaults: { kind: 'ema', placement: 'overlay', visible: true, color: '#F0B90B', period: 9, lineWidth: 1 },
  },
  {
    kind: 'sma',
    label: 'SMA (Basit Ort.)',
    placement: 'overlay',
    defaults: { kind: 'sma', placement: 'overlay', visible: true, color: '#38BDF8', period: 20, lineWidth: 1 },
  },
  {
    kind: 'bb',
    label: 'Bollinger Bantları',
    placement: 'overlay',
    defaults: {
      kind: 'bb',
      placement: 'overlay',
      visible: true,
      color: '#A855F7',
      period: 20,
      mult: 2,
      lineWidth: 1,
    },
  },
  {
    kind: 'vwap',
    label: 'VWAP',
    placement: 'overlay',
    defaults: { kind: 'vwap', placement: 'overlay', visible: true, color: '#EC4899', period: 50, lineWidth: 1 },
  },
  {
    kind: 'rsi',
    label: 'RSI (Alt Pane)',
    placement: 'pane',
    defaults: { kind: 'rsi', placement: 'pane', visible: true, color: '#A855F7', period: 14, lineWidth: 1 },
  },
  {
    kind: 'macd',
    label: 'MACD (Alt Pane)',
    placement: 'pane',
    defaults: {
      kind: 'macd',
      placement: 'pane',
      visible: true,
      color: '#38BDF8',
      color2: '#F97316',
      period: 12,
      period2: 26,
      period3: 9,
      lineWidth: 1,
    },
  },
  {
    kind: 'stoch',
    label: 'Stochastic (Alt Pane)',
    placement: 'pane',
    defaults: {
      kind: 'stoch',
      placement: 'pane',
      visible: true,
      color: '#0ECB81',
      color2: '#F0B90B',
      period: 14,
      period2: 3,
      lineWidth: 1,
    },
  },
  {
    kind: 'adx',
    label: 'ADX (Alt Pane)',
    placement: 'pane',
    defaults: { kind: 'adx', placement: 'pane', visible: true, color: '#F59E0B', period: 14, lineWidth: 1 },
  },
  {
    kind: 'atr',
    label: 'ATR % (Alt Pane)',
    placement: 'pane',
    defaults: { kind: 'atr', placement: 'pane', visible: true, color: '#06B6D4', period: 14, lineWidth: 1 },
  },
];

export const DEFAULT_INDICATORS: ChartIndicator[] = [
  { id: 'ema-9', kind: 'ema', placement: 'overlay', visible: true, color: '#F0B90B', period: 9, lineWidth: 1 },
  { id: 'ema-20', kind: 'ema', placement: 'overlay', visible: true, color: '#38BDF8', period: 20, lineWidth: 1 },
  { id: 'rsi-14', kind: 'rsi', placement: 'pane', visible: true, color: '#A855F7', period: 14, lineWidth: 1 },
];

const STORAGE_KEY = 'csp_chart_indicators_v1';

export function loadSavedIndicators(): ChartIndicator[] {
  if (typeof window === 'undefined') return DEFAULT_INDICATORS;
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_INDICATORS;
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) return parsed;
  } catch {
    // ignore corrupt storage
  }
  return DEFAULT_INDICATORS;
}

export function saveIndicators(list: ChartIndicator[]) {
  if (typeof window === 'undefined') return;
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify(list));
}

export function formatIndicatorTitle(ind: ChartIndicator): string {
  switch (ind.kind) {
    case 'ema':
      return `EMA(${ind.period})`;
    case 'sma':
      return `SMA(${ind.period})`;
    case 'bb':
      return `BB(${ind.period}, ${ind.mult ?? 2})`;
    case 'vwap':
      return 'VWAP';
    case 'rsi':
      return `RSI(${ind.period})`;
    case 'macd':
      return `MACD(${ind.period},${ind.period2 ?? 26},${ind.period3 ?? 9})`;
    case 'stoch':
      return `STOCH(${ind.period},${ind.period2 ?? 3})`;
    case 'adx':
      return `ADX(${ind.period})`;
    case 'atr':
      return `ATR%(${ind.period})`;
  }
}

export function calcEmaValues(values: number[], period: number): number[] {
  const p = Math.max(1, Math.round(period));
  const k = 2 / (p + 1);
  let prev = values[0] ?? 0;
  return values.map((v, i) => {
    prev = i === 0 ? v : v * k + prev * (1 - k);
    return prev;
  });
}

export function calcEma(candles: KlineCandleDto[], period: number): LinePoint[] {
  const vals = calcEmaValues(
    candles.map((c) => c.close),
    period
  );
  return candles.map((c, i) => ({ time: c.time as UTCTimestamp, value: vals[i] }));
}

export function calcSma(candles: KlineCandleDto[], period: number): LinePoint[] {
  const p = Math.max(1, Math.round(period));
  const out: LinePoint[] = [];
  let sum = 0;
  for (let i = 0; i < candles.length; i++) {
    sum += candles[i].close;
    if (i >= p) sum -= candles[i - p].close;
    if (i >= p - 1) {
      out.push({ time: candles[i].time as UTCTimestamp, value: sum / p });
    }
  }
  return out;
}

export function calcBollinger(candles: KlineCandleDto[], period: number, mult: number) {
  const p = Math.max(2, Math.round(period));
  const m = mult > 0 ? mult : 2;
  const upper: LinePoint[] = [];
  const middle: LinePoint[] = [];
  const lower: LinePoint[] = [];

  for (let i = p - 1; i < candles.length; i++) {
    const slice = candles.slice(i - p + 1, i + 1);
    const mean = slice.reduce((acc, c) => acc + c.close, 0) / p;
    const variance = slice.reduce((acc, c) => acc + (c.close - mean) ** 2, 0) / p;
    const sd = Math.sqrt(variance);
    const time = candles[i].time as UTCTimestamp;
    middle.push({ time, value: mean });
    upper.push({ time, value: mean + m * sd });
    lower.push({ time, value: mean - m * sd });
  }
  return { upper, middle, lower };
}

export function calcVwap(candles: KlineCandleDto[]): LinePoint[] {
  let pv = 0;
  let vv = 0;
  return candles.map((c) => {
    const typ = (c.high + c.low + c.close) / 3;
    pv += typ * c.volume;
    vv += c.volume;
    return { time: c.time as UTCTimestamp, value: vv > 0 ? pv / vv : c.close };
  });
}

export function calcRsi(candles: KlineCandleDto[], period: number): LinePoint[] {
  const p = Math.max(2, Math.round(period));
  if (candles.length <= p) return [];
  const out: LinePoint[] = [];
  let avgGain = 0;
  let avgLoss = 0;

  for (let i = 1; i <= p; i++) {
    const d = candles[i].close - candles[i - 1].close;
    if (d >= 0) avgGain += d;
    else avgLoss += -d;
  }
  avgGain /= p;
  avgLoss /= p;

  const toRsi = (g: number, l: number) => (l < 1e-12 ? 100 : 100 - 100 / (1 + g / l));
  out.push({ time: candles[p].time as UTCTimestamp, value: toRsi(avgGain, avgLoss) });

  for (let i = p + 1; i < candles.length; i++) {
    const d = candles[i].close - candles[i - 1].close;
    const gain = d > 0 ? d : 0;
    const loss = d < 0 ? -d : 0;
    avgGain = (avgGain * (p - 1) + gain) / p;
    avgLoss = (avgLoss * (p - 1) + loss) / p;
    out.push({ time: candles[i].time as UTCTimestamp, value: toRsi(avgGain, avgLoss) });
  }
  return out;
}

export function calcMacd(candles: KlineCandleDto[], fast: number, slow: number, signalPeriod: number) {
  const closes = candles.map((c) => c.close);
  const emaFast = calcEmaValues(closes, fast);
  const emaSlow = calcEmaValues(closes, slow);
  const macdVals = closes.map((_, i) => emaFast[i] - emaSlow[i]);
  const sigVals = calcEmaValues(macdVals, signalPeriod);

  return {
    macd: candles.map((c, i) => ({ time: c.time as UTCTimestamp, value: macdVals[i] })),
    signal: candles.map((c, i) => ({ time: c.time as UTCTimestamp, value: sigVals[i] })),
    hist: candles.map((c, i) => {
      const v = macdVals[i] - sigVals[i];
      return {
        time: c.time as UTCTimestamp,
        value: v,
        color: v >= 0 ? 'rgba(14,203,129,0.55)' : 'rgba(246,70,93,0.55)',
      };
    }),
  };
}

export function calcStoch(candles: KlineCandleDto[], kPeriod: number, dPeriod: number) {
  const kp = Math.max(2, Math.round(kPeriod));
  const dp = Math.max(1, Math.round(dPeriod));
  const kPts: LinePoint[] = [];
  const kVals: number[] = [];

  for (let i = kp - 1; i < candles.length; i++) {
    const win = candles.slice(i - kp + 1, i + 1);
    const hh = Math.max(...win.map((c) => c.high));
    const ll = Math.min(...win.map((c) => c.low));
    const kVal = hh > ll ? ((candles[i].close - ll) / (hh - ll)) * 100 : 50;
    kVals.push(kVal);
    kPts.push({ time: candles[i].time as UTCTimestamp, value: kVal });
  }

  const dPts: LinePoint[] = [];
  for (let i = dp - 1; i < kVals.length; i++) {
    const avg = kVals.slice(i - dp + 1, i + 1).reduce((a, b) => a + b, 0) / dp;
    dPts.push({ time: kPts[i].time, value: avg });
  }
  return { k: kPts, d: dPts };
}

export function calcAdx(candles: KlineCandleDto[], period: number): LinePoint[] {
  const p = Math.max(2, Math.round(period));
  if (candles.length <= p) return [];
  const out: LinePoint[] = [];
  for (let i = p; i < candles.length; i++) {
    let plus = 0;
    let minus = 0;
    let tr = 0;
    for (let j = i - p + 1; j <= i; j++) {
      const up = candles[j].high - candles[j - 1].high;
      const dn = candles[j - 1].low - candles[j].low;
      if (up > dn && up > 0) plus += up;
      if (dn > up && dn > 0) minus += dn;
      tr += Math.max(
        candles[j].high - candles[j].low,
        Math.abs(candles[j].high - candles[j - 1].close),
        Math.abs(candles[j].low - candles[j - 1].close)
      );
    }
    const pdi = tr > 1e-12 ? (100 * plus) / tr : 0;
    const ndi = tr > 1e-12 ? (100 * minus) / tr : 0;
    const adx = pdi + ndi > 1e-9 ? (100 * Math.abs(pdi - ndi)) / (pdi + ndi) : 20;
    out.push({ time: candles[i].time as UTCTimestamp, value: adx });
  }
  return out;
}

export function calcAtrPct(candles: KlineCandleDto[], period: number): LinePoint[] {
  const p = Math.max(1, Math.round(period));
  if (candles.length <= p) return [];
  const out: LinePoint[] = [];
  for (let i = p; i < candles.length; i++) {
    let sum = 0;
    for (let j = i - p + 1; j <= i; j++) {
      sum += Math.max(
        candles[j].high - candles[j].low,
        Math.abs(candles[j].high - candles[j - 1].close),
        Math.abs(candles[j].low - candles[j - 1].close)
      );
    }
    const atr = sum / p;
    const pct = candles[i].close > 0 ? (atr / candles[i].close) * 100 : 0;
    out.push({ time: candles[i].time as UTCTimestamp, value: pct });
  }
  return out;
}
