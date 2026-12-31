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
import type { OpportunityRow } from '../types';

type FilterKind = 'best' | 'liq' | 'ml30' | 'all';

function formatPrice(p: number): string {
  if (p >= 100) return p.toFixed(2);
  if (p >= 1) return p.toFixed(4);
  return p.toFixed(6);
}

const PAGE_SIZE = 80;

export function OpportunityView() {
  const snapshot = useAppStore((s) => s.snapshot);
  const openChart = useAppStore((s) => s.openChart);
  const openTechnical = useAppStore((s) => s.openTechnical);
  const openAi = useAppStore((s) => s.openAi);
  const requestRotation = useAppStore((s) => s.requestRotation);
  const [filter, setFilter] = useState<FilterKind>('best');
  const [query, setQuery] = useState('');
  const [showAll, setShowAll] = useState(false);
  const [rotateStatus, setRotateStatus] = useState<{ ok: boolean; text: string } | null>(null);
  const buyingSym: string | null = null;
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

  function instantRotateBuy(symbol: string) {
    setRotateStatus(null);
    requestRotation(symbol);
  }

  const rows = snapshot?.rows ?? [];
  const top3 = useMemo(
    () => rows.filter((r) => r.v6_allow && r.final_score >= 30).slice(0, 3),
    [rows]
  );

  const { bestRows, usingBestFallback } = useMemo(() => {
    const strict = rows.filter(
      (r) =>
        r.v6_allow &&
        (r.tier === 'ELİT' ||
          r.tier === 'HIZLI' ||
          r.final_score >= 40 ||
          (r.short_liq_usdt ?? 0) >= 500)
    );
    if (strict.length < 5) {
      return {
        bestRows: rows.filter((r) => r.v6_allow).slice(0, 8),
        usingBestFallback: strict.length < 5 && rows.some((r) => r.v6_allow),
      };
    }
    return { bestRows: strict, usingBestFallback: false };
  }, [rows]);

  const sortedRows = useMemo(() => {
    const q = query.trim().toUpperCase();
    const base =
      filter === 'best'
        ? bestRows
        : filter === 'liq'
          ? rows.filter((r) => (r.short_liq_usdt ?? 0) >= 100)
          : filter === 'ml30'
            ? rows.filter((r) => typeof r.ml30_score === 'number' && r.v6_allow)
            : rows;
    const list = base.filter((r) => !q || r.symbol.includes(q));
    list.sort((a, b) => {
      if (filter === 'ml30') {
        return (b.ml30_score ?? -1) - (a.ml30_score ?? -1);
      }
      if (filter === 'liq') {
        const liqDiff = (b.short_liq_usdt ?? 0) - (a.short_liq_usdt ?? 0);
        if (liqDiff !== 0) return liqDiff;
        return b.final_score - a.final_score;
      }
      const allowDiff = Number(Boolean(b.v6_allow)) - Number(Boolean(a.v6_allow));
      if (allowDiff !== 0) return allowDiff;
      return b.final_score - a.final_score;
    });
    return list;
  }, [rows, bestRows, filter, query]);

  const filtered = useMemo(
    () => (showAll ? sortedRows : sortedRows.slice(0, PAGE_SIZE)),
    [sortedRows, showAll]
  );
  const hiddenCount = Math.max(0, sortedRows.length - filtered.length);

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
            {rows.length === 0
              ? 'İlk tarama turu bekleniyor... (15 saniyede bir güncellenir)'
              : 'v6 onaylı ve skor ≥ 30 koşulunu sağlayan öne çıkan fırsat bulunamadı.'}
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
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2.5 min-w-0">
        <div className="flex flex-wrap items-center gap-1.5 min-w-0">
          {(
            [
              ['best', `En İyiler (${bestRows.length})`],
              ['liq', 'Short Liq Olanlar'],
              ['ml30', '30 SN MODEL'],
              ['all', `Tümü (${snapshot?.total_symbols ?? 0})`],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              onClick={() => {
                setFilter(key);
                setShowAll(false);
              }}
              className={`touch-target rounded-md px-2.5 py-1.5 text-xs font-medium ${
                filter === key
                  ? key === 'ml30'
                    ? 'bg-[#8B5CF6] text-white font-semibold'
                    : 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                  : 'bg-[var(--subbar)] text-[var(--muted)] border border-[var(--border)]'
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="flex items-center gap-2 basis-full min-w-0 sm:flex-initial sm:w-56 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5">
          <Search className="w-3.5 h-3.5 text-[var(--muted)] shrink-0" />
          <input
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setShowAll(false);
            }}
            aria-label="Sembol ara"
            placeholder="Sembol ara (HOME, STRK...)"
            enterKeyHint="search"
            className="w-full min-w-0 bg-transparent text-sm text-[var(--text)] outline-none placeholder:text-[var(--muted)]"
          />
        </div>
      </div>

      {filter === 'ml30' && (
        <div className="rounded-lg border border-[#8B5CF6]/30 bg-[#8B5CF6]/10 px-3 py-1.5 text-[11px] text-[#A78BFA]">
          30 SN MODEL · 37 özellik (defter derinliği + kitap akışı + short likidasyon + bağlam) · sıra: 30 saniye
          içinde giriş fiyatını aşma olasılığı
        </div>
      )}

      {filter === 'best' && usingBestFallback && (
        <div className="rounded-lg border border-[#F0B90B]/30 bg-[#F0B90B]/10 px-3 py-1.5 text-[11px] text-[var(--gold)]">
          Sıkı kriterlerde 5&apos;ten az sonuç bulundu — v6 onaylı ilk 8 fırsat gösteriliyor.
        </div>
      )}

      {/* Tablo */}
      <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <table className="w-full text-left border-collapse text-xs">
          <thead className={filtered.length ? "whitespace-nowrap" : "hidden sm:table-header-group whitespace-nowrap"}>
            <tr className="border-b border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]">
              <th className="py-2.5 px-2.5 text-right font-medium w-10">#</th>
              <th className="py-2.5 px-3 font-medium">Sembol</th>
              <th className="py-2.5 px-2 text-right font-medium">Fiyat</th>
              <th className="py-2.5 px-2 text-right font-medium">1dk / 5dk</th>
              <th className="py-2.5 px-2 text-right font-medium">Skor</th>
              <th className="py-2.5 px-2 text-right font-medium">30 SN</th>
              <th className="py-2.5 px-2 text-right font-medium">ML 15dk</th>
              <th className="py-2.5 px-2 text-right font-medium">Short Liq</th>
              <th className="py-2.5 px-2 text-right font-medium">Durum</th>
              <th className="py-2.5 px-3 text-right font-medium">İşlem</th>
            </tr>
          </thead>
          <tbody>
            {filtered.length === 0 ? (
              <tr>
                <td colSpan={10} className="py-8 px-4 text-center text-xs text-[var(--muted)]">
                  {rows.length === 0
                    ? 'Tarama verisi bekleniyor...'
                    : 'Seçili filtre veya aramayla eşleşen fırsat bulunamadı.'}
                </td>
              </tr>
            ) : (
              filtered.map((r, idx) => {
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
                    tabIndex={0}
                    onClick={() => openChart(r.symbol)}
                    onKeyDown={(e) => {
                      if (e.target !== e.currentTarget) return;
                      if (e.key === 'Enter') {
                        e.preventDefault();
                        openChart(r.symbol);
                      }
                    }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      openRowMenu(r.symbol, e.clientX, e.clientY);
                    }}
                    className="hover-row cursor-pointer border-b border-[var(--border)]/60 last:border-0 transition-colors duration-150 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-[#F0B90B]"
                  >
                    <td className="py-2.5 px-2.5 text-right font-mono text-[var(--muted)]">
                      {idx + 1}
                    </td>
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
                        filter === 'ml30' ? 'font-semibold text-[#A78BFA]' : 'text-[var(--muted)]'
                      }`}
                      title="30 saniyelik model skoru (0-100)"
                    >
                      {typeof r.ml30_score === 'number' ? `${r.ml30_score.toFixed(0)}/100` : '—'}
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
                      {(r.short_liq_usdt ?? 0) >= 100
                        ? `$${Math.round(r.short_liq_usdt).toLocaleString('tr-TR')}`
                        : '—'}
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
                          className="touch-target rounded bg-[#0ECB81] px-2.5 py-1 text-[11px] font-bold text-[#0B0E11] transition-opacity duration-150 disabled:opacity-50"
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
              })
            )}
          </tbody>
        </table>
      </div>

      {sortedRows.length > PAGE_SIZE && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-2 text-xs text-[var(--muted)] min-w-0">
          <span className="min-w-0">
            {filtered.length} / {sortedRows.length} fırsat gösteriliyor
          </span>
          <button
            type="button"
            onClick={() => setShowAll((v) => !v)}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)]"
          >
            {showAll ? `İlk ${PAGE_SIZE} Satırı Göster` : `Tümünü Göster (+${hiddenCount})`}
          </button>
        </div>
      )}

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
      className={`cursor-pointer text-left rounded-lg border p-3 bg-[var(--surface)] transition-[border-color,transform] duration-150 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[#F0B90B] ${
        isElite ? 'border-[#F0B90B]/50' : 'border-[var(--border)]'
      }`}
    >
      <div className="flex flex-wrap items-center justify-between gap-1.5 min-w-0">
        <span className="text-xs font-bold text-[var(--text)] flex items-center gap-1.5 min-w-0">
          {isElite ? <Flame className="w-3.5 h-3.5 text-[var(--gold)] shrink-0" /> : <TrendingUp className="w-3.5 h-3.5 text-[var(--green)] shrink-0" />}
          <span className="truncate">#{rank} {row.symbol}</span>
        </span>
        <span
          className={`rounded px-1.5 py-0.5 text-[10px] font-semibold shrink-0 ${
            isElite ? 'bg-[#F0B90B]/15 text-[var(--gold)]' : 'bg-[#0ECB81]/15 text-[var(--green)]'
          }`}
        >
          {row.tier} · {row.final_score.toFixed(0)}/100
        </span>
      </div>
      <div className="mt-2 flex flex-wrap items-baseline justify-between gap-1.5 text-xs min-w-0">
        <span className="font-mono text-[var(--text)]">{formatPrice(row.last_price)}</span>
        <span className={row.pred_15m_pct >= 0 ? 'text-[var(--green)] font-mono' : 'text-[var(--red)] font-mono'}>
          ML15 {row.pred_15m_pct >= 0 ? '+' : ''}
          {row.pred_15m_pct.toFixed(2)}%
        </span>
      </div>
      <div className="mt-1.5 flex flex-wrap items-center justify-between gap-1.5 text-[11px] text-[var(--muted)] min-w-0">
        <span>5dk {(row.chg_5m ?? 0) >= 0 ? '+' : ''}{(row.chg_5m ?? 0).toFixed(2)}%</span>
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <span>{(row.short_liq_usdt ?? 0) >= 100 ? `Liq $${Math.round(row.short_liq_usdt)}` : row.eta_label}</span>
          <button
            type="button"
            disabled={rotationPending}
            onClick={(e) => {
              e.stopPropagation();
              onBuy();
            }}
            className="touch-target rounded bg-[#0ECB81] px-2.5 py-1 text-[11px] font-bold text-[#0B0E11] inline-flex items-center gap-0.5 transition-opacity duration-150 disabled:opacity-50"
          >
            <Zap className="w-3 h-3" />
            {busy ? '...' : 'AL'}
          </button>
        </div>
      </div>
    </div>
  );
}
