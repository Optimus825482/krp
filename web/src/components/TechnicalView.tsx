import { useCallback, useEffect, useMemo, useState } from 'react';
import { Bot, CandlestickChart, RefreshCw, Search } from 'lucide-react';
import { useAppStore } from '../store';
import type { OrderbookSummaryDto } from '../types';

const INTERVALS = ['1m', '5m', '15m', '1h', '4h'] as const;

interface TaSummaryDto {
  last_close: number;
  rsi14: number;
  ema9: number;
  ema20: number;
  ema50: number;
  ribbon: string;
  adx14: number;
  atr14_pct: number;
  bb_pos: number;
  macd_hist: number;
  vwap: number;
  dist_vwap_pct: number;
  dist_high20_pct: number;
  vol_zscore_20: number;
}

interface TaResponseDto {
  symbol: string;
  interval: string;
  ta: TaSummaryDto | null;
  orderbook: OrderbookSummaryDto | null;
}

function fmtPrice(p: number): string {
  if (p >= 100) return p.toFixed(2);
  if (p >= 1) return p.toFixed(4);
  return p.toFixed(6);
}

export function TechnicalView() {
  const selectedSymbol = useAppStore((s) => s.selectedSymbol);
  const snapshot = useAppStore((s) => s.snapshot);
  const openChart = useAppStore((s) => s.openChart);
  const openAi = useAppStore((s) => s.openAi);

  const [symbol, setSymbol] = useState(selectedSymbol || 'HOMETRY');
  const [symbolInput, setSymbolInput] = useState(selectedSymbol || 'HOMETRY');
  const [interval, setInterval] = useState<(typeof INTERVALS)[number]>('5m');
  const [data, setData] = useState<TaResponseDto | null>(null);
  const [loading, setLoading] = useState(true);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    if (selectedSymbol) {
      setSymbol(selectedSymbol);
      setSymbolInput(selectedSymbol);
    }
  }, [selectedSymbol]);

  const quickSymbols = useMemo(
    () => (snapshot?.rows ?? []).slice(0, 8).map((r) => r.symbol),
    [snapshot?.rows]
  );

  const load = useCallback(
    async (signal?: AbortSignal) => {
      setLoading(true);
      setErr(null);
      try {
        const res = await fetch(
          `/api/ta?symbol=${encodeURIComponent(symbol)}&interval=${encodeURIComponent(interval)}`,
          { cache: 'no-store', signal }
        );
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const json: TaResponseDto = await res.json();
        if (!signal?.aborted) setData(json);
      } catch (e) {
        if ((e as Error).name !== 'AbortError') {
          setErr('Teknik analiz verisi alınamadı.');
        }
      } finally {
        if (!signal?.aborted) setLoading(false);
      }
    },
    [symbol, interval]
  );

  useEffect(() => {
    const abort = new AbortController();
    void load(abort.signal);
    const timer = window.setInterval(() => {
      if (!document.hidden) void load(abort.signal);
    }, 15000);
    const onRefresh = () => void load(abort.signal);
    window.addEventListener('desk-refresh', onRefresh);
    return () => {
      abort.abort();
      window.clearInterval(timer);
      window.removeEventListener('desk-refresh', onRefresh);
    };
  }, [load]);

  function submitSymbol(e: React.FormEvent) {
    e.preventDefault();
    const cleaned = symbolInput.trim().toUpperCase();
    if (cleaned) setSymbol(cleaned);
  }

  const ta = data?.ta ?? null;
  const ob = data?.orderbook ?? null;
  const ribbonCls =
    ta?.ribbon === 'BULL'
      ? 'bg-[#0ECB81]/15 text-[var(--green)]'
      : ta?.ribbon === 'BEAR'
        ? 'bg-[#F6465D]/15 text-[var(--red)]'
        : 'bg-[var(--subbar)] text-[var(--gold)]';

  return (
    <div className="space-y-3">
      {/* Üst Kontrol Çubuğu */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <div className="flex flex-wrap items-center gap-2">
          <form onSubmit={submitSymbol} className="flex items-center gap-1.5">
            <div className="flex items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5">
              <Search className="w-3.5 h-3.5 text-[var(--muted)]" />
              <input
                value={symbolInput}
                onChange={(e) => setSymbolInput(e.target.value.toUpperCase())}
                placeholder="HOMETRY"
                enterKeyHint="search"
                className="w-28 bg-transparent text-sm font-semibold text-[var(--text)] outline-none"
              />
            </div>
            <button
              type="submit"
              className="touch-target rounded-md bg-[#F0B90B] px-3 py-1.5 text-xs font-bold text-[#0B0E11]"
            >
              Getir
            </button>
          </form>

          <div className="flex items-center gap-1">
            {INTERVALS.map((iv) => (
              <button
                key={iv}
                type="button"
                onClick={() => setInterval(iv)}
                className={`touch-target rounded-md px-2.5 py-1 text-xs font-mono font-semibold ${
                  interval === iv
                    ? 'bg-[#F0B90B] text-[#0B0E11]'
                    : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
                }`}
              >
                {iv}
              </button>
            ))}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => openChart(symbol)}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <CandlestickChart className="w-3.5 h-3.5 text-[var(--gold)]" />
            Grafik
          </button>
          <button
            type="button"
            onClick={() => openAi(symbol)}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <Bot className="w-3.5 h-3.5 text-[var(--gold)]" />
            Scanner AI
          </button>
          <button
            type="button"
            onClick={() => void load()}
            disabled={loading}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            Yenile
          </button>
        </div>
      </div>

      {/* Hızlı Sembol Seçimi */}
      {quickSymbols.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5">
          {quickSymbols.map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => {
                setSymbol(s);
                setSymbolInput(s);
              }}
              className={`rounded-md px-2.5 py-1 text-[11px] font-semibold ${
                symbol === s
                  ? 'bg-[#F0B90B]/20 text-[var(--gold)] border border-[#F0B90B]/50'
                  : 'bg-[var(--surface)] text-[var(--muted)] border border-[var(--border)]'
              }`}
            >
              {s}
            </button>
          ))}
        </div>
      )}

      {err && (
        <div className="rounded-lg border border-[#F6465D]/40 bg-[#F6465D]/15 px-3 py-2 text-xs text-[var(--red)]">
          {err}
        </div>
      )}

      {/* Teknik Göstergeler */}
      {ta ? (
        <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-2.5">
          <MetricCard
            label={`${symbol} (${interval}) SON FİYAT`}
            value={fmtPrice(ta.last_close)}
            sub={`VWAP: ${fmtPrice(ta.vwap)} (${ta.dist_vwap_pct >= 0 ? '+' : ''}${ta.dist_vwap_pct.toFixed(2)}%)`}
          />
          <MetricCard
            label="EMA RIBBON (9 / 20 / 50)"
            value={ta.ribbon}
            badgeClass={ribbonCls}
            sub={`${fmtPrice(ta.ema9)} / ${fmtPrice(ta.ema20)} / ${fmtPrice(ta.ema50)}`}
          />
          <MetricCard
            label="RSI (14)"
            value={ta.rsi14.toFixed(1)}
            valueClass={
              ta.rsi14 >= 70
                ? 'text-[var(--red)]'
                : ta.rsi14 <= 35
                  ? 'text-[var(--green)]'
                  : 'text-[var(--text)]'
            }
            sub={ta.rsi14 >= 70 ? 'Aşırı alım bölgesi' : ta.rsi14 <= 30 ? 'Aşırı satım bölgesi' : 'Nötr momentum'}
          />
          <MetricCard
            label="ADX (14) & ATR %"
            value={`${ta.adx14.toFixed(1)} ADX`}
            sub={`ATR14: %${ta.atr14_pct.toFixed(2)}`}
          />
          <MetricCard
            label="MACD HİSTOGRAM"
            value={ta.macd_hist.toFixed(6)}
            valueClass={ta.macd_hist >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}
            sub={ta.macd_hist >= 0 ? 'Pozitif ivme' : 'Negatif ivme'}
          />
          <MetricCard
            label="BOLLINGER KONUMU"
            value={`%${(ta.bb_pos * 100).toFixed(0)}`}
            sub="0% alt bant · 100% üst bant"
          />
          <MetricCard
            label="20 BAR ZİRVE MESAFESİ"
            value={`${ta.dist_high20_pct >= 0 ? '+' : ''}${ta.dist_high20_pct.toFixed(2)}%`}
            sub="Son 20 mum yüksekliğine göre"
          />
          <MetricCard
            label="HACİM Z-SKORU (20)"
            value={ta.vol_zscore_20.toFixed(2)}
            valueClass={ta.vol_zscore_20 >= 1.5 ? 'text-[var(--gold)]' : 'text-[var(--text)]'}
            sub={ta.vol_zscore_20 >= 1.5 ? 'Anormal hacim artışı' : 'Normal hacim bandı'}
          />
        </div>
      ) : (
        !loading && (
          <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 text-xs text-[var(--muted)]">
            {symbol} için yeterli mum verisi bulunamadı.
          </div>
        )
      )}

      {/* Emir Defteri Duvarları */}
      {ob && (
        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span className="font-bold text-[var(--text)]">EMİR DEFTERİ DERİNLİĞİ</span>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono tabular-nums text-[11px]">
              <span>Spread: <b className="text-[var(--gold)]">%{ob.spread_pct.toFixed(3)}</b></span>
              <span>Alış: <b className="text-[var(--green)]">{Math.round(ob.bid_total_try).toLocaleString('tr-TR')} TL</b></span>
              <span>Satış: <b className="text-[var(--red)]">{Math.round(ob.ask_total_try).toLocaleString('tr-TR')} TL</b></span>
              <span>
                Dengesizlik:{' '}
                <b className={ob.imbalance_pct >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                  {ob.imbalance_pct >= 0 ? '+' : ''}
                  {ob.imbalance_pct.toFixed(1)}%
                </b>
              </span>
            </div>
          </div>

          <div className="grid grid-cols-2 gap-2">
            <div className="min-w-0 rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-2">
              <div className="text-[10px] font-semibold text-[var(--muted)]">Micro-Price Sapması</div>
              <div
                className={`mt-0.5 font-mono tabular-nums text-sm font-bold ${
                  (ob.microprice_dev_bps ?? 0) > 0.05
                    ? 'text-[var(--green)]'
                    : (ob.microprice_dev_bps ?? 0) < -0.05
                      ? 'text-[var(--red)]'
                      : 'text-[var(--text)]'
                }`}
              >
                {(ob.microprice_dev_bps ?? 0) >= 0 ? '+' : ''}
                {(ob.microprice_dev_bps ?? 0).toFixed(2)} bps
              </div>
              <div className="text-[10px] text-[var(--muted)] truncate">Stoikov orta fiyat farkı</div>
            </div>
            <div className="min-w-0 rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-2">
              <div className="text-[10px] font-semibold text-[var(--muted)]">Book Slope</div>
              <div
                className={`mt-0.5 font-mono tabular-nums text-sm font-bold ${
                  (ob.book_slope_ratio ?? 1) >= 1.15
                    ? 'text-[var(--green)]'
                    : (ob.book_slope_ratio ?? 1) <= 0.85
                      ? 'text-[var(--red)]'
                      : 'text-[var(--text)]'
                }`}
              >
                {(ob.book_slope_ratio ?? 1).toFixed(2)}x
              </div>
              <div className="text-[10px] text-[var(--muted)] truncate">İlk 5 kademe alış / satış eğimi</div>
            </div>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 gap-3 text-xs">
            <div className="overflow-x-auto rounded border border-[var(--border)]">
              <div className="bg-[var(--subbar)] px-2.5 py-1.5 font-semibold text-[var(--green)]">
                ALIŞ DUVARLARI (BID)
              </div>
              <table className="w-full text-right font-mono">
                <thead>
                  <tr className="border-b border-[var(--border)] text-[var(--muted)] text-[11px]">
                    <th className="py-1.5 px-2.5 text-left">Fiyat</th>
                    <th className="py-1.5 px-2">Miktar</th>
                    <th className="py-1.5 px-2.5">Tutar (TRY)</th>
                  </tr>
                </thead>
                <tbody>
                  {ob.top_bids.map((w, i) => (
                    <tr key={i} className="border-b border-[var(--border)]/50 last:border-0">
                      <td className="py-1.5 px-2.5 text-left text-[var(--green)]">{fmtPrice(w.price)}</td>
                      <td className="py-1.5 px-2 text-[var(--text)]">{w.qty.toFixed(2)}</td>
                      <td className="py-1.5 px-2.5 text-[var(--text)]">
                        {Math.round(w.notional_try).toLocaleString('tr-TR')}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            <div className="overflow-x-auto rounded border border-[var(--border)]">
              <div className="bg-[var(--subbar)] px-2.5 py-1.5 font-semibold text-[var(--red)]">
                SATIŞ DUVARLARI (ASK)
              </div>
              <table className="w-full text-right font-mono">
                <thead>
                  <tr className="border-b border-[var(--border)] text-[var(--muted)] text-[11px]">
                    <th className="py-1.5 px-2.5 text-left">Fiyat</th>
                    <th className="py-1.5 px-2">Miktar</th>
                    <th className="py-1.5 px-2.5">Tutar (TRY)</th>
                  </tr>
                </thead>
                <tbody>
                  {ob.top_asks.map((w, i) => (
                    <tr key={i} className="border-b border-[var(--border)]/50 last:border-0">
                      <td className="py-1.5 px-2.5 text-left text-[var(--red)]">{fmtPrice(w.price)}</td>
                      <td className="py-1.5 px-2 text-[var(--text)]">{w.qty.toFixed(2)}</td>
                      <td className="py-1.5 px-2.5 text-[var(--text)]">
                        {Math.round(w.notional_try).toLocaleString('tr-TR')}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function MetricCard({
  label,
  value,
  sub,
  valueClass = 'text-[var(--text)]',
  badgeClass,
}: {
  label: string;
  value: string;
  sub: string;
  valueClass?: string;
  badgeClass?: string;
}) {
  return (
    <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
      <div className="text-[10px] font-semibold text-[var(--muted)]">{label}</div>
      <div className="mt-1">
        {badgeClass ? (
          <span className={`inline-block rounded px-2 py-0.5 font-mono text-sm font-bold ${badgeClass}`}>
            {value}
          </span>
        ) : (
          <div className={`font-mono text-base font-bold ${valueClass}`}>{value}</div>
        )}
      </div>
      <div className="mt-1 text-[11px] text-[var(--muted)] truncate">{sub}</div>
    </div>
  );
}
export default TechnicalView;
