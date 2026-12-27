import { useCallback, useEffect, useMemo, useState } from 'react';
import { ChevronLeft, ChevronRight, Download, RefreshCw, X } from 'lucide-react';
import { useAppStore } from '../store';
import { downloadXlsx } from '../lib/xlsxExport';
import type { ClosedOppTrade, DriftStatus, MlStatusResponse, PaperSummaryDto } from '../types';

const PAGE_SIZE = 40;
const ISTANBUL_OFFSET_MS = 3 * 3600 * 1000;
const COMMISSION_RATE = 0.001;

type PaperWithTotal = PaperSummaryDto & { closed_total?: number };

interface DateRangeDto {
  min: string | null;
  max: string | null;
}

interface PaperReportItem extends ClosedOppTrade {
  pos_id?: number;
  day?: string;
  fees_try?: number;
}

interface PaperFilteredSummary {
  count: number;
  wins: number;
  losses: number;
  net_pnl_try: number;
  fees_try: number;
  win_rate_pct: number;
}

interface PaperReportResponse {
  items: PaperReportItem[];
  total_filtered: number;
  total_all: number;
  page: number;
  page_size: number;
  timezone: string;
  date_range: DateRangeDto;
  filtered_summary: PaperFilteredSummary;
  all_summary: PaperFilteredSummary;
  fees_estimated?: boolean;
}

interface MlReportItem {
  id?: number;
  symbol: string;
  entry_price: number;
  actual_price: number | null;
  pred_15m_pct: number;
  pred_up?: number;
  pred_dn?: number;
  actual_pct: number | null;
  hit: boolean | null;
  created_at: string;
  created_at_iso?: string;
  created_at_ms?: number;
  day?: string;
  target_at_iso?: string;
}

interface MlFilteredSummary {
  total: number;
  resolved: number;
  pending: number;
  hits: number;
  misses: number;
  hit_rate_pct: number;
}

interface MlReportResponse {
  items: MlReportItem[];
  total_filtered: number;
  total_all: number;
  page: number;
  page_size: number;
  timezone: string;
  date_range: DateRangeDto;
  filtered_summary: MlFilteredSummary;
  all_summary: MlFilteredSummary;
}

interface ReportsDto {
  scans_24h: number;
  elite_scans_24h: number;
  fast_scans_24h: number;
  opp_eval_total: number;
  opp_eval_hits: number;
  opp_eval_hit_pct: number;
  opp_avg_ret_pct: number;
  ai_pred_total: number;
  ai_pred_hits: number;
  ai_pred_hit_pct: number;
  live_symbols: number;
  elite_now: number;
  fast_now: number;
}

function csvCell(value: string | number | boolean | null | undefined): string {
  const raw = value == null ? '' : String(value);
  const safe = /^[=+\-@\t\r]/.test(raw) ? `'${raw}` : raw;
  return `"${safe.replace(/"/g, '""')}"`;
}

function trFoldUpper(raw: string): string {
  return raw.replace(/İ/g, 'I').replace(/ı/g, 'I').toUpperCase();
}

function formatIstanbulDayFromEpochSec(epochSec: number): string {
  if (!Number.isFinite(epochSec) || epochSec <= 0) return '';
  return new Date(epochSec * 1000 + ISTANBUL_OFFSET_MS).toISOString().slice(0, 10);
}

function estimateRoundTripFeeTry(qtyTry: number, netPnlTry: number): number {
  if (!Number.isFinite(qtyTry) || qtyTry <= 0) return 0;
  const entryFee = qtyTry * COMMISSION_RATE;
  const netProceeds = Math.max(0, qtyTry + (Number.isFinite(netPnlTry) ? netPnlTry : 0));
  const exitFee = (netProceeds / (1 - COMMISSION_RATE)) * COMMISSION_RATE;
  return entryFee + exitFee;
}

function formatDateRange(range: DateRangeDto | null | undefined): string {
  if (!range?.min && !range?.max) return '—';
  if (range.min && range.max && range.min !== range.max) return `${range.min} → ${range.max}`;
  return range.min ?? range.max ?? '—';
}

function computeLocalDateRange(days: string[]): DateRangeDto {
  let min: string | null = null;
  let max: string | null = null;
  for (const d of days) {
    if (!d) continue;
    if (min == null || d < min) min = d;
    if (max == null || d > max) max = d;
  }
  return { min, max };
}

function downloadCsv(filename: string, content: string) {
  const blob = new Blob([content], { type: 'text/csv;charset=utf-8;' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

function buildPaperQueryString(params: {
  page?: number;
  pageSize?: number;
  day: string;
  symbol: string;
  badge: string;
  pnl: 'all' | 'win' | 'loss';
  all?: boolean;
}): string {
  const sp = new URLSearchParams();
  if (params.all) {
    sp.set('all', 'true');
  } else {
    sp.set('page', String(params.page ?? 1));
    sp.set('page_size', String(params.pageSize ?? PAGE_SIZE));
  }
  if (params.day.trim()) sp.set('day', params.day.trim());
  if (params.symbol.trim()) sp.set('symbol', params.symbol.trim());
  if (params.badge.trim()) sp.set('badge', params.badge.trim());
  if (params.pnl !== 'all') sp.set('pnl', params.pnl);
  return sp.toString();
}

function buildMlQueryString(params: {
  page?: number;
  pageSize?: number;
  day: string;
  symbol: string;
  outcome: 'all' | 'hit' | 'miss' | 'pending';
  all?: boolean;
}): string {
  const sp = new URLSearchParams();
  if (params.all) {
    sp.set('all', 'true');
  } else {
    sp.set('page', String(params.page ?? 1));
    sp.set('page_size', String(params.pageSize ?? PAGE_SIZE));
  }
  if (params.day.trim()) sp.set('day', params.day.trim());
  if (params.symbol.trim()) sp.set('symbol', params.symbol.trim());
  if (params.outcome !== 'all') sp.set('outcome', params.outcome);
  return sp.toString();
}

export function ReportsMlView({ mode = 'all' }: { mode?: 'all' | 'ml' | 'reports' }) {
  const snapshot = useAppStore((s) => s.snapshot);
  const openChart = useAppStore((s) => s.openChart);
  const [ml, setMl] = useState<MlStatusResponse | null>(null);
  const [rep, setRep] = useState<ReportsDto | null>(null);
  const [paperServer, setPaperServer] = useState<PaperReportResponse | null>(null);
  const [paperServerUnavailable, setPaperServerUnavailable] = useState(false);
  const [mlServer, setMlServer] = useState<MlReportResponse | null>(null);
  const [mlServerUnavailable, setMlServerUnavailable] = useState(false);
  const [busy, setBusy] = useState(false);
  const [exportBusy, setExportBusy] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [symbolFilter, setSymbolFilter] = useState('');
  const [dayFilter, setDayFilter] = useState('');
  const [badgeFilter, setBadgeFilter] = useState('');
  const [statusFilter, setStatusFilter] = useState<'all' | 'hit' | 'miss' | 'pending'>('all');
  const [pnlFilter, setPnlFilter] = useState<'all' | 'win' | 'loss'>('all');
  const [tradesPage, setTradesPage] = useState(1);
  const [tradesShowAll, setTradesShowAll] = useState(false);
  const [forecastsPage, setForecastsPage] = useState(1);
  const [forecastsShowAll, setForecastsShowAll] = useState(false);

  const normQuery = trFoldUpper(symbolFilter.trim());
  const normBadge = trFoldUpper(badgeFilter.trim());
  const normDay = dayFilter.trim();

  const fetchPaperReport = useCallback(async () => {
    if (mode === 'ml') return;
    try {
      const qs = buildPaperQueryString({
        page: tradesPage,
        pageSize: PAGE_SIZE,
        day: normDay,
        symbol: symbolFilter,
        badge: badgeFilter,
        pnl: pnlFilter,
        all: tradesShowAll,
      });
      const res = await fetch(`/api/reports/paper?${qs}`);
      if (res.ok) {
        setPaperServer((await res.json()) as PaperReportResponse);
        setPaperServerUnavailable(false);
        return;
      }
      if (res.status === 404 || res.status === 501 || res.status === 503) {
        setPaperServer(null);
        setPaperServerUnavailable(true);
      }
    } catch {
      setPaperServer(null);
      setPaperServerUnavailable(true);
    }
  }, [mode, tradesPage, tradesShowAll, normDay, symbolFilter, badgeFilter, pnlFilter]);

  const fetchMlReport = useCallback(async () => {
    if (mode === 'reports') return;
    try {
      const qs = buildMlQueryString({
        page: forecastsPage,
        pageSize: PAGE_SIZE,
        day: normDay,
        symbol: symbolFilter,
        outcome: statusFilter,
        all: forecastsShowAll,
      });
      const res = await fetch(`/api/reports/ml?${qs}`);
      if (res.ok) {
        setMlServer((await res.json()) as MlReportResponse);
        setMlServerUnavailable(false);
        return;
      }
      if (res.status === 404 || res.status === 501 || res.status === 503) {
        setMlServer(null);
        setMlServerUnavailable(true);
      }
    } catch {
      setMlServer(null);
      setMlServerUnavailable(true);
    }
  }, [mode, forecastsPage, forecastsShowAll, normDay, symbolFilter, statusFilter]);

  const refreshSummary = useCallback(async () => {
    setBusy(true);
    try {
      const errors: string[] = [];
      const [mRes, rRes] = await Promise.allSettled([fetch('/api/ml/status'), fetch('/api/reports')]);
      if (mRes.status === 'fulfilled') {
        if (mRes.value.ok) {
          setMl(await mRes.value.json());
        } else {
          errors.push(`ML durumu alınamadı (HTTP ${mRes.value.status})`);
        }
      } else {
        errors.push('ML servisine ulaşılamadı');
      }
      if (rRes.status === 'fulfilled') {
        if (rRes.value.ok) {
          setRep(await rRes.value.json());
        } else {
          errors.push(`Rapor verisi alınamadı (HTTP ${rRes.value.status})`);
        }
      } else {
        errors.push('Rapor servisine ulaşılamadı');
      }
      setLoadError(errors.length > 0 ? errors.join(' · ') : null);
    } catch {
      setLoadError('Rapor verileri yenilenirken bağlantı hatası oluştu.');
    } finally {
      setBusy(false);
    }
  }, []);

  const refreshAll = useCallback(async () => {
    await Promise.all([refreshSummary(), fetchPaperReport(), fetchMlReport()]);
  }, [refreshSummary, fetchPaperReport, fetchMlReport]);

  useEffect(() => {
    void refreshSummary();
    const timer = window.setInterval(() => {
      void refreshAll();
    }, 20000);
    const onRefresh = () => void refreshAll();
    window.addEventListener('desk-refresh', onRefresh);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('desk-refresh', onRefresh);
    };
  }, [refreshSummary, refreshAll]);

  useEffect(() => {
    void fetchPaperReport();
  }, [fetchPaperReport]);

  useEffect(() => {
    void fetchMlReport();
  }, [fetchMlReport]);

  useEffect(() => {
    setTradesPage(1);
    setForecastsPage(1);
  }, [normQuery, normBadge, normDay, statusFilter, pnlFilter]);

  const paper = snapshot?.paper as PaperWithTotal | undefined;
  const localTrades: PaperReportItem[] = useMemo(
    () =>
      (paper?.closed_trades ?? []).map((t) => ({
        ...t,
        day: formatIstanbulDayFromEpochSec(t.exit_ts),
        fees_try: estimateRoundTripFeeTry(t.qty_try, t.net_pnl_try),
      })),
    [paper?.closed_trades]
  );
  const closedTotal = Math.max(paper?.closed_total ?? 0, localTrades.length);
  const localForecasts: MlReportItem[] = useMemo(() => ml?.recent_forecasts ?? [], [ml?.recent_forecasts]);

  const isTradeFilterActive = Boolean(normQuery) || Boolean(normBadge) || Boolean(normDay) || pnlFilter !== 'all';
  const isForecastFilterActive = Boolean(normQuery) || Boolean(normDay) || statusFilter !== 'all';

  const localFilteredTrades = useMemo(() => {
    return localTrades.filter((t) => {
      if (normDay && (t.day ?? '') !== normDay) return false;
      if (normQuery) {
        const hit =
          trFoldUpper(t.symbol).includes(normQuery) ||
          trFoldUpper(t.exit_reason).includes(normQuery) ||
          trFoldUpper(t.entry_reason).includes(normQuery);
        if (!hit) return false;
      }
      if (normBadge) {
        const hit =
          trFoldUpper(t.entry_reason).includes(normBadge) ||
          trFoldUpper(t.exit_reason).includes(normBadge) ||
          trFoldUpper(t.size_reason).includes(normBadge);
        if (!hit) return false;
      }
      if (pnlFilter === 'win' && t.net_pnl_try <= 0) return false;
      if (pnlFilter === 'loss' && t.net_pnl_try > 0) return false;
      return true;
    });
  }, [localTrades, normDay, normQuery, normBadge, pnlFilter]);

  const localTradeStats: PaperFilteredSummary = useMemo(() => {
    let netPnlTry = 0;
    let feesTry = 0;
    let wins = 0;
    let losses = 0;
    for (const t of localFilteredTrades) {
      netPnlTry += t.net_pnl_try;
      feesTry += t.fees_try ?? estimateRoundTripFeeTry(t.qty_try, t.net_pnl_try);
      if (t.net_pnl_try > 0) wins += 1;
      else losses += 1;
    }
    const count = localFilteredTrades.length;
    return {
      count,
      wins,
      losses,
      net_pnl_try: netPnlTry,
      fees_try: feesTry,
      win_rate_pct: count > 0 ? (wins / count) * 100 : 0,
    };
  }, [localFilteredTrades]);

  const localFilteredForecasts = useMemo(() => {
    return localForecasts.filter((f) => {
      if (normDay && f.day && f.day !== normDay) return false;
      if (normDay && !f.day) return false;
      if (normQuery && !trFoldUpper(f.symbol).includes(normQuery)) return false;
      if (statusFilter === 'hit' && f.hit !== true) return false;
      if (statusFilter === 'miss' && f.hit !== false) return false;
      if (statusFilter === 'pending' && f.hit != null) return false;
      return true;
    });
  }, [localForecasts, normDay, normQuery, statusFilter]);

  const localForecastStats: MlFilteredSummary = useMemo(() => {
    let resolved = 0;
    let hits = 0;
    let misses = 0;
    let pending = 0;
    for (const f of localFilteredForecasts) {
      if (f.hit == null) {
        pending += 1;
      } else {
        resolved += 1;
        if (f.hit) hits += 1;
        else misses += 1;
      }
    }
    return {
      total: localFilteredForecasts.length,
      resolved,
      pending,
      hits,
      misses,
      hit_rate_pct: resolved > 0 ? (hits / resolved) * 100 : 0,
    };
  }, [localFilteredForecasts]);

  const usingPaperServer = Boolean(paperServer && !paperServerUnavailable);
  const tradesTotalAll = usingPaperServer ? paperServer!.total_all : closedTotal;
  const tradesTotalFiltered = usingPaperServer ? paperServer!.total_filtered : localFilteredTrades.length;
  const tradesDateRange: DateRangeDto = usingPaperServer
    ? paperServer!.date_range
    : computeLocalDateRange(localTrades.map((t) => t.day ?? ''));
  const filteredTradeStats = usingPaperServer ? paperServer!.filtered_summary : localTradeStats;
  const allPaperStats: PaperFilteredSummary = usingPaperServer
    ? paperServer!.all_summary
    : {
        count: localTrades.length,
        wins: paper?.wins ?? 0,
        losses: paper?.losses ?? 0,
        net_pnl_try: paper?.total_pnl_try ?? 0,
        fees_try: localTrades.reduce((acc, t) => acc + (t.fees_try ?? 0), 0),
        win_rate_pct: paper?.win_rate_pct ?? 0,
      };
  const tradesTotalPages = Math.max(1, Math.ceil(tradesTotalFiltered / PAGE_SIZE));
  const safeTradesPage = Math.min(usingPaperServer ? paperServer!.page : tradesPage, tradesTotalPages);
  const visibleTrades = usingPaperServer
    ? paperServer!.items
    : tradesShowAll
      ? localFilteredTrades
      : localFilteredTrades.slice((safeTradesPage - 1) * PAGE_SIZE, safeTradesPage * PAGE_SIZE);

  const usingMlServer = Boolean(mlServer && !mlServerUnavailable);
  const forecastsTotalAll = usingMlServer ? mlServer!.total_all : localForecasts.length;
  const forecastsTotalFiltered = usingMlServer ? mlServer!.total_filtered : localFilteredForecasts.length;
  const forecastsDateRange: DateRangeDto = usingMlServer
    ? mlServer!.date_range
    : computeLocalDateRange(localForecasts.map((f) => f.day ?? ''));
  const filteredForecastStats = usingMlServer ? mlServer!.filtered_summary : localForecastStats;
  const forecastsTotalPages = Math.max(1, Math.ceil(forecastsTotalFiltered / PAGE_SIZE));
  const safeForecastsPage = Math.min(usingMlServer ? mlServer!.page : forecastsPage, forecastsTotalPages);
  const visibleForecasts = usingMlServer
    ? mlServer!.items
    : forecastsShowAll
      ? localFilteredForecasts
      : localFilteredForecasts.slice((safeForecastsPage - 1) * PAGE_SIZE, safeForecastsPage * PAGE_SIZE);

  async function fetchAllReportItems<T>(url: string): Promise<T[]> {
    let res: Response;
    try {
      res = await fetch(url);
    } catch {
      throw new Error('Bağlantı hatası');
    }
    let payload: unknown = null;
    try {
      payload = await res.json();
    } catch {
      if (!res.ok) {
        throw new Error(`HTTP ${res.status}`);
      }
      throw new Error('Geçersiz sunucu yanıtı');
    }
    const errMsg =
      payload && typeof payload === 'object' && 'error' in payload && typeof (payload as { error?: unknown }).error === 'string'
        ? (payload as { error: string }).error.trim()
        : '';
    if (!res.ok) {
      throw new Error(errMsg ? `HTTP ${res.status}: ${errMsg}` : `HTTP ${res.status}`);
    }
    if (errMsg) {
      throw new Error(errMsg);
    }
    if (!payload || typeof payload !== 'object' || !Array.isArray((payload as { items?: unknown }).items)) {
      throw new Error('Geçersiz sunucu yanıtı');
    }
    return (payload as { items: T[] }).items;
  }

  function reportExportError(err: unknown) {
    const reason = err instanceof Error && err.message ? err.message : 'Bilinmeyen hata';
    setLoadError(`Tam dışa aktarım alınamadı (${reason}). Dosya oluşturulmadı.`);
  }

  async function fetchAllFilteredTradesForExport(): Promise<PaperReportItem[]> {
    if (!paperServerUnavailable) {
      const qs = buildPaperQueryString({
        day: normDay,
        symbol: symbolFilter,
        badge: badgeFilter,
        pnl: pnlFilter,
        all: true,
      });
      return fetchAllReportItems<PaperReportItem>(`/api/reports/paper?${qs}`);
    }
    return localFilteredTrades;
  }

  async function fetchAllFilteredForecastsForExport(): Promise<MlReportItem[]> {
    if (!mlServerUnavailable) {
      const qs = buildMlQueryString({
        day: normDay,
        symbol: symbolFilter,
        outcome: statusFilter,
        all: true,
      });
      return fetchAllReportItems<MlReportItem>(`/api/reports/ml?${qs}`);
    }
    return localFilteredForecasts;
  }

  async function exportPaperCsv() {
    setExportBusy(true);
    setLoadError(null);
    try {
      const rows = await fetchAllFilteredTradesForExport();
      const header = 'day,entry_wall,exit_wall,symbol,qty_try,net_pnl_try,net_pnl_pct,fees_try,entry_reason,exit_reason\n';
      const lines = rows
        .map((t) =>
          [
            csvCell(t.day ?? formatIstanbulDayFromEpochSec(t.exit_ts)),
            csvCell(t.entry_wall),
            csvCell(t.exit_wall),
            csvCell(t.symbol),
            csvCell(t.qty_try.toFixed(2)),
            csvCell(t.net_pnl_try.toFixed(2)),
            csvCell(t.net_pnl_pct.toFixed(2)),
            csvCell((t.fees_try ?? estimateRoundTripFeeTry(t.qty_try, t.net_pnl_try)).toFixed(2)),
            csvCell(t.entry_reason),
            csvCell(t.exit_reason),
          ].join(',')
        )
        .join('\n');
      downloadCsv('paper_trades_rapor.csv', header + lines);
    } catch (err) {
      reportExportError(err);
    } finally {
      setExportBusy(false);
    }
  }

  async function exportPaperXlsx() {
    setExportBusy(true);
    setLoadError(null);
    try {
      const rows = await fetchAllFilteredTradesForExport();
      downloadXlsx(
        'paper_trades_rapor.xlsx',
        'Paper İşlemleri',
        ['Gün (UTC+3)', 'Giriş', 'Çıkış', 'Sembol', 'Tutar (TL)', 'Net K/Z (TL)', 'Net K/Z (%)', 'Tah. Komisyon (TL)', 'Giriş Rozet/Neden', 'Çıkış Nedeni'],
        rows.map((t) => [
          t.day ?? formatIstanbulDayFromEpochSec(t.exit_ts),
          t.entry_wall,
          t.exit_wall,
          t.symbol,
          Number(t.qty_try.toFixed(2)),
          Number(t.net_pnl_try.toFixed(2)),
          Number(t.net_pnl_pct.toFixed(2)),
          Number((t.fees_try ?? estimateRoundTripFeeTry(t.qty_try, t.net_pnl_try)).toFixed(2)),
          t.entry_reason,
          t.exit_reason,
        ])
      );
    } catch (err) {
      reportExportError(err);
    } finally {
      setExportBusy(false);
    }
  }

  async function exportForecastsCsv() {
    setExportBusy(true);
    setLoadError(null);
    try {
      const rows = await fetchAllFilteredForecastsForExport();
      const header = 'day,created_at,symbol,entry_price,actual_price,pred_15m_pct,actual_pct,hit\n';
      const lines = rows
        .map((f) =>
          [
            csvCell(f.day ?? ''),
            csvCell(f.created_at),
            csvCell(f.symbol),
            csvCell(f.entry_price),
            csvCell(f.actual_price ?? ''),
            csvCell(f.pred_15m_pct.toFixed(3)),
            csvCell(f.actual_pct?.toFixed(3) ?? ''),
            csvCell(f.hit == null ? 'BEKLIYOR' : f.hit ? 'ISABET' : 'KACTI'),
          ].join(',')
        )
        .join('\n');
      downloadCsv('ml_15dk_tahmin_karnesi.csv', header + lines);
    } catch (err) {
      reportExportError(err);
    } finally {
      setExportBusy(false);
    }
  }

  async function exportForecastsXlsx() {
    setExportBusy(true);
    setLoadError(null);
    try {
      const rows = await fetchAllFilteredForecastsForExport();
      downloadXlsx(
        'ml_15dk_tahmin_karnesi.xlsx',
        'ML 15dk Tahminleri',
        ['Gün (UTC+3)', 'Saat', 'Sembol', 'Giriş Fiyatı', 'Gerçek Fiyat', 'Tahmin (%)', 'Gerçek (%)', 'Sonuç'],
        rows.map((f) => [
          f.day ?? '',
          f.created_at,
          f.symbol,
          f.entry_price,
          f.actual_price ?? '',
          Number(f.pred_15m_pct.toFixed(3)),
          f.actual_pct != null ? Number(f.actual_pct.toFixed(3)) : '',
          f.hit == null ? 'BEKLIYOR' : f.hit ? 'ISABET' : 'KACTI',
        ])
      );
    } catch (err) {
      reportExportError(err);
    } finally {
      setExportBusy(false);
    }
  }

  const driftStatus: DriftStatus = ml?.drift_status ?? 'OK';
  const driftBadgeCls =
    driftStatus === 'DRIFT'
      ? 'bg-[#F6465D]/15 text-[var(--red)] border border-[#F6465D]/35'
      : driftStatus === 'WARN'
        ? 'bg-[#F0B90B]/15 text-[var(--gold)] border border-[#F0B90B]/35'
        : 'bg-[#0ECB81]/15 text-[var(--green)] border border-[#0ECB81]/35';
  const brierSamples = ml?.brier_samples ?? ml?.matured_total ?? 0;

  return (
    <div className="space-y-3">
      {/* Başlık & Kontrol */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <div>
          <h2 className="text-sm font-bold text-[var(--text)]">
            {mode === 'reports'
              ? 'Paper İşlem Raporları & Kalıcı Geçmiş'
              : mode === 'ml'
                ? 'Hibrit Master ML & 15dk Tahmin Takibi'
                : 'Fırsat Başarısı, Hibrit Master ML & 24 Saat Raporu'}
          </h2>
          <p className="text-xs text-[var(--muted)]">
            Gün sınırları Istanbul (UTC+3) saatine göredir. CSV/Excel indirmeleri geçerli filtrenin tüm kayıtlarını içerir.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            onClick={() => void refreshAll()}
            disabled={busy}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 active:scale-[0.97] transition-transform duration-150 ease-out"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${busy ? 'animate-spin' : ''}`} />
            Yenile & Değerlendir
          </button>
          {mode !== 'reports' && (
            <>
              <button
                onClick={() => void exportForecastsCsv()}
                disabled={exportBusy}
                className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 disabled:opacity-50 active:scale-[0.97] transition-transform duration-150 ease-out"
              >
                <Download className="w-3.5 h-3.5 text-[var(--gold)]" />
                Tahmin CSV
              </button>
              <button
                onClick={() => void exportForecastsXlsx()}
                disabled={exportBusy}
                className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 disabled:opacity-50 active:scale-[0.97] transition-transform duration-150 ease-out"
              >
                <Download className="w-3.5 h-3.5 text-[var(--gold)]" />
                Tahmin Excel
              </button>
            </>
          )}
          {mode !== 'ml' && (
            <>
              <button
                onClick={() => void exportPaperCsv()}
                disabled={exportBusy}
                className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 disabled:opacity-50 active:scale-[0.97] transition-transform duration-150 ease-out"
              >
                <Download className="w-3.5 h-3.5 text-[var(--green)]" />
                Paper CSV
              </button>
              <button
                onClick={() => void exportPaperXlsx()}
                disabled={exportBusy}
                className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5 disabled:opacity-50 active:scale-[0.97] transition-transform duration-150 ease-out"
              >
                <Download className="w-3.5 h-3.5 text-[var(--green)]" />
                Paper Excel
              </button>
            </>
          )}
        </div>
      </div>

      {loadError && (
        <div
          role="alert"
          className="rounded-lg border border-[#F6465D]/40 bg-[#F6465D]/15 px-3 py-2 text-xs text-[var(--red)] flex items-center justify-between gap-2"
        >
          <span>{loadError}</span>
          <button type="button" onClick={() => setLoadError(null)} aria-label="Hata mesajını kapat">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* 5 Canlı Performans KPI Kartı */}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-5 gap-2.5">
        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">15DK ML CANLI İSABET</div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--green)]">
            %{(ml?.hit_rate_pct ?? 0).toFixed(1)}
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            İsabet: {ml?.matured_hits ?? 0}/{ml?.matured_total ?? 0} (bekleyen {ml?.pending_total ?? 0} hariç) · MAE: %
            {(ml?.mae_pct ?? 0).toFixed(2)}
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[10px] font-semibold text-[var(--muted)] truncate">
              KALİBRASYON & DRIFT
            </span>
            <span
              className={`shrink-0 rounded px-1.5 py-0.5 font-mono text-[10px] font-bold tracking-wide ${driftBadgeCls}`}
            >
              {driftStatus}
            </span>
          </div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--text)]">
            {ml?.brier_score != null ? `BS ${ml.brier_score.toFixed(3)}` : 'BS —'}
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            {ml?.brier_skill_score != null
              ? `BSS ${ml.brier_skill_score >= 0 ? '+' : ''}${ml.brier_skill_score.toFixed(3)} · n=${brierSamples}`
              : brierSamples > 0
                ? `Yetersiz örnek (n=${brierSamples}/10)`
                : 'Olgunlaşan tahmin bekleniyor'}
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">24S FIRSAT TARAMASI</div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--text)]">
            {(rep?.scans_24h ?? 0).toLocaleString('tr-TR')} kayıt
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            ELİT: {rep?.elite_scans_24h ?? 0} · HIZLI: {rep?.fast_scans_24h ?? 0} · Ort. 15dk:{' '}
            {(rep?.opp_avg_ret_pct ?? 0) >= 0 ? '+' : ''}
            {(rep?.opp_avg_ret_pct ?? 0).toFixed(2)}%
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">10K PAPER ÖZETİ</div>
          <div
            className={`mt-1 font-mono tabular-nums text-lg font-bold ${
              (paper?.total_pnl_try ?? 0) >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
            }`}
          >
            {(paper?.total_equity_try ?? 10000).toFixed(2)} TL
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            Başarı: %{(paper?.win_rate_pct ?? 0).toFixed(1)} · PF {(paper?.profit_factor ?? 0).toFixed(2)} ·{' '}
            {paper?.wins ?? 0}K / {paper?.losses ?? 0}Z
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">SCANNER AI KARNESİ</div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--gold)]">
            %{(rep?.ai_pred_hit_pct ?? 0).toFixed(1)}
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            Olgunlaşan AI Tahmini: {rep?.ai_pred_hits ?? 0}/{rep?.ai_pred_total ?? 0}
          </div>
        </div>
      </div>

      {/* 5 Master ML Model Kartı */}
      {ml && mode !== 'reports' && (
        <div className="grid grid-cols-2 sm:grid-cols-5 gap-2">
          <ModelCard name="Fast-Riser" metric={`AUC ${ml.meta.oos_auc_fast_riser.toFixed(4)}`} />
          <ModelCard name="Exit-Reversal" metric={`AUC ${ml.meta.oos_auc_exit_reversal.toFixed(4)}`} />
          <ModelCard name="15m Yukarı" metric={`AUC ${ml.meta.oos_auc_15m_up.toFixed(4)}`} />
          <ModelCard name="15m Düşüş" metric={`AUC ${ml.meta.oos_auc_15m_dn.toFixed(4)}`} />
          <ModelCard name="15m Getiri" metric={`RMSE ${ml.meta.oos_rmse_15m_ret.toFixed(3)}%`} />
        </div>
      )}

      {/* Filtre Çubuğu */}
      <div className="flex flex-wrap items-center gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-2 text-xs">
        <input
          type="date"
          value={dayFilter}
          onChange={(e) => setDayFilter(e.target.value)}
          aria-label="Gün filtresi (UTC+3)"
          title="Gün filtresi (UTC+3)"
          className="touch-target rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-xs text-[var(--text)] outline-none focus:border-[#F0B90B]"
        />
        <input
          type="search"
          value={symbolFilter}
          onChange={(e) => setSymbolFilter(e.target.value)}
          placeholder="Sembol veya neden ara..."
          aria-label="Rapor filtrele"
          className="touch-target w-full sm:w-48 rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-xs text-[var(--text)] outline-none focus:border-[#F0B90B]"
        />
        {mode !== 'ml' && (
          <>
            <select
              value={badgeFilter}
              onChange={(e) => setBadgeFilter(e.target.value)}
              aria-label="Rozet filtresi"
              className="touch-target rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-xs text-[var(--text)]"
            >
              <option value="">Tüm Rozetler</option>
              <option value="ELİT">ELİT</option>
              <option value="HIZLI">HIZLI</option>
              <option value="TP">TP / Kâr Al</option>
              <option value="STOP">STOP</option>
            </select>
            <select
              value={pnlFilter}
              onChange={(e) => setPnlFilter(e.target.value as 'all' | 'win' | 'loss')}
              aria-label="Kâr zarar filtresi"
              className="touch-target rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-xs text-[var(--text)]"
            >
              <option value="all">Tümü (K/Z)</option>
              <option value="win">Kârlı</option>
              <option value="loss">Zararlı</option>
            </select>
          </>
        )}
        {mode !== 'reports' && (
          <select
            value={statusFilter}
            onChange={(e) => setStatusFilter(e.target.value as 'all' | 'hit' | 'miss' | 'pending')}
            aria-label="Tahmin sonuç filtresi"
            className="touch-target rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-xs text-[var(--text)]"
          >
            <option value="all">Tümü (Sonuç)</option>
            <option value="hit">İsabet</option>
            <option value="miss">Kaçtı</option>
            <option value="pending">Bekliyor</option>
          </select>
        )}
        {(symbolFilter || dayFilter || badgeFilter || statusFilter !== 'all' || pnlFilter !== 'all') && (
          <button
            type="button"
            onClick={() => {
              setSymbolFilter('');
              setDayFilter('');
              setBadgeFilter('');
              setStatusFilter('all');
              setPnlFilter('all');
            }}
            className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs text-[var(--muted)] hover:text-[var(--text)] active:scale-[0.97] transition-transform duration-150 ease-out"
          >
            Filtreyi Temizle
          </button>
        )}
      </div>

      {/* Kapalı Paper İşlemleri Özeti (Raporlar veya Tümü modunda) */}
      {mode !== 'ml' && (
        <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-semibold text-[var(--text)]">
                KAPALI 10K PAPER İŞLEMLERİ ({isTradeFilterActive ? `${tradesTotalFiltered}/${tradesTotalAll}` : tradesTotalAll})
              </span>
              <span className="rounded border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--muted)]">
                Tarih Aralığı: {formatDateRange(tradesDateRange)} (UTC+3)
              </span>
              {!usingPaperServer && paperServerUnavailable && (
                <span className="rounded border border-[#F0B90B]/35 bg-[#F0B90B]/10 px-1.5 py-0.5 text-[10px] text-[var(--gold)]">
                  Yerel özet ({localTrades.length} kayıt)
                </span>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono tabular-nums text-[11px]">
              <span className="text-[var(--muted)]">
                Genel Portföy Toplamı:{' '}
                <strong className={allPaperStats.net_pnl_try >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                  {allPaperStats.net_pnl_try >= 0 ? '+' : ''}
                  {allPaperStats.net_pnl_try.toFixed(2)} TL
                </strong>{' '}
                ({allPaperStats.wins}K / {allPaperStats.losses}Z · Tah. Komisyon {allPaperStats.fees_try.toFixed(2)} TL)
              </span>
              {isTradeFilterActive && (
                <span className="rounded border border-[#F0B90B]/35 bg-[#F0B90B]/10 px-1.5 py-0.5 text-[var(--gold)]">
                  Filtreli Toplam: {filteredTradeStats.net_pnl_try >= 0 ? '+' : ''}
                  {filteredTradeStats.net_pnl_try.toFixed(2)} TL ({filteredTradeStats.wins}K / {filteredTradeStats.losses}Z · %
                  {filteredTradeStats.win_rate_pct.toFixed(1)} · Komisyon {filteredTradeStats.fees_try.toFixed(2)} TL)
                </span>
              )}
            </div>
          </div>
          <table className="w-full text-left border-collapse text-xs">
            <thead>
              <tr className="border-b border-[var(--border)] text-[var(--muted)]">
                <th className="py-2 px-3">Gün / Çıkış</th>
                <th className="py-2 px-2">Sembol</th>
                <th className="py-2 px-2 text-right">Tutar</th>
                <th className="py-2 px-2 text-right">Net K/Z</th>
                <th className="py-2 px-3 text-right">Neden</th>
              </tr>
            </thead>
            <tbody>
              {visibleTrades.map((t) => (
                <tr key={t.id} className="hover-row border-b border-[var(--border)]/60 last:border-0">
                  <td className="py-2 px-3 font-mono tabular-nums text-[var(--muted)]">
                    {t.day ? `${t.day} ` : ''}
                    {t.exit_wall}
                  </td>
                  <td
                    onClick={() => openChart(t.symbol)}
                    className="py-2 px-2 font-semibold text-[var(--text)] cursor-pointer"
                  >
                    {t.symbol}
                  </td>
                  <td className="py-2 px-2 text-right font-mono tabular-nums text-[var(--text)]">
                    {t.qty_try.toFixed(0)} TL
                  </td>
                  <td
                    className={`py-2 px-2 text-right font-mono tabular-nums ${
                      t.net_pnl_try >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                    }`}
                  >
                    {t.net_pnl_try >= 0 ? '+' : ''}
                    {t.net_pnl_try.toFixed(2)} TL ({t.net_pnl_pct >= 0 ? '+' : ''}
                    {t.net_pnl_pct.toFixed(2)}%)
                  </td>
                  <td className="py-2 px-3 text-right text-[var(--muted)]">{t.exit_reason}</td>
                </tr>
              ))}
              {visibleTrades.length === 0 && (
                <tr>
                  <td colSpan={5} className="py-6 text-center text-[var(--muted)]">
                    {tradesTotalAll === 0 ? 'Henüz kapanmış paper işlemi yok.' : 'Filtreyle eşleşen işlem bulunamadı.'}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
          {tradesTotalFiltered > PAGE_SIZE && (
            <PaginationBar
              total={tradesTotalFiltered}
              page={safeTradesPage}
              totalPages={tradesTotalPages}
              showAll={tradesShowAll}
              onPrev={() => setTradesPage((p) => Math.max(1, p - 1))}
              onNext={() => setTradesPage((p) => Math.min(tradesTotalPages, p + 1))}
              onToggleAll={() => {
                setTradesShowAll((prev) => !prev);
                setTradesPage(1);
              }}
            />
          )}
        </div>
      )}

      {/* Son 15dk ML Tahminleri Tablosu (ML veya Tümü modunda) */}
      {mode !== 'reports' && (
        <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-semibold text-[var(--text)]">
                SON 15 DK ML TAHMİNLERİ VE DEĞERLENDİRME SONUÇLARI (
                {isForecastFilterActive ? `${forecastsTotalFiltered}/${forecastsTotalAll}` : forecastsTotalAll})
              </span>
              <span className="rounded border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--muted)]">
                Tarih Aralığı: {formatDateRange(forecastsDateRange)} (UTC+3)
              </span>
              {!usingMlServer && mlServerUnavailable && (
                <span className="rounded border border-[#F0B90B]/35 bg-[#F0B90B]/10 px-1.5 py-0.5 text-[10px] text-[var(--gold)]">
                  Son {localForecasts.length} tahmin özeti
                </span>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono tabular-nums text-[11px]">
              <span className="text-[var(--muted)]">
                Genel Başarı (bekleyen hariç): %{(ml?.hit_rate_pct ?? 0).toFixed(1)} ({ml?.matured_hits ?? 0}/
                {ml?.matured_total ?? 0})
              </span>
              {isForecastFilterActive && (
                <span className="rounded border border-[#F0B90B]/35 bg-[#F0B90B]/10 px-1.5 py-0.5 text-[var(--gold)]">
                  Filtreli Toplam: %{filteredForecastStats.hit_rate_pct.toFixed(1)} ({filteredForecastStats.hits}/
                  {filteredForecastStats.resolved}
                  {filteredForecastStats.pending > 0 ? ` · ${filteredForecastStats.pending} bekliyor hariç` : ''})
                </span>
              )}
            </div>
          </div>
          <table className="w-full text-left border-collapse text-xs">
            <thead>
              <tr className="border-b border-[var(--border)] text-[var(--muted)]">
                <th className="py-2 px-3">Gün / Saat</th>
                <th className="py-2 px-2">Sembol</th>
                <th className="py-2 px-2 text-right">Giriş → Gerçek</th>
                <th className="py-2 px-2 text-right">Tahmin</th>
                <th className="py-2 px-2 text-right">Gerçek %</th>
                <th className="py-2 px-3 text-right">Sonuç</th>
              </tr>
            </thead>
            <tbody>
              {visibleForecasts.map((f, idx) => (
                <tr key={f.id ?? idx} className="hover-row border-b border-[var(--border)]/60 last:border-0">
                  <td className="py-2 px-3 font-mono tabular-nums text-[var(--muted)]">
                    {f.day ? `${f.day} ` : ''}
                    {f.created_at}
                  </td>
                  <td
                    onClick={() => openChart(f.symbol)}
                    className="py-2 px-2 font-semibold text-[var(--text)] cursor-pointer"
                  >
                    {f.symbol}
                  </td>
                  <td className="py-2 px-2 text-right font-mono tabular-nums text-[var(--muted)]">
                    {f.entry_price.toFixed(4)} → {f.actual_price != null ? f.actual_price.toFixed(4) : '…'}
                  </td>
                  <td
                    className={`py-2 px-2 text-right font-mono tabular-nums ${
                      f.pred_15m_pct >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                    }`}
                  >
                    {f.pred_15m_pct >= 0 ? '+' : ''}
                    {f.pred_15m_pct.toFixed(2)}%
                  </td>
                  <td
                    className={`py-2 px-2 text-right font-mono tabular-nums ${
                      f.actual_pct == null
                        ? 'text-[var(--muted)]'
                        : f.actual_pct >= 0
                          ? 'text-[var(--green)]'
                          : 'text-[var(--red)]'
                    }`}
                  >
                    {f.actual_pct == null
                      ? 'Bekliyor'
                      : `${f.actual_pct >= 0 ? '+' : ''}${f.actual_pct.toFixed(2)}%`}
                  </td>
                  <td className="py-2 px-3 text-right">
                    {f.hit == null ? (
                      <span className="text-[var(--muted)]">Bekliyor</span>
                    ) : f.hit ? (
                      <span className="rounded bg-[#0ECB81]/15 px-1.5 py-0.5 text-[var(--green)] font-semibold">
                        İSABET
                      </span>
                    ) : (
                      <span className="rounded bg-[#F6465D]/15 px-1.5 py-0.5 text-[var(--red)] font-semibold">
                        KAÇTI
                      </span>
                    )}
                  </td>
                </tr>
              ))}
              {visibleForecasts.length === 0 && (
                <tr>
                  <td colSpan={6} className="py-6 text-center text-[var(--muted)]">
                    {forecastsTotalAll === 0 ? 'Henüz 15dk ML tahmini yok.' : 'Filtreyle eşleşen tahmin bulunamadı.'}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
          {forecastsTotalFiltered > PAGE_SIZE && (
            <PaginationBar
              total={forecastsTotalFiltered}
              page={safeForecastsPage}
              totalPages={forecastsTotalPages}
              showAll={forecastsShowAll}
              onPrev={() => setForecastsPage((p) => Math.max(1, p - 1))}
              onNext={() => setForecastsPage((p) => Math.min(forecastsTotalPages, p + 1))}
              onToggleAll={() => {
                setForecastsShowAll((prev) => !prev);
                setForecastsPage(1);
              }}
            />
          )}
        </div>
      )}
    </div>
  );
}

function PaginationBar({
  total,
  page,
  totalPages,
  showAll,
  onPrev,
  onNext,
  onToggleAll,
}: {
  total: number;
  page: number;
  totalPages: number;
  showAll: boolean;
  onPrev: () => void;
  onNext: () => void;
  onToggleAll: () => void;
}) {
  const start = showAll ? 1 : (page - 1) * PAGE_SIZE + 1;
  const end = showAll ? total : Math.min(total, page * PAGE_SIZE);
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs">
      <span className="font-mono tabular-nums text-[var(--muted)]">
        Gösterilen: {start}–{end} / {total}
      </span>
      <div className="flex items-center gap-1.5">
        {!showAll && (
          <>
            <button
              type="button"
              onClick={onPrev}
              disabled={page <= 1}
              className="touch-target rounded border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-xs text-[var(--text)] disabled:opacity-40 flex items-center gap-1 active:scale-[0.97] transition-transform duration-150 ease-out"
            >
              <ChevronLeft className="w-3.5 h-3.5" />
              Önceki
            </button>
            <span className="px-1.5 font-mono tabular-nums text-[var(--muted)]">
              {page}/{totalPages}
            </span>
            <button
              type="button"
              onClick={onNext}
              disabled={page >= totalPages}
              className="touch-target rounded border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-xs text-[var(--text)] disabled:opacity-40 flex items-center gap-1 active:scale-[0.97] transition-transform duration-150 ease-out"
            >
              Sonraki
              <ChevronRight className="w-3.5 h-3.5" />
            </button>
          </>
        )}
        <button
          type="button"
          onClick={onToggleAll}
          className="touch-target rounded border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-xs font-medium text-[var(--text)] active:scale-[0.97] transition-transform duration-150 ease-out"
        >
          {showAll ? `Sayfala (${PAGE_SIZE})` : `Tümünü Göster (${total})`}
        </button>
      </div>
    </div>
  );
}

function ModelCard({ name, metric }: { name: string; metric: string }) {
  return (
    <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2.5">
      <div className="text-[10px] text-[var(--muted)]">{name}</div>
      <div className="mt-0.5 font-mono text-xs font-bold text-[var(--green)]">{metric}</div>
    </div>
  );
}
