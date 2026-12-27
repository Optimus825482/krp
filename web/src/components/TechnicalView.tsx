import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Bot, CandlestickChart, RefreshCw, Search } from 'lucide-react';
import { useAppStore } from '../store';
import type { OrderbookSummaryDto } from '../types';
import {
  deriveSignalCommentary,
  fmtNumOrDash,
  fmtPriceOrDash,
  fmtSignedPctOrDash,
  fmtTryOrDash,
  isFiniteNum,
} from '../lib/technicalAnalysis';

const INTERVALS = ['1m', '5m', '15m', '1h', '4h'] as const;

interface TaSummaryDto {
  last_close?: number | null;
  rsi14?: number | null;
  ema9?: number | null;
  ema20?: number | null;
  ema50?: number | null;
  ribbon?: string | null;
  adx14?: number | null;
  atr14_pct?: number | null;
  bb_pos?: number | null;
  macd_hist?: number | null;
  vwap?: number | null;
  dist_vwap_pct?: number | null;
  dist_high20_pct?: number | null;
  vol_zscore_20?: number | null;
}

interface TaResponseDto {
  symbol: string;
  interval: string;
  ta: TaSummaryDto | null;
  orderbook: Partial<OrderbookSummaryDto> | null;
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
  const abortRef = useRef<AbortController | null>(null);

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
    async (opts?: { clearBefore?: boolean }) => {
      if (abortRef.current) abortRef.current.abort();
      const ac = new AbortController();
      abortRef.current = ac;

      if (opts?.clearBefore) setData(null);
      setLoading(true);
      setErr(null);
      try {
        const res = await fetch(
          `/api/ta?symbol=${encodeURIComponent(symbol)}&interval=${encodeURIComponent(interval)}`,
          { cache: 'no-store', signal: ac.signal }
        );
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const json: TaResponseDto = await res.json();
        if (!ac.signal.aborted) setData(json);
      } catch (e) {
        if ((e as Error).name !== 'AbortError' && !ac.signal.aborted) {
          setErr('Teknik analiz verisi alınamadı.');
        }
      } finally {
        if (!ac.signal.aborted) setLoading(false);
      }
    },
    [symbol, interval]
  );

  useEffect(() => {
    void load({ clearBefore: true });
    const timer = window.setInterval(() => {
      if (!document.hidden) void load();
    }, 15000);
    const onRefresh = () => void load();
    window.addEventListener('desk-refresh', onRefresh);
    return () => {
      if (abortRef.current) abortRef.current.abort();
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
  const commentary = useMemo(() => deriveSignalCommentary(ta, ob), [ta, ob]);

  const ribbonLabel = ta?.ribbon ? ta.ribbon.toUpperCase() : '—';
  const ribbonCls =
    ribbonLabel === 'BULL'
      ? 'bg-[#0ECB81]/15 text-[var(--green)]'
      : ribbonLabel === 'BEAR'
        ? 'bg-[#F6465D]/15 text-[var(--red)]'
        : 'bg-[var(--subbar)] text-[var(--gold)]';

  const biasCls =
    commentary?.bias === 'UP'
      ? 'bg-[#0ECB81]/15 text-[var(--green)]'
      : commentary?.bias === 'DOWN'
        ? 'bg-[#F6465D]/15 text-[var(--red)]'
        : 'bg-[var(--subbar)] text-[var(--gold)]';

  return (
    <div className="min-w-0 max-w-full overflow-x-hidden space-y-3">
      {/* Üst Kontrol Çubuğu */}
      <div className="flex flex-wrap items-center justify-between gap-2 min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <div className="flex flex-wrap items-center gap-2 min-w-0 max-w-full w-full sm:w-auto">
          <form onSubmit={submitSymbol} className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full w-full sm:w-auto">
            <div className="flex flex-1 min-w-[120px] max-w-full items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 focus-within:border-[#F0B90B]">
              <Search className="w-3.5 h-3.5 text-[var(--muted)] shrink-0" />
              <input
                value={symbolInput}
                onChange={(e) => setSymbolInput(e.target.value.toUpperCase())}
                placeholder="HOMETRY"
                enterKeyHint="search"
                className="min-w-0 w-full flex-1 bg-transparent text-sm font-semibold text-[var(--text)] outline-none"
              />
            </div>
            <button
              type="submit"
              className="touch-target shrink-0 max-w-full rounded-md bg-[#F0B90B] px-3 py-1.5 text-xs font-bold text-[#0B0E11] transition-[transform] duration-150 ease-out active:scale-[0.97]"
            >
              Getir
            </button>
          </form>

          <div className="flex flex-wrap items-center gap-1 min-w-0 max-w-full" role="group" aria-label="Zaman dilimi">
            {INTERVALS.map((iv) => (
              <button
                key={iv}
                type="button"
                aria-pressed={interval === iv}
                onClick={() => setInterval(iv)}
                className={`touch-target rounded-md px-2.5 py-1 text-xs font-mono font-semibold transition-[transform,background-color,color] duration-150 ease-out active:scale-[0.97] ${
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

        <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
          <button
            type="button"
            onClick={() => openChart(symbol)}
            className="touch-target max-w-full rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
          >
            <CandlestickChart className="w-3.5 h-3.5 text-[var(--gold)] shrink-0" />
            Grafiğe Geç
          </button>
          <button
            type="button"
            onClick={() => openAi(symbol)}
            className="touch-target max-w-full rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
          >
            <Bot className="w-3.5 h-3.5 text-[var(--gold)] shrink-0" />
            Scanner AI
          </button>
          <button
            type="button"
            onClick={() => void load()}
            disabled={loading}
            className="touch-target max-w-full rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 disabled:opacity-60 transition-[transform,background-color] duration-150 ease-out active:scale-[0.97]"
          >
            <RefreshCw className={`w-3.5 h-3.5 shrink-0 ${loading ? 'animate-spin' : ''}`} />
            Yenile
          </button>
        </div>
      </div>

      {/* Hızlı Sembol Seçimi */}
      {quickSymbols.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
          {quickSymbols.map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => {
                setSymbol(s);
                setSymbolInput(s);
              }}
              className={`touch-target rounded-md px-2.5 py-1 text-[11px] font-semibold transition-[transform,background-color,color] duration-150 ease-out active:scale-[0.97] ${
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
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[#F6465D]/40 bg-[#F6465D]/15 px-3 py-2 text-xs text-[var(--red)]">
          <span>{err}</span>
          <button
            type="button"
            onClick={() => void load()}
            className="touch-target rounded border border-[#F6465D]/50 px-2.5 py-1 text-[11px] font-semibold text-[var(--red)]"
          >
            Tekrar Dene
          </button>
        </div>
      )}

      {loading && !data && !err && (
        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-6 text-center text-xs text-[var(--muted)]">
          {symbol} ({interval}) teknik analiz verisi yükleniyor...
        </div>
      )}

      {/* Sinyal Özeti & Yorum (Windows summary_strip eşleniği) */}
      {commentary && (
        <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2 min-w-0">
            <div className="flex flex-wrap items-center gap-2 min-w-0">
              <span className="text-xs font-bold text-[var(--text)]">
                SİNYAL YORUMU ({symbol} · {interval})
              </span>
              <span className={`inline-flex items-center rounded px-2 py-0.5 font-mono text-[11px] font-bold ${biasCls}`}>
                {commentary.bias === 'UP' ? '▲' : commentary.bias === 'DOWN' ? '▼' : '–'} {commentary.label}
              </span>
            </div>
            <span className="font-mono text-[11px] text-[var(--muted)]">
              Skor: {commentary.score >= 0 ? '+' : ''}{commentary.score.toFixed(1)}
            </span>
          </div>
          <p className="text-xs text-[var(--text)] leading-relaxed">{commentary.summary}</p>
          {commentary.reasons.length > 0 && (
            <ul className="space-y-1 text-[11px] text-[var(--muted)]">
              {commentary.reasons.map((r, i) => (
                <li key={i} className="leading-snug">· {r}</li>
              ))}
            </ul>
          )}
        </div>
      )}

      {/* Teknik Göstergeler */}
      {ta ? (
        <div className="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 lg:grid-cols-4 gap-2.5 min-w-0 max-w-full">
          <MetricCard
            label={`${symbol} (${interval}) SON FİYAT`}
            value={fmtPriceOrDash(ta.last_close)}
            sub={`VWAP: ${fmtPriceOrDash(ta.vwap)} (${fmtSignedPctOrDash(ta.dist_vwap_pct)})`}
          />
          <MetricCard
            label="EMA RIBBON (9 / 20 / 50)"
            value={ribbonLabel}
            badgeClass={ribbonCls}
            sub={`${fmtPriceOrDash(ta.ema9)} / ${fmtPriceOrDash(ta.ema20)} / ${fmtPriceOrDash(ta.ema50)}`}
          />
          <MetricCard
            label="RSI (14)"
            value={fmtNumOrDash(ta.rsi14, 1)}
            valueClass={
              !isFiniteNum(ta.rsi14)
                ? 'text-[var(--muted)]'
                : ta.rsi14 >= 70
                  ? 'text-[var(--red)]'
                  : ta.rsi14 <= 35
                    ? 'text-[var(--green)]'
                    : 'text-[var(--text)]'
            }
            sub={
              !isFiniteNum(ta.rsi14)
                ? 'Veri yok'
                : ta.rsi14 >= 70
                  ? 'Aşırı alım bölgesi'
                  : ta.rsi14 <= 30
                    ? 'Aşırı satım bölgesi'
                    : 'Nötr momentum'
            }
          />
          <MetricCard
            label="ADX (14) & ATR %"
            value={isFiniteNum(ta.adx14) ? `${ta.adx14.toFixed(1)} ADX` : '—'}
            sub={`ATR14: ${isFiniteNum(ta.atr14_pct) ? `%${ta.atr14_pct.toFixed(2)}` : '—'}`}
          />
          <MetricCard
            label="MACD HİSTOGRAM"
            value={fmtNumOrDash(ta.macd_hist, 6)}
            valueClass={
              !isFiniteNum(ta.macd_hist)
                ? 'text-[var(--muted)]'
                : ta.macd_hist >= 0
                  ? 'text-[var(--green)]'
                  : 'text-[var(--red)]'
            }
            sub={
              !isFiniteNum(ta.macd_hist)
                ? 'Veri yok'
                : ta.macd_hist >= 0
                  ? 'Pozitif ivme'
                  : 'Negatif ivme'
            }
          />
          <MetricCard
            label="BOLLINGER KONUMU"
            value={isFiniteNum(ta.bb_pos) ? `%${(ta.bb_pos * 100).toFixed(0)}` : '—'}
            sub="0% alt bant · 100% üst bant"
          />
          <MetricCard
            label="20 BAR ZİRVE MESAFESİ"
            value={fmtSignedPctOrDash(ta.dist_high20_pct)}
            sub="Son 20 mum yüksekliğine göre"
          />
          <MetricCard
            label="HACİM Z-SKORU (20)"
            value={fmtNumOrDash(ta.vol_zscore_20, 2)}
            valueClass={
              !isFiniteNum(ta.vol_zscore_20)
                ? 'text-[var(--muted)]'
                : ta.vol_zscore_20 >= 1.5
                  ? 'text-[var(--gold)]'
                  : 'text-[var(--text)]'
            }
            sub={
              !isFiniteNum(ta.vol_zscore_20)
                ? 'Veri yok'
                : ta.vol_zscore_20 >= 1.5
                  ? 'Anormal hacim artışı'
                  : 'Normal hacim bandı'
            }
          />
        </div>
      ) : (
        !loading &&
        !err && (
          <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 text-xs text-[var(--muted)]">
            {symbol} ({interval}) için yeterli mum verisi bulunamadı.
          </div>
        )
      )}

      {/* Emir Defteri Duvarları */}
      {ob ? (
        <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs min-w-0">
            <span className="font-bold text-[var(--text)]">EMİR DEFTERİ DERİNLİĞİ</span>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono tabular-nums text-[11px] min-w-0">
              <span>
                Spread:{' '}
                <b className="text-[var(--gold)]">
                  {isFiniteNum(ob.spread_pct) ? `%${ob.spread_pct.toFixed(3)}` : '—'}
                </b>
              </span>
              <span>
                Alış: <b className="text-[var(--green)]">{fmtTryOrDash(ob.bid_total_try)}</b>
              </span>
              <span>
                Satış: <b className="text-[var(--red)]">{fmtTryOrDash(ob.ask_total_try)}</b>
              </span>
              <span>
                Dengesizlik:{' '}
                <b
                  className={
                    !isFiniteNum(ob.imbalance_pct)
                      ? 'text-[var(--muted)]'
                      : ob.imbalance_pct >= 0
                        ? 'text-[var(--green)]'
                        : 'text-[var(--red)]'
                  }
                >
                  {fmtSignedPctOrDash(ob.imbalance_pct, 1)}
                </b>
              </span>
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 min-w-0">
            <div className="min-w-0 rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-2">
              <div className="text-[10px] font-semibold text-[var(--muted)]">Micro-Price Sapması</div>
              <div
                className={`mt-0.5 font-mono tabular-nums text-sm font-bold ${
                  !isFiniteNum(ob.microprice_dev_bps)
                    ? 'text-[var(--muted)]'
                    : ob.microprice_dev_bps > 0.05
                      ? 'text-[var(--green)]'
                      : ob.microprice_dev_bps < -0.05
                        ? 'text-[var(--red)]'
                        : 'text-[var(--text)]'
                }`}
              >
                {isFiniteNum(ob.microprice_dev_bps)
                  ? `${ob.microprice_dev_bps >= 0 ? '+' : ''}${ob.microprice_dev_bps.toFixed(2)} bps`
                  : '—'}
              </div>
              <div className="text-[10px] text-[var(--muted)] truncate">Stoikov orta fiyat farkı</div>
            </div>
            <div className="min-w-0 rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-2">
              <div className="text-[10px] font-semibold text-[var(--muted)]">Book Slope</div>
              <div
                className={`mt-0.5 font-mono tabular-nums text-sm font-bold ${
                  !isFiniteNum(ob.book_slope_ratio)
                    ? 'text-[var(--muted)]'
                    : ob.book_slope_ratio >= 1.15
                      ? 'text-[var(--green)]'
                      : ob.book_slope_ratio <= 0.85
                        ? 'text-[var(--red)]'
                        : 'text-[var(--text)]'
                }`}
              >
                {fmtNumOrDash(ob.book_slope_ratio, 2, 'x')}
              </div>
              <div className="text-[10px] text-[var(--muted)] truncate">İlk 5 kademe alış / satış eğimi</div>
            </div>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 gap-3 text-xs min-w-0 max-w-full">
            <div className="min-w-0 max-w-full overflow-x-auto rounded border border-[var(--border)]">
              <div className="bg-[var(--subbar)] px-2.5 py-1.5 font-semibold text-[var(--green)]">
                ALIŞ DUVARLARI (BID)
              </div>
              {(ob.top_bids ?? []).length === 0 ? (
                <div className="px-2.5 py-3 text-[11px] text-[var(--muted)]">Alış duvarı verisi yok.</div>
              ) : (
                <table className="w-full text-right font-mono">
                  <thead>
                    <tr className="border-b border-[var(--border)] text-[var(--muted)] text-[11px]">
                      <th className="py-1.5 px-2.5 text-left">Fiyat</th>
                      <th className="py-1.5 px-2">Miktar</th>
                      <th className="py-1.5 px-2.5">Tutar (TRY)</th>
                    </tr>
                  </thead>
                  <tbody>
                    {(ob.top_bids ?? []).map((w, i) => (
                      <tr key={i} className="border-b border-[var(--border)]/50 last:border-0">
                        <td className="py-1.5 px-2.5 text-left text-[var(--green)]">{fmtPriceOrDash(w.price)}</td>
                        <td className="py-1.5 px-2 text-[var(--text)]">{fmtNumOrDash(w.qty, 2)}</td>
                        <td className="py-1.5 px-2.5 text-[var(--text)]">
                          {isFiniteNum(w.notional_try) ? Math.round(w.notional_try).toLocaleString('tr-TR') : '—'}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>

            <div className="min-w-0 max-w-full overflow-x-auto rounded border border-[var(--border)]">
              <div className="bg-[var(--subbar)] px-2.5 py-1.5 font-semibold text-[var(--red)]">
                SATIŞ DUVARLARI (ASK)
              </div>
              {(ob.top_asks ?? []).length === 0 ? (
                <div className="px-2.5 py-3 text-[11px] text-[var(--muted)]">Satış duvarı verisi yok.</div>
              ) : (
                <table className="w-full text-right font-mono">
                  <thead>
                    <tr className="border-b border-[var(--border)] text-[var(--muted)] text-[11px]">
                      <th className="py-1.5 px-2.5 text-left">Fiyat</th>
                      <th className="py-1.5 px-2">Miktar</th>
                      <th className="py-1.5 px-2.5">Tutar (TRY)</th>
                    </tr>
                  </thead>
                  <tbody>
                    {(ob.top_asks ?? []).map((w, i) => (
                      <tr key={i} className="border-b border-[var(--border)]/50 last:border-0">
                        <td className="py-1.5 px-2.5 text-left text-[var(--red)]">{fmtPriceOrDash(w.price)}</td>
                        <td className="py-1.5 px-2 text-[var(--text)]">{fmtNumOrDash(w.qty, 2)}</td>
                        <td className="py-1.5 px-2.5 text-[var(--text)]">
                          {isFiniteNum(w.notional_try) ? Math.round(w.notional_try).toLocaleString('tr-TR') : '—'}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          </div>
        </div>
      ) : (
        !loading &&
        !err && (
          <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 text-xs text-[var(--muted)]">
            {symbol} için emir defteri verisi bulunamadı.
          </div>
        )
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
    <div className="min-w-0 max-w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 [overflow-wrap:anywhere]">
      <div className="text-[10px] font-semibold text-[var(--muted)]">{label}</div>
      <div className="mt-1">
        {badgeClass ? (
          <span className={`inline-block max-w-full rounded px-2 py-0.5 font-mono text-sm font-bold break-words ${badgeClass}`}>
            {value}
          </span>
        ) : (
          <div className={`font-mono text-base font-bold break-words ${valueClass}`}>{value}</div>
        )}
      </div>
      <div className="mt-1 text-[11px] text-[var(--muted)] truncate">{sub}</div>
    </div>
  );
}

export default TechnicalView;
