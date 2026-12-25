import { useEffect, useMemo, useRef, useState } from 'react';
import {
  CandlestickSeries,
  ColorType,
  HistogramSeries,
  LineSeries,
  createChart,
  type UTCTimestamp,
} from 'lightweight-charts';
import { Bot, Zap } from 'lucide-react';
import { useAppStore } from '../store';
import type { KlineCandleDto } from '../types';

const INTERVALS = ['1m', '5m', '15m', '1h', '4h'] as const;

interface TaData {
  ta?: {
    rsi14: number;
    ema9: number;
    ema20: number;
    ema50: number;
    ribbon: string;
    adx14: number;
    atr14_pct: number;
    bb_pos: number;
    macd_hist: number;
    dist_vwap_pct: number;
    dist_high20_pct: number;
    vol_zscore_20: number;
  };
  orderbook?: {
    spread_pct: number;
    bid_total_try: number;
    ask_total_try: number;
    imbalance_pct: number;
    top_bids: Array<{ price: number; notional_try: number }>;
    top_asks: Array<{ price: number; notional_try: number }>;
  };
}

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
  const setTab = useAppStore((s) => s.setTab);
  const [interval, setInterval] = useState<(typeof INTERVALS)[number]>('5m');
  const [candles, setCandles] = useState<KlineCandleDto[]>([]);
  const [taData, setTaData] = useState<TaData | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [actionMsg, setActionMsg] = useState<string | null>(null);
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
        const [kRes, taRes] = await Promise.all([
          fetch(`/api/klines?symbol=${encodeURIComponent(symbol)}&interval=${interval}&limit=160`),
          fetch(`/api/ta?symbol=${encodeURIComponent(symbol)}&interval=${interval}`),
        ]);
        if (!kRes.ok) throw new Error('Mum verisi alınamadı');
        const kData = await kRes.json();
        const tData = taRes.ok ? await taRes.json() : null;
        if (alive) {
          setCandles(kData.candles ?? []);
          if (tData) setTaData(tData);
        }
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
      height: window.innerWidth < 640 ? 300 : 410,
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
      if (containerRef.current) chart.applyOptions({ width: containerRef.current.clientWidth });
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      chart.remove();
    };
  }, [candles]);

  async function quickRotate() {
    setActionMsg('Rotasyon emri gönderiliyor...');
    const res = await fetch('/api/tr/rotate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol }),
    });
    const d = await res.json().catch(() => ({}));
    setActionMsg(d.ok ? d.message : d.error || 'İşlem başarısız');
  }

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

        <div className="flex flex-wrap items-center gap-1.5">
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
          <button
            onClick={quickRotate}
            className="touch-target rounded bg-[#0ECB81] px-2.5 py-1 text-xs font-semibold text-[#0B0E11] flex items-center gap-1"
          >
            <Zap className="w-3.5 h-3.5" />
            TR Hızlı Al
          </button>
          <button
            onClick={() => setTab('tr_ai')}
            className="touch-target rounded border border-[#232A35] bg-[#171C24] px-2.5 py-1 text-xs text-[#EAECEF] flex items-center gap-1"
          >
            <Bot className="w-3.5 h-3.5 text-[#F0B90B]" />
            AI Sor
          </button>
        </div>
      </div>

      {actionMsg && (
        <div className="rounded-lg border border-[#F0B90B]/40 bg-[#F0B90B]/10 px-3 py-2 text-xs text-[#EAECEF]">
          {actionMsg}
        </div>
      )}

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
          <div className="h-[300px] flex items-center justify-center text-xs text-[#848E9C]">
            Grafik yükleniyor...
          </div>
        )}
        {err && (
          <div className="h-[300px] flex items-center justify-center text-xs text-[#F6465D]">{err}</div>
        )}
        <div ref={containerRef} className={candles.length === 0 ? 'hidden' : 'w-full'} />
      </div>

      {/* Teknik Analiz & Orderbook Duvarları */}
      {taData?.ta && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
          <div className="rounded-lg border border-[#232A35] bg-[#12161C] p-3">
            <div className="text-xs font-bold text-[#EAECEF] mb-2">
              TEKNİK ANALİZ ({interval})
            </div>
            <div className="grid grid-cols-3 gap-2 text-xs">
              <MiniStat label="RSI (14)" val={taData.ta.rsi14.toFixed(1)} tone={taData.ta.rsi14 > 70 ? 'red' : 'neutral'} />
              <MiniStat label="ADX (14)" val={taData.ta.adx14.toFixed(1)} tone={taData.ta.adx14 >= 25 ? 'green' : 'neutral'} />
              <MiniStat label="EMA Ribbon" val={taData.ta.ribbon} tone={taData.ta.ribbon === 'BULL' ? 'green' : 'gold'} />
              <MiniStat label="VWAP Mesafe" val={`${taData.ta.dist_vwap_pct >= 0 ? '+' : ''}${taData.ta.dist_vwap_pct.toFixed(2)}%`} tone="neutral" />
              <MiniStat label="BB Pozisyon" val={taData.ta.bb_pos.toFixed(2)} tone="neutral" />
              <MiniStat label="ATR % / Vol Z" val={`%${taData.ta.atr14_pct.toFixed(2)} / ${taData.ta.vol_zscore_20.toFixed(1)}`} tone="neutral" />
            </div>
          </div>

          {taData.orderbook && (
            <div className="rounded-lg border border-[#232A35] bg-[#12161C] p-3">
              <div className="flex items-center justify-between text-xs font-bold text-[#EAECEF] mb-2">
                <span>EMİR DEFTERİ DUVARLARI</span>
                <span className={taData.orderbook.imbalance_pct >= 0 ? 'text-[#0ECB81]' : 'text-[#F6465D]'}>
                  Denge {taData.orderbook.imbalance_pct >= 0 ? '+' : ''}
                  {taData.orderbook.imbalance_pct.toFixed(1)}% · Spread %{taData.orderbook.spread_pct.toFixed(2)}
                </span>
              </div>
              <div className="grid grid-cols-2 gap-2 text-[11px] font-mono">
                <div className="space-y-1">
                  <div className="text-[#0ECB81] font-sans font-semibold">En Büyük Bidler</div>
                  {taData.orderbook.top_bids.map((b, i) => (
                    <div key={i} className="flex justify-between text-[#EAECEF]">
                      <span>{b.price.toFixed(4)}</span>
                      <span className="text-[#848E9C]">{Math.round(b.notional_try).toLocaleString('tr-TR')}</span>
                    </div>
                  ))}
                </div>
                <div className="space-y-1">
                  <div className="text-[#F6465D] font-sans font-semibold">En Büyük Asklar</div>
                  {taData.orderbook.top_asks.map((a, i) => (
                    <div key={i} className="flex justify-between text-[#EAECEF]">
                      <span>{a.price.toFixed(4)}</span>
                      <span className="text-[#848E9C]">{Math.round(a.notional_try).toLocaleString('tr-TR')}</span>
                    </div>
                  ))}
                </div>
              </div>
            </div>
          )}
        </div>
      )}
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
    <div className="rounded-lg border border-[#232A35] bg-[#0B0E11] p-2">
      <div className="text-[10px] text-[#848E9C]">{label}</div>
      <div className={`mt-0.5 font-mono text-xs font-semibold ${cls}`}>{val}</div>
    </div>
  );
}
