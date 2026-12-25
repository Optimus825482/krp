import { useMemo, useState } from 'react';
import { Flame, Search, TrendingUp } from 'lucide-react';
import { useAppStore } from '../store';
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
  const [filter, setFilter] = useState<FilterKind>('best');
  const [query, setQuery] = useState('');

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
      {/* Üst Özet Kartları */}
      <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
        {top3.length === 0 ? (
          <div className="sm:col-span-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 text-xs text-[var(--muted)]">
            İlk tarama turu bekleniyor... (15 saniyede bir güncellenir)
          </div>
        ) : (
          top3.map((r, i) => <TopCard key={r.symbol} rank={i + 1} row={r} onClick={() => openChart(r.symbol)} />)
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
              <th className="py-2.5 px-3 text-right font-medium">Durum</th>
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
                  <td className="py-2.5 px-3 text-right">
                    <span className={`inline-block rounded px-2 py-0.5 text-[11px] font-semibold ${tierCls}`}>
                      {r.tier}
                    </span>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function TopCard({ rank, row, onClick }: { rank: number; row: OpportunityRow; onClick: () => void }) {
  const isElite = row.tier === 'ELİT';
  return (
    <button
      onClick={onClick}
      className={`text-left rounded-lg border p-3 bg-[var(--surface)] ${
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
      <div className="mt-1 flex items-center justify-between text-[11px] text-[var(--muted)]">
        <span>5dk {(row.chg_5m ?? 0) >= 0 ? '+' : ''}{(row.chg_5m ?? 0).toFixed(2)}%</span>
        <span>{row.short_liq_usdt > 0 ? `Liq $${Math.round(row.short_liq_usdt)}` : row.eta_label}</span>
      </div>
    </button>
  );
}
