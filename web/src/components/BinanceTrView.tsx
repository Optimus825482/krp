import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { Bot, Plus, Power, RefreshCw, Search, ShieldAlert, SlidersHorizontal, X, Zap } from 'lucide-react';
import { useAppStore } from '../store';
import { confirmRotation, postTrAction, sendRotation, sendTrade } from '../tradeRequests';
import type { EntryGateConfig } from '../types';
import { ChartView } from './ChartView';
import { EntryGateSettings } from './EntryGateSettings';
import { ScannerAiView } from './ScannerAiView';

interface TrAssetBalanceDto {
  asset: string;
  free: number;
  locked: number;
  try_value: number;
  live_price: number;
  avg_cost?: number | null;
  pnl_try?: number | null;
  pnl_pct?: number | null;
}

interface TrOpenOrderDto {
  order_id: string;
  symbol: string;
  side: string;
  price: number;
  orig_qty: number;
  executed_qty: number;
}

interface TrAutoState {
  enabled: boolean;
  alloc_pct: number;
  configured: boolean;
  last_scan_msg: string | null;
  last_opened: string[];
  entry_cfg?: EntryGateConfig;
}

interface TrAccountDto {
  configured: boolean;
  free_try: number;
  total_try_estimate: number;
  total_pnl_try: number;
  total_pnl_pct: number | null;
  updated_at_wall: string;
  balances: TrAssetBalanceDto[];
  open_orders: TrOpenOrderDto[];
  error: string | null;
}

interface TrTradeRecord {
  order_id: string;
  symbol: string;
  side: string;
  price: number;
  executed_qty: number;
  quote_qty: number;
  status: string;
  time_wall: string;
}

interface SmartStopDto {
  symbol: string;
  entry_price: number;
  qty: number;
  be_armed: boolean;
  trail_armed: boolean;
  be_active: boolean;
  trail_active: boolean;
  be_trigger_pct: number;
  trail_trigger_pct: number;
  trail_dist_pct: number;
  peak_price: number;
  stop_price: number;
  price_stale?: boolean;
  price_age_ms?: number | null;
  needs_rearm?: boolean;
  exit_reason?: string | null;
  sale_client_id?: string | null;
}

interface SmartStopLogDto {
  id: number;
  created_at: string;
  symbol: string;
  event: string;
  detail: string;
}

type OrderMode = 'market_buy' | 'limit_buy' | 'limit_sell' | 'stop_limit' | 'oco';
type TradeHistory =
  | { symbol: string; status: 'loading' | 'error' }
  | { symbol: string; status: 'ready'; trades: TrTradeRecord[] };

function fmtPx(px: number): string {
  if (!(px > 0)) return '—';
  if (px < 0.1) return px.toFixed(6);
  if (px < 1) return px.toFixed(5);
  if (px < 100) return px.toFixed(4);
  return px.toFixed(2);
}

function fmtQty(q: number): string {
  if (q === 0) return '0';
  if (q >= 100) return q.toFixed(2);
  if (q >= 1) return q.toFixed(4);
  return q.toFixed(6);
}

function stopWarnings(stop: SmartStopDto): string[] {
  const warnings: string[] = [];
  if (stop.exit_reason || stop.sale_client_id) warnings.push('Stop çıkışı bekleniyor.');
  if (stop.needs_rearm) warnings.push('Akıllı stopu yeniden kurun.');
  if (stop.price_stale) {
    warnings.push(stop.price_age_ms == null
      ? 'Güncel stop fiyatı alınamadı.'
      : `Stop fiyatı güncel değil (son veri ${Math.floor(stop.price_age_ms / 1000).toLocaleString('tr-TR')} sn önce).`);
  }
  return warnings;
}

export function BinanceTrView() {
  const snapshot = useAppStore((s) => s.snapshot);
  const livePrices = useAppStore((s) => s.livePrices);
  const selectedSymbol = useAppStore((s) => s.selectedSymbol);
  const openChart = useAppStore((s) => s.openChart);

  const [tr, setTr] = useState<TrAccountDto | null>(null);
  const [autoState, setAutoState] = useState<TrAutoState | null>(null);
  const [autoBusy, setAutoBusy] = useState(false);
  const [autoScanning, setAutoScanning] = useState(false);
  const [showAutoCfg, setShowAutoCfg] = useState(false);
  const [allocInput, setAllocInput] = useState('25');
  const [subTab, setSubTab] = useState<'positions' | 'orders' | 'history' | 'smart_stop'>('positions');
  const [hideSmall, setHideSmall] = useState(true);
  const [showOrderPanel, setShowOrderPanel] = useState(false);
  const [splitSymbol, setSplitSymbol] = useState<string | null>(null);
  const [assistantOpen, setAssistantOpen] = useState(false);

  const [orderMode, setOrderMode] = useState<OrderMode>('market_buy');
  const [orderSymbol, setOrderSymbol] = useState<string | null>(selectedSymbol || 'BTCTRY');
  const [symQuery, setSymQuery] = useState(selectedSymbol || 'BTCTRY');
  const [symFocused, setSymFocused] = useState(false);
  const searchWrapRef = useRef<HTMLDivElement | null>(null);

  const [buyTry, setBuyTry] = useState('250');
  const [qtyInput, setQtyInput] = useState('');
  const [priceInput, setPriceInput] = useState('');
  const [stopInput, setStopInput] = useState('');
  const [tpInput, setTpInput] = useState('');

  const [beTriggerPct, setBeTriggerPct] = useState('1.0');
  const [trailTriggerPct, setTrailTriggerPct] = useState('2.5');
  const [trailDistPct, setTrailDistPct] = useState('1.0');

  const [history, setHistory] = useState<TradeHistory | null>(null);
  const [historyRefresh, setHistoryRefresh] = useState(0);
  const [stops, setStops] = useState<SmartStopDto[]>([]);
  const [stopLogs, setStopLogs] = useState<SmartStopLogDto[]>([]);
  const [allSymbols, setAllSymbols] = useState<string[]>([]);
  const [msg, setMsg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const submittingRef = useRef(false);
  const stopListRequest = useRef(0);
  const [stopPending, setStopPending] = useState(false);
  const stopPendingRef = useRef(false);

  const rowMap = useMemo(() => {
    const m = new Map<string, { price: number; chg5m: number; ml15: number; rev: number }>();
    for (const r of snapshot?.rows ?? []) {
      m.set(r.symbol.toUpperCase(), {
        price: r.last_price,
        chg5m: r.chg_5m ?? 0,
        ml15: r.pred_15m_pct,
        rev: r.pred_15m_rev,
      });
    }
    return m;
  }, [snapshot]);

  const stopMap = useMemo(() => {
    const m = new Map<string, SmartStopDto>();
    for (const s of stops) {
      m.set(s.symbol.toUpperCase(), s);
    }
    return m;
  }, [stops]);

  const mergedSymbols = useMemo(() => {
    const set = new Set<string>(allSymbols);
    for (const r of snapshot?.rows ?? []) set.add(r.symbol);
    for (const b of tr?.balances ?? []) {
      if (b.asset !== 'TRY') set.add(`${b.asset}TRY`);
    }
    if (orderSymbol) set.add(orderSymbol);
    return Array.from(set).sort();
  }, [allSymbols, snapshot, tr, orderSymbol]);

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

  async function refreshAccount(manual = false) {
    if (manual) setBusy(true);
    try {
      await Promise.allSettled([
        fetch('/api/tr/account').then(async (response) => {
          if (response.ok) setTr(await response.json());
        }),
        refreshSmartStops(),
      ]);
    } finally {
      if (manual) setBusy(false);
    }
  }

  async function refreshSmartStops(): Promise<SmartStopDto[]> {
    const request = ++stopListRequest.current;
    const response = await fetch('/api/tr/smart-stops');
    if (!response.ok) throw new Error('Akıllı stop listesi alınamadı.');
    const data: { stops: SmartStopDto[]; logs: SmartStopLogDto[] } = await response.json();
    if (!Array.isArray(data?.stops) || !Array.isArray(data?.logs)) {
      throw new Error('Akıllı stop listesi alınamadı.');
    }
    if (request === stopListRequest.current) {
      setStops(data.stops);
      setStopLogs(data.logs);
    }
    return data.stops;
  }

  useEffect(() => {
    refreshAccount(true);
    fetch('/api/symbols')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => {
        if (d && Array.isArray(d.symbols)) setAllSymbols(d.symbols);
      })
      .catch(() => {});
    fetch('/api/tr/auto')
      .then((r) => (r.ok ? r.json() : null))
      .then((d: TrAutoState | null) => {
        if (d) {
          setAutoState(d);
          setAllocInput(String(Math.round(d.alloc_pct ?? 25)));
        }
      })
      .catch(() => {});
    const t = window.setInterval(() => refreshAccount(false), 5000);
    return () => window.clearInterval(t);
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

  useEffect(() => {
    if (subTab !== 'history' || !orderSymbol) {
      setHistory(null);
      return;
    }
    const abort = new AbortController();
    const symbol = orderSymbol;
    setHistory({ symbol, status: 'loading' });

    async function refreshHistory() {
      try {
        const response = await fetch(`/api/tr/trades?symbol=${encodeURIComponent(symbol)}`, { signal: abort.signal });
        if (!response.ok) throw new Error('İşlem geçmişi alınamadı.');
        const data: { ok?: boolean; trades: TrTradeRecord[] } = await response.json();
        if (data?.ok === false || !Array.isArray(data?.trades)) {
          throw new Error('İşlem geçmişi alınamadı.');
        }
        if (!abort.signal.aborted) setHistory({ symbol, status: 'ready', trades: data.trades });
      } catch {
        if (!abort.signal.aborted) setHistory({ symbol, status: 'error' });
      }
    }

    void refreshHistory();
    return () => abort.abort();
  }, [subTab, orderSymbol, historyRefresh]);

  const currentHistory = history?.symbol === orderSymbol ? history : null;
  const trades = currentHistory?.status === 'ready' ? currentHistory.trades : [];

  function changeSymbolQuery(query: string) {
    setSymQuery(query.toUpperCase());
    setSymFocused(true);
    setOrderSymbol(null);
    setHistory(null);
    setBuyTry('');
    setQtyInput('');
    setPriceInput('');
    setStopInput('');
    setTpInput('');
  }

  function fillFromLive(sym: string, modeOverride?: OrderMode) {
    if (submittingRef.current) return;
    const up = sym.toUpperCase();
    setOrderSymbol(up);
    setSymQuery(up);
    if (modeOverride) setOrderMode(modeOverride);
    const base = up.replace(/TRY$/i, '');
    const bal = tr?.balances.find((b) => b.asset.toUpperCase() === base);
    const live = (bal?.live_price && bal.live_price > 0 ? bal.live_price : 0) || rowMap.get(up)?.price || 0;
    const digits = live >= 1 ? 4 : 6;
    setQtyInput(bal && bal.free > 0 ? bal.free.toString() : '');
    setPriceInput(live > 0 ? live.toFixed(digits) : '');
    setStopInput(live > 0 ? (live * 0.985).toFixed(digits) : '');
    setTpInput(live > 0 ? (live * 1.03).toFixed(digits) : '');
  }

  async function runFormAction(action: () => Promise<{ text: string }>, progress: string) {
    if (submittingRef.current) return;
    submittingRef.current = true;
    setSubmitting(true);
    setSymFocused(false);
    setMsg(progress);
    try {
      const result = await action();
      setMsg(result.text);
      void refreshAccount(true);
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  }

  async function submitOrder(e: FormEvent) {
    e.preventDefault();
    if (!orderSymbol || submittingRef.current) return;
    let url: Parameters<typeof sendTrade>[0];
    let values: Record<string, number>;
    const qty = Number(qtyInput) || 0;
    const price = Number(priceInput) || 0;
    const stopPx = Number(stopInput) || 0;
    const tpPx = Number(tpInput) || 0;

    switch (orderMode) {
      case 'market_buy':
        url = '/api/tr/buy';
        values = { try_amount: Number(buyTry) };
        break;
      case 'limit_buy':
      case 'limit_sell':
        url = orderMode === 'limit_buy' ? '/api/tr/limit-buy' : '/api/tr/limit-sell';
        values = { quantity: qty, price };
        break;
      case 'stop_limit':
        url = '/api/tr/stop-limit-sell';
        values = { quantity: qty, stop_price: stopPx, limit_price: price };
        break;
      case 'oco':
        url = '/api/tr/oco-sell';
        values = {
          quantity: qty,
          tp_price: tpPx,
          sl_stop_price: stopPx,
          sl_limit_price: priceInput === '' ? stopPx * 0.995 : price,
        };
        break;
    }

    if (!Object.values(values).every((value) => Number.isFinite(value) && value > 0)) {
      setMsg('Emir için gerekli tutar, miktar ve fiyatları sıfırdan büyük girin.');
      return;
    }
    await runFormAction(
      () => sendTrade(url, { symbol: orderSymbol, ...values }, `${orderSymbol} emri borsaya iletildi.`),
      `${orderSymbol} emri gönderiliyor…`,
    );
  }

  async function rotateBuy() {
    if (!orderSymbol || submittingRef.current || !confirmRotation(orderSymbol)) return;
    await runFormAction(() => sendRotation(orderSymbol), `${orderSymbol} rotasyonu yürütülüyor…`);
  }

  async function marketSell(asset: string, qty: number) {
    await runFormAction(async () => {
      try {
        const { response, result } = await postTrAction('/api/tr/sell', { symbol: asset, quantity: qty });
        if (!response.ok || result?.ok !== true) {
          return { text: result?.error ?? `${asset} piyasa satışı doğrulanamadı.` };
        }
        return {
          text: result.pending
            ? `${asset} piyasa satışının sonucu doğrulanıyor.`
            : `${asset} piyasa satışı gönderildi.`,
        };
      } catch {
        return { text: `${asset} piyasa satışı doğrulanamadı.` };
      }
    }, `${asset} piyasa satışı gönderiliyor…`);
  }

  async function toggleSmartStop(asset: string, qty: number, entryPrice: number, mode: 'be' | 'trail' | 'all', isSet: boolean) {
    if (stopPendingRef.current) return;
    stopPendingRef.current = true;
    setStopPending(true);
    setMsg(null);
    const sym = `${asset}TRY`;
    const label = mode === 'all' ? 'stopları' : mode === 'be' ? 'BE' : 'TRL';
    const body = isSet
      ? { symbol: sym, mode }
      : {
          symbol: sym,
          entry_price: entryPrice,
          qty,
          mode,
          trigger_pct: mode === 'be' ? Number(beTriggerPct) || 1.0 : Number(trailTriggerPct) || 2.5,
          dist_pct: Number(trailDistPct) || 1.0,
        };
    try {
      const { response, result } = await postTrAction(
        isSet ? '/api/tr/smart-stops/cancel' : '/api/tr/smart-stops/arm', body,
      );
      if (!response.ok || result?.ok !== true) {
        const status = response.ok ? '' : ` (HTTP ${response.status})`;
        setMsg(result?.error || `${sym} ${label} işlemi başarısız${status}.`);
        await refreshSmartStops().catch(() => {});
        return;
      }
      const verified = (await refreshSmartStops()).find((stop) => stop.symbol.toUpperCase() === sym);
      const armed = mode === 'all' ? Boolean(verified) : mode === 'be'
        ? Boolean(verified?.be_armed || verified?.be_active)
        : Boolean(verified?.trail_armed || verified?.trail_active);
      setMsg(armed === isSet
        ? `${sym} ${label} durumu sunucuda doğrulanamadı.`
        : `${sym} ${label} ${isSet ? 'iptal edildi' : 'etkinleştirildi'}.`);
    } catch {
      setMsg(`${sym} ${label} durumu sunucuda doğrulanamadı.`);
    } finally {
      stopPendingRef.current = false;
      setStopPending(false);
    }
  }

  async function cancelOrder(symbol: string, order_id: string) {
    await fetch('/api/tr/cancel', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol, order_id }),
    });
    refreshAccount(true);
  }

  const visiblePositions = useMemo(() => {
    const list = (tr?.balances ?? []).filter((b) => b.asset !== 'TRY');
    if (!hideSmall) return list;
    return list.filter((b) => b.try_value >= 50 || b.live_price === 0);
  }, [tr, hideSmall]);

  const liveTotals = useMemo(() => {
    if (!tr) {
      return { totalBalance: 0, totalPnlTry: 0, totalPnlPct: null as number | null };
    }
    let balSum = tr.free_try;
    let pnlSum = 0;
    let costSum = 0;
    for (const b of tr.balances) {
      if (b.asset === 'TRY') {
        balSum += b.locked;
        continue;
      }
      const sym = `${b.asset.toUpperCase()}TRY`;
      const held = b.free + b.locked;
      const px = livePrices[sym] ?? (b.live_price > 0 ? b.live_price : 0);
      const val = px > 0 ? held * px : b.try_value;
      balSum += val;
      if (val >= 50 && b.avg_cost && b.avg_cost > 0 && px > 0) {
        pnlSum += (px - b.avg_cost) * held;
        costSum += b.avg_cost * held;
      }
    }
    const pct = costSum > 0 ? (pnlSum / costSum) * 100 : tr.total_pnl_pct;
    return {
      totalBalance: balSum > 0 ? balSum : tr.total_try_estimate,
      totalPnlTry: costSum > 0 ? pnlSum : tr.total_pnl_try,
      totalPnlPct: pct,
    };
  }, [tr, livePrices]);

  const totalPnlTry = liveTotals.totalPnlTry;
  const totalPnlPct = liveTotals.totalPnlPct;
  const activeAiSymbol =
    splitSymbol ?? (visiblePositions[0] ? `${visiblePositions[0].asset}TRY` : selectedSymbol);

  return (
    <div className="space-y-3">
      {/* Masaüstü ile Birebir Üst Araç Çubuğu & Canlı Hesap Özeti */}
      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-2.5 flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => setSubTab('positions')}
            className={`touch-target rounded-md px-2.5 py-1.5 text-xs font-semibold transition-colors ${
              subTab === 'positions'
                ? 'bg-[#0ECB81]/20 border border-[#0ECB81] text-[var(--green)]'
                : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)] hover:text-[var(--text)]'
            }`}
          >
            Açık Pozisyonlar [{visiblePositions.length}]
          </button>
          <button
            type="button"
            onClick={() => setSubTab('orders')}
            className={`touch-target rounded-md px-2.5 py-1.5 text-xs font-semibold transition-colors ${
              subTab === 'orders'
                ? 'bg-[#F0B90B]/20 border border-[#F0B90B] text-[var(--gold)]'
                : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)] hover:text-[var(--text)]'
            }`}
          >
            Açık Emirler [{tr?.error ? '—' : tr?.open_orders.length ?? 0}]
          </button>
          <button
            type="button"
            onClick={() => setSubTab('history')}
            className={`touch-target rounded-md px-2.5 py-1.5 text-xs font-semibold transition-colors ${
              subTab === 'history'
                ? 'bg-[#F0B90B]/20 border border-[#F0B90B] text-[var(--gold)]'
                : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)] hover:text-[var(--text)]'
            }`}
          >
            İşlem Geçmişi
          </button>
          <button
            type="button"
            onClick={() => setShowOrderPanel((v) => !v)}
            disabled={submitting}
            aria-expanded={showOrderPanel}
            className="touch-target rounded-md bg-[#0ECB81] px-3 py-1.5 text-xs font-bold text-[#0B0E11] flex items-center gap-1 hover:opacity-90 disabled:opacity-50"
          >
            <Plus className="w-3.5 h-3.5" />
            Alım Yap
          </button>
          <button
            type="button"
            onClick={() => setSubTab('smart_stop')}
            className={`touch-target rounded-md px-2.5 py-1.5 text-xs font-semibold transition-colors ${
              subTab === 'smart_stop'
                ? 'bg-[#F0B90B]/20 border border-[#F0B90B] text-[var(--gold)]'
                : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)] hover:text-[var(--text)]'
            }`}
          >
            Akıllı Stop Günlüğü ({stops.length})
          </button>
          <button
            type="button"
            onClick={() => refreshAccount(true)}
            disabled={busy}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${busy ? 'animate-spin' : ''}`} />
            Hesabı Yenile
          </button>
          <label className="flex items-center gap-1.5 text-xs text-[var(--muted)] cursor-pointer pl-1">
            <input type="checkbox" checked={hideSmall} onChange={(e) => setHideSmall(e.target.checked)} />
            50 TL altını gizle
          </label>
        </div>

        {/* Sağ Bakiye & Anlık Kâr/Zarar Özeti */}
        <div className="flex flex-wrap items-center gap-3 text-xs">
          <div className="flex items-center gap-1">
            <span className="text-[var(--muted)]">Serbest TRY:</span>
            <span className="font-mono font-bold text-[var(--green)]">
              {(tr?.free_try ?? 0).toFixed(2)} TRY
            </span>
          </div>
          <div className="flex items-center gap-1">
            <span className="text-[var(--muted)]">Bakiye:</span>
            <span className="font-mono font-bold text-[var(--text)]">
              {liveTotals.totalBalance.toFixed(2)} TRY
            </span>
          </div>
          {totalPnlPct != null && (
            <div
              className={`rounded-md px-2.5 py-1 font-mono font-bold border ${
                totalPnlTry >= 0
                  ? 'border-[#0ECB81]/40 bg-[#0ECB81]/15 text-[var(--green)]'
                  : 'border-[#F6465D]/40 bg-[#F6465D]/15 text-[var(--red)]'
              }`}
            >
              {totalPnlTry >= 0 ? '+' : ''}
              {totalPnlTry.toFixed(2)} TL ({totalPnlPct >= 0 ? '+' : ''}
              {totalPnlPct.toFixed(2)}%)
            </div>
          )}
          {tr?.updated_at_wall && (
            <span className="font-mono text-[10px] text-[var(--muted)]">
              Son: {tr.updated_at_wall}
            </span>
          )}
        </div>
      </div>

      {!tr?.configured ? (
        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-wrap items-center justify-between gap-3 text-xs">
          <span className="text-[var(--muted)]">
            Gerçek Binance TR hesabınızı görmek ve işlem açmak için Coolify / <code>.env</code> içine{' '}
            <code>BINANCE_TR_API_KEY</code> ve <code>BINANCE_TR_API_SECRET</code> ekleyin.
          </span>
        </div>
      ) : (
        <>
          {/* Gerçek Hesap Otonom Sistemi */}
          <div
            className={`rounded-lg border px-3 py-2 flex flex-wrap items-center justify-between gap-2 text-xs ${
              autoState?.enabled
                ? 'border-[#0ECB81]/50 bg-[#0ECB81]/10'
                : 'border-[var(--border)] bg-[var(--surface)]'
            }`}
          >
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={autoBusy || autoScanning}
                onClick={async () => {
                  const nextEnabled = !(autoState?.enabled ?? false);
                  if (
                    nextEnabled &&
                    !window.confirm(
                      'Gerçek Binance TR hesabında otonom alım sistemi açılsın mı? Uygun fırsat bulunduğunda serbest TRY bakiyesiyle otomatik piyasa alımı yapılır.'
                    )
                  ) {
                    return;
                  }
                  setAutoBusy(true);
                  try {
                    const res = await fetch('/api/tr/auto/toggle', {
                      method: 'POST',
                      headers: { 'Content-Type': 'application/json' },
                      body: JSON.stringify({ enabled: nextEnabled }),
                    });
                    const data = await res.json().catch(() => ({}));
                    if (!res.ok) {
                      setMsg(data.error || 'Otonom durum değiştirilemedi.');
                    } else {
                      setAutoState(data);
                      setAllocInput(String(Math.round(data.alloc_pct ?? 25)));
                      setMsg(
                        data.enabled
                          ? 'Gerçek hesap otonom sistemi DEVREYE ALINDI. "Tarama Yap" ile hemen fırsat arayabilirsiniz.'
                          : 'Gerçek hesap otonom sistemi kapatıldı.'
                      );
                    }
                  } finally {
                    setAutoBusy(false);
                  }
                }}
                className={`touch-target rounded-md px-3 py-1.5 font-semibold flex items-center gap-1.5 ${
                  autoState?.enabled
                    ? 'bg-[#0ECB81] text-[#0B0E11]'
                    : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                }`}
              >
                <Power className="w-3.5 h-3.5" />
                {autoState?.enabled ? 'Otonom İşlemi Kapat' : 'Otonom İşlemi Aç'}
              </button>

              <label className="flex items-center gap-1.5 text-[var(--muted)]">
                <span>Tahsis:</span>
                <input
                  type="number"
                  min={5}
                  max={90}
                  step={5}
                  value={allocInput}
                  onChange={(e) => setAllocInput(e.target.value)}
                  onBlur={async () => {
                    const num = Number(allocInput);
                    if (!Number.isFinite(num)) return;
                    const res = await fetch('/api/tr/auto/toggle', {
                      method: 'POST',
                      headers: { 'Content-Type': 'application/json' },
                      body: JSON.stringify({ alloc_pct: num }),
                    });
                    if (res.ok) {
                      const data = await res.json();
                      setAutoState(data);
                      setAllocInput(String(Math.round(data.alloc_pct ?? 25)));
                    }
                  }}
                  className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-right font-mono text-[var(--text)]"
                />
                <span>%</span>
                <span className="font-mono text-[11px] text-[var(--text)]">
                  (≈{(((tr?.free_try ?? 0) * Math.min(90, Math.max(5, Number(allocInput) || 25))) / 100).toFixed(0)} TL)
                </span>
              </label>

              {autoState?.enabled && (
                <button
                  type="button"
                  disabled={autoScanning || submitting}
                  onClick={async () => {
                    if (autoScanning) return;
                    setAutoScanning(true);
                    try {
                      const res = await fetch('/api/tr/auto/scan', { method: 'POST' });
                      const data = await res.json().catch(() => ({}));
                      if (!res.ok || data.ok === false) {
                        setMsg(data.error || 'Gerçek otonom tarama başarısız oldu.');
                      } else {
                        if (data.state) setAutoState(data.state);
                        setMsg(data.message || 'Gerçek otonom tarama tamamlandı.');
                        if (Array.isArray(data.opened) && data.opened.length > 0) {
                          void refreshAccount(true);
                        }
                      }
                    } finally {
                      setAutoScanning(false);
                    }
                  }}
                  className="touch-target rounded-md bg-[#F0B90B] px-3 py-1.5 font-bold text-[#0B0E11] flex items-center gap-1.5 disabled:opacity-50"
                >
                  <RefreshCw className={`w-3.5 h-3.5 ${autoScanning ? 'animate-spin' : ''}`} />
                  Tarama Yap
                </button>
              )}

              <button
                type="button"
                onClick={() => setShowAutoCfg((v) => !v)}
                aria-expanded={showAutoCfg}
                className={`touch-target rounded-md border px-2.5 py-1.5 font-medium flex items-center gap-1 ${
                  showAutoCfg
                    ? 'border-[#F0B90B] bg-[#F0B90B]/15 text-[var(--gold)]'
                    : 'border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                }`}
              >
                <SlidersHorizontal className="w-3.5 h-3.5" />
                Eşikler
              </button>
            </div>

            {autoState?.last_scan_msg && (
              <span className="text-[11px] text-[var(--muted)]">{autoState.last_scan_msg}</span>
            )}
          </div>

          {showAutoCfg && (
            <EntryGateSettings
              title="GERÇEK HESAP OTONOM GİRİŞ EŞİKLERİ"
              value={autoState?.entry_cfg}
              saving={autoBusy}
              onSave={async (cfg: EntryGateConfig) => {
                setAutoBusy(true);
                try {
                  const res = await fetch('/api/tr/auto/toggle', {
                    method: 'POST',
                    headers: { 'Content-Type': 'application/json' },
                    body: JSON.stringify({ entry_cfg: cfg }),
                  });
                  const data = await res.json().catch(() => ({}));
                  if (res.ok) {
                    setAutoState(data);
                    setMsg('Gerçek hesap otonom giriş eşikleri güncellendi.');
                  } else {
                    setMsg(data.error || 'Eşikler kaydedilemedi.');
                  }
                } finally {
                  setAutoBusy(false);
                }
              }}
            />
          )}
          {tr.error && (
            <div className="rounded-lg border border-[#F6465D]/40 bg-[#F6465D]/10 px-3 py-2 text-xs text-[var(--red)]">
              {tr.error}
            </div>
          )}

          {msg && (
            <div className="rounded-lg border border-[#F0B90B]/40 bg-[#F0B90B]/10 px-3 py-2 text-xs text-[var(--gold)] flex items-center justify-between gap-2">
              <span role="status" className="min-w-0 [overflow-wrap:anywhere]">{msg}</span>
              <button type="button" onClick={() => setMsg(null)} aria-label="İşlem mesajını kapat" className="shrink-0 text-[var(--muted)] hover:text-[var(--text)]">
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          )}

          {/* Açılır Emir Gönderme Paneli (+ Alım Yap) */}
          {showOrderPanel && (
            <form
              onSubmit={submitOrder}
              aria-label="Binance TR emir formu"
              aria-busy={submitting}
              className="rounded-lg border border-[#F0B90B]/50 bg-[var(--surface)] p-3"
            >
              <fieldset disabled={submitting} className="min-w-0 space-y-2.5 disabled:opacity-75">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap gap-1">
                    {(
                      [
                        ['market_buy', 'Piyasa Al'],
                        ['limit_buy', 'Limit Al'],
                        ['limit_sell', 'Limit Sat'],
                        ['stop_limit', 'Stop-Limit Sat'],
                        ['oco', 'OCO (TP+SL)'],
                      ] as Array<[OrderMode, string]>
                    ).map(([m, lbl]) => (
                      <button
                        key={m}
                        type="button"
                        onClick={() => setOrderMode(m)}
                        className={`rounded px-2.5 py-1 text-xs font-medium ${
                          orderMode === m
                            ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                            : 'bg-[var(--subbar)] text-[var(--muted)]'
                        }`}
                      >
                        {lbl}
                      </button>
                    ))}
                  </div>
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={rotateBuy}
                      disabled={!orderSymbol}
                      className="touch-target rounded-md bg-[#F0B90B] px-3 py-1 text-xs font-semibold text-[#0B0E11] flex items-center gap-1 disabled:opacity-50"
                    >
                      <Zap className="w-3.5 h-3.5 shrink-0" />
                      Tümüyle Rotasyon Al{orderSymbol ? ` (${orderSymbol})` : ''}
                    </button>
                    <button
                      type="button"
                      onClick={() => setShowOrderPanel(false)}
                      aria-label="Emir formunu kapat"
                      className="text-[var(--muted)] hover:text-[var(--text)]"
                    >
                      <X className="w-4 h-4" />
                    </button>
                  </div>
                </div>

                {!orderSymbol && (
                  <p id="tr-order-symbol-help" role="status" className="text-xs text-[var(--muted)]">
                    Emir veya rotasyon için arama sonucundan bir sembol seçin.
                  </p>
                )}
                <div className="flex flex-wrap items-center gap-2">
                  <div ref={searchWrapRef} className="relative w-44">
                    <div className="flex items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 focus-within:border-[#F0B90B]">
                      <Search className="w-3.5 h-3.5 text-[var(--muted)] shrink-0" />
                      <input
                        value={symQuery}
                        onFocus={(e) => {
                          setSymFocused(true);
                          if (orderSymbol) e.currentTarget.select();
                        }}
                        onChange={(e) => changeSymbolQuery(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                            e.preventDefault();
                            const match = suggestions.find((sym) => sym === symQuery.trim()) ??
                              (suggestions.length === 1 ? suggestions[0] : null);
                            if (symFocused && match) {
                              fillFromLive(match);
                              setSymFocused(false);
                            }
                          } else if (e.key === 'Escape') {
                            setSymFocused(false);
                          }
                        }}
                        aria-label="Emir sembolü"
                        aria-describedby={orderSymbol ? undefined : 'tr-order-symbol-help'}
                        placeholder="Sembol ara..."
                        enterKeyHint="search"
                        autoComplete="off"
                        className="w-full bg-transparent text-base sm:text-sm font-semibold text-[var(--text)] outline-none placeholder:text-[var(--muted)]"
                      />
                    </div>
                    {symFocused && symQuery.trim().length >= 2 && (
                      <div className="absolute left-0 right-0 top-full mt-1 z-40 max-h-60 overflow-y-auto rounded-lg border border-[var(--border)] bg-[var(--surface)] shadow-xl">
                        {suggestions.length === 0 ? (
                          <div className="px-3 py-2 text-xs text-[var(--muted)]">Eşleşen sembol yok</div>
                        ) : (
                          suggestions.map((sym) => (
                            <button
                              key={sym}
                              type="button"
                              onClick={() => {
                                fillFromLive(sym);
                                setSymFocused(false);
                              }}
                              className="touch-target hover-row w-full px-3 py-2 text-left text-xs font-semibold text-[var(--text)] border-b border-[var(--border)]/50 last:border-0"
                            >
                              {sym}
                            </button>
                          ))
                        )}
                      </div>
                    )}
                  </div>

                  {orderMode === 'market_buy' ? (
                    <input
                      type="number"
                      step="any"
                      inputMode="decimal"
                      value={buyTry}
                      onChange={(e) => setBuyTry(e.target.value)}
                      aria-label="Tutar (TRY)"
                      placeholder="Tutar (TRY)"
                      className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-sm font-mono text-[var(--text)]"
                    />
                  ) : (
                    <>
                      <input
                        type="number"
                        step="any"
                        inputMode="decimal"
                        value={qtyInput}
                        onChange={(e) => setQtyInput(e.target.value)}
                        aria-label="Miktar (Adet)"
                        placeholder="Miktar (Adet)"
                        className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-sm font-mono text-[var(--text)]"
                      />
                      {orderMode === 'oco' && (
                        <input
                          type="number"
                          step="any"
                          inputMode="decimal"
                          value={tpInput}
                          onChange={(e) => setTpInput(e.target.value)}
                          aria-label="TP Fiyatı"
                          placeholder="TP Fiyatı"
                          className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-sm font-mono text-[var(--text)]"
                        />
                      )}
                      {(orderMode === 'stop_limit' || orderMode === 'oco') && (
                        <input
                          type="number"
                          step="any"
                          inputMode="decimal"
                          value={stopInput}
                          onChange={(e) => setStopInput(e.target.value)}
                          aria-label="Stop Tetik Fiyat"
                          placeholder="Stop Tetik Fiyat"
                          className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-sm font-mono text-[var(--text)]"
                        />
                      )}
                      <input
                        type="number"
                        step="any"
                        inputMode="decimal"
                        value={priceInput}
                        onChange={(e) => setPriceInput(e.target.value)}
                        aria-label={orderMode === 'oco' ? 'SL Limit Fiyat' : 'Limit Fiyat'}
                        placeholder={orderMode === 'oco' ? 'SL Limit Fiyat' : 'Limit Fiyat'}
                        className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-base sm:text-sm font-mono text-[var(--text)]"
                      />
                    </>
                  )}

                  <button
                    type="submit"
                    disabled={!orderSymbol}
                    className={`touch-target rounded-md px-3.5 py-1.5 text-xs font-semibold disabled:opacity-50 ${
                      orderMode === 'market_buy' || orderMode === 'limit_buy'
                        ? 'bg-[#0ECB81] text-[#0B0E11]'
                        : 'bg-[#F6465D] text-white'
                    }`}
                  >
                    Emir Gönder
                  </button>
                  <button
                    type="button"
                    onClick={() => orderSymbol && fillFromLive(orderSymbol)}
                    disabled={!orderSymbol}
                    className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-[11px] text-[var(--muted)] disabled:opacity-50"
                  >
                    Anlıktan Doldur
                  </button>
                </div>
              </fieldset>
            </form>
          )}

          {/* 1) Açık Pozisyonlar Tablosu (Masaüstü ile Birebir 10 Sütun) */}
          {subTab === 'positions' && (
            <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
              {visiblePositions.length === 0 ? (
                <div className="p-6 text-center text-xs text-[var(--muted)]">
                  50 TL üzeri açık Binance TR pozisyonu bulunamadı.
                </div>
              ) : (
                <table className="w-full text-left border-collapse text-xs whitespace-nowrap">
                  <thead>
                    <tr className="border-b border-[var(--border)] bg-[var(--subbar)] text-[10px] font-semibold text-[var(--muted)]">
                      <th className="py-2.5 px-3">VARLIK</th>
                      <th className="py-2.5 px-2 text-right">MİKTAR (SERBEST / KİL.)</th>
                      <th className="py-2.5 px-2 text-right">ORT. MALİYET</th>
                      <th className="py-2.5 px-2 text-right">ANLIK FİYAT</th>
                      <th className="py-2.5 px-2 text-right">DEĞER (TRY)</th>
                      <th className="py-2.5 px-2 text-right">KÂR / ZARAR</th>
                      <th className="py-2.5 px-2">ÇIKIŞ SİNYALİ</th>
                      <th className="py-2.5 px-2">AÇIK EMİR</th>
                      <th className="py-2.5 px-2 text-right">AKSİYON</th>
                      <th className="py-2.5 px-3 text-right">KAPAT</th>
                    </tr>
                  </thead>
                  <tbody>
                    {visiblePositions.map((b) => {
                      const sym = `${b.asset}TRY`;
                      const market = rowMap.get(sym.toUpperCase());
                      const held = b.free + b.locked;
                      const livePx =
                        livePrices[sym.toUpperCase()] ??
                        (b.live_price > 0 ? b.live_price : (market?.price ?? 0));
                      const tryValue = livePx > 0 ? held * livePx : b.try_value;
                      const ss = stopMap.get(sym.toUpperCase());
                      const warnings = ss ? stopWarnings(ss) : [];
                      const exitPending = Boolean(ss?.exit_reason || ss?.sale_client_id);
                      const beSet = Boolean(ss && !ss.needs_rearm && (ss.be_armed || ss.be_active));
                      const trlSet = Boolean(ss && !ss.needs_rearm && (ss.trail_armed || ss.trail_active));
                      const exitScore = market ? Math.round(market.rev * 100) : 0;
                      const exitLabel =
                        exitScore >= 64
                          ? `🔥 DÖNÜŞ ${exitScore}`
                          : exitScore >= 45
                            ? `⚠ SIKILAŞTIR ${exitScore}`
                            : '● TUT';
                      const matchingOrders = tr.open_orders.filter(
                        (o) => o.symbol.replace('_', '').toUpperCase() === sym.toUpperCase()
                      );
                      const pnlTry =
                        b.avg_cost && b.avg_cost > 0 && livePx > 0
                          ? (livePx - b.avg_cost) * held
                          : (b.pnl_try ?? null);
                      const pnlPct =
                        b.avg_cost && b.avg_cost > 0 && livePx > 0
                          ? ((livePx - b.avg_cost) / b.avg_cost) * 100
                          : (b.pnl_pct ?? null);
                      return (
                        <tr key={b.asset} className="hover-row border-b border-[var(--border)]/60 last:border-0">
                          <td className="py-2.5 px-3 font-bold text-[var(--text)]">{b.asset}</td>
                          <td className="py-2.5 px-2 text-right font-mono text-[var(--text)]">
                            {fmtQty(b.free)}{' '}
                            <span className="text-[var(--muted)]">/ {fmtQty(b.locked)}</span>
                          </td>
                          <td className="py-2.5 px-2 text-right font-mono text-[var(--muted)]">
                            {b.avg_cost && b.avg_cost > 0 ? fmtPx(b.avg_cost) : '—'}
                          </td>
                          <td className="py-2.5 px-2 text-right font-mono font-semibold text-[var(--text)]">
                            {fmtPx(livePx)}
                          </td>
                          <td className="py-2.5 px-2 text-right font-mono font-semibold text-[var(--text)]">
                            {tryValue.toFixed(2)}
                          </td>
                          <td className="py-2.5 px-2 text-right font-mono font-semibold">
                            {pnlTry != null && pnlPct != null ? (
                              <span className={pnlTry >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                                {pnlTry >= 0 ? '+' : ''}
                                {pnlTry.toFixed(2)} ({pnlPct >= 0 ? '+' : ''}
                                {pnlPct.toFixed(2)}%)
                              </span>
                            ) : (
                              <span className="text-[var(--muted)]">—</span>
                            )}
                          </td>
                          <td className="py-2.5 px-2">
                            <span
                              className={`inline-block rounded px-2 py-0.5 text-[11px] font-medium ${
                                exitScore >= 64
                                  ? 'bg-[#F6465D]/15 text-[var(--red)]'
                                  : exitScore >= 45
                                    ? 'bg-[#F0B90B]/15 text-[var(--gold)]'
                                    : 'bg-[#0ECB81]/15 text-[var(--green)]'
                              }`}
                            >
                              {exitLabel}
                            </span>
                            {ss && ss.stop_price > 0 && (
                              <span className="ml-1.5 font-mono text-[10px] text-[var(--gold)]">
                                Stop {fmtPx(ss.stop_price)}
                              </span>
                            )}
                          </td>
                          <td className="py-2.5 px-2 font-mono text-[11px] text-[var(--muted)]">
                            {matchingOrders.length === 0
                              ? 'Yok'
                              : matchingOrders
                                  .map((o) => `${o.side} @ ${fmtPx(o.price)}`)
                                  .join(', ')}
                          </td>
                          <td className="py-2.5 px-2 text-right">
                            <div className="inline-flex items-center gap-1">
                              <button
                                type="button"
                                onClick={() => {
                                  if (typeof window !== 'undefined' && window.innerWidth < 768) {
                                    setSplitSymbol(sym);
                                    setAssistantOpen(true);
                                  } else {
                                    setSplitSymbol((prev) => (prev === sym ? null : sym));
                                  }
                                }}
                                className={`rounded border px-2 py-1 text-[10px] font-semibold ${
                                  splitSymbol === sym
                                    ? 'border-[#F0B90B] bg-[#F0B90B] text-[#0B0E11]'
                                    : 'border-[#F0B90B]/40 bg-[#F0B90B]/15 text-[var(--gold)]'
                                }`}
                              >
                                SC-AI
                              </button>
                              <button
                                type="button"
                                onClick={() => openChart(sym)}
                                className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[10px] font-semibold text-[var(--text)]"
                              >
                                GRAF
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  toggleSmartStop(
                                    b.asset,
                                    held,
                                    b.avg_cost && b.avg_cost > 0 ? b.avg_cost : livePx,
                                    'be',
                                    beSet
                                  )
                                }
                                title="Başabaş (BE) Akıllı Stop"
                                disabled={stopPending || exitPending}
                                className={`rounded px-2 py-1 text-[10px] font-semibold disabled:opacity-50 ${
                                  beSet && ss?.be_active
                                    ? 'bg-[#0ECB81] text-[#0B0E11]'
                                    : beSet
                                      ? 'bg-[#F0B90B] text-[#0B0E11]'
                                      : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                                }`}
                              >
                                BE
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  toggleSmartStop(
                                    b.asset,
                                    held,
                                    b.avg_cost && b.avg_cost > 0 ? b.avg_cost : livePx,
                                    'trail',
                                    trlSet
                                  )
                                }
                                title="Trailing Akıllı Stop"
                                disabled={stopPending || exitPending}
                                className={`rounded px-2 py-1 text-[10px] font-semibold disabled:opacity-50 ${
                                  trlSet && ss?.trail_active
                                    ? 'bg-[#0ECB81] text-[#0B0E11]'
                                    : trlSet
                                      ? 'bg-[#F0B90B] text-[#0B0E11]'
                                      : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                                }`}
                              >
                                TRL
                              </button>
                              <button
                                type="button"
                                onClick={() => {
                                  fillFromLive(sym, 'limit_sell');
                                  setShowOrderPanel(true);
                                }}
                                disabled={submitting}
                                className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[10px] text-[var(--text)]"
                              >
                                EMİR
                              </button>
                            </div>
                            {warnings.length > 0 && (
                              <div className="mt-1 max-w-52 whitespace-normal text-[11px] text-[var(--gold)]">
                                {warnings.join(' ')}
                              </div>
                            )}
                          </td>
                          <td className="py-2.5 px-3 text-right">
                            {b.free > 0 && (
                              <button
                                type="button"
                                onClick={() => marketSell(b.asset, b.free)}
                                disabled={submitting || exitPending}
                                title="Tümünü Piyasa Sat"
                                className="rounded bg-[#F6465D] px-2.5 py-1 text-[10px] font-bold text-white hover:opacity-90 disabled:opacity-50"
                              >
                                KAPAT
                              </button>
                            )}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              )}
            </div>
          )}

          {/* Masaüstü: 50/50 Yan Yana Canlı Grafik & Scanner AI */}
          {subTab === 'positions' && splitSymbol && (
            <div className="hidden md:grid md:grid-cols-2 gap-3 items-stretch">
              <div className="min-w-0">
                <ChartView embedded symbolOverride={splitSymbol} />
              </div>
              <div className="min-w-0">
                <ScannerAiView
                  embedded
                  symbolOverride={splitSymbol}
                  onClose={() => setSplitSymbol(null)}
                />
              </div>
            </div>
          )}

          {/* Mobil / PWA: Seçili Grafik */}
          {subTab === 'positions' && splitSymbol && (
            <div className="md:hidden">
              <ChartView embedded symbolOverride={splitSymbol} />
            </div>
          )}

          {/* Mobil / PWA: Yüzen Sohbet Asistanı Butonu (FAB) */}
          <button
            type="button"
            onClick={() => setAssistantOpen(true)}
            className="md:hidden fixed bottom-20 right-4 z-40 rounded-full bg-[#F0B90B] text-[#0B0E11] px-4 py-2.5 shadow-xl font-bold text-xs flex items-center gap-1.5"
          >
            <Bot className="w-4 h-4" />
            Scanner AI
          </button>

          {/* Mobil / PWA: Açılır Sohbet Asistanı Penceresi */}
          {assistantOpen && (
            <div className="md:hidden fixed inset-0 z-50 flex flex-col justify-end bg-black/50 backdrop-blur-[1px]">
              <div className="h-[80dvh] rounded-t-2xl border-t border-[#F0B90B]/50 bg-[var(--surface)] flex flex-col overflow-hidden pb-[env(safe-area-inset-bottom)]">
                <div className="flex items-center justify-between px-4 py-2.5 border-b border-[var(--border)] bg-[var(--subbar)]">
                  <div className="flex items-center gap-2 text-xs font-bold text-[var(--gold)]">
                    <Bot className="w-4 h-4" />
                    <span>{activeAiSymbol} · Scanner AI Asistan</span>
                  </div>
                  <button
                    type="button"
                    onClick={() => setAssistantOpen(false)}
                    className="rounded border border-[var(--border)] bg-[var(--surface)] p-1 text-[var(--muted)]"
                    aria-label="Kapat"
                  >
                    <X className="w-4 h-4" />
                  </button>
                </div>
                <div className="flex-1 min-h-0 p-2">
                  <ScannerAiView
                    embedded
                    symbolOverride={activeAiSymbol}
                    onClose={() => setAssistantOpen(false)}
                  />
                </div>
              </div>
            </div>
          )}

          {/* 2) Açık Emirler */}
          {subTab === 'orders' && (
            <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-2">
              {tr.error ? (
                  <div role="alert" className="text-xs text-red-400">Açık emirler doğrulanamadı.</div>
                ) : tr.open_orders.length === 0 ? (
                <div className="text-xs text-[var(--muted)]">Açık emir yok.</div>
              ) : (
                tr.open_orders.map((o) => (
                  <div
                    key={o.order_id}
                    className="flex items-center justify-between rounded border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-xs"
                  >
                    <span>
                      <strong>{o.symbol}</strong> ·{' '}
                      <span className={o.side === 'ALIŞ' ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                        {o.side}
                      </span>{' '}
                      · Fiyat {fmtPx(o.price)} · Miktar {fmtQty(o.orig_qty)} (Gerç: {fmtQty(o.executed_qty)})
                    </span>
                    <button
                      type="button"
                      onClick={() => cancelOrder(o.symbol, o.order_id)}
                      className="rounded bg-[#F6465D] px-2.5 py-1 text-[11px] font-semibold text-white"
                    >
                      İptal Et
                    </button>
                  </div>
                ))
              )}
            </div>
          )}

          {/* 3) İşlem Geçmişi */}
          {subTab === 'history' && (
            <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
              <div className="border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 flex items-center justify-between text-xs">
                <span className="font-semibold text-[var(--text)]">
                  {orderSymbol ? `${orderSymbol} — Son Emir Geçmişi` : 'Son Emir Geçmişi'}
                </span>
                <button
                  type="button"
                  onClick={() => setHistoryRefresh((revision) => revision + 1)}
                  disabled={!orderSymbol || currentHistory?.status === 'loading'}
                  className="touch-target text-[var(--gold)] font-medium disabled:opacity-50"
                >
                  Yenile
                </button>
              </div>
              {!orderSymbol ? (
                <div role="status" className="p-4 text-xs text-[var(--muted)]">Geçmişi görmek için bir sembol seçin.</div>
              ) : !currentHistory || currentHistory.status === 'loading' ? (
                <div role="status" className="p-4 text-xs text-[var(--muted)]">İşlem geçmişi yükleniyor…</div>
              ) : currentHistory.status === 'error' ? (
                <div role="alert" className="p-4 text-xs text-[var(--red)]">İşlem geçmişi alınamadı.</div>
              ) : trades.length === 0 ? (
                <div role="status" className="p-4 text-xs text-[var(--muted)]">Seçili sembolde kayıtlı emir yok.</div>
              ) : (
                <table className="w-full text-left border-collapse text-xs">
                  <thead>
                    <tr className="border-b border-[var(--border)] text-[var(--muted)]">
                      <th className="py-2 px-3">Zaman</th>
                      <th className="py-2 px-2">Yön</th>
                      <th className="py-2 px-2 text-right">Fiyat</th>
                      <th className="py-2 px-2 text-right">Miktar</th>
                      <th className="py-2 px-2 text-right">Tutar (TRY)</th>
                      <th className="py-2 px-3 text-right">Durum</th>
                    </tr>
                  </thead>
                  <tbody>
                    {trades.map((t) => (
                      <tr key={t.order_id} className="border-b border-[var(--border)]/60 last:border-0">
                        <td className="py-2 px-3 font-mono text-[var(--muted)]">{t.time_wall}</td>
                        <td
                          className={`py-2 px-2 font-semibold ${
                            t.side === 'ALIŞ' ? 'text-[var(--green)]' : 'text-[var(--red)]'
                          }`}
                        >
                          {t.side}
                        </td>
                        <td className="py-2 px-2 text-right font-mono text-[var(--text)]">{fmtPx(t.price)}</td>
                        <td className="py-2 px-2 text-right font-mono text-[var(--muted)]">{fmtQty(t.executed_qty)}</td>
                        <td className="py-2 px-2 text-right font-mono text-[var(--text)]">
                          {t.quote_qty.toFixed(2)}
                        </td>
                        <td className="py-2 px-3 text-right text-[var(--muted)]">{t.status}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          )}

          {/* 4) Akıllı Stop (BE + Trailing) Ayarları & Günlük */}
          {subTab === 'smart_stop' && (
            <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-3">
              <div className="flex flex-wrap items-center gap-3 text-xs">
                <span className="font-bold text-[var(--text)] flex items-center gap-1">
                  <ShieldAlert className="w-4 h-4 text-[var(--gold)]" />
                  7/24 Sunucu Taraflı BE & Trailing Parametreleri:
                </span>
                <label className="flex items-center gap-1 text-[var(--muted)]">
                  BE Tetik %
                  <input
                    type="number"
                    step="0.1"
                    value={beTriggerPct}
                    onChange={(e) => setBeTriggerPct(e.target.value)}
                    className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 font-mono text-[var(--text)]"
                  />
                </label>
                <label className="flex items-center gap-1 text-[var(--muted)]">
                  TRL Tetik %
                  <input
                    type="number"
                    step="0.1"
                    value={trailTriggerPct}
                    onChange={(e) => setTrailTriggerPct(e.target.value)}
                    className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 font-mono text-[var(--text)]"
                  />
                </label>
                <label className="flex items-center gap-1 text-[var(--muted)]">
                  TRL Mesafe %
                  <input
                    type="number"
                    step="0.1"
                    value={trailDistPct}
                    onChange={(e) => setTrailDistPct(e.target.value)}
                    className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 font-mono text-[var(--text)]"
                  />
                </label>
              </div>
              {stops.length > 0 && (
                <ul aria-label="Akıllı stop durumları" className="space-y-1.5">
                  {stops.map((stop) => {
                    const warnings = stopWarnings(stop);
                    return (
                      <li key={stop.symbol} className="flex flex-wrap gap-x-2 rounded border border-[var(--gold)]/40 bg-[var(--gold)]/10 px-2.5 py-1.5 text-xs text-[var(--gold)]">
                        <strong>{stop.symbol}</strong>
                        <span>{warnings.join(' ') || 'Takipte'}</span>
                        <button
                          type="button"
                          disabled={stopPending || Boolean(stop.sale_client_id)}
                          aria-label={stop.symbol + ' tüm akıllı stopları iptal et'}
                          className="touch-target ml-auto rounded border border-current px-2 py-1 disabled:opacity-50"
                          onClick={() => {
                            if (window.confirm(stop.symbol + ' için tüm akıllı stoplar iptal edilsin mi?')) {
                              void toggleSmartStop(stop.symbol.replace(/TRY$/, ''), 0, 0, 'all', true);
                            }
                          }}
                        >
                          Stopları iptal et
                        </button>
                      </li>
                    );
                  })}
                </ul>
              )}
              <div className="space-y-1.5 max-h-64 overflow-y-auto">
                {stopLogs.length === 0 ? (
                  <div className="text-xs text-[var(--muted)]">Henüz akıllı stop günlüğü yok.</div>
                ) : (
                  stopLogs.map((l) => (
                    <div
                      key={l.id}
                      className="flex items-center justify-between rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-xs"
                    >
                      <span>
                        <strong className="text-[var(--gold)]">{l.symbol}</strong> · {l.event} — {l.detail}
                      </span>
                      <span className="font-mono text-[10px] text-[var(--muted)]">{l.created_at}</span>
                    </div>
                  ))
                )}
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
}
