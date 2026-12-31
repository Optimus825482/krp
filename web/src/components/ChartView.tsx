import { useEffect, useMemo, useRef, useState, type MutableRefObject } from 'react';
import {
  CandlestickSeries,
  ColorType,
  CrosshairMode,
  HistogramSeries,
  LineSeries,
  createChart,
  type IChartApi,
  type IPriceLine,
  type ISeriesApi,
  type LineWidth,
  type UTCTimestamp,
} from 'lightweight-charts';
import {
  Bot,
  Clock,
  Eye,
  EyeOff,
  Maximize2,
  Minimize2,
  Palette,
  Plus,
  RotateCcw,
  Search,
  Settings2,
  X,
  Zap,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import { useAppStore } from '../store';
import type { KlineCandleDto } from '../types';
import { ScannerAiView } from './ScannerAiView';
import {
  DEFAULT_INDICATORS,
  INDICATOR_CATALOG,
  calcAdx,
  calcAtrPct,
  calcBollinger,
  calcEma,
  calcMacd,
  calcRsi,
  calcSma,
  calcStoch,
  calcVwap,
  formatIndicatorTitle,
  loadSavedIndicators,
  saveIndicators,
  type ChartIndicator,
  type IndicatorKind,
} from '../lib/indicators';
import {
  CHART_INTERVALS,
  computeEffectiveStopPrice,
  fmtNumOrDash,
  fmtPriceOrDash,
  fmtSignedPctOrDash,
  intervalsForLayout,
  isFiniteNum,
  type ChartInterval,
  type ChartLayout,
} from '../lib/technicalAnalysis';

const LAYOUT_OPTIONS: ReadonlyArray<{ value: ChartLayout; label: string; title: string }> = [
  { value: 1, label: '1', title: 'Tekli grafik (1m–4h)' },
  { value: 2, label: '2', title: 'İkili grafik (1m / 5m)' },
  { value: 4, label: '4', title: 'Dörtlü grafik (1m / 5m / 15m / 1h)' },
];

const INTERVAL_SEC: Record<ChartInterval, number> = {
  '1m': 60,
  '5m': 300,
  '15m': 900,
  '1h': 3600,
  '4h': 14400,
};

interface ChartStyleConfig {
  bgColor: string;
  showVertGrid: boolean;
  showHorzGrid: boolean;
  showCrosshair: boolean;
  showCountdown: boolean;
}

const DEFAULT_CHART_STYLE: ChartStyleConfig = {
  bgColor: '',
  showVertGrid: true,
  showHorzGrid: true,
  showCrosshair: true,
  showCountdown: true,
};

const STYLE_STORAGE_KEY = 'csp_chart_style_v1';

function loadChartStyle(): ChartStyleConfig {
  if (typeof window === 'undefined') return DEFAULT_CHART_STYLE;
  try {
    const raw = window.localStorage.getItem(STYLE_STORAGE_KEY);
    if (!raw) return DEFAULT_CHART_STYLE;
    return { ...DEFAULT_CHART_STYLE, ...JSON.parse(raw) };
  } catch {
    return DEFAULT_CHART_STYLE;
  }
}

function formatCountdown(periodSec: number): string {
  const nowSec = Math.floor(Date.now() / 1000);
  const rem = periodSec - (nowSec % periodSec);
  const hrs = Math.floor(rem / 3600);
  const mins = Math.floor((rem % 3600) / 60);
  const secs = rem % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return hrs > 0 ? `${pad(hrs)}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`;
}

interface TrBalanceItem {
  asset: string;
  free: number;
  locked: number;
  try_value: number;
  avg_cost?: number | null;
}

interface ActivePositionLine {
  source: 'TR' | 'PAPER';
  entryPrice: number;
  stopPrice: number | null;
  valueTry: number;
  pnlTry: number | null;
  pnlPct: number | null;
}

interface TaData {
  ta?: {
    rsi14?: number | null;
    ema9?: number | null;
    ema20?: number | null;
    ema50?: number | null;
    ribbon?: string | null;
    adx14?: number | null;
    atr14_pct?: number | null;
    bb_pos?: number | null;
    macd_hist?: number | null;
    dist_vwap_pct?: number | null;
    dist_high20_pct?: number | null;
    vol_zscore_20?: number | null;
  };
  orderbook?: {
    spread_pct?: number | null;
    bid_total_try?: number | null;
    ask_total_try?: number | null;
    imbalance_pct?: number | null;
    top_bids?: Array<{ price: number; notional_try: number }>;
    top_asks?: Array<{ price: number; notional_try: number }>;
  };
}

function attachIndicators(
  chart: IChartApi,
  indicators: ChartIndicator[]
): Array<(cs: KlineCandleDto[]) => void> {
  const updaters: Array<(cs: KlineCandleDto[]) => void> = [];

  for (const ind of indicators.filter((i) => i.visible && i.placement === 'overlay')) {
    const lw = (ind.lineWidth ?? 1) as LineWidth;
    if (ind.kind === 'ema') {
      const s = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: formatIndicatorTitle(ind) }, 0);
      updaters.push((cs) => s.setData(calcEma(cs, ind.period)));
    } else if (ind.kind === 'sma') {
      const s = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: formatIndicatorTitle(ind) }, 0);
      updaters.push((cs) => s.setData(calcSma(cs, ind.period)));
    } else if (ind.kind === 'vwap') {
      const s = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: 'VWAP' }, 0);
      updaters.push((cs) => s.setData(calcVwap(cs)));
    } else if (ind.kind === 'bb') {
      const su = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: `${formatIndicatorTitle(ind)} Üst` }, 0);
      const sm = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, lineStyle: 2 }, 0);
      const sl = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw }, 0);
      updaters.push((cs) => {
        const bb = calcBollinger(cs, ind.period, ind.mult ?? 2);
        su.setData(bb.upper);
        sm.setData(bb.middle);
        sl.setData(bb.lower);
      });
    }
  }

  const visiblePanes = indicators.filter((i) => i.visible && i.placement === 'pane');
  visiblePanes.forEach((ind, idx) => {
    const paneIdx = idx + 1;
    const lw = (ind.lineWidth ?? 1) as LineWidth;
    if (ind.kind === 'rsi') {
      const s = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: formatIndicatorTitle(ind) }, paneIdx);
      s.createPriceLine({ price: 70, color: 'rgba(246,70,93,0.45)', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: '' });
      s.createPriceLine({ price: 30, color: 'rgba(14,203,129,0.45)', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: '' });
      updaters.push((cs) => s.setData(calcRsi(cs, ind.period)));
    } else if (ind.kind === 'macd') {
      const h = chart.addSeries(HistogramSeries, { title: formatIndicatorTitle(ind) }, paneIdx);
      const ml = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw }, paneIdx);
      const sl = chart.addSeries(LineSeries, { color: ind.color2 ?? '#F97316', lineWidth: lw }, paneIdx);
      updaters.push((cs) => {
        const m = calcMacd(cs, ind.period, ind.period2 ?? 26, ind.period3 ?? 9);
        h.setData(m.hist);
        ml.setData(m.macd);
        sl.setData(m.signal);
      });
    } else if (ind.kind === 'stoch') {
      const sk = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: formatIndicatorTitle(ind) }, paneIdx);
      const sd = chart.addSeries(LineSeries, { color: ind.color2 ?? '#F0B90B', lineWidth: lw }, paneIdx);
      sk.createPriceLine({ price: 80, color: 'rgba(246,70,93,0.4)', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: '' });
      sk.createPriceLine({ price: 20, color: 'rgba(14,203,129,0.4)', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: '' });
      updaters.push((cs) => {
        const st = calcStoch(cs, ind.period, ind.period2 ?? 3);
        sk.setData(st.k);
        sd.setData(st.d);
      });
    } else if (ind.kind === 'adx') {
      const s = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: formatIndicatorTitle(ind) }, paneIdx);
      s.createPriceLine({ price: 25, color: 'rgba(240,185,11,0.5)', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: '' });
      updaters.push((cs) => s.setData(calcAdx(cs, ind.period)));
    } else if (ind.kind === 'atr') {
      const s = chart.addSeries(LineSeries, { color: ind.color, lineWidth: lw, title: formatIndicatorTitle(ind) }, paneIdx);
      updaters.push((cs) => s.setData(calcAtrPct(cs, ind.period)));
    }
  });

  return updaters;
}

function clearPriceLines(
  series: ISeriesApi<'Candlestick'> | null,
  linesRef: MutableRefObject<IPriceLine[]>
) {
  if (series) {
    for (const line of linesRef.current) {
      try {
        series.removePriceLine(line);
      } catch {
        // ignore already removed line
      }
    }
  }
  linesRef.current = [];
}

function syncPriceLines(
  series: ISeriesApi<'Candlestick'> | null,
  linesRef: MutableRefObject<IPriceLine[]>,
  activePositions: ActivePositionLine[]
) {
  clearPriceLines(series, linesRef);
  if (!series) return;

  for (const pos of activePositions) {
    if (pos.entryPrice > 0) {
      const col =
        pos.pnlTry == null
          ? '#F0B90B'
          : pos.pnlTry >= 0
            ? '#0ECB81'
            : '#F6465D';
      const pnlStr =
        pos.pnlPct != null && pos.pnlTry != null
          ? ` (${pos.pnlPct >= 0 ? '+' : ''}${pos.pnlPct.toFixed(2)}% / ${pos.pnlTry >= 0 ? '+' : ''}${pos.pnlTry.toFixed(0)} TL)`
          : '';
      linesRef.current.push(
        series.createPriceLine({
          price: pos.entryPrice,
          color: col,
          lineWidth: 2,
          lineStyle: 2,
          axisLabelVisible: true,
          title: `${pos.source} ALIM · ${pos.valueTry.toFixed(0)} TL${pnlStr}`,
        })
      );
    }

    if (pos.stopPrice != null && pos.stopPrice > 0) {
      linesRef.current.push(
        series.createPriceLine({
          price: pos.stopPrice,
          color: '#F6465D',
          lineWidth: 1,
          lineStyle: 3,
          axisLabelVisible: true,
          title: `${pos.source} STOP`,
        })
      );
    }
  }
}

function zoomChartRange(chart: IChartApi | null, factor: number) {
  if (!chart) return;
  const ts = chart.timeScale();
  const range = ts.getVisibleLogicalRange();
  if (!range) return;
  const span = range.to - range.from;
  const nextSpan = Math.max(12, Math.min(260, span * factor));
  ts.setVisibleLogicalRange({
    from: range.to - nextSpan,
    to: range.to,
  });
}

function fitChartRange(chart: IChartApi | null, container: HTMLDivElement | null) {
  if (!chart) return;
  if (container && container.clientWidth > 0) {
    chart.applyOptions({ width: container.clientWidth });
  }
  chart.timeScale().fitContent();
}

export function ChartView({
  embedded = false,
  symbolOverride,
}: {
  embedded?: boolean;
  symbolOverride?: string;
} = {}) {
  const storeSymbol = useAppStore((s) => s.selectedSymbol);
  const symbol = symbolOverride ?? storeSymbol;
  const snapshot = useAppStore((s) => s.snapshot);
  const theme = useAppStore((s) => s.theme);
  const openChart = useAppStore((s) => s.openChart);
  const setTab = useAppStore((s) => s.setTab);
  const [interval, setInterval] = useState<ChartInterval>('5m');
  const [layout, setLayout] = useState<ChartLayout>(1);
  const [mobilePaneFilter, setMobilePaneFilter] = useState<'all' | ChartInterval>('all');
  const [fullscreen, setFullscreen] = useState(false);

  const effectiveLayout: ChartLayout = embedded ? 1 : layout;
  const activeLayoutIntervals = intervalsForLayout(effectiveLayout);
  const extraPaneIntervals = effectiveLayout > 1 ? activeLayoutIntervals.slice(1) : [];

  function handleLayoutChange(next: ChartLayout) {
    setLayout(next);
    setMobilePaneFilter('all');
    if (next > 1) {
      setInterval(intervalsForLayout(next)[0]);
    }
  }

  function handleExpandInterval(iv: ChartInterval) {
    setLayout(1);
    setMobilePaneFilter('all');
    setInterval(iv);
  }

  const [candles, setCandles] = useState<KlineCandleDto[]>([]);
  const [taData, setTaData] = useState<TaData | null>(null);
  const [trBalances, setTrBalances] = useState<TrBalanceItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [assistantOpen, setAssistantOpen] = useState(false);

  useEffect(() => {
    if (!assistantOpen && !fullscreen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (assistantOpen) setAssistantOpen(false);
      else if (fullscreen) setFullscreen(false);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [assistantOpen, fullscreen]);

  const [indicators, setIndicators] = useState<ChartIndicator[]>(() => loadSavedIndicators());
  const [showPicker, setShowPicker] = useState(false);
  const [showStylePanel, setShowStylePanel] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [chartStyle, setChartStyle] = useState<ChartStyleConfig>(() => loadChartStyle());
  const [countdown, setCountdown] = useState(() => formatCountdown(INTERVAL_SEC['5m']));
  const [allSymbols, setAllSymbols] = useState<string[]>([]);
  const [symQuery, setSymQuery] = useState(symbol);
  const [symFocused, setSymFocused] = useState(false);
  const searchWrapRef = useRef<HTMLDivElement | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<IChartApi | null>(null);
  const candleSeriesRef = useRef<ISeriesApi<'Candlestick'> | null>(null);
  const volSeriesRef = useRef<ISeriesApi<'Histogram'> | null>(null);
  const indicatorUpdatersRef = useRef<Array<(cs: KlineCandleDto[]) => void>>([]);
  const priceLinesRef = useRef<IPriceLine[]>([]);
  const hasFittedRef = useRef(false);
  const candlesRef = useRef<KlineCandleDto[]>(candles);

  useEffect(() => {
    setSymQuery(symbol);
  }, [symbol]);

  useEffect(() => {
    const ac = new AbortController();
    fetch('/api/symbols', { signal: ac.signal })
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => {
        if (!ac.signal.aborted && d && Array.isArray(d.symbols)) setAllSymbols(d.symbols);
      })
      .catch(() => {});
    return () => ac.abort();
  }, []);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (searchWrapRef.current && !searchWrapRef.current.contains(e.target as Node)) {
        setSymFocused(false);
      }
    };
    document.addEventListener('mousedown', onDocClick);
    return () => document.removeEventListener('mousedown', onDocClick);
  }, []);

  const mergedSymbols = useMemo(() => {
    const set = new Set<string>(allSymbols);
    for (const r of snapshot?.rows ?? []) set.add(r.symbol);
    set.add(symbol);
    return Array.from(set).sort();
  }, [allSymbols, snapshot, symbol]);

  const suggestions = useMemo(() => {
    const q = symQuery.trim().toUpperCase();
    if (q.length < 2) return [];
    const starts: string[] = [];
    const contains: string[] = [];
    for (const s of mergedSymbols) {
      if (s.startsWith(q)) starts.push(s);
      else if (s.includes(q)) contains.push(s);
    }
    return [...starts, ...contains].slice(0, 25);
  }, [symQuery, mergedSymbols]);

  const row = useMemo(
    () => snapshot?.rows.find((r) => r.symbol === symbol),
    [snapshot, symbol]
  );

  // 50 TL üzeri açık Binance TR veya Paper pozisyonu
  const activePositions = useMemo<ActivePositionLine[]>(() => {
    const list: ActivePositionLine[] = [];

    const livePx = row?.last_price ?? candles[candles.length - 1]?.close ?? 0;
    const base = symbol.replace(/TRY$/i, '').toUpperCase();
    const trMatch = trBalances.find((b) => b.asset.toUpperCase() === base && b.try_value >= 50);
    if (trMatch) {
      const qty = trMatch.free + trMatch.locked;
      const entry = trMatch.avg_cost && trMatch.avg_cost > 0 ? trMatch.avg_cost : 0;
      let pnlTry: number | null = null;
      let pnlPct: number | null = null;
      if (entry > 0 && livePx > 0) {
        pnlPct = ((livePx - entry) / entry) * 100;
        pnlTry = (livePx - entry) * qty;
      }
      list.push({
        source: 'TR',
        entryPrice: entry,
        stopPrice: null,
        valueTry: trMatch.try_value,
        pnlTry,
        pnlPct,
      });
    }

    const paperPos = snapshot?.paper.open_positions.find(
      (p) => p.symbol.toUpperCase() === symbol.toUpperCase() && p.invested_try >= 50
    );
    if (paperPos) {
      const valNet = paperPos.qty * paperPos.live_price * 0.999;
      const pnlTry = valNet - paperPos.invested_try;
      const pnlPct = paperPos.invested_try > 0 ? (pnlTry / paperPos.invested_try) * 100 : 0;
      list.push({
        source: 'PAPER',
        entryPrice: paperPos.entry_price,
        stopPrice: computeEffectiveStopPrice(
          paperPos.entry_price,
          paperPos.hard_stop_pct,
          paperPos.be_floor_price
        ),
        valueTry: valNet,
        pnlTry,
        pnlPct,
      });
    }

    return list;
  }, [symbol, row, candles, trBalances, snapshot]);

  function updateIndicators(next: ChartIndicator[]) {
    setIndicators(next);
    saveIndicators(next);
  }

  function updateStyle(patch: Partial<ChartStyleConfig>) {
    const next = { ...chartStyle, ...patch };
    setChartStyle(next);
    window.localStorage.setItem(STYLE_STORAGE_KEY, JSON.stringify(next));
  }

  function addIndicator(kind: IndicatorKind) {
    const spec = INDICATOR_CATALOG.find((c) => c.kind === kind);
    if (!spec) return;
    const id = `${kind}-${Date.now()}-${Math.floor(Math.random() * 1000)}`;
    const next: ChartIndicator = { id, ...spec.defaults };
    updateIndicators([...indicators, next]);
    setEditingId(id);
    setShowPicker(false);
  }

  function patchIndicator(id: string, patch: Partial<ChartIndicator>) {
    updateIndicators(indicators.map((ind) => (ind.id === id ? { ...ind, ...patch } : ind)));
  }

  function removeIndicator(id: string) {
    if (editingId === id) setEditingId(null);
    updateIndicators(indicators.filter((ind) => ind.id !== id));
  }

  // Sonraki mum geri sayım sayacı
  useEffect(() => {
    const sec = INTERVAL_SEC[interval];
    setCountdown(formatCountdown(sec));
    const timer = window.setInterval(() => {
      setCountdown(formatCountdown(sec));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [interval]);

  function applyCandleData(cs: KlineCandleDto[]) {
    const csSeries = candleSeriesRef.current;
    const vSeries = volSeriesRef.current;
    const chart = chartRef.current;
    if (!csSeries || !vSeries || !chart || cs.length === 0) return;

    csSeries.setData(
      cs.map((c) => ({
        time: c.time as UTCTimestamp,
        open: c.open,
        high: c.high,
        low: c.low,
        close: c.close,
      }))
    );
    vSeries.setData(
      cs.map((c) => ({
        time: c.time as UTCTimestamp,
        value: c.volume,
        color: c.close >= c.open ? 'rgba(14,203,129,0.26)' : 'rgba(246,70,93,0.26)',
      }))
    );
    for (const fn of indicatorUpdatersRef.current) {
      fn(cs);
    }
    if (!hasFittedRef.current) {
      fitChartRange(chart, containerRef.current);
      hasFittedRef.current = true;
    }
  }

  useEffect(() => {
    let alive = true;
    let first = true;
    let controller: AbortController | null = null;
    setCandles([]);
    candlesRef.current = [];
    setTaData(null);
    hasFittedRef.current = false;
    async function load() {
      if (controller) controller.abort();
      const ac = new AbortController();
      controller = ac;
      if (first) setLoading(true);
      setErr(null);
      try {
        const [kRes, taRes, trRes] = await Promise.all([
          fetch(`/api/klines?symbol=${encodeURIComponent(symbol)}&interval=${interval}&limit=180`, { signal: ac.signal }),
          fetch(`/api/ta?symbol=${encodeURIComponent(symbol)}&interval=${interval}`, { signal: ac.signal }),
          fetch('/api/tr/account', { signal: ac.signal }),
        ]);
        if (!kRes.ok) throw new Error('Mum verisi alınamadı');
        const kData = await kRes.json();
        const tData = taRes.ok ? await taRes.json() : null;
        const accData = trRes.ok ? await trRes.json() : null;
        if (alive && !ac.signal.aborted) {
          setCandles(kData.candles ?? []);
          setTaData(tData);
          if (accData?.balances) setTrBalances(accData.balances);
        }
      } catch (e) {
        if (e instanceof DOMException && e.name === 'AbortError') return;
        if (alive && !ac.signal.aborted) setErr(e instanceof Error ? e.message : 'Grafik hatası');
      } finally {
        if (alive && !ac.signal.aborted && first) {
          setLoading(false);
          first = false;
        }
      }
    }
    load();
    const t = window.setInterval(load, 15000);
    return () => {
      alive = false;
      if (controller) controller.abort();
      window.clearInterval(t);
    };
  }, [symbol, interval]);

  // Yapısal grafik yaşam döngüsü
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;

    const visiblePanes = indicators.filter((i) => i.visible && i.placement === 'pane');
    const isMulti = effectiveLayout > 1;
    const baseHeight = isMulti
      ? fullscreen
        ? 300
        : 240
      : embedded
        ? 280
        : fullscreen
          ? Math.max(360, window.innerHeight - 230)
          : window.innerWidth < 640
            ? 290
            : 380;
    const paneHeight = isMulti ? 80 : embedded ? 90 : 110;
    const totalHeight = baseHeight + visiblePanes.length * paneHeight;

    const isLight = theme === 'light';
    const bgColor = chartStyle.bgColor || (isLight ? '#FFFFFF' : '#0B0E11');
    const gridColor = isLight ? '#EEF1F6' : '#171C24';

    const chart = createChart(el, {
      layout: {
        background: { type: ColorType.Solid, color: bgColor },
        textColor: isLight ? '#5E6673' : '#848E9C',
      },
      grid: {
        vertLines: { visible: chartStyle.showVertGrid, color: gridColor },
        horzLines: { visible: chartStyle.showHorzGrid, color: gridColor },
      },
      crosshair: {
        mode: chartStyle.showCrosshair ? CrosshairMode.Normal : CrosshairMode.Hidden,
      },
      width: el.clientWidth,
      height: totalHeight,
      timeScale: { timeVisible: true, borderColor: isLight ? '#DCE1E8' : '#232A35' },
      rightPriceScale: { borderColor: isLight ? '#DCE1E8' : '#232A35' },
    });

    const candleSeries = chart.addSeries(
      CandlestickSeries,
      {
        upColor: '#0ECB81',
        downColor: '#F6465D',
        borderVisible: false,
        wickUpColor: '#0ECB81',
        wickDownColor: '#F6465D',
      },
      0
    );

    const volSeries = chart.addSeries(
      HistogramSeries,
      {
        priceFormat: { type: 'volume' },
        priceScaleId: '',
      },
      0
    );
    volSeries.priceScale().applyOptions({ scaleMargins: { top: 0.84, bottom: 0 } });

    const updaters = attachIndicators(chart, indicators);

    chartRef.current = chart;
    candleSeriesRef.current = candleSeries;
    volSeriesRef.current = volSeries;
    indicatorUpdatersRef.current = updaters;
    priceLinesRef.current = [];
    hasFittedRef.current = false;

    if (candlesRef.current.length > 0) {
      applyCandleData(candlesRef.current);
    }

    const ro = new ResizeObserver(() => {
      if (containerRef.current && containerRef.current.clientWidth > 0) {
        chart.applyOptions({ width: containerRef.current.clientWidth });
      }
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      clearPriceLines(candleSeries, priceLinesRef);
      chartRef.current = null;
      candleSeriesRef.current = null;
      volSeriesRef.current = null;
      indicatorUpdatersRef.current = [];
      chart.remove();
    };
  }, [symbol, interval, theme, indicators, chartStyle, embedded, effectiveLayout, fullscreen]);

  // 15 sn canlı mum güncellemesi: kullanıcının sol/sağ kaydırma ve zoom pozisyonunu bozmaz
  useEffect(() => {
    candlesRef.current = candles;
    applyCandleData(candles);
  }, [candles]);

  // 50 TL+ Açık Pozisyon Alım / Stop Çizgileri
  useEffect(() => {
    syncPriceLines(candleSeriesRef.current, priceLinesRef, activePositions);
  }, [activePositions, symbol, interval, theme, indicators, chartStyle, fullscreen]);

  function handleQuickBuy() {
    if (symQuery !== symbol || !symbol.trim()) return;
    useAppStore.getState().requestRotation(symbol);
  }

  const editingInd = indicators.find((i) => i.id === editingId) ?? null;
  const visiblePaneCount = indicators.filter((i) => i.visible && i.placement === 'pane').length;
  const mainHiddenOnMobile =
    effectiveLayout > 1 && mobilePaneFilter !== 'all' && mobilePaneFilter !== interval;

  const wrapperClass = fullscreen
    ? 'fixed inset-0 z-50 overflow-y-auto overflow-x-hidden bg-[var(--bg)] p-2 sm:p-3 pt-[max(0.5rem,env(safe-area-inset-top))] pb-[max(0.75rem,env(safe-area-inset-bottom))] space-y-2.5'
    : 'min-w-0 max-w-full w-full overflow-x-hidden space-y-2.5';

  return (
    <div className={wrapperClass}>
      {/* Üst Sembol & Periyot Barı */}
      <div
        className={`flex flex-wrap items-center justify-between gap-2 min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] ${
          embedded ? 'px-2.5 py-2' : 'p-2.5 sm:p-3'
        }`}
      >
        <div className="flex flex-wrap items-center gap-2 min-w-0 max-w-full w-full sm:w-auto">
          {embedded ? (
            <span className="text-sm font-bold text-[var(--text)]">{symbol}</span>
          ) : (
            <div ref={searchWrapRef} className="relative flex-1 min-w-[120px] max-w-full sm:flex-none sm:w-52">
              <div className="flex min-w-0 w-full items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 focus-within:border-[#F0B90B]">
                <Search className="w-3.5 h-3.5 text-[var(--muted)] shrink-0" />
                <input
                  value={symQuery}
                  onFocus={(e) => {
                    setSymFocused(true);
                    if (symQuery === symbol) e.currentTarget.select();
                  }}
                  onChange={(e) => {
                    setSymQuery(e.target.value.toUpperCase());
                    setSymFocused(true);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && suggestions.length > 0) {
                      e.preventDefault();
                      openChart(suggestions[0]);
                      setSymFocused(false);
                    } else if (e.key === 'Escape') {
                      setSymQuery(symbol);
                      setSymFocused(false);
                    }
                  }}
                  placeholder="Sembol ara (2+ harf)..."
                  enterKeyHint="search"
                  className="min-w-0 flex-1 w-full bg-transparent text-sm font-semibold text-[var(--text)] outline-none placeholder:text-[var(--muted)] placeholder:font-normal"
                />
                {symQuery && (
                  <button
                    type="button"
                    onClick={() => {
                      setSymQuery('');
                      setSymFocused(true);
                    }}
                    className="touch-target shrink-0 inline-flex items-center justify-center text-[var(--muted)] hover:text-[var(--text)]"
                    aria-label="Temizle"
                  >
                    <X className="w-3.5 h-3.5" />
                  </button>
                )}
              </div>

              {symFocused && symQuery.trim().length >= 2 && (
                <div className="absolute left-0 right-0 top-full mt-1 z-40 max-h-64 overflow-y-auto rounded-lg border border-[var(--border)] bg-[var(--surface)] shadow-xl">
                  {suggestions.length === 0 ? (
                    <div className="px-3 py-2 text-xs text-[var(--muted)]">Eşleşen sembol yok</div>
                  ) : (
                    suggestions.map((sym) => {
                      const info = snapshot?.rows.find((r) => r.symbol === sym);
                      return (
                        <button
                          key={sym}
                          type="button"
                          onClick={() => {
                            openChart(sym);
                            setSymQuery(sym);
                            setSymFocused(false);
                          }}
                          className="touch-target hover-row w-full px-3 py-2 text-left text-xs flex items-center justify-between border-b border-[var(--border)]/50 last:border-0"
                        >
                          <span className="font-semibold text-[var(--text)]">{sym}</span>
                          {info && (
                            <span className="font-mono text-[11px] text-[var(--muted)]">
                              {fmtPriceOrDash(info.last_price)}
                            </span>
                          )}
                        </button>
                      );
                    })
                  )}
                </div>
              )}
            </div>
          )}
          {(row || candles.length > 0) && (
            <span className="font-mono text-xs sm:text-sm font-semibold text-[var(--text)]">
              {fmtPriceOrDash(row?.last_price ?? candles[candles.length - 1]?.close)}
            </span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1 min-w-0 max-w-full">
          {!embedded && (
            <div
              role="group"
              aria-label="Grafik düzeni"
              className="inline-flex flex-wrap items-center rounded border border-[var(--border)] bg-[var(--subbar)] p-0.5 mr-0.5 max-w-full"
            >
              {LAYOUT_OPTIONS.map((opt) => (
                <button
                  key={opt.value}
                  type="button"
                  title={opt.title}
                  aria-label={`${opt.label} grafik`}
                  aria-pressed={effectiveLayout === opt.value}
                  onClick={() => handleLayoutChange(opt.value)}
                  className={`touch-target rounded px-2 py-1 text-xs font-mono font-semibold transition-[transform,background-color,color] duration-150 ease-out active:scale-[0.97] ${
                    effectiveLayout === opt.value
                      ? 'bg-[#F0B90B] text-[#0B0E11]'
                      : 'text-[var(--muted)] hover:text-[var(--text)]'
                  }`}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          )}
          {effectiveLayout === 1 ? (
            CHART_INTERVALS.map((iv) => (
              <button
                key={iv}
                type="button"
                onClick={() => setInterval(iv)}
                className={`touch-target rounded px-2 py-1 text-xs font-medium transition-[transform,background-color,color] duration-150 ease-out active:scale-[0.97] ${
                  interval === iv
                    ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                    : 'bg-[var(--subbar)] text-[var(--muted)]'
                }`}
              >
                {iv}
              </button>
            ))
          ) : (
            <span className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[11px] font-mono text-[var(--muted)]">
              {activeLayoutIntervals.join(' · ')}
            </span>
          )}
          <button
            type="button"
            onClick={() => {
              setShowPicker((v) => !v);
              setShowStylePanel(false);
            }}
            className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-xs font-semibold text-[var(--gold)] flex items-center gap-1 transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
          >
            <Plus className="w-3.5 h-3.5" />
            {embedded ? `Göst. (${indicators.length})` : 'İndikatör'}
          </button>
          <button
            type="button"
            onClick={() => {
              setShowStylePanel((v) => !v);
              setShowPicker(false);
            }}
            className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-xs font-semibold text-[var(--text)] flex items-center gap-1 transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
          >
            <Palette className="w-3.5 h-3.5 text-[var(--gold)]" />
            {!embedded && 'Görünüm'}
          </button>
          {!embedded && (
            <>
              <button
                type="button"
                onClick={() => setFullscreen((v) => !v)}
                aria-label={fullscreen ? 'Tam ekrandan çık' : 'Tam ekran'}
                title={fullscreen ? 'Tam ekrandan çık (Esc)' : 'Tam ekran'}
                className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-xs font-semibold text-[var(--text)] flex items-center gap-1 transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
              >
                {fullscreen ? (
                  <Minimize2 className="w-3.5 h-3.5 text-[var(--gold)]" />
                ) : (
                  <Maximize2 className="w-3.5 h-3.5 text-[var(--gold)]" />
                )}
                <span className="hidden sm:inline">{fullscreen ? 'Çık' : 'Tam'}</span>
              </button>
              <button
                type="button"
                onClick={handleQuickBuy}
                disabled={symQuery !== symbol}
                className="touch-target rounded bg-[#0ECB81] px-2.5 py-1 text-xs font-semibold text-[#0B0E11] flex items-center gap-1 disabled:opacity-50 transition-[transform,opacity] duration-150 ease-out active:scale-[0.97]"
              >
                <Zap className="w-3.5 h-3.5" />
                AL
              </button>
              <button
                type="button"
                onClick={() => setTab('ai')}
                className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-xs text-[var(--text)] flex items-center gap-1 transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
              >
                <Bot className="w-3.5 h-3.5 text-[var(--gold)]" />
                AI Sor
              </button>
            </>
          )}
        </div>
      </div>

      {/* Mobil Çoklu Grafik Panel Seçici (320/360/390px) */}
      {effectiveLayout > 1 && (
        <div
          role="tablist"
          aria-label="Mobil grafik paneli seçici"
          className="md:hidden flex flex-wrap items-center gap-1.5 min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-1.5"
        >
          <button
            type="button"
            role="tab"
            aria-selected={mobilePaneFilter === 'all'}
            onClick={() => setMobilePaneFilter('all')}
            className={`touch-target rounded px-2.5 py-1 text-xs font-semibold transition-[transform,background-color,color] duration-150 ease-out active:scale-[0.97] ${
              mobilePaneFilter === 'all'
                ? 'bg-[#F0B90B] text-[#0B0E11]'
                : 'bg-[var(--subbar)] text-[var(--muted)]'
            }`}
          >
            Tümü
          </button>
          {activeLayoutIntervals.map((iv) => (
            <button
              key={iv}
              type="button"
              role="tab"
              aria-selected={mobilePaneFilter === iv}
              onClick={() => setMobilePaneFilter(iv)}
              className={`touch-target rounded px-2.5 py-1 text-xs font-mono font-semibold transition-[transform,background-color,color] duration-150 ease-out active:scale-[0.97] ${
                mobilePaneFilter === iv
                  ? 'bg-[#F0B90B] text-[#0B0E11]'
                  : 'bg-[var(--subbar)] text-[var(--muted)]'
              }`}
            >
              {iv}
            </button>
          ))}
        </div>
      )}

      {/* Grafik Görünüm & Kılavuz Ayarları Paneli */}
      {showStylePanel && (
        <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 flex flex-wrap items-center gap-3 sm:gap-4 text-xs">
          <div className="flex flex-wrap items-center gap-2 min-w-0 max-w-full">
            <span className="text-[var(--muted)] font-semibold">Arka Plan:</span>
            {[
              ['', 'Tema'],
              ['#0B0E11', 'Siyah'],
              ['#0F172A', 'Lacivert'],
              ['#18181B', 'Antrasit'],
              ['#FFFFFF', 'Beyaz'],
            ].map(([col, lbl]) => (
              <button
                key={lbl}
                type="button"
                onClick={() => updateStyle({ bgColor: col })}
                className={`touch-target rounded px-2 py-1 text-[11px] border ${
                  chartStyle.bgColor === col
                    ? 'border-[#F0B90B] bg-[#F0B90B]/15 text-[var(--gold)] font-semibold'
                    : 'border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                }`}
              >
                {lbl}
              </button>
            ))}
            <input
              type="color"
              value={chartStyle.bgColor || (theme === 'light' ? '#FFFFFF' : '#0B0E11')}
              onChange={(e) => updateStyle({ bgColor: e.target.value })}
              className="w-8 h-8 rounded cursor-pointer bg-transparent"
              title="Özel arka plan rengi"
            />
          </div>

          <label className="touch-target flex items-center gap-1.5 text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={chartStyle.showVertGrid}
              onChange={(e) => updateStyle({ showVertGrid: e.target.checked })}
            />
            Dikey Kılavuz
          </label>
          <label className="touch-target flex items-center gap-1.5 text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={chartStyle.showHorzGrid}
              onChange={(e) => updateStyle({ showHorzGrid: e.target.checked })}
            />
            Yatay Kılavuz
          </label>
          <label className="touch-target flex items-center gap-1.5 text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={chartStyle.showCrosshair}
              onChange={(e) => updateStyle({ showCrosshair: e.target.checked })}
            />
            Artı İmleci
          </label>
          <label className="touch-target flex items-center gap-1.5 text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={chartStyle.showCountdown}
              onChange={(e) => updateStyle({ showCountdown: e.target.checked })}
            />
            Mum Geri Sayım
          </label>
          <button
            type="button"
            onClick={() => updateStyle(DEFAULT_CHART_STYLE)}
            className="touch-target ml-auto text-[11px] text-[var(--muted)] flex items-center gap-1"
          >
            <RotateCcw className="w-3 h-3" />
            Sıfırla
          </button>
        </div>
      )}

      {/* İndikatör Seçici Paneli */}
      {showPicker && (
        <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs font-bold text-[var(--text)] min-w-0">
            <span>İNDİKATÖR EKLE (Tüm panellere uygulanır)</span>
            <button
              type="button"
              onClick={() => updateIndicators(DEFAULT_INDICATORS)}
              className="touch-target text-[11px] text-[var(--muted)] flex items-center gap-1"
            >
              <RotateCcw className="w-3 h-3" />
              Varsayılana Sıfırla
            </button>
          </div>
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 text-xs">
            <div>
              <div className="text-[10px] font-semibold text-[var(--muted)] mb-1">GRAFİK ÜZERİ (OVERLAY)</div>
              <div className="flex flex-wrap gap-1.5">
                {INDICATOR_CATALOG.filter((c) => c.placement === 'overlay').map((c) => (
                  <button
                    key={c.kind}
                    type="button"
                    onClick={() => addIndicator(c.kind)}
                    className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-xs text-[var(--text)] hover:border-[#F0B90B]"
                  >
                    + {c.label}
                  </button>
                ))}
              </div>
            </div>
            <div>
              <div className="text-[10px] font-semibold text-[var(--muted)] mb-1">ALT PANE (AYRI GRAFİK)</div>
              <div className="flex flex-wrap gap-1.5">
                {INDICATOR_CATALOG.filter((c) => c.placement === 'pane').map((c) => (
                  <button
                    key={c.kind}
                    type="button"
                    onClick={() => addIndicator(c.kind)}
                    className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-xs text-[var(--text)] hover:border-[#F0B90B]"
                  >
                    + {c.label}
                  </button>
                ))}
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Aktif İndikatör Rozetleri */}
      {(!embedded || showPicker) && indicators.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
          {indicators.map((ind) => (
            <div
              key={ind.id}
              className={`inline-flex flex-wrap items-center gap-1 min-w-0 max-w-full rounded-md border px-2 py-1 text-[11px] ${
                editingId === ind.id
                  ? 'border-[#F0B90B] bg-[#F0B90B]/15 text-[var(--text)]'
                  : 'border-[var(--border)] bg-[var(--surface)] text-[var(--text)]'
              } ${!ind.visible ? 'opacity-50' : ''}`}
            >
              <span className="w-2 h-2 rounded-full shrink-0" style={{ backgroundColor: ind.color }} />
              <span className="font-mono font-semibold">{formatIndicatorTitle(ind)}</span>
              <span className="text-[9px] text-[var(--muted)]">
                {ind.placement === 'overlay' ? 'Üst' : 'Pane'}
              </span>
              <button
                type="button"
                onClick={() => patchIndicator(ind.id, { visible: !ind.visible })}
                title={ind.visible ? 'Gizle' : 'Göster'}
                aria-label={`${formatIndicatorTitle(ind)} ${ind.visible ? 'gizle' : 'göster'}`}
                className="touch-target inline-flex items-center justify-center p-0.5 text-[var(--muted)] hover:text-[var(--text)]"
              >
                {ind.visible ? <Eye className="w-3.5 h-3.5" /> : <EyeOff className="w-3.5 h-3.5" />}
              </button>
              <button
                type="button"
                onClick={() => setEditingId(editingId === ind.id ? null : ind.id)}
                title="Ayarlar"
                aria-label={`${formatIndicatorTitle(ind)} ayarlar`}
                className="touch-target inline-flex items-center justify-center p-0.5 text-[var(--gold)]"
              >
                <Settings2 className="w-3.5 h-3.5" />
              </button>
              <button
                type="button"
                onClick={() => removeIndicator(ind.id)}
                title="Kaldır"
                aria-label={`${formatIndicatorTitle(ind)} kaldır`}
                className="touch-target inline-flex items-center justify-center p-0.5 text-[var(--muted)] hover:text-[var(--red)]"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          ))}
        </div>
      )}

      {/* Seçili İndikatör Ayar Paneli */}
      {editingInd && (
        <div className="min-w-0 max-w-full rounded-lg border border-[#F0B90B]/50 bg-[var(--surface)] p-3 flex flex-wrap items-center gap-3 text-xs">
          <span className="font-bold text-[var(--gold)]">{formatIndicatorTitle(editingInd)} Ayarları</span>
          {editingInd.kind !== 'vwap' && (
            <label className="flex items-center gap-1 text-[var(--muted)]">
              {editingInd.kind === 'macd' ? 'Hızlı' : 'Periyot'}
              <input
                type="number"
                min={1}
                max={200}
                value={editingInd.period}
                onChange={(e) => patchIndicator(editingInd.id, { period: Math.max(1, Number(e.target.value) || 1) })}
                className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 font-mono text-[var(--text)]"
              />
            </label>
          )}
          {(editingInd.kind === 'macd' || editingInd.kind === 'stoch') && (
            <label className="flex items-center gap-1 text-[var(--muted)]">
              {editingInd.kind === 'macd' ? 'Yavaş' : '%D'}
              <input
                type="number"
                min={1}
                max={200}
                value={editingInd.period2 ?? 26}
                onChange={(e) => patchIndicator(editingInd.id, { period2: Math.max(1, Number(e.target.value) || 1) })}
                className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 font-mono text-[var(--text)]"
              />
            </label>
          )}
          {editingInd.kind === 'macd' && (
            <label className="flex items-center gap-1 text-[var(--muted)]">
              Sinyal
              <input
                type="number"
                min={1}
                max={100}
                value={editingInd.period3 ?? 9}
                onChange={(e) => patchIndicator(editingInd.id, { period3: Math.max(1, Number(e.target.value) || 1) })}
                className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 font-mono text-[var(--text)]"
              />
            </label>
          )}
          {editingInd.kind === 'bb' && (
            <label className="flex items-center gap-1 text-[var(--muted)]">
              Çarpan
              <input
                type="number"
                step="0.1"
                min={0.5}
                max={5}
                value={editingInd.mult ?? 2}
                onChange={(e) => patchIndicator(editingInd.id, { mult: Math.max(0.5, Number(e.target.value) || 2) })}
                className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 font-mono text-[var(--text)]"
              />
            </label>
          )}
          <label className="flex items-center gap-1 text-[var(--muted)]">
            Renk
            <input
              type="color"
              value={editingInd.color}
              onChange={(e) => patchIndicator(editingInd.id, { color: e.target.value })}
              className="w-8 h-8 rounded cursor-pointer bg-transparent"
            />
          </label>
          {(editingInd.kind === 'macd' || editingInd.kind === 'stoch') && (
            <label className="flex items-center gap-1 text-[var(--muted)]">
              Renk 2
              <input
                type="color"
                value={editingInd.color2 ?? '#F97316'}
                onChange={(e) => patchIndicator(editingInd.id, { color2: e.target.value })}
                className="w-8 h-8 rounded cursor-pointer bg-transparent"
              />
            </label>
          )}
          <div className="flex flex-wrap items-center gap-1 text-[var(--muted)] min-w-0 max-w-full">
            <span>Kalınlık</span>
            <div className="inline-flex flex-wrap rounded border border-[var(--border)] bg-[var(--bg)] p-0.5 max-w-full">
              {([1, 2, 3, 4] as const).map((w) => {
                const active = (editingInd.lineWidth ?? 1) === w;
                return (
                  <button
                    key={w}
                    type="button"
                    onClick={() => patchIndicator(editingInd.id, { lineWidth: w })}
                    className={`touch-target px-2 py-0.5 rounded font-mono text-[11px] transition-colors ${
                      active
                        ? 'bg-[#F0B90B] text-black font-bold'
                        : 'text-[var(--muted)] hover:text-[var(--text)]'
                    }`}
                  >
                    {w}px
                  </button>
                );
              })}
            </div>
          </div>
          <button
            type="button"
            onClick={() => setEditingId(null)}
            className="touch-target ml-auto text-xs text-[var(--muted)]"
          >
            Kapat
          </button>
        </div>
      )}

      {!embedded && !fullscreen && row && (
        <div className="grid grid-cols-2 lg:grid-cols-5 gap-2 min-w-0 max-w-full">
          <MiniStat
            label="Master ML 15dk"
            val={fmtSignedPctOrDash(row.pred_15m_pct)}
            tone={row.pred_15m_pct >= 0 ? 'green' : 'red'}
          />
          <MiniStat
            label="Yukarı / Düşüş"
            val={`%${Math.round(row.pred_15m_up * 100)} / %${Math.round(row.pred_15m_dn * 100)}`}
            tone="neutral"
          />
          <MiniStat
            label="Fast-Riser / Dönüş"
            val={`%${Math.round(row.pred_15m_fast * 100)} / %${Math.round(row.pred_15m_rev * 100)}`}
            tone="gold"
          />
          <MiniStat
            label="Sembol DNA (+%1 İsabet)"
            val={`%${(row.dna_hit1_rate * 100).toFixed(1)} (${row.dna_samples})`}
            tone="neutral"
          />
          <MiniStat
            label="Rise15 (+%1 olasılığı)"
            val={`%${Math.round((row.pred_rise15 ?? 0) * 100)}`}
            tone="gold"
          />
        </div>
      )}

      {/* Grafik Alanı + Canlı Pozisyon & Mum Geri Sayım Rozetleri */}
      <div
        className={
          effectiveLayout > 1
            ? 'grid grid-cols-1 md:grid-cols-2 gap-2.5 min-w-0 w-full'
            : 'min-w-0 w-full'
        }
      >
        <div
          className={`relative min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2 ${
            mainHiddenOnMobile ? 'hidden md:block' : ''
          }`}
        >
          <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2 text-[11px] min-w-0 max-w-full">
            <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
              {effectiveLayout > 1 && (
                <span className="inline-flex items-center gap-1 rounded bg-[#F0B90B]/15 px-1.5 py-0.5 font-mono font-semibold text-[var(--gold)]">
                  {symbol} · {interval}
                </span>
              )}
              {activePositions.map((p) => (
                <span
                  key={p.source}
                  className={`rounded px-2 py-0.5 font-mono font-semibold max-w-full [overflow-wrap:anywhere] ${
                    p.pnlTry == null
                      ? 'bg-[#F0B90B]/15 text-[var(--gold)]'
                      : p.pnlTry >= 0
                        ? 'bg-[#0ECB81]/15 text-[var(--green)]'
                        : 'bg-[#F6465D]/15 text-[var(--red)]'
                  }`}
                >
                  {p.source} ALIM: {fmtPriceOrDash(p.entryPrice)} · {p.valueTry.toFixed(0)} TL
                  {p.pnlPct != null && p.pnlTry != null
                    ? ` (${p.pnlPct >= 0 ? '+' : ''}${p.pnlPct.toFixed(2)}% / ${p.pnlTry >= 0 ? '+' : ''}${p.pnlTry.toFixed(0)} TL)`
                    : ''}
                  {p.stopPrice != null ? ` · STOP ${fmtPriceOrDash(p.stopPrice)}` : ''}
                </span>
              ))}
            </div>
            <div className="ml-auto flex flex-wrap items-center gap-1 max-w-full">
              {chartStyle.showCountdown && (
                <span className="inline-flex items-center gap-1 rounded bg-[var(--subbar)] border border-[var(--border)] px-2 py-0.5 font-mono font-semibold text-[var(--gold)]">
                  <Clock className="w-3 h-3 shrink-0" />
                  {effectiveLayout > 1 ? countdown : `Sonraki Mum: ${countdown}`}
                </span>
              )}
              <button
                type="button"
                onClick={() => zoomChartRange(chartRef.current, 0.72)}
                title="Yakınlaştır"
                aria-label={`${interval} grafiğini yakınlaştır`}
                className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
              >
                <ZoomIn className="w-3.5 h-3.5" />
              </button>
              <button
                type="button"
                onClick={() => zoomChartRange(chartRef.current, 1.38)}
                title="Uzaklaştır"
                aria-label={`${interval} grafiğini uzaklaştır`}
                className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
              >
                <ZoomOut className="w-3.5 h-3.5" />
              </button>
              <button
                type="button"
                onClick={() => fitChartRange(chartRef.current, containerRef.current)}
                title="Görünümü sığdır"
                aria-label={`${interval} grafiğini sığdır`}
                className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
              >
                <RotateCcw className="w-3.5 h-3.5" />
              </button>
              {effectiveLayout > 1 && (
                <button
                  type="button"
                  onClick={() => handleExpandInterval(interval)}
                  title={`${interval} tekli görünüm`}
                  aria-label={`${interval} grafiğini büyüt`}
                  className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
                >
                  <Maximize2 className="w-3.5 h-3.5" />
                </button>
              )}
            </div>
          </div>

          {loading && candles.length === 0 && (
            <div
              className="flex items-center justify-center text-xs text-[var(--muted)]"
              style={{ height: (effectiveLayout > 1 ? 240 : 300) + visiblePaneCount * 80 }}
            >
              Grafik yükleniyor...
            </div>
          )}
          {err && candles.length === 0 && (
            <div
              className="flex items-center justify-center text-xs text-[var(--red)]"
              style={{ height: (effectiveLayout > 1 ? 240 : 300) + visiblePaneCount * 80 }}
            >
              {err}
            </div>
          )}
          <div ref={containerRef} className={candles.length === 0 ? 'hidden' : 'w-full min-w-0'} />
        </div>

        {extraPaneIntervals.map((paneIv) => {
          const hiddenOnMobile = mobilePaneFilter !== 'all' && mobilePaneFilter !== paneIv;
          return (
            <SubChartPane
              key={`${symbol}-${paneIv}`}
              symbol={symbol}
              interval={paneIv}
              theme={theme}
              chartStyle={chartStyle}
              indicators={indicators}
              activePositions={activePositions}
              fullscreen={fullscreen}
              onExpand={() => handleExpandInterval(paneIv)}
              className={hiddenOnMobile ? 'hidden md:block' : ''}
            />
          );
        })}
      </div>

      {/* Teknik Analiz & Orderbook Duvarları */}
      {!embedded && !fullscreen && taData?.ta && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-3 min-w-0 max-w-full">
          <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
            <div className="text-xs font-bold text-[var(--text)] mb-2">TEKNİK ANALİZ ({interval})</div>
            <div className="grid grid-cols-2 sm:grid-cols-3 gap-2 text-xs min-w-0">
              <MiniStat
                label="RSI (14)"
                val={fmtNumOrDash(taData.ta.rsi14, 1)}
                tone={isFiniteNum(taData.ta.rsi14) && taData.ta.rsi14 > 70 ? 'red' : 'neutral'}
              />
              <MiniStat
                label="ADX (14)"
                val={fmtNumOrDash(taData.ta.adx14, 1)}
                tone={isFiniteNum(taData.ta.adx14) && taData.ta.adx14 >= 25 ? 'green' : 'neutral'}
              />
              <MiniStat
                label="EMA Ribbon"
                val={taData.ta.ribbon || '—'}
                tone={taData.ta.ribbon === 'BULL' ? 'green' : taData.ta.ribbon === 'BEAR' ? 'red' : 'gold'}
              />
              <MiniStat label="VWAP Mesafe" val={fmtSignedPctOrDash(taData.ta.dist_vwap_pct)} tone="neutral" />
              <MiniStat label="BB Pozisyon" val={fmtNumOrDash(taData.ta.bb_pos, 2)} tone="neutral" />
              <MiniStat
                label="ATR % / Vol Z"
                val={`${fmtNumOrDash(taData.ta.atr14_pct, 2, '%')} / ${fmtNumOrDash(taData.ta.vol_zscore_20, 1)}`}
                tone="neutral"
              />
            </div>
          </div>

          {taData.orderbook && (
            <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
              <div className="flex flex-wrap items-center justify-between gap-1.5 text-xs font-bold text-[var(--text)] mb-2 min-w-0">
                <span>EMİR DEFTERİ DUVARLARI</span>
                <span
                  className={
                    isFiniteNum(taData.orderbook.imbalance_pct)
                      ? taData.orderbook.imbalance_pct >= 0
                        ? 'text-[var(--green)]'
                        : 'text-[var(--red)]'
                      : 'text-[var(--muted)]'
                  }
                >
                  Denge {fmtSignedPctOrDash(taData.orderbook.imbalance_pct, 1)} · Spread %{fmtNumOrDash(taData.orderbook.spread_pct, 2)}
                </span>
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 text-[11px] font-mono min-w-0">
                <div className="space-y-1 min-w-0">
                  <div className="text-[var(--green)] font-sans font-semibold">En Büyük Bidler</div>
                  {(taData.orderbook.top_bids ?? []).length === 0 ? (
                    <div className="text-[var(--muted)] font-sans">Veri yok</div>
                  ) : (
                    (taData.orderbook.top_bids ?? []).map((b, i) => (
                      <div key={i} className="flex flex-wrap justify-between gap-x-2 min-w-0 text-[var(--text)]">
                        <span>{fmtPriceOrDash(b.price)}</span>
                        <span className="text-[var(--muted)]">
                          {isFiniteNum(b.notional_try) ? Math.round(b.notional_try).toLocaleString('tr-TR') : '—'}
                        </span>
                      </div>
                    ))
                  )}
                </div>
                <div className="space-y-1 min-w-0">
                  <div className="text-[var(--red)] font-sans font-semibold">En Büyük Asklar</div>
                  {(taData.orderbook.top_asks ?? []).length === 0 ? (
                    <div className="text-[var(--muted)] font-sans">Veri yok</div>
                  ) : (
                    (taData.orderbook.top_asks ?? []).map((a, i) => (
                      <div key={i} className="flex flex-wrap justify-between gap-x-2 min-w-0 text-[var(--text)]">
                        <span>{fmtPriceOrDash(a.price)}</span>
                        <span className="text-[var(--muted)]">
                          {isFiniteNum(a.notional_try) ? Math.round(a.notional_try).toLocaleString('tr-TR') : '—'}
                        </span>
                      </div>
                    ))
                  )}
                </div>
              </div>
            </div>
          )}
        </div>
      )}

      {/* Grafik Sayfası Yüzen Asistan Butonu & Penceresi */}
      {!embedded && !fullscreen && !assistantOpen && (
        <button
          type="button"
          onClick={() => setAssistantOpen(true)}
          className="touch-target fixed bottom-[calc(56px+env(safe-area-inset-bottom)+12px)] right-4 lg:bottom-11 lg:right-5 z-40 rounded-full bg-[#0ECB81] text-[#0B0E11] px-4 py-2.5 shadow-xl font-bold text-xs flex items-center gap-2 transition-[transform] duration-150 ease-out active:scale-[0.97]"
        >
          <Bot className="w-4 h-4" />
          Asistan
        </button>
      )}
      {!embedded && !fullscreen && assistantOpen && (
        <div className="fixed bottom-[calc(56px+env(safe-area-inset-bottom)+12px)] right-3 lg:bottom-11 lg:right-5 z-50 w-[min(94vw,430px)] h-[min(74dvh,560px)] rounded-2xl shadow-2xl border border-[#0ECB81]/50 bg-[var(--surface)] overflow-hidden">
          <ScannerAiView
            floating
            symbolOverride={symbol}
            onClose={() => setAssistantOpen(false)}
          />
        </div>
      )}
    </div>
  );
}

function SubChartPane({
  symbol,
  interval,
  theme,
  chartStyle,
  indicators,
  activePositions,
  fullscreen,
  onExpand,
  className = '',
}: {
  symbol: string;
  interval: ChartInterval;
  theme: 'dark' | 'light';
  chartStyle: ChartStyleConfig;
  indicators: ChartIndicator[];
  activePositions: ActivePositionLine[];
  fullscreen: boolean;
  onExpand: () => void;
  className?: string;
}) {
  const [candles, setCandles] = useState<KlineCandleDto[]>([]);
  const [loading, setLoading] = useState(true);
  const [err, setErr] = useState<string | null>(null);
  const [countdown, setCountdown] = useState(() => formatCountdown(INTERVAL_SEC[interval]));

  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<IChartApi | null>(null);
  const candleSeriesRef = useRef<ISeriesApi<'Candlestick'> | null>(null);
  const volSeriesRef = useRef<ISeriesApi<'Histogram'> | null>(null);
  const indicatorUpdatersRef = useRef<Array<(cs: KlineCandleDto[]) => void>>([]);
  const priceLinesRef = useRef<IPriceLine[]>([]);
  const hasFittedRef = useRef(false);
  const candlesRef = useRef<KlineCandleDto[]>([]);

  const visiblePaneCount = indicators.filter((i) => i.visible && i.placement === 'pane').length;

  useEffect(() => {
    const sec = INTERVAL_SEC[interval];
    setCountdown(formatCountdown(sec));
    const timer = window.setInterval(() => {
      setCountdown(formatCountdown(sec));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [interval]);

  function applyPaneData(cs: KlineCandleDto[]) {
    const csSeries = candleSeriesRef.current;
    const vSeries = volSeriesRef.current;
    const chart = chartRef.current;
    if (!csSeries || !vSeries || !chart || cs.length === 0) return;

    csSeries.setData(
      cs.map((c) => ({
        time: c.time as UTCTimestamp,
        open: c.open,
        high: c.high,
        low: c.low,
        close: c.close,
      }))
    );
    vSeries.setData(
      cs.map((c) => ({
        time: c.time as UTCTimestamp,
        value: c.volume,
        color: c.close >= c.open ? 'rgba(14,203,129,0.26)' : 'rgba(246,70,93,0.26)',
      }))
    );
    for (const fn of indicatorUpdatersRef.current) {
      fn(cs);
    }
    if (!hasFittedRef.current) {
      fitChartRange(chart, containerRef.current);
      hasFittedRef.current = true;
    }
  }

  useEffect(() => {
    let alive = true;
    let first = true;
    let controller: AbortController | null = null;
    setCandles([]);
    candlesRef.current = [];
    setLoading(true);
    setErr(null);
    hasFittedRef.current = false;

    async function load() {
      if (controller) controller.abort();
      const ac = new AbortController();
      controller = ac;
      try {
        const res = await fetch(
          `/api/klines?symbol=${encodeURIComponent(symbol)}&interval=${interval}&limit=180`,
          { signal: ac.signal }
        );
        if (!res.ok) throw new Error('Mum verisi alınamadı');
        const data = await res.json();
        if (alive && !ac.signal.aborted) {
          setCandles(data.candles ?? []);
          setErr(null);
        }
      } catch (e) {
        if (e instanceof DOMException && e.name === 'AbortError') return;
        if (alive && !ac.signal.aborted) {
          setErr(e instanceof Error ? e.message : 'Grafik hatası');
        }
      } finally {
        if (alive && !ac.signal.aborted && first) {
          setLoading(false);
          first = false;
        }
      }
    }

    load();
    const t = window.setInterval(load, 15000);
    return () => {
      alive = false;
      if (controller) controller.abort();
      window.clearInterval(t);
    };
  }, [symbol, interval]);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;

    const baseHeight = fullscreen ? 300 : 240;
    const paneHeight = 80;
    const totalHeight = baseHeight + visiblePaneCount * paneHeight;

    const isLight = theme === 'light';
    const bgColor = chartStyle.bgColor || (isLight ? '#FFFFFF' : '#0B0E11');
    const gridColor = isLight ? '#EEF1F6' : '#171C24';

    const chart = createChart(el, {
      layout: {
        background: { type: ColorType.Solid, color: bgColor },
        textColor: isLight ? '#5E6673' : '#848E9C',
      },
      grid: {
        vertLines: { visible: chartStyle.showVertGrid, color: gridColor },
        horzLines: { visible: chartStyle.showHorzGrid, color: gridColor },
      },
      crosshair: {
        mode: chartStyle.showCrosshair ? CrosshairMode.Normal : CrosshairMode.Hidden,
      },
      width: el.clientWidth,
      height: totalHeight,
      timeScale: { timeVisible: true, borderColor: isLight ? '#DCE1E8' : '#232A35' },
      rightPriceScale: { borderColor: isLight ? '#DCE1E8' : '#232A35' },
    });

    const candleSeries = chart.addSeries(
      CandlestickSeries,
      {
        upColor: '#0ECB81',
        downColor: '#F6465D',
        borderVisible: false,
        wickUpColor: '#0ECB81',
        wickDownColor: '#F6465D',
      },
      0
    );

    const volSeries = chart.addSeries(
      HistogramSeries,
      {
        priceFormat: { type: 'volume' },
        priceScaleId: '',
      },
      0
    );
    volSeries.priceScale().applyOptions({ scaleMargins: { top: 0.84, bottom: 0 } });

    const updaters = attachIndicators(chart, indicators);

    chartRef.current = chart;
    candleSeriesRef.current = candleSeries;
    volSeriesRef.current = volSeries;
    indicatorUpdatersRef.current = updaters;
    priceLinesRef.current = [];
    hasFittedRef.current = false;

    if (candlesRef.current.length > 0) {
      applyPaneData(candlesRef.current);
    }

    const ro = new ResizeObserver(() => {
      if (containerRef.current && containerRef.current.clientWidth > 0) {
        chart.applyOptions({ width: containerRef.current.clientWidth });
      }
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      clearPriceLines(candleSeries, priceLinesRef);
      chartRef.current = null;
      candleSeriesRef.current = null;
      volSeriesRef.current = null;
      indicatorUpdatersRef.current = [];
      chart.remove();
    };
  }, [symbol, interval, theme, indicators, chartStyle, fullscreen, visiblePaneCount]);

  useEffect(() => {
    candlesRef.current = candles;
    applyPaneData(candles);
  }, [candles]);

  useEffect(() => {
    syncPriceLines(candleSeriesRef.current, priceLinesRef, activePositions);
  }, [activePositions, symbol, interval, theme, indicators, chartStyle, fullscreen]);

  const lastClose = candles[candles.length - 1]?.close;
  const placeholderHeight = (fullscreen ? 300 : 240) + visiblePaneCount * 80;

  return (
    <div className={`relative min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2 ${className}`}>
      <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2 text-[11px] min-w-0 max-w-full">
        <div className="flex items-center gap-1.5 min-w-0">
          <span className="inline-flex items-center rounded bg-[#F0B90B]/15 px-1.5 py-0.5 font-mono font-semibold text-[var(--gold)]">
            {symbol} · {interval}
          </span>
          {isFiniteNum(lastClose) && (
            <span className="font-mono text-[var(--text)] truncate">
              {fmtPriceOrDash(lastClose)}
            </span>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-1 shrink-0">
          {chartStyle.showCountdown && (
            <span className="inline-flex items-center gap-1 rounded bg-[var(--subbar)] border border-[var(--border)] px-2 py-0.5 font-mono font-semibold text-[var(--gold)]">
              <Clock className="w-3 h-3 shrink-0" />
              {countdown}
            </span>
          )}
          <button
            type="button"
            onClick={() => zoomChartRange(chartRef.current, 0.72)}
            title="Yakınlaştır"
            aria-label={`${interval} grafiğini yakınlaştır`}
            className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
          >
            <ZoomIn className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={() => zoomChartRange(chartRef.current, 1.38)}
            title="Uzaklaştır"
            aria-label={`${interval} grafiğini uzaklaştır`}
            className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
          >
            <ZoomOut className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={() => fitChartRange(chartRef.current, containerRef.current)}
            title="Görünümü sığdır"
            aria-label={`${interval} grafiğini sığdır`}
            className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={onExpand}
            title={`${interval} tekli görünüm`}
            aria-label={`${interval} grafiğini büyüt`}
            className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)] transition-[transform,color] duration-150 ease-out active:scale-[0.97]"
          >
            <Maximize2 className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {loading && candles.length === 0 && (
        <div
          className="flex items-center justify-center text-xs text-[var(--muted)]"
          style={{ height: placeholderHeight }}
        >
          Grafik yükleniyor...
        </div>
      )}
      {err && candles.length === 0 && (
        <div
          className="flex items-center justify-center text-xs text-[var(--red)]"
          style={{ height: placeholderHeight }}
        >
          {err}
        </div>
      )}
      <div ref={containerRef} className={candles.length === 0 ? 'hidden' : 'w-full min-w-0'} />
    </div>
  );
}

function MiniStat({ label, val, tone }: { label: string; val: string; tone: 'green' | 'red' | 'gold' | 'neutral' }) {
  const cls =
    tone === 'green'
      ? 'text-[var(--green)]'
      : tone === 'red'
        ? 'text-[var(--red)]'
        : tone === 'gold'
          ? 'text-[var(--gold)]'
          : 'text-[var(--text)]';
  return (
    <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--bg)] p-2 [overflow-wrap:anywhere]">
      <div className="text-[10px] text-[var(--muted)]">{label}</div>
      <div className={`mt-0.5 font-mono text-xs font-semibold break-words ${cls}`}>{val}</div>
    </div>
  );
}
