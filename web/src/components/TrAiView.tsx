import { useEffect, useState, type FormEvent } from 'react';
import { Brain, RefreshCw, Send, Trash2, Wallet, Zap } from 'lucide-react';
import { useAppStore } from '../store';

interface TrAccountDto {
  configured: boolean;
  free_try: number;
  total_try_estimate: number;
  balances: Array<{ asset: string; free: number; locked: number; try_value: number }>;
  open_orders: Array<{ order_id: string; symbol: string; side: string; price: number; orig_qty: number }>;
  error: string | null;
}

interface AiMsg {
  role: string;
  symbol: string | null;
  content: string;
  created_at: string;
}

interface MemoryItem {
  id: number;
  created_at: string;
  layer: string;
  kind: string;
  symbol: string | null;
  content: string;
}

interface PredictionItem {
  id: number;
  created_at: string;
  symbol: string;
  pred_pct: number;
  direction: string;
  actual_pct: number | null;
  hit: boolean | null;
}

export function TrAiView() {
  const selectedSymbol = useAppStore((s) => s.selectedSymbol);
  const setTab = useAppStore((s) => s.setTab);
  const [tr, setTr] = useState<TrAccountDto | null>(null);
  const [buyTry, setBuyTry] = useState('250');
  const [trMsg, setTrMsg] = useState<string | null>(null);

  const [aiSubTab, setAiSubTab] = useState<'chat' | 'memory' | 'preds'>('chat');
  const [msgs, setMsgs] = useState<AiMsg[]>([]);
  const [memories, setMemories] = useState<MemoryItem[]>([]);
  const [preds, setPreds] = useState<PredictionItem[]>([]);
  const [memQuery, setMemQuery] = useState('');
  const [newLesson, setNewLesson] = useState('');
  const [question, setQuestion] = useState('');
  const [sending, setSending] = useState(false);
  const [llmModels, setLlmModels] = useState<string[]>([]);
  const [activeModel, setActiveModel] = useState('');

  async function refreshTr() {
    const res = await fetch('/api/tr/account');
    if (res.ok) setTr(await res.json());
  }

  async function refreshAi() {
    const [mRes, memRes, pRes] = await Promise.all([
      fetch('/api/ai/messages'),
      fetch(`/api/memory?q=${encodeURIComponent(memQuery)}&symbol=${encodeURIComponent(selectedSymbol)}`),
      fetch('/api/predictions'),
    ]);
    if (mRes.ok) setMsgs(await mRes.json());
    if (memRes.ok) setMemories(await memRes.json());
    if (pRes.ok) setPreds(await pRes.json());
  }

  useEffect(() => {
    refreshTr();
    refreshAi();
    fetch('/api/settings')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => {
        if (!d) return;
        if (Array.isArray(d.llm_models)) setLlmModels(d.llm_models);
        if (d.llm_model) setActiveModel(d.llm_model);
      });
  }, [selectedSymbol]);

  async function switchActiveModel(m: string) {
    setActiveModel(m);
    await fetch('/api/settings', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ llm_model: m }),
    });
  }

  async function marketBuy(e: FormEvent) {
    e.preventDefault();
    setTrMsg(null);
    const res = await fetch('/api/tr/buy', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol: selectedSymbol, try_amount: Number(buyTry) || 0 }),
    });
    const d = await res.json();
    setTrMsg(d.ok ? `${selectedSymbol} için ${buyTry} TL alım gönderildi.` : d.error);
    refreshTr();
  }

  async function rotateBuy() {
    setTrMsg('Rotasyon alımı yapılıyor...');
    const res = await fetch('/api/tr/rotate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol: selectedSymbol }),
    });
    const d = await res.json();
    setTrMsg(d.ok ? d.message : d.error);
    refreshTr();
  }

  async function marketSell(asset: string, qty: number) {
    const res = await fetch('/api/tr/sell', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol: asset, quantity: qty }),
    });
    const d = await res.json();
    setTrMsg(d.ok ? `${asset} satışı gönderildi.` : d.error);
    refreshTr();
  }

  async function cancelOrder(symbol: string, order_id: string) {
    await fetch('/api/tr/cancel', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ symbol, order_id }),
    });
    refreshTr();
  }

  async function sendQuestion(qText: string, sym?: string) {
    if (!qText.trim() || sending) return;
    setSending(true);
    setMsgs((prev) => [...prev, { role: 'user', symbol: sym ?? null, content: qText, created_at: 'şimdi' }]);
    try {
      const res = await fetch('/api/ai/ask', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ symbol: sym ?? selectedSymbol, question: qText }),
      });
      const data = await res.json();
      setMsgs((prev) => [
        ...prev,
        { role: 'assistant', symbol: sym ?? null, content: data.reply ?? 'Yanıt yok', created_at: 'şimdi' },
      ]);
      refreshAi();
    } finally {
      setSending(false);
    }
  }

  async function addLesson(e: FormEvent) {
    e.preventDefault();
    if (!newLesson.trim()) return;
    await fetch('/api/memory', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ layer: 'semantic', kind: 'lesson', symbol: selectedSymbol, content: newLesson.trim() }),
    });
    setNewLesson('');
    refreshAi();
  }

  async function deleteMem(id: number) {
    await fetch(`/api/memory/${id}`, { method: 'DELETE' });
    refreshAi();
  }

  async function reflectNow() {
    setSending(true);
    try {
      const res = await fetch('/api/ai/reflect', { method: 'POST' });
      const d = await res.json();
      setMsgs((prev) => [
        ...prev,
        { role: 'assistant', symbol: null, content: `🧠 Öz-Yansıtma Kuralı: ${d.rule}`, created_at: 'şimdi' },
      ]);
      refreshAi();
    } finally {
      setSending(false);
    }
  }

  return (
    <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
      {/* BİNANCE TR CANLI HESAP & EMİR */}
      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-3">
        <div className="flex items-center justify-between">
          <h2 className="text-xs font-bold text-[var(--text)] flex items-center gap-1.5">
            <Wallet className="w-4 h-4 text-[var(--gold)]" />
            BİNANCE TR CANLI HESAP & İŞLEM
          </h2>
          <button onClick={refreshTr} className="text-[var(--muted)] hover:text-[var(--text)] p-1">
            <RefreshCw className="w-3.5 h-3.5" />
          </button>
        </div>

        {!tr?.configured ? (
          <div className="rounded-md border border-[var(--border)] bg-[var(--bg)] p-3 text-xs text-[var(--muted)] flex items-center justify-between gap-2">
            <span>API anahtarı tanımlı değil. Ayarlar sekmesinden ekleyebilirsiniz.</span>
            <button
              onClick={() => setTab('settings')}
              className="rounded bg-[#F0B90B] px-2.5 py-1 text-xs font-semibold text-[#0B0E11]"
            >
              Ayarlar
            </button>
          </div>
        ) : tr.error ? (
          <p className="text-xs text-[var(--red)]">{tr.error}</p>
        ) : (
          <>
            <div className="flex items-center justify-between rounded-md bg-[var(--bg)] border border-[var(--border)] px-3 py-2 text-xs">
              <span className="text-[var(--muted)]">
                Serbest TRY: <strong className="text-[var(--green)] font-mono">{tr.free_try.toFixed(2)}</strong>
              </span>
              <span className="text-[var(--muted)]">
                Toplam Tahmini: <strong className="text-[var(--text)] font-mono">{tr.total_try_estimate.toFixed(2)} TL</strong>
              </span>
            </div>

            <form onSubmit={marketBuy} className="flex flex-wrap items-center gap-2">
              <input
                type="number"
                value={buyTry}
                onChange={(e) => setBuyTry(e.target.value)}
                className="w-24 rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm font-mono text-[var(--text)]"
              />
              <button
                type="submit"
                className="touch-target rounded bg-[#0ECB81] px-3 py-1.5 text-xs font-semibold text-[#0B0E11]"
              >
                {selectedSymbol} Al (TL)
              </button>
              <button
                type="button"
                onClick={rotateBuy}
                className="touch-target rounded bg-[#F0B90B] px-3 py-1.5 text-xs font-semibold text-[#0B0E11] flex items-center gap-1"
              >
                <Zap className="w-3.5 h-3.5" />
                Tümüyle Rotasyon Al
              </button>
            </form>

            {trMsg && <p className="text-xs text-[var(--gold)]">{trMsg}</p>}

            <div className="space-y-1.5 max-h-56 overflow-y-auto">
              {tr.balances.map((b) => (
                <div
                  key={b.asset}
                  className="flex items-center justify-between rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-xs"
                >
                  <div>
                    <span className="font-semibold text-[var(--text)]">{b.asset}</span>
                    <span className="ml-2 font-mono text-[var(--muted)]">{b.free.toFixed(4)}</span>
                  </div>
                  <div className="flex items-center gap-2">
                    <span className="font-mono text-[var(--text)]">{b.try_value.toFixed(0)} TL</span>
                    {b.asset !== 'TRY' && b.free > 0 && (
                      <button
                        onClick={() => marketSell(b.asset, b.free)}
                        className="rounded bg-[#F6465D] px-2 py-0.5 text-[10px] font-semibold text-white"
                      >
                        SAT
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>

            {tr.open_orders.length > 0 && (
              <div className="space-y-1">
                <div className="text-[11px] font-semibold text-[var(--muted)]">Açık Emirler</div>
                {tr.open_orders.map((o) => (
                  <div
                    key={o.order_id}
                    className="flex items-center justify-between rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1 text-[11px]"
                  >
                    <span>
                      {o.symbol} {o.side} · {o.price} ({o.orig_qty})
                    </span>
                    <button
                      onClick={() => cancelOrder(o.symbol, o.order_id)}
                      className="text-[var(--red)] font-semibold"
                    >
                      İptal
                    </button>
                  </div>
                ))}
              </div>
            )}
          </>
        )}
      </div>

      {/* SCANNER AI + KATMANLI VEKTÖREL HAFIZA */}
      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 flex flex-col h-[500px]">
        <div className="flex flex-wrap items-center justify-between gap-2 mb-2">
          <div className="flex items-center gap-1">
            {(
              [
                ['chat', 'Sohbet'],
                ['memory', `Vektörel Hafıza (${memories.length})`],
                ['preds', `Tahminler (${preds.length})`],
              ] as const
            ).map(([k, lbl]) => (
              <button
                key={k}
                onClick={() => setAiSubTab(k)}
                className={`rounded px-2.5 py-1 text-xs font-medium ${
                  aiSubTab === k ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold' : 'bg-[var(--subbar)] text-[var(--muted)]'
                }`}
              >
                {lbl}
              </button>
            ))}
          </div>
          <div className="flex items-center gap-1.5">
            {llmModels.length > 1 && (
              <select
                value={activeModel}
                onChange={(e) => switchActiveModel(e.target.value)}
                className="rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-[11px] text-[var(--text)]"
                title="Aktif LLM Modeli"
              >
                {llmModels.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            )}
            <button
              onClick={reflectNow}
              disabled={sending}
              className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[11px] text-[var(--gold)] flex items-center gap-1"
            >
              <Brain className="w-3.5 h-3.5" />
              Kendini Geliştir
            </button>
          </div>
        </div>

        {aiSubTab === 'chat' && (
          <>
            <div className="flex flex-wrap gap-1.5 mb-2">
              <button
                onClick={() => sendQuestion(`${selectedSymbol} için anlık kısa durum ve çıkış riski nedir?`, selectedSymbol)}
                className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[11px] text-[var(--text)]"
              >
                ⚡ Anlık Analiz ({selectedSymbol})
              </button>
              <button
                onClick={() => sendQuestion('Şu an en hızlı yükselme potansiyeli taşıyan top fırsatları kısaca özetle.')}
                className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2 py-1 text-[11px] text-[var(--text)]"
              >
                🔎 Fırsat Tara
              </button>
            </div>
            <div className="flex-1 overflow-y-auto space-y-2 pr-1">
              {msgs.map((m, idx) => (
                <div
                  key={idx}
                  className={`rounded-lg px-3 py-2 text-xs whitespace-pre-wrap ${
                    m.role === 'user'
                      ? 'bg-[#F0B90B]/15 text-[var(--text)] ml-6'
                      : 'bg-[var(--subbar)] text-[var(--text)] mr-6 border border-[var(--border)]'
                  }`}
                >
                  {m.content}
                </div>
              ))}
            </div>
            <form
              onSubmit={(e) => {
                e.preventDefault();
                const q = question;
                setQuestion('');
                sendQuestion(q, selectedSymbol);
              }}
              className="mt-2 flex items-center gap-2"
            >
              <input
                value={question}
                onChange={(e) => setQuestion(e.target.value)}
                placeholder="Kısa analiz sor..."
                className="flex-1 rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-sm text-[var(--text)] outline-none focus:border-[#F0B90B]"
              />
              <button
                type="submit"
                disabled={sending}
                className="touch-target rounded-md bg-[#F0B90B] px-3 py-2 text-xs font-semibold text-[#0B0E11] flex items-center gap-1"
              >
                <Send className="w-3.5 h-3.5" />
                Sor
              </button>
            </form>
          </>
        )}

        {aiSubTab === 'memory' && (
          <div className="flex-1 flex flex-col gap-2 overflow-hidden">
            <div className="flex gap-1.5">
              <input
                value={memQuery}
                onChange={(e) => setMemQuery(e.target.value)}
                placeholder="Vektör hafızada ara..."
                className="flex-1 rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm text-[var(--text)]"
              />
              <button onClick={refreshAi} className="rounded bg-[var(--subbar)] border border-[var(--border)] px-2.5 text-xs">
                Ara
              </button>
            </div>
            <div className="flex-1 overflow-y-auto space-y-1.5">
              {memories.map((m) => (
                <div
                  key={m.id}
                  className="rounded border border-[var(--border)] bg-[var(--bg)] p-2 text-xs flex items-start justify-between gap-2"
                >
                  <div>
                    <div className="flex items-center gap-1.5 text-[10px]">
                      <span className="rounded bg-[#F0B90B]/15 px-1.5 py-0.5 font-semibold text-[var(--gold)]">
                        {m.layer}
                      </span>
                      <span className="text-[var(--muted)]">{m.kind}</span>
                      {m.symbol && <span className="text-[var(--green)] font-semibold">{m.symbol}</span>}
                    </div>
                    <div className="mt-1 text-[var(--text)]">{m.content}</div>
                  </div>
                  <button onClick={() => deleteMem(m.id)} className="text-[var(--muted)] hover:text-[var(--red)] p-1">
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              ))}
            </div>
            <form onSubmit={addLesson} className="flex gap-1.5">
              <input
                value={newLesson}
                onChange={(e) => setNewLesson(e.target.value)}
                placeholder={`${selectedSymbol} için kalıcı ders ekle...`}
                className="flex-1 rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm text-[var(--text)]"
              />
              <button type="submit" className="rounded bg-[#0ECB81] px-3 text-xs font-semibold text-[#0B0E11]">
                Ekle
              </button>
            </form>
          </div>
        )}

        {aiSubTab === 'preds' && (
          <div className="flex-1 overflow-y-auto space-y-1.5">
            {preds.map((p) => (
              <div
                key={p.id}
                className="flex items-center justify-between rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-xs"
              >
                <div>
                  <span className="font-semibold text-[var(--text)]">{p.symbol}</span>
                  <span className="ml-2 text-[var(--muted)]">{p.direction} ({p.pred_pct >= 0 ? '+' : ''}{p.pred_pct.toFixed(2)}%)</span>
                </div>
                <span className={p.hit == null ? 'text-[var(--muted)]' : p.hit ? 'text-[var(--green)] font-semibold' : 'text-[var(--red)] font-semibold'}>
                  {p.hit == null ? 'Bekliyor' : p.hit ? 'İSABET' : 'KAÇTI'}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
