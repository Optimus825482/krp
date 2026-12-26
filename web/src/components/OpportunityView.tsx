import { useEffect, useMemo, useState } from 'react';
import {
  Activity,
  Bot,
  CandlestickChart,
  Flame,
  MoreHorizontal,
  Search,
  TrendingUp,
  X,
  Zap,
} from 'lucide-react';
import { useAppStore } from '../store';
import { confirmRotation, sendRotation } from '../tradeRequests';
import type { OpportunityRow } from '../types';

type FilterKind = 'best' | 'liq' | 'all';

function formatPrice(p: number): string {
  if (p >= 100) return p.toFixed(2);
  if (p >= 1) return p.toFixed(4);
  return p.toFixed(6);
}

export function OpportunityView() {
  const snapshot = useAppStore((s) => s.snapshot);
  const openChart = useAppStore((s) => s.openChart);
  const openTechnical = useAppStore((s) => s.openTechnical);
  const openAi = useAppStore((s) => s.openAi);
  const [filter, setFilter] = useState<FilterKind>('best');
  const [query, setQuery] = useState('');
  const [rotateStatus, setRotateStatus] = useState<{ ok: boolean; text: string } | null>(null);
  const [buyingSym, setBuyingSym] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ symbol: string; x: number; y: number } | null>(null);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setMenu(null);
    };
    window.addEventListener('click', close);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('click', close);
      window.removeEventListener('keydown', onKey);
    };
  }, [menu]);

  function openRowMenu(symbol: string, clientX: number, clientY: number) {
    const x = Math.min(clientX, Math.max(12, window.innerWidth - 210));
    const y = Math.min(clientY, Math.max(12, window.innerHeight - 210));
    setMenu({ symbol, x, y });
  }

  async function instantRotateBuy(symbol: string) {
    if (buyingSym || !confirmRotation(symbol)) return;
    setBuyingSym(symbol);
    setRotateStatus({
      ok: true,
      text: `${symbol} rotasyonu yürütülüyor…`,
    });
    try {
      setRotateStatus(await sendRotation(symbol));
    } finally {
      setBuyingSym(null);
    }
  }

  const rows = snapshot?.rows ?? [];
  const top3 = useMemo(() => rows.slice(0, 3), [rows]);

  const filtered = useMemo(() => {
    const q = query.trim().toUpperCase();
    return rows
      .filter((r) => {
        if (q && !r.symbol.includes(q)) return false;
        if (filter === 'liq') return r.short_liq_usdt > 0;
        if (filter === 'best') return r.tier === 'ELİT' || r.tier === 'HIZLI';
        return true;
      })
      .slice(0, 80);
  }, [rows, filter, query]);

  return (
    <div className="space-y-3">
      {rotateStatus && (
        <div
          className={`rounded-lg border px-3 py-2 text-xs flex items-center justify-between gap-2 ${
            rotateStatus.ok
              ? 'border-[#0ECB81]/40 bg-[#0ECB81]/15 text-[var(--green)]'
              : 'border-[#F6465D]/40 bg-[#F6465D]/15 text-[var(--red)]'
          }`}
        >
          <span role="status" className="min-w-0 [overflow-wrap:anywhere]">{rotateStatus.text}</span>
          <button type="button" onClick={() => setRotateStatus(null)} className="shrink-0">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* Üst Özet Kartları */}
      <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
        {top3.length === 0 ? (
          <div className="sm:col-span-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 text-xs text-[var(--muted)]">
            İlk tarama turu bekleniyor... (15 saniyede bir güncellenir)
          </div>
        ) : (
          top3.map((r, i) => (
            <TopCard
              key={r.symbol}
              rank={i + 1}
              row={r}
              busy={buyingSym === r.symbol}
              rotationPending={buyingSym !== null}
              onClick={() => openChart(r.symbol)}
              onBuy={() => instantRotateBuy(r.symbol)}
            />
          ))
        )}
      </div>

      {/* Filtre & Arama */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2.5">
        <div className="flex items-center gap-1.5">
          {(
            [
              ['best', `En İyiler (${(snapshot?.elite_count ?? 0) + (snapshot?.fast_count ?? 0)})`],
              ['liq', 'Short Liq Olanlar'],
              ['all', `Tümü (${snapshot?.total_symbols ?? 0})`],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              onClick={() => setFilter(key)}
              className={`touch-target rounded-md px-2.5 py-1.5 text-xs font-medium ${
                filter === key
                  ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                  : 'bg-[var(--subbar)] text-[var(--muted)] border border-[var(--border)]'
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="flex items-center gap-2 flex-1 sm:flex-initial sm:w-56 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5">
          <Search className="w-3.5 h-3.5 text-[var(--muted)]" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Sembol ara (HOME, STRK...)"
            enterKeyHint="search"
            className="w-full bg-transparent text-sm text-[var(--text)] outline-none placeholder:text-[var(--muted)]"
          />
        </div>
      </div>

      {/* Tablo */}
      <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <table className="w-full text-left border-collapse text-xs">
          <thead>
            <tr className="border-b border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]">
              <th className="py-2.5 px-3 font-medium">Sembol</th>
              <th className="py-2.5 px-2 text-right font-medium">Fiyat</th>
              <th className="py-2.5 px-2 text-right font-medium">1dk / 5dk</th>
              <th className="py-2.5 px-2 text-right font-medium">Skor</th>
              <th className="py-2.5 px-2 text-right font-medium">ML 15dk</th>
              <th className="py-2.5 px-2 text-right font-medium">Short Liq</th>
              <th className="py-2.5 px-2 text-right font-medium">Durum</th>
              <th className="py-2.5 px-3 text-right font-medium">İşlem</th>
            </tr>
          </thead>
          <tbody>
            {filtered.map((r) => {
              const ch5 = r.chg_5m ?? 0;
              const ch1 = r.chg_1m ?? 0;
              const tierCls =
                r.tier === 'ELİT'
                  ? 'bg-[#F0B90B]/15 text-[var(--gold)]'
                  : r.tier === 'HIZLI'
                    ? 'bg-[#0ECB81]/15 text-[var(--green)]'
                    : 'bg-[var(--subbar)] text-[var(--muted)]';
              return (
                <tr
                  key={r.symbol}
                  onClick={() => openChart(r.symbol)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    openRowMenu(r.symbol, e.clientX, e.clientY);
                  }}
                  className="hover-row cursor-pointer border-b border-[var(--border)]/60 last:border-0"
                >
                  <td className="py-2.5 px-3 font-semibold text-[var(--text)]">
                    <div>{r.symbol}</div>
                    <div className="text-[10px] font-normal text-[var(--muted)]">{r.eta_label}</div>
                  </td>
                  <td className="py-2.5 px-2 text-right font-mono text-[var(--text)]">
                    {formatPrice(r.last_price)}
                  </td>
                  <td className="py-2.5 px-2 text-right font-mono">
                    <span className={ch1 >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                      {ch1 >= 0 ? '+' : ''}
                      {ch1.toFixed(2)}%
                    </span>
                    <span className="text-[var(--muted)]"> / </span>
                    <span className={ch5 >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                      {ch5 >= 0 ? '+' : ''}
                      {ch5.toFixed(2)}%
                    </span>
                  </td>
                  <td className="py-2.5 px-2 text-right font-mono font-semibold text-[var(--gold)]">
                    {r.final_score.toFixed(0)}
                  </td>
                  <td
                    className={`py-2.5 px-2 text-right font-mono ${
                      r.pred_15m_pct >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                    }`}
                  >
                    {r.pred_15m_pct >= 0 ? '+' : ''}
                    {r.pred_15m_pct.toFixed(2)}%
                  </td>
                  <td className="py-2.5 px-2 text-right font-mono text-[var(--gold)]">
                    {r.short_liq_usdt > 0 ? `$${Math.round(r.short_liq_usdt).toLocaleString('tr-TR')}` : '—'}
                  </td>
                  <td className="py-2.5 px-2 text-right">
                    <span className={`inline-block rounded px-2 py-0.5 text-[11px] font-semibold ${tierCls}`}>
                      {r.tier}
                    </span>
                  </td>
                  <td className="py-2 px-3 text-right">
                    <div className="inline-flex items-center justify-end gap-1">
                      <button
                        type="button"
                        disabled={buyingSym !== null}
                        onClick={(e) => {
                          e.stopPropagation();
                          instantRotateBuy(r.symbol);
                        }}
                        className="touch-target rounded bg-[#0ECB81] px-2.5 py-1 text-[11px] font-bold text-[#0B0E11] hover:opacity-90 disabled:opacity-50"
                      >
                        {buyingSym === r.symbol ? '...' : 'AL'}
                      </button>
                      <button
                        type="button"
                        aria-label={`${r.symbol} işlemleri`}
                        onClick={(e) => {
                          e.stopPropagation();
                          const rect = e.currentTarget.getBoundingClientRect();
                          openRowMenu(r.symbol, rect.left, rect.bottom + 4);
                        }}
                        className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] px-1.5 py-1 text-[var(--text)]"
                      >
                        <MoreHorizontal className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>

      {menu && (
        <div
          role="menu"
          onClick={(e) => e.stopPropagation()}
          style={{ left: menu.x, top: menu.y }}
          className="fixed z-50 w-48 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-1.5 shadow-xl text-xs"
        >
          <div className="px-2 py-1 text-[11px] font-bold text-[var(--gold)] border-b border-[var(--border)] mb-1">
            {menu.symbol}
          </div>
          <button
            type="button"
            onClick={() => {
              openChart(menu.symbol);
              setMenu(null);
            }}
            className="touch-target w-full rounded px-2.5 py-2 text-left flex items-center gap-2 hover-row text-[var(--text)]"
          >
            <CandlestickChart className="w-3.5 h-3.5 text-[var(--gold)]" />
            Grafik Aç
          </button>
          <button
            type="button"
            onClick={() => {
              openTechnical(menu.symbol);
              setMenu(null);
            }}
            className="touch-target w-full rounded px-2.5 py-2 text-left flex items-center gap-2 hover-row text-[var(--text)]"
          >
            <Activity className="w-3.5 h-3.5 text-[var(--green)]" />
            Teknik Analiz
          </button>
          <button
            type="button"
            onClick={() => {
              openAi(menu.symbol);
              setMenu(null);
            }}
            className="touch-target w-full rounded px-2.5 py-2 text-left flex items-center gap-2 hover-row text-[var(--text)]"
          >
            <Bot className="w-3.5 h-3.5 text-[var(--gold)]" />
            Scanner AI
          </button>
          <button
            type="button"
            disabled={buyingSym !== null}
            onClick={() => {
              const sym = menu.symbol;
              setMenu(null);
              void instantRotateBuy(sym);
            }}
            className="touch-target w-full rounded px-2.5 py-2 text-left flex items-center gap-2 hover-row text-[var(--green)] font-semibold disabled:opacity-40"
          >
            <Zap className="w-3.5 h-3.5" />
            Hızlı Al (Rotasyon)
          </button>
        </div>
      )}
    </div>
  );
}

function TopCard({
  rank,
  row,
  busy,
  rotationPending,
  onClick,
  onBuy,
}: {
  rank: number;
  row: OpportunityRow;
  busy: boolean;
  rotationPending: boolean;
  onClick: () => void;
  onBuy: () => void;
}) {
  const isElite = row.tier === 'ELİT';
  return (
    <div
      onClick={onClick}
      role="button"
      tabIndex={0}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return;
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          onClick();
        }
      }}
      className={`cursor-pointer text-left rounded-lg border p-3 bg-[var(--surface)] ${
        isElite ? 'border-[#F0B90B]/50' : 'border-[var(--border)]'
      }`}
    >
      <div className="flex items-center justify-between">
        <span className="text-xs font-bold text-[var(--text)] flex items-center gap-1.5">
          {isElite ? <Flame className="w-3.5 h-3.5 text-[var(--gold)]" /> : <TrendingUp className="w-3.5 h-3.5 text-[var(--green)]" />}
          #{rank} {row.symbol}
        </span>
        <span
          className={`rounded px-1.5 py-0.5 text-[10px] font-semibold ${
            isElite ? 'bg-[#F0B90B]/15 text-[var(--gold)]' : 'bg-[#0ECB81]/15 text-[var(--green)]'
          }`}
        >
          {row.tier} · {row.final_score.toFixed(0)}/100
        </span>
      </div>
      <div className="mt-2 flex items-baseline justify-between text-xs">
        <span className="font-mono text-[var(--text)]">{formatPrice(row.last_price)}</span>
        <span className={row.pred_15m_pct >= 0 ? 'text-[var(--green)] font-mono' : 'text-[var(--red)] font-mono'}>
          ML15 {row.pred_15m_pct >= 0 ? '+' : ''}
          {row.pred_15m_pct.toFixed(2)}%
        </span>
      </div>
      <div className="mt-1.5 flex items-center justify-between text-[11px] text-[var(--muted)]">
        <span>5dk {(row.chg_5m ?? 0) >= 0 ? '+' : ''}{(row.chg_5m ?? 0).toFixed(2)}%</span>
        <div className="flex items-center gap-2">
          <span>{row.short_liq_usdt > 0 ? `Liq $${Math.round(row.short_liq_usdt)}` : row.eta_label}</span>
          <button
            type="button"
            disabled={rotationPending}
            onClick={(e) => {
              e.stopPropagation();
              onBuy();
            }}
            className="touch-target rounded bg-[#0ECB81] px-2.5 py-1 text-[11px] font-bold text-[#0B0E11] inline-flex items-center gap-0.5 hover:opacity-90 disabled:opacity-50"
          >
            <Zap className="w-3 h-3" />
            {busy ? '...' : 'AL'}
          </button>
        </div>
      </div>
    </div>
  );
}
