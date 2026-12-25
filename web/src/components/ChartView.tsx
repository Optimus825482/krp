import { useEffect, useMemo, useRef, useState } from 'react';
import {
  CandlestickSeries,
  ColorType,
  HistogramSeries,
  LineSeries,
  createChart,
  type UTCTimestamp,
} from 'lightweight-charts';
import { useAppStore } from '../store';
import type { KlineCandleDto } from '../types';

const INTERVALS = ['1m', '5m', '15m', '1h', '4h'] as const;

function calcEma(candles: KlineCandleDto[], period: number) {
  const k = 2 / (period + 1);
  let prev = candles[0]?.close ?? 0;
  return candles.map((c, idx) => {
    prev = idx === 0 ? c.close : c.close * k + prev * (1 - k);
    return { time: c.time as UTCTimestamp, value: prev };
  });
}

export function ChartView() {
  const symbol = useAppStore((s) => s.selectedSymbol);
  const snapshot = useAppStore((s) => s.snapshot);
  const openChart = useAppStore((s) => s.openChart);
  const [interval, setInterval] = useState<(typeof INTERVALS)[number]>('5m');
  const [candles, setCandles] = useState<KlineCandleDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);

  const row = useMemo(
    () => snapshot?.rows.find((r) => r.symbol === symbol),
    [snapshot, symbol]
  );

  useEffect(() => {
    let alive = true;
    async function load() {
      setLoading(true);
      setErr(null);
      try {
        const res = await fetch(`/api/klines?symbol=${encodeURIComponent(symbol)}&interval=${interval}&limit=160`);
        if (!res.ok) throw new Error('Mum verisi alınamadı');
        const data = await res.json();
        if (alive) setCandles(data.candles ?? []);
      } catch (e) {
        if (alive) setErr(e instanceof Error ? e.message : 'Grafik hatası');
      } finally {
        if (alive) setLoading(false);
      }
    }
    load();
    const t = window.setInterval(load, 15000);
    return () => {
      alive = false;
      window.clearInterval(t);
    };
  }, [symbol, interval]);

  useEffect(() => {
    const el = containerRef.current;
    if (!el || candles.length === 0) return;

    const chart = createChart(el, {
      layout: {
        background: { type: ColorType.Solid, color: '#0B0E11' },
        textColor: '#848E9C',
      },
      grid: {
        vertLines: { color: '#171C24' },
        horzLines: { color: '#171C24' },
      },
      width: el.clientWidth,
      height: window.innerWidth < 640 ? 320 : 440,
      timeScale: { timeVisible: true, borderColor: '#232A35' },
      rightPriceScale: { borderColor: '#232A35' },
    });

    const candleSeries = chart.addSeries(CandlestickSeries, {
      upColor: '#0ECB81',
      downColor: '#F6465D',
      borderVisible: false,
      wickUpColor: '#0ECB81',
      wickDownColor: '#F6465D',
    });
    candleSeries.setData(
      candles.map((c) => ({
        time: c.time as UTCTimestamp,
        open: c.open,
        high: c.high,
        low: c.low,
        close: c.close,
      }))
    );

    const volSeries = chart.addSeries(HistogramSeries, {
      priceFormat: { type: 'volume' },
      priceScaleId: '',
    });
    volSeries.priceScale().applyOptions({ scaleMargins: { top: 0.82, bottom: 0 } });
    volSeries.setData(
      candles.map((c) => ({
        time: c.time as UTCTimestamp,
        value: c.volume,
        color: c.close >= c.open ? 'rgba(14,203,129,0.28)' : 'rgba(246,70,93,0.28)',
      }))
    );

    const ema9 = chart.addSeries(LineSeries, { color: '#F0B90B', lineWidth: 1 });
    ema9.setData(calcEma(candles, 9));
    const ema20 = chart.addSeries(LineSeries, { color: '#38BDF8', lineWidth: 1 });
    ema20.setData(calcEma(candles, 20));

    chart.timeScale().fitContent();

    const ro = new ResizeObserver(() => {
      if (containerRef.current) {
        chart.applyOptions({ width: containerRef.current.clientWidth });
      }
    });
    ro.observe(el);

    return () => {
      ro.disconnect();
      chart.remove();
    };
  }, [candles]);

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[#232A35] bg-[#12161C] p-3">
        <div className="flex items-center gap-2">
          <select
            value={symbol}
            onChange={(e) => openChart(e.target.value)}
            className="rounded-md border border-[#232A35] bg-[#0B0E11] px-2.5 py-1.5 text-sm font-semibold text-[#EAECEF]"
          >
            {(snapshot?.rows ?? [{ symbol }]).slice(0, 60).map((r) => (
              <option key={r.symbol} value={r.symbol}>
                {r.symbol}
              </option>
            ))}
          </select>
          {row && (
            <span className="font-mono text-sm font-semibold text-[#EAECEF]">
              {row.last_price.toFixed(row.last_price >= 1 ? 4 : 6)}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1">
          {INTERVALS.map((iv) => (
            <button
              key={iv}
              onClick={() => setInterval(iv)}
              className={`touch-target rounded px-2.5 py-1 text-xs font-medium ${
                interval === iv
                  ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                  : 'bg-[#171C24] text-[#848E9C]'
              }`}
            >
              {iv}
            </button>
          ))}
        </div>
      </div>

      {/* Master ML & Sembol DNA Kartı */}
      {row && (
        <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
          <MiniStat
            label="Master ML 15dk"
            val={`${row.pred_15m_pct >= 0 ? '+' : ''}${row.pred_15m_pct.toFixed(2)}%`}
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
        </div>
      )}

      <div className="rounded-lg border border-[#232A35] bg-[#0B0E11] p-2">
        {loading && candles.length === 0 && (
          <div className="h-[320px] flex items-center justify-center text-xs text-[#848E9C]">
            Grafik yükleniyor...
          </div>
        )}
        {err && (
          <div className="h-[320px] flex items-center justify-center text-xs text-[#F6465D]">{err}</div>
        )}
        <div ref={containerRef} className={candles.length === 0 ? 'hidden' : 'w-full'} />
      </div>
    </div>
  );
}

function MiniStat({ label, val, tone }: { label: string; val: string; tone: 'green' | 'red' | 'gold' | 'neutral' }) {
  const cls =
    tone === 'green'
      ? 'text-[#0ECB81]'
      : tone === 'red'
        ? 'text-[#F6465D]'
        : tone === 'gold'
          ? 'text-[#F0B90B]'
          : 'text-[#EAECEF]';
  return (
    <div className="rounded-lg border border-[#232A35] bg-[#12161C] p-2.5">
      <div className="text-[10px] text-[#848E9C]">{label}</div>
      <div className={`mt-0.5 font-mono text-xs font-semibold ${cls}`}>{val}</div>
    </div>
  );
}
