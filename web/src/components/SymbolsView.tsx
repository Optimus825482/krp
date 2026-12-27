import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  Activity,
  Ban,
  Bot,
  CandlestickChart,
  MoreHorizontal,
  RefreshCw,
  Search,
  ShieldCheck,
  X,
} from 'lucide-react';
import { useAppStore } from '../store';

type SymbolMode = 'normal' | 'exempt' | 'banned' | 'fixed';
type EditableMode = 'normal' | 'exempt' | 'banned';
type FilterMode = 'all' | EditableMode;
type SortKey =
  | 'symbol'
  | 'price'
  | 'c1'
  | 'c3'
  | 'c5'
  | 'c15'
  | 'c60'
  | 'chop'
  | 'adx'
  | 'spread'
  | 'taker'
  | 'mode';

const MODE_ORDER: Record<SymbolMode, number> = {
  exempt: 0,
  normal: 1,
  banned: 2,
  fixed: 3,
};

// Windows varsayılan HIZ / FLAG / H1 filtre eşikleri (yalnızca görünüm filtresi).
const DEFAULT_HIZ_5M_PCT = 2.0;
const DEFAULT_HIZ_15M_PCT = 2.0;
const DEFAULT_H1_3M_PCT = 0.3;
const DEFAULT_H1_5M_PCT = 6.0;
const DEFAULT_H1_15M_PCT = 0.8;
const DEFAULT_FLAG_PUMP_MIN_PCT = 7.0;
const DEFAULT_FLAG_R5_MIN_PCT = -0.5;
const DEFAULT_FLAG_R5_MAX_PCT = 2.0;
const DEFAULT_FLAG_ADX_MIN = 25.0;
const DEFAULT_FLAG_TAKER_MIN = 50.0;
const DEFAULT_SPREAD_MAX_PCT = 0.45;
const PUMP_WATCHLIST_LIMIT = 8;

function clampMargin(v: number): number {
  if (!Number.isFinite(v)) return 15;
  return Math.max(0, Math.min(80, v));
}

function relaxPumpThreshold(threshold: number, marginPct: number): number {
  return Math.max(0, threshold * (1 - clampMargin(marginPct) / 100));
}

function matchesHiz(r: SymbolRow): boolean {
  const c5 = r.changes[2];
  const c15 = r.changes[3];
  return c5 != null && c15 != null && c5 >= DEFAULT_HIZ_5M_PCT && c15 >= DEFAULT_HIZ_15M_PCT;
}

function matchesH1(r: SymbolRow): boolean {
  const c3 = r.changes[1];
  const c5 = r.changes[2];
  const c15 = r.changes[3];
  if (c3 == null || c5 == null || c15 == null) return false;
  if (c3 < DEFAULT_H1_3M_PCT || c5 < DEFAULT_H1_5M_PCT || c15 < DEFAULT_H1_15M_PCT) return false;
  if (r.plus == null || r.minus == null || r.plus <= r.minus) return false;
  if (r.spread != null && r.spread > DEFAULT_SPREAD_MAX_PCT) return false;
  return true;
}

function matchesFlag(r: SymbolRow): boolean {
  // /api/desk/symbols dd30/EMA15m/5m-yeşil verisini taşımaz; mevcut 1s/5d + ADX/taker/spread proxy'si kullanılır.
  const c60 = r.changes[4];
  const c5 = r.changes[2];
  if (c60 == null || c5 == null) return false;
  if (c60 < DEFAULT_FLAG_PUMP_MIN_PCT) return false;
  if (c5 < DEFAULT_FLAG_R5_MIN_PCT || c5 > DEFAULT_FLAG_R5_MAX_PCT) return false;
  if (r.adx == null || r.adx < DEFAULT_FLAG_ADX_MIN) return false;
  if (r.taker == null || r.taker < DEFAULT_FLAG_TAKER_MIN) return false;
  if (r.spread != null && r.spread > DEFAULT_SPREAD_MAX_PCT) return false;
  return true;
}

function matchesSignalFilter(r: SymbolRow): boolean {
  return matchesHiz(r) || matchesFlag(r) || matchesH1(r);
}

function pumpPreFilterScore(r: SymbolRow, marginPct: number): { hit: boolean; score: number } {
  const tHiz5 = relaxPumpThreshold(DEFAULT_HIZ_5M_PCT, marginPct);
  const tHiz15 = relaxPumpThreshold(DEFAULT_HIZ_15M_PCT, marginPct);
  const tH1_3 = relaxPumpThreshold(DEFAULT_H1_3M_PCT, marginPct);
  const tH1_5 = relaxPumpThreshold(DEFAULT_H1_5M_PCT, marginPct);
  const tH1_15 = relaxPumpThreshold(DEFAULT_H1_15M_PCT, marginPct);

  const c3 = r.changes[1];
  const c5 = r.changes[2];
  const c15 = r.changes[3];

  const hizHit = c5 != null && c15 != null && c5 >= tHiz5 && c15 >= tHiz15;
  const h1Hit =
    c3 != null &&
    c5 != null &&
    c15 != null &&
    c3 >= tH1_3 &&
    c5 >= tH1_5 &&
    c15 >= tH1_15;

  const ratios: number[] = [];
  if (c5 != null && tHiz5 > 0) ratios.push(c5 / tHiz5);
  if (c15 != null && tHiz15 > 0) ratios.push(c15 / tHiz15);
  if (c3 != null && tH1_3 > 0) ratios.push(c3 / tH1_3);
  if (c5 != null && tH1_5 > 0) ratios.push(c5 / tH1_5);
  if (c15 != null && tH1_15 > 0) ratios.push(c15 / tH1_15);

  const score = ratios.length > 0 ? Math.max(...ratios) : -Infinity;
  return { hit: hizHit || h1Hit, score };
}

interface SymbolRow {
  symbol: string;
  price: number;
  changes: [number | null, number | null, number | null, number | null, number | null];
  mode: SymbolMode;
  chop: number | null;
  adx: number | null;
  plus: number | null;
  minus: number | null;
  spread: number | null;
  taker: number | null;
}

interface MenuState {
  symbol: string;
  mode: SymbolMode;
  x: number;
  y: number;
}

function formatPrice(p: number): string {
  if (p >= 100) return p.toFixed(2);
  if (p >= 1) return p.toFixed(4);
  return p.toFixed(6);
}

function fmtPct(v: number | null): string {
  if (v == null || !Number.isFinite(v)) return '—';
  return `${v >= 0 ? '+' : ''}${v.toFixed(2)}%`;
}

function pctClass(v: number | null): string {
  if (v == null) return 'text-[var(--muted)]';
  return v >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]';
}

const MODE_LABEL: Record<SymbolMode, string> = {
  normal: 'Normal',
  exempt: 'Muaf',
  banned: 'Yasaklı',
  fixed: 'Sabit Yasak',
};

const MODE_BADGE: Record<SymbolMode, string> = {
  normal: 'bg-[var(--subbar)] text-[var(--muted)] border border-[var(--border)]',
  exempt: 'bg-[#0ECB81]/15 text-[var(--green)] border border-[#0ECB81]/40',
  banned: 'bg-[#F6465D]/15 text-[var(--red)] border border-[#F6465D]/40',
  fixed: 'bg-[#F0B90B]/15 text-[var(--gold)] border border-[#F0B90B]/40',
};

export function SymbolsView() {
  const openChart = useAppStore((s) => s.openChart);
  const openTechnical = useAppStore((s) => s.openTechnical);
  const openAi = useAppStore((s) => s.openAi);

  const [rows, setRows] = useState<SymbolRow[]>([]);
  const [persistent, setPersistent] = useState(false);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState<FilterMode>('all');
  const [signalFilterEnabled, setSignalFilterEnabled] = useState(false);
  const [pumpOnlyEnabled, setPumpOnlyEnabled] = useState(false);
  const [pumpMarginPct, setPumpMarginPct] = useState(15);
  const [sortKey, setSortKey] = useState<SortKey>('c5');
  const [sortAsc, setSortAsc] = useState(false);
  const [status, setStatus] = useState<{ ok: boolean; text: string } | null>(null);
  const [menu, setMenu] = useState<MenuState | null>(null);
  const [updatingSym, setUpdatingSym] = useState<string | null>(null);

  const load = useCallback(async (signal?: AbortSignal) => {
    setBusy(true);
    try {
      const res = await fetch('/api/desk/symbols', { cache: 'no-store', signal });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const data = await res.json();
      if (!signal?.aborted) {
        setRows(Array.isArray(data.rows) ? data.rows : []);
        setPersistent(Boolean(data.persistent));
      }
    } catch (e) {
      if ((e as Error).name !== 'AbortError') {
        setStatus({ ok: false, text: 'Sembol listesi alınamadı.' });
      }
    } finally {
      if (!signal?.aborted) {
        setLoading(false);
        setBusy(false);
      }
    }
  }, []);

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

  async function setSymbolMode(symbol: string, mode: EditableMode) {
    if (updatingSym) return;
    setUpdatingSym(symbol);
    setMenu(null);
    try {
      const res = await fetch('/api/desk/symbols', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ symbol, mode }),
      });
      if (!res.ok) {
        const msg =
          res.status === 403
            ? `${symbol} sabit yasaklı, değiştirilemez.`
            : res.status === 503
              ? 'Veritabanı bağlantısı olmadan kural kaydedilemedi.'
              : `${symbol} kuralı güncellenemedi (HTTP ${res.status}).`;
        setStatus({ ok: false, text: msg });
        return;
      }
      const updated = await res.json();
      setRows((prev) =>
        prev.map((r) => (r.symbol === updated.symbol ? { ...r, mode: updated.mode } : r))
      );
      setStatus({ ok: true, text: `${symbol} → ${MODE_LABEL[mode]} olarak kaydedildi.` });
    } catch {
      setStatus({ ok: false, text: `${symbol} için sunucu bağlantısı kurulamadı.` });
    } finally {
      setUpdatingSym(null);
    }
  }

  const counts = useMemo(() => {
    let normal = 0;
    let exempt = 0;
    let banned = 0;
    let fixed = 0;
    for (const r of rows) {
      if (r.mode === 'exempt') exempt += 1;
      else if (r.mode === 'banned') banned += 1;
      else if (r.mode === 'fixed') fixed += 1;
      else normal += 1;
    }
    return { total: rows.length, normal, exempt, banned, fixed };
  }, [rows]);

  const pumpInfo = useMemo(() => {
    if (!pumpOnlyEnabled) {
      return { keys: null as Set<string> | null, count: 0, isWatchlist: false };
    }
    const candidates: string[] = [];
    const scored: Array<{ symbol: string; score: number }> = [];
    for (const r of rows) {
      if (r.mode === 'banned' || r.mode === 'fixed' || r.mode === 'exempt') continue;
      const res = pumpPreFilterScore(r, pumpMarginPct);
      if (res.hit) {
        candidates.push(r.symbol);
      } else if (Number.isFinite(res.score)) {
        scored.push({ symbol: r.symbol, score: res.score });
      }
    }
    if (candidates.length > 0) {
      return { keys: new Set(candidates), count: candidates.length, isWatchlist: false };
    }
    scored.sort((a, b) => b.score - a.score);
    const watch = scored.slice(0, PUMP_WATCHLIST_LIMIT).map((s) => s.symbol);
    return { keys: new Set(watch), count: watch.length, isWatchlist: watch.length > 0 };
  }, [rows, pumpOnlyEnabled, pumpMarginPct]);

  const signalMatchCount = useMemo(() => {
    if (!signalFilterEnabled) return 0;
    return rows.filter(matchesSignalFilter).length;
  }, [rows, signalFilterEnabled]);

  const filtered = useMemo(() => {
    const q = query.trim().toUpperCase();
    const list = rows.filter((r) => {
      if (q && !r.symbol.includes(q)) return false;
      if (filter !== 'all' && r.mode !== filter) return false;
      if (signalFilterEnabled && !matchesSignalFilter(r)) return false;
      if (pumpInfo.keys && !pumpInfo.keys.has(r.symbol)) return false;
      return true;
    });
    const numVal = (r: SymbolRow): number | null => {
      switch (sortKey) {
        case 'price':
          return r.price;
        case 'c1':
          return r.changes[0];
        case 'c3':
          return r.changes[1];
        case 'c5':
          return r.changes[2];
        case 'c15':
          return r.changes[3];
        case 'c60':
          return r.changes[4];
        case 'chop':
          return r.chop;
        case 'adx':
          return r.adx;
        case 'spread':
          return r.spread;
        case 'taker':
          return r.taker;
        case 'mode':
          return MODE_ORDER[r.mode];
        default:
          return null;
      }
    };
    list.sort((a, b) => {
      if (sortKey === 'symbol') {
        return sortAsc ? a.symbol.localeCompare(b.symbol) : b.symbol.localeCompare(a.symbol);
      }
      const av = numVal(a);
      const bv = numVal(b);
      const aValid = av != null && Number.isFinite(av);
      const bValid = bv != null && Number.isFinite(bv);
      if (!aValid && !bValid) return a.symbol.localeCompare(b.symbol);
      if (!aValid) return 1;
      if (!bValid) return -1;
      const diff = sortAsc ? av - bv : bv - av;
      return diff !== 0 ? diff : a.symbol.localeCompare(b.symbol);
    });
    return list;
  }, [rows, query, filter, signalFilterEnabled, pumpInfo, sortKey, sortAsc]);

  function toggleSort(key: SortKey) {
    if (sortKey === key) setSortAsc((v) => !v);
    else {
      setSortKey(key);
      setSortAsc(key === 'symbol' || key === 'mode');
    }
  }

  function ariaSort(key: SortKey): 'ascending' | 'descending' | 'none' {
    if (sortKey !== key) return 'none';
    return sortAsc ? 'ascending' : 'descending';
  }

  function sortBtn(key: SortKey, label: string, align: 'left' | 'right' = 'right') {
    const active = sortKey === key;
    return (
      <button
        type="button"
        onClick={() => toggleSort(key)}
        className={`w-full inline-flex items-center gap-1 font-semibold cursor-pointer hover:text-[var(--text)] ${
          align === 'right' ? 'justify-end' : 'justify-start'
        } ${active ? 'text-[var(--gold)]' : ''}`}
      >
        <span>{label}</span>
        {active && <span>{sortAsc ? '↑' : '↓'}</span>}
      </button>
    );
  }

  function openRowMenu(r: SymbolRow, clientX: number, clientY: number) {
    const x = Math.min(clientX, Math.max(12, window.innerWidth - 220));
    const y = Math.min(clientY, Math.max(12, window.innerHeight - 280));
    setMenu({ symbol: r.symbol, mode: r.mode, x, y });
  }

  return (
    <div className="space-y-3">
      {status && (
        <div
          className={`rounded-lg border px-3 py-2 text-xs flex items-center justify-between gap-2 ${
            status.ok
              ? 'border-[#0ECB81]/40 bg-[#0ECB81]/15 text-[var(--green)]'
              : 'border-[#F6465D]/40 bg-[#F6465D]/15 text-[var(--red)]'
          }`}
        >
          <span role="status">{status.text}</span>
          <button type="button" onClick={() => setStatus(null)} aria-label="Kapat">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* Özet & Araç Çubuğu */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2.5">
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          {(
            [
              ['all', `Tümü (${counts.total})`],
              ['normal', `Normal (${counts.normal})`],
              ['exempt', `Muaf (${counts.exempt})`],
              ['banned', `Yasaklı (${counts.banned})`],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              type="button"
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
          {counts.fixed > 0 && (
            <span className="text-[11px] text-[var(--gold)] px-1">Sabit: {counts.fixed}</span>
          )}
        </div>

        <div className="flex items-center gap-2 flex-1 sm:flex-initial">
          <div className="flex items-center gap-2 flex-1 sm:w-52 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5">
            <Search className="w-3.5 h-3.5 text-[var(--muted)] shrink-0" />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Sembol ara..."
              enterKeyHint="search"
              className="w-full bg-transparent text-sm text-[var(--text)] outline-none placeholder:text-[var(--muted)]"
            />
          </div>
          <button
            type="button"
            onClick={() => void load()}
            disabled={busy}
            title={persistent ? 'PostgreSQL kalıcı' : 'Geçici bellek'}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${busy ? 'animate-spin' : ''}`} />
            <span className="hidden sm:inline">Yenile</span>
          </button>
        </div>

        <div className="w-full flex flex-wrap items-center gap-2 border-t border-[var(--border)]/60 pt-2 text-xs">
          <label
            title="Açıkken HIZ, FLAG ve H1 koşullarından en az birini geçen semboller listelenir. Yalnızca görünümü süzer; paper giriş kurallarını değiştirmez."
            className="touch-target inline-flex items-center gap-2 rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 cursor-pointer select-none text-[var(--text)]"
          >
            <input
              type="checkbox"
              checked={signalFilterEnabled}
              onChange={(e) => setSignalFilterEnabled(e.target.checked)}
              className="accent-[#F0B90B] w-4 h-4"
            />
            <span className="font-medium">Filtrele</span>
            <span className="text-[11px] text-[var(--muted)]">HIZ/FLAG/H1</span>
          </label>
          {signalFilterEnabled && (
            <span className="text-[11px] text-[var(--muted)]">
              {signalMatchCount}/{counts.total} eşleşti
            </span>
          )}

          <label
            title="Açıkken snapshot gerektirmeyen HIZ/H1 pump ön filtresini (Marj % altı) geçen adaylar listelenir; aday yoksa eşiklere en yakın 8 sembol izleme olarak gösterilir. Yalnızca görünümü süzer."
            className="touch-target inline-flex items-center gap-2 rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 cursor-pointer select-none text-[var(--text)]"
          >
            <input
              type="checkbox"
              checked={pumpOnlyEnabled}
              onChange={(e) => setPumpOnlyEnabled(e.target.checked)}
              className="accent-[#F0B90B] w-4 h-4"
            />
            <span className="font-medium">Pump adayları</span>
          </label>

          {pumpOnlyEnabled && (
            <div className="flex flex-wrap items-center gap-2">
              <label className="inline-flex items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-[11px] text-[var(--muted)]">
                <span>Marj %</span>
                <input
                  type="number"
                  min={0}
                  max={80}
                  step={1}
                  value={pumpMarginPct}
                  onChange={(e) => setPumpMarginPct(clampMargin(Number(e.target.value)))}
                  aria-label="Pump adayları marj yüzdesi"
                  className="touch-target w-16 bg-transparent text-right font-mono text-sm text-[var(--text)] outline-none"
                />
              </label>
              <span className="text-[11px] text-[var(--muted)]">
                {pumpInfo.isWatchlist
                  ? `aday yok · en yakın ${pumpInfo.count} izleme`
                  : `canlı ön filtre: ${pumpInfo.count} aday`}
              </span>
            </div>
          )}
        </div>
      </div>

      {/* Tablo */}
      <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <table className="w-full text-left border-collapse text-xs">
          <thead>
            <tr className="border-b border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]">
              <th aria-sort={ariaSort('symbol')} className="py-2 px-3">
                {sortBtn('symbol', 'Sembol', 'left')}
              </th>
              <th aria-sort={ariaSort('price')} className="py-2 px-2 text-right">
                {sortBtn('price', 'Fiyat')}
              </th>
              <th aria-sort={ariaSort('c1')} className="py-2 px-2 text-right">
                {sortBtn('c1', '1d')}
              </th>
              <th aria-sort={ariaSort('c3')} className="py-2 px-2 text-right hidden md:table-cell">
                {sortBtn('c3', '3d')}
              </th>
              <th aria-sort={ariaSort('c5')} className="py-2 px-2 text-right">
                {sortBtn('c5', '5d')}
              </th>
              <th aria-sort={ariaSort('c15')} className="py-2 px-2 text-right hidden sm:table-cell">
                {sortBtn('c15', '15d')}
              </th>
              <th aria-sort={ariaSort('c60')} className="py-2 px-2 text-right hidden lg:table-cell">
                {sortBtn('c60', '1s')}
              </th>
              <th aria-sort={ariaSort('chop')} className="py-2 px-2 text-right hidden md:table-cell">
                {sortBtn('chop', 'CHOP')}
              </th>
              <th aria-sort={ariaSort('adx')} className="py-2 px-2 text-right hidden lg:table-cell">
                {sortBtn('adx', 'ADX (+DI/-DI)')}
              </th>
              <th aria-sort={ariaSort('spread')} className="py-2 px-2 text-right hidden xl:table-cell">
                {sortBtn('spread', 'Spread')}
              </th>
              <th aria-sort={ariaSort('taker')} className="py-2 px-2 text-right hidden xl:table-cell">
                {sortBtn('taker', 'Taker')}
              </th>
              <th aria-sort={ariaSort('mode')} className="py-2 px-2 text-right">
                {sortBtn('mode', 'Kural')}
              </th>
              <th className="py-2 px-2 text-right font-medium">İşlem</th>
            </tr>
          </thead>
          <tbody>
            {loading ? (
              <tr>
                <td colSpan={13} className="py-8 text-center text-[var(--muted)]">
                  Sembol evreni yükleniyor...
                </td>
              </tr>
            ) : filtered.length === 0 ? (
              <tr>
                <td colSpan={13} className="py-8 text-center text-[var(--muted)]">
                  Eşleşen sembol bulunamadı.
                </td>
              </tr>
            ) : (
              filtered.map((r) => (
                <tr
                  key={r.symbol}
                  onClick={() => openChart(r.symbol)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    openRowMenu(r, e.clientX, e.clientY);
                  }}
                  className="hover-row cursor-pointer border-b border-[var(--border)]/60 last:border-0"
                >
                  <td className="py-2 px-3 font-semibold text-[var(--text)]">{r.symbol}</td>
                  <td className="py-2 px-2 text-right font-mono text-[var(--text)]">
                    {formatPrice(r.price)}
                  </td>
                  <td className={`py-2 px-2 text-right font-mono ${pctClass(r.changes[0])}`}>
                    {fmtPct(r.changes[0])}
                  </td>
                  <td className={`py-2 px-2 text-right font-mono hidden md:table-cell ${pctClass(r.changes[1])}`}>
                    {fmtPct(r.changes[1])}
                  </td>
                  <td className={`py-2 px-2 text-right font-mono ${pctClass(r.changes[2])}`}>
                    {fmtPct(r.changes[2])}
                  </td>
                  <td className={`py-2 px-2 text-right font-mono hidden sm:table-cell ${pctClass(r.changes[3])}`}>
                    {fmtPct(r.changes[3])}
                  </td>
                  <td className={`py-2 px-2 text-right font-mono hidden lg:table-cell ${pctClass(r.changes[4])}`}>
                    {fmtPct(r.changes[4])}
                  </td>
                  <td className="py-2 px-2 text-right font-mono hidden md:table-cell text-[var(--muted)]">
                    {r.chop != null ? r.chop.toFixed(1) : '—'}
                  </td>
                  <td className="py-2 px-2 text-right font-mono hidden lg:table-cell text-[var(--muted)]">
                    {r.adx != null
                      ? `${r.adx.toFixed(0)} (${r.plus?.toFixed(0) ?? '-'}/${r.minus?.toFixed(0) ?? '-'})`
                      : '—'}
                  </td>
                  <td className="py-2 px-2 text-right font-mono hidden xl:table-cell text-[var(--muted)]">
                    {r.spread != null ? `%${r.spread.toFixed(2)}` : '—'}
                  </td>
                  <td className="py-2 px-2 text-right font-mono hidden xl:table-cell text-[var(--muted)]">
                    {r.taker != null ? `%${r.taker.toFixed(0)}` : '—'}
                  </td>
                  <td className="py-2 px-2 text-right">
                    <span className={`inline-block rounded px-1.5 py-0.5 text-[10px] font-semibold ${MODE_BADGE[r.mode]}`}>
                      {MODE_LABEL[r.mode]}
                    </span>
                  </td>
                  <td className="py-1.5 px-2 text-right">
                    <button
                      type="button"
                      aria-label={`${r.symbol} işlemleri`}
                      onClick={(e) => {
                        e.stopPropagation();
                        const rect = e.currentTarget.getBoundingClientRect();
                        openRowMenu(r, rect.left, rect.bottom + 4);
                      }}
                      className="touch-target inline-flex items-center justify-center rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[var(--text)]"
                    >
                      <MoreHorizontal className="w-4 h-4" />
                    </button>
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      {/* Satır Bağlam / Mobil İşlem Menüsü */}
      {menu && (
        <div
          role="menu"
          onClick={(e) => e.stopPropagation()}
          style={{ left: menu.x, top: menu.y }}
          className="fixed z-50 w-52 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-1.5 shadow-xl text-xs"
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
          <div className="my-1 border-t border-[var(--border)]" />
          <button
            type="button"
            disabled={menu.mode === 'fixed' || updatingSym === menu.symbol}
            onClick={() => void setSymbolMode(menu.symbol, 'normal')}
            className="touch-target w-full rounded px-2.5 py-2 text-left flex items-center gap-2 hover-row text-[var(--text)] disabled:opacity-40"
          >
            Normal Yap
          </button>
          <button
            type="button"
            disabled={menu.mode === 'fixed' || updatingSym === menu.symbol}
            onClick={() => void setSymbolMode(menu.symbol, 'exempt')}
            className="touch-target w-full rounded px-2.5 py-2 text-left flex items-center gap-2 hover-row text-[var(--green)] disabled:opacity-40"
          >
            <ShieldCheck className="w-3.5 h-3.5" />
            Muaf Tut
          </button>
          <button
            type="button"
            disabled={menu.mode === 'fixed' || updatingSym === menu.symbol}
            onClick={() => void setSymbolMode(menu.symbol, 'banned')}
            className="touch-target w-full rounded px-2.5 py-2 text-left flex items-center gap-2 hover-row text-[var(--red)] disabled:opacity-40"
          >
            <Ban className="w-3.5 h-3.5" />
            Yasakla
          </button>
        </div>
      )}
    </div>
  );
}
export default SymbolsView;
