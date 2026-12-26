import { useEffect, useMemo, useState, type FormEvent } from 'react';
import { RefreshCw, ShieldAlert, Wallet, Zap } from 'lucide-react';
import { useAppStore } from '../store';

interface TrAccountDto {
  configured: boolean;
  free_try: number;
  total_try_estimate: number;
  balances: Array<{ asset: string; free: number; locked: number; try_value: number }>;
  open_orders: Array<{ order_id: string; symbol: string; side: string; price: number; orig_qty: number }>;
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
}

interface SmartStopLogDto {
  id: number;
  created_at: string;
  symbol: string;
  event: string;
  detail: String;
}

type OrderMode = 'market_buy' | 'limit_buy' | 'limit_sell' | 'stop_limit' | 'oco';

export function BinanceTrView() {
  const snapshot = useAppStore((s) => s.snapshot);
  const selectedSymbol = useAppStore((s) => s.selectedSymbol);
  const openChart = useAppStore((s) => s.openChart);

  const [tr, setTr] = useState<TrAccountDto | null>(null);
  const [subTab, setSubTab] = useState<'positions' | 'orders' | 'history' | 'smart_stop'>('positions');
  const [hideSmall, setHideSmall] = useState(true);

  const [orderMode, setOrderMode] = useState<OrderMode>('market_buy');
  const [orderSymbol, setOrderSymbol] = useState(selectedSymbol || 'BTCTRY');
  const [buyTry, setBuyTry] = useState('250');
  const [qtyInput, setQtyInput] = useState('');
  const [priceInput, setPriceInput] = useState('');
  const [stopInput, setStopInput] = useState('');
  const [tpInput, setTpInput] = useState('');

  const [beTriggerPct, setBeTriggerPct] = useState('1.0');
  const [trailTriggerPct, setTrailTriggerPct] = useState('2.5');
  const [trailDistPct, setTrailDistPct] = useState('1.0');

  const [trades, setTrades] = useState<TrTradeRecord[]>([]);
  const [stops, setStops] = useState<SmartStopDto[]>([]);
  const [stopLogs, setStopLogs] = useState<SmartStopLogDto[]>([]);
  const [allSymbols, setAllSymbols] = useState<string[]>([]);
  const [msg, setMsg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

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

  async function refreshAccount() {
    setBusy(true);
    try {
      const [accRes, ssRes] = await Promise.all([
        fetch('/api/tr/account'),
        fetch('/api/tr/smart-stops'),
      ]);
      if (accRes.ok) setTr(await accRes.json());
      if (ssRes.ok) {
        const d = await ssRes.json();
        setStops(d.stops ?? []);
        setStopLogs(d.logs ?? []);
      }
    } finally {
      setBusy(false);
    }
  }

  async function refreshTrades(sym: string) {
    const res = await fetch(`/api/tr/trades?symbol=${encodeURIComponent(sym)}`);
    if (res.ok) {
      const d = await res.json();
      setTrades(d.trades ?? []);
    }
  }

  useEffect(() => {
    refreshAccount();
    fetch('/api/symbols')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => {
        if (d && Array.isArray(d.symbols)) setAllSymbols(d.symbols);
      })
      .catch(() => {});
    const t = window.setInterval(refreshAccount, 15000);
    return () => window.clearInterval(t);
  }, []);

  useEffect(() => {
    if (subTab === 'history') refreshTrades(orderSymbol);
  }, [subTab, orderSymbol]);

  function fillFromLive(sym: string) {
    setOrderSymbol(sym);
    const live = rowMap.get(sym.toUpperCase())?.price ?? 0;
    const base = sym.replace(/TRY$/i, '');
    const bal = tr?.balances.find((b) => b.asset.toUpperCase() === base.toUpperCase());
    if (bal && bal.free > 0) setQtyInput(bal.free.toString());
    if (live > 0) {
      setPriceInput(live.toFixed(live >= 1 ? 4 : 6));
      setStopInput((live * 0.985).toFixed(live >= 1 ? 4 : 6));
      setTpInput((live * 1.03).toFixed(live >= 1 ? 4 : 6));
    }
  }

  async function submitOrder(e: FormEvent) {
    e.preventDefault();
    setMsg(null);
    let url = '/api/tr/buy';
    let body: Record<string, unknown> = {};
    const qty = Number(qtyInput) || 0;
    const price = Number(priceInput) || 0;
    const stopPx = Number(stopInput) || 0;
    const tpPx = Number(tpInput) || 0;

    if (orderMode === 'market_buy') {
      url = '/api/tr/buy';
      body = { symbol: orderSymbol, try_amount: Number(buyTry) || 0 };
    } else if (orderMode === 'limit_buy') {
      url = '/api/tr/limit-buy';
      body = { symbol: orderSymbol, quantity: qty, price };
    } else if (orderMode === 'limit_sell') {
      url = '/api/tr/limit-sell';
      body = { symbol: orderSymbol, quantity: qty, price };
    } else if (orderMode === 'stop_limit') {
      url = '/api/tr/stop-limit-sell';
      body = { symbol: orderSymbol, quantity: qty, stop_price: stopPx, limit_price: price };
    } else if (orderMode === 'oco') {
      url = '/api/tr/oco-sell';
      body = {
        symbol: orderSymbol,
        quantity: qty,
        tp_price: tpPx,
        sl_stop_price: stopPx,
        sl_limit_price: price || stopPx * 0.995,
      };
    }

    const res = await fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    const d = await res.json();
    setMsg(d.ok ? `${orderSymbol} emri borsaya iletildi.` : d.error || 'Emir hatası');
    refreshAccount();
  }

  async function rotateBuy() {
    setMsg('Mevcut pozisyonlar satılıp rotasyon alımı yapılıyor...');
    const res = await fetch('/api/tr/rotate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol: orderSymbol }),
    });
    const d = await res.json();
    setMsg(d.ok ? d.message : d.error);
    refreshAccount();
  }

  async function marketSell(asset: string, qty: number) {
    setMsg(null);
    const res = await fetch('/api/tr/sell', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol: asset, quantity: qty }),
    });
    const d = await res.json();
    setMsg(d.ok ? `${asset} piyasa satışı gönderildi.` : d.error);
    refreshAccount();
  }

  async function toggleSmartStop(asset: string, qty: number, entryPrice: number, mode: 'be' | 'trail', isSet: boolean) {
    const sym = `${asset}TRY`;
    if (isSet) {
      await fetch('/api/tr/smart-stops/cancel', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ symbol: sym, mode }),
      });
      setMsg(`${sym} ${mode.toUpperCase()} iptal edildi.`);
    } else {
      await fetch('/api/tr/smart-stops/arm', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          symbol: sym,
          entry_price: entryPrice,
          qty,
          mode,
          trigger_pct: mode === 'be' ? Number(beTriggerPct) || 1.0 : Number(trailTriggerPct) || 2.5,
          dist_pct: Number(trailDistPct) || 1.0,
        }),
      });
      setMsg(`${sym} 7/24 sunucu ${mode.toUpperCase()} silahlandırıldı.`);
    }
    refreshAccount();
  }

  async function cancelOrder(symbol: string, order_id: string) {
    await fetch('/api/tr/cancel', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol, order_id }),
    });
    refreshAccount();
  }

  const visibleBalances = useMemo(() => {
    const list = tr?.balances ?? [];
    if (!hideSmall) return list;
    return list.filter((b) => b.asset === 'TRY' || b.try_value >= 50);
  }, [tr, hideSmall]);

  return (
    <div className="space-y-3">
      {/* Üst Hesap Özeti */}
      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-4">
          <div className="flex items-center gap-2">
            <Wallet className="w-5 h-5 text-[var(--gold)]" />
            <div>
              <div className="text-[10px] font-semibold text-[var(--muted)]">TAHMİNİ BAKİYE</div>
              <div className="font-mono text-base font-bold text-[var(--text)]">
                {(tr?.total_try_estimate ?? 0).toFixed(2)} TRY
              </div>
            </div>
          </div>
          <div>
            <div className="text-[10px] font-semibold text-[var(--muted)]">SERBEST TRY</div>
            <div className="font-mono text-base font-bold text-[var(--green)]">
              {(tr?.free_try ?? 0).toFixed(2)} TRY
            </div>
          </div>
          <div>
            <div className="text-[10px] font-semibold text-[var(--muted)]">7/24 AKILLI STOP</div>
            <div className="font-mono text-base font-bold text-[var(--gold)]">
              {stops.length} sembol
            </div>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <label className="flex items-center gap-1.5 text-xs text-[var(--muted)] cursor-pointer">
            <input type="checkbox" checked={hideSmall} onChange={(e) => setHideSmall(e.target.checked)} />
            50 TL altını gizle
          </label>
          <button
            onClick={refreshAccount}
            disabled={busy}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${busy ? 'animate-spin' : ''}`} />
            Hesabı Yenile
          </button>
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
          {tr.error && (
            <div className="rounded-lg border border-[#F6465D]/40 bg-[#F6465D]/10 px-3 py-2 text-xs text-[var(--red)]">
              {tr.error}
            </div>
          )}

          {/* Gelişmiş Emir Gönderme Paneli (Piyasa / Limit / Stop-Limit / OCO / Rotasyon) */}
          <form
            onSubmit={submitOrder}
            className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-2.5"
          >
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
              <button
                type="button"
                onClick={rotateBuy}
                className="touch-target rounded-md bg-[#F0B90B] px-3 py-1 text-xs font-semibold text-[#0B0E11] flex items-center gap-1"
              >
                <Zap className="w-3.5 h-3.5" />
                Tümüyle Rotasyon Al ({orderSymbol})
              </button>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <select
                value={orderSymbol}
                onChange={(e) => fillFromLive(e.target.value)}
                className="rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm font-semibold text-[var(--text)]"
              >
                {(allSymbols.length > 0
                  ? allSymbols
                  : (snapshot?.rows ?? [{ symbol: 'BTCTRY' }]).map((r) => r.symbol)
                ).map((sym) => (
                  <option key={sym} value={sym}>
                    {sym}
                  </option>
                ))}
              </select>

              {orderMode === 'market_buy' ? (
                <input
                  type="number"
                  inputMode="decimal"
                  value={buyTry}
                  onChange={(e) => setBuyTry(e.target.value)}
                  placeholder="Tutar (TRY)"
                  className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm font-mono text-[var(--text)]"
                />
              ) : (
                <>
                  <input
                    type="number"
                    step="any"
                    inputMode="decimal"
                    value={qtyInput}
                    onChange={(e) => setQtyInput(e.target.value)}
                    placeholder="Miktar (Adet)"
                    className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm font-mono text-[var(--text)]"
                  />
                  {orderMode === 'oco' && (
                    <input
                      type="number"
                      step="any"
                      inputMode="decimal"
                      value={tpInput}
                      onChange={(e) => setTpInput(e.target.value)}
                      placeholder="TP Fiyatı"
                      className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm font-mono text-[var(--text)]"
                    />
                  )}
                  {(orderMode === 'stop_limit' || orderMode === 'oco') && (
                    <input
                      type="number"
                      step="any"
                      inputMode="decimal"
                      value={stopInput}
                      onChange={(e) => setStopInput(e.target.value)}
                      placeholder="Stop Tetik Fiyat"
                      className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm font-mono text-[var(--text)]"
                    />
                  )}
                  <input
                    type="number"
                    step="any"
                    inputMode="decimal"
                    value={priceInput}
                    onChange={(e) => setPriceInput(e.target.value)}
                    placeholder={orderMode === 'oco' ? 'SL Limit Fiyat' : 'Limit Fiyat'}
                    className="w-28 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm font-mono text-[var(--text)]"
                  />
                </>
              )}

              <button
                type="submit"
                className={`touch-target rounded-md px-3.5 py-1.5 text-xs font-semibold ${
                  orderMode === 'market_buy' || orderMode === 'limit_buy'
                    ? 'bg-[#0ECB81] text-[#0B0E11]'
                    : 'bg-[#F6465D] text-white'
                }`}
              >
                Emir Gönder
              </button>
              <button
                type="button"
                onClick={() => fillFromLive(orderSymbol)}
                className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1.5 text-[11px] text-[var(--muted)]"
              >
                Anlıktan Doldur
              </button>
              {msg && <span className="text-xs text-[var(--gold)]">{msg}</span>}
            </div>
          </form>

          {/* Alt Sekmeler */}
          <div className="flex flex-wrap items-center gap-1.5">
            {(
              [
                ['positions', `Açık Pozisyonlar (${visibleBalances.length})`],
                ['orders', `Açık Emirler (${tr.open_orders.length})`],
                ['history', 'İşlem Geçmişi'],
                ['smart_stop', `Akıllı Stop Günlüğü (${stopLogs.length})`],
              ] as const
            ).map(([k, lbl]) => (
              <button
                key={k}
                onClick={() => setSubTab(k)}
                className={`touch-target rounded-md px-3 py-1.5 text-xs font-semibold ${
                  subTab === k
                    ? 'bg-[#F0B90B] text-[#0B0E11]'
                    : 'border border-[var(--border)] bg-[var(--surface)] text-[var(--muted)]'
                }`}
              >
                {lbl}
              </button>
            ))}
          </div>

          {/* 1) Açık Pozisyonlar Tablosu */}
          {subTab === 'positions' && (
            <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
              <table className="w-full text-left border-collapse text-xs">
                <thead>
                  <tr className="border-b border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]">
                    <th className="py-2.5 px-3">VARLIK</th>
                    <th className="py-2.5 px-2 text-right">MİKTAR</th>
                    <th className="py-2.5 px-2 text-right">ANLIK</th>
                    <th className="py-2.5 px-2 text-right">DEĞER (TRY)</th>
                    <th className="py-2.5 px-2 text-right">5dk / ML15</th>
                    <th className="py-2.5 px-2">ÇIKIŞ & STOP</th>
                    <th className="py-2.5 px-3 text-right">AKSİYON</th>
                  </tr>
                </thead>
                <tbody>
                  {visibleBalances.map((b) => {
                    const sym = `${b.asset}TRY`;
                    const market = rowMap.get(sym);
                    const livePx = market?.price ?? 0;
                    const ss = stopMap.get(sym.toUpperCase());
                    const beSet = Boolean(ss && (ss.be_armed || ss.be_active));
                    const trlSet = Boolean(ss && (ss.trail_armed || ss.trail_active));
                    const exitScore = market ? Math.round(market.rev * 100) : 0;
                    const exitLabel =
                      b.asset === 'TRY'
                        ? 'NAKİT'
                        : exitScore >= 64
                          ? `🔥 DÖNÜŞ ${exitScore}`
                          : exitScore >= 45
                            ? `⚠ SIKILAŞTIR ${exitScore}`
                            : `● TUT ${exitScore}`;
                    return (
                      <tr key={b.asset} className="hover-row border-b border-[var(--border)]/60 last:border-0">
                        <td className="py-2.5 px-3 font-bold text-[var(--text)]">{b.asset}</td>
                        <td className="py-2.5 px-2 text-right font-mono text-[var(--muted)]">
                          {b.free.toFixed(4)}
                        </td>
                        <td className="py-2.5 px-2 text-right font-mono text-[var(--text)]">
                          {b.asset === 'TRY' ? '1.0000' : livePx > 0 ? livePx.toFixed(4) : '—'}
                        </td>
                        <td className="py-2.5 px-2 text-right font-mono font-semibold text-[var(--text)]">
                          {b.try_value.toFixed(2)}
                        </td>
                        <td className="py-2.5 px-2 text-right font-mono">
                          {market ? (
                            <>
                              <span className={market.chg5m >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                                {market.chg5m >= 0 ? '+' : ''}
                                {market.chg5m.toFixed(2)}%
                              </span>
                              <span className="text-[var(--muted)]"> / </span>
                              <span className={market.ml15 >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'}>
                                {market.ml15 >= 0 ? '+' : ''}
                                {market.ml15.toFixed(2)}%
                              </span>
                            </>
                          ) : (
                            '—'
                          )}
                        </td>
                        <td className="py-2.5 px-2">
                          <span
                            className={`inline-block rounded px-2 py-0.5 text-[11px] font-medium ${
                              b.asset === 'TRY'
                                ? 'bg-[var(--subbar)] text-[var(--muted)]'
                                : exitScore >= 64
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
                              Stop {ss.stop_price.toFixed(4)}
                            </span>
                          )}
                        </td>
                        <td className="py-2.5 px-3 text-right">
                          {b.asset !== 'TRY' && (
                            <div className="inline-flex items-center gap-1">
                              <button
                                onClick={() => toggleSmartStop(b.asset, b.free, livePx, 'be', beSet)}
                                title="Başabaş (BE) Akıllı Stop"
                                className={`rounded px-2 py-1 text-[10px] font-semibold ${
                                  ss?.be_active
                                    ? 'bg-[#0ECB81] text-[#0B0E11]'
                                    : beSet
                                      ? 'bg-[#F0B90B] text-[#0B0E11]'
                                      : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                                }`}
                              >
                                BE
                              </button>
                              <button
                                onClick={() => toggleSmartStop(b.asset, b.free, livePx, 'trail', trlSet)}
                                title="Trailing Akıllı Stop"
                                className={`rounded px-2 py-1 text-[10px] font-semibold ${
                                  ss?.trail_active
                                    ? 'bg-[#0ECB81] text-[#0B0E11]'
                                    : trlSet
                                      ? 'bg-[#F0B90B] text-[#0B0E11]'
                                      : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                                }`}
                              >
                                TRL
                              </button>
                              <button
                                onClick={() => openChart(sym)}
                                className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[10px] text-[var(--text)]"
                              >
                                GRAF
                              </button>
                              {b.free > 0 && (
                                <button
                                  onClick={() => marketSell(b.asset, b.free)}
                                  className="rounded bg-[#F6465D] px-2 py-1 text-[10px] font-semibold text-white"
                                >
                                  SAT
                                </button>
                              )}
                            </div>
                          )}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}

          {/* 2) Açık Emirler */}
          {subTab === 'orders' && (
            <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-2">
              {tr.open_orders.length === 0 ? (
                <div className="text-xs text-[var(--muted)]">Açık emir yok.</div>
              ) : (
                tr.open_orders.map((o) => (
                  <div
                    key={o.order_id}
                    className="flex items-center justify-between rounded border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-xs"
                  >
                    <span>
                      <strong>{o.symbol}</strong> · {o.side} · Fiyat {o.price} · Miktar {o.orig_qty}
                    </span>
                    <button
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
                <span className="font-semibold text-[var(--text)]">{orderSymbol} — Son Emir Geçmişi</span>
                <button onClick={() => refreshTrades(orderSymbol)} className="text-[var(--gold)] font-medium">
                  Yenile
                </button>
              </div>
              {trades.length === 0 ? (
                <div className="p-4 text-xs text-[var(--muted)]">Seçili sembolde kayıtlı emir yok.</div>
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
                        <td className="py-2 px-2 text-right font-mono text-[var(--text)]">{t.price}</td>
                        <td className="py-2 px-2 text-right font-mono text-[var(--muted)]">{t.executed_qty}</td>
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
