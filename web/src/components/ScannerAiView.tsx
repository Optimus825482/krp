import { useEffect, useRef, useState, type FormEvent } from 'react';
import { Bot, Brain, MessageSquarePlus, RefreshCw, Send, Trash2, X } from 'lucide-react';
import { useAppStore } from '../store';

function fmtPrice(p?: number): string {
  if (!p || !Number.isFinite(p)) return '';
  if (p >= 100) return p.toFixed(2);
  if (p >= 1) return p.toFixed(4);
  return p.toFixed(6);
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

export function ScannerAiView({
  embedded = false,
  floating = false,
  symbolOverride,
  onClose,
}: {
  embedded?: boolean;
  floating?: boolean;
  symbolOverride?: string;
  onClose?: () => void;
} = {}) {
  const storeSymbol = useAppStore((s) => s.selectedSymbol);
  const livePrices = useAppStore((s) => s.livePrices);
  const snapshot = useAppStore((s) => s.snapshot);
  const [scopeSymbol, setScopeSymbol] = useState<string | null>(null);
  const [symDraft, setSymDraft] = useState('');
  const [allSymbols, setAllSymbols] = useState<string[]>([]);
  const activeSymbol: string | null =
    embedded || floating ? (symbolOverride ?? storeSymbol) : scopeSymbol;
  const livePrice = activeSymbol
    ? (livePrices[activeSymbol] ??
      snapshot?.rows.find((r) => r.symbol === activeSymbol)?.last_price)
    : undefined;
  const [aiSubTab, setAiSubTab] = useState<'chat' | 'memory' | 'preds'>('chat');
  const [msgs, setMsgs] = useState<AiMsg[]>([]);
  const [memories, setMemories] = useState<MemoryItem[]>([]);
  const [preds, setPreds] = useState<PredictionItem[]>([]);
  const [memQuery, setMemQuery] = useState('');
  const [newLesson, setNewLesson] = useState('');
  const [question, setQuestion] = useState('');
  const [sending, setSending] = useState(false);
  const [aiError, setAiError] = useState<string | null>(null);
  const [llmModels, setLlmModels] = useState<string[]>([]);
  const [activeModel, setActiveModel] = useState('');
  const messagesEndRef = useRef<HTMLDivElement | null>(null);
  const prevSymbolRef = useRef<string | null>(null);

  async function refreshAi() {
    const symParam = activeSymbol ? `&symbol=${encodeURIComponent(activeSymbol)}` : '';
    const [mRes, memRes, pRes] = await Promise.all([
      fetch('/api/ai/messages'),
      fetch(`/api/memory?q=${encodeURIComponent(memQuery)}${symParam}`),
      fetch('/api/predictions'),
    ]);
    if (mRes.ok) setMsgs(await mRes.json());
    if (memRes.ok) setMemories(await memRes.json());
    if (pRes.ok) setPreds(await pRes.json());
  }

  useEffect(() => {
    refreshAi();
  }, [activeSymbol]);

  useEffect(() => {
    if (embedded || floating) return;
    fetch('/api/symbols')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => {
        if (d && Array.isArray(d.symbols)) setAllSymbols(d.symbols);
      })
      .catch(() => {});
  }, [embedded, floating]);

  useEffect(() => {
    if (!floating || !activeSymbol) {
      prevSymbolRef.current = activeSymbol;
      return;
    }
    if (prevSymbolRef.current && prevSymbolRef.current !== activeSymbol) {
      setMsgs((prev) => [
        ...prev,
        {
          role: 'assistant',
          symbol: activeSymbol,
          content: `Grafikte **${activeSymbol}** sembolüne geçtin. Bu coin için ne öğrenmek istersin?`,
          created_at: 'şimdi',
        },
      ]);
    }
    prevSymbolRef.current = activeSymbol;
  }, [floating, activeSymbol]);

  useEffect(() => {
    messagesEndRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [msgs.length, sending, aiSubTab]);

  useEffect(() => {
    fetch('/api/settings')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => {
        if (!d) return;
        if (Array.isArray(d.llm_models)) setLlmModels(d.llm_models);
        if (d.llm_model) setActiveModel(d.llm_model);
      });
  }, []);

  async function switchActiveModel(m: string) {
    const prevModel = activeModel;
    setActiveModel(m);
    setAiError(null);
    try {
      const res = await fetch('/api/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ llm_model: m }),
      });
      if (!res.ok) {
        const errData = await res.json().catch(() => null);
        setActiveModel(prevModel);
        setAiError(errData?.error || `Model değiştirilemedi (HTTP ${res.status}).`);
      }
    } catch {
      setActiveModel(prevModel);
      setAiError('Model değiştirilirken sunucuya ulaşılamadı.');
    }
  }

  async function startNewChat() {
    if (sending) return;
    if (!window.confirm('Mevcut sohbet geçmişi silinsin mi?')) return;
    setAiError(null);
    try {
      const res = await fetch('/api/ai/messages', { method: 'DELETE' });
      if (!res.ok) {
        const errData = await res.json().catch(() => null);
        setAiError(errData?.error || `Sohbet temizlenemedi (HTTP ${res.status}).`);
        return;
      }
      setMsgs([]);
    } catch {
      setAiError('Sohbet temizlenirken sunucuya ulaşılamadı.');
    }
  }

  async function sendQuestion(qText: string, sym?: string | null) {
    if (!qText.trim() || sending) return;
    const targetSym = sym === undefined ? activeSymbol : sym;
    setAiError(null);
    setSending(true);
    setMsgs((prev) => [
      ...prev,
      { role: 'user', symbol: targetSym ?? null, content: qText, created_at: 'şimdi' },
    ]);
    try {
      const res = await fetch('/api/ai/ask', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ symbol: targetSym ?? null, question: qText }),
      });
      const data = await res.json().catch(() => null);
      if (!res.ok || data?.ok === false) {
        setAiError(data?.error || `AI yanıtı alınamadı (HTTP ${res.status}).`);
        return;
      }
      setMsgs((prev) => [
        ...prev,
        { role: 'assistant', symbol: targetSym ?? null, content: data?.reply ?? 'Yanıt yok', created_at: 'şimdi' },
      ]);
      void refreshAi();
    } catch {
      setAiError('AI sunucusuna ulaşılamadı. Lütfen tekrar deneyin.');
    } finally {
      setSending(false);
    }
  }

  async function addLesson(e: FormEvent) {
    e.preventDefault();
    if (!newLesson.trim()) return;
    setAiError(null);
    try {
      const res = await fetch('/api/memory', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          layer: 'semantic',
          kind: 'lesson',
          symbol: activeSymbol ?? 'GENEL',
          content: newLesson.trim(),
        }),
      });
      if (!res.ok) {
        const errData = await res.json().catch(() => null);
        setAiError(errData?.error || `Ders kaydedilemedi (HTTP ${res.status}).`);
        return;
      }
      setNewLesson('');
      void refreshAi();
    } catch {
      setAiError('Ders eklenirken sunucuya ulaşılamadı.');
    }
  }

  async function deleteMem(id: number) {
    setAiError(null);
    try {
      const res = await fetch(`/api/memory/${id}`, { method: 'DELETE' });
      if (!res.ok) {
        const errData = await res.json().catch(() => null);
        setAiError(errData?.error || `Hafıza kaydı silinemedi (HTTP ${res.status}).`);
        return;
      }
      void refreshAi();
    } catch {
      setAiError('Hafıza kaydı silinirken sunucuya ulaşılamadı.');
    }
  }

  async function reflectNow() {
    setAiError(null);
    setSending(true);
    try {
      const res = await fetch('/api/ai/reflect', { method: 'POST' });
      const d = await res.json().catch(() => null);
      if (!res.ok || d?.ok === false) {
        setAiError(d?.error || `Öz-yansıtma başarısız oldu (HTTP ${res.status}).`);
        return;
      }
      setMsgs((prev) => [
        ...prev,
        { role: 'assistant', symbol: null, content: `🧠 Öz-Yansıtma Kuralı: ${d?.rule ?? 'Üretilemedi'}`, created_at: 'şimdi' },
      ]);
      void refreshAi();
    } catch {
      setAiError('Öz-yansıtma sırasında sunucuya ulaşılamadı.');
    } finally {
      setSending(false);
    }
  }

  return (
    <div
      className={`min-w-0 w-full flex flex-col ${
        floating
          ? 'h-full bg-[var(--surface)] p-3'
          : embedded
            ? 'h-full min-h-[460px] rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3'
            : 'h-[calc(100dvh-160px)] min-h-[460px] rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3'
      }`}
    >
      {floating ? (
        <div className="flex items-center justify-between gap-2 pb-2.5 mb-2 border-b border-[var(--border)]">
          <div className="flex items-center gap-2 min-w-0">
            <span className="w-7 h-7 rounded-lg bg-[#0ECB81]/15 border border-[#0ECB81]/40 text-[var(--green)] flex items-center justify-center shrink-0">
              <Bot className="w-4 h-4" />
            </span>
            <div className="min-w-0">
              <div className="flex items-center gap-1.5 text-xs font-bold text-[var(--text)]">
                <span className="truncate">{activeSymbol ?? 'GENEL PİYASA'}</span>
                {livePrice != null && (
                  <span className="font-mono text-[var(--green)]">₺{fmtPrice(livePrice)}</span>
                )}
              </div>
              <div className="text-[10px] text-[var(--muted)] truncate">
                Grafik Asistanı · Scanner AI
              </div>
            </div>
          </div>
          <div className="flex items-center gap-1 shrink-0">
            <button
              type="button"
              onClick={() => void startNewChat()}
              disabled={sending}
              className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] p-1.5 text-[var(--gold)] hover:text-[var(--text)]"
              title="Yeni Sohbet"
              aria-label="Yeni Sohbet"
            >
              <MessageSquarePlus className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              onClick={() => void refreshAi()}
              className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] p-1.5 text-[var(--muted)] hover:text-[var(--text)]"
              title="Sohbeti yenile"
              aria-label="Sohbeti yenile"
            >
              <RefreshCw className="w-3.5 h-3.5" />
            </button>
            {onClose && (
              <button
                type="button"
                onClick={onClose}
                className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] p-1.5 text-[var(--muted)] hover:text-[var(--text)]"
                aria-label="Asistanı kapat"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            )}
          </div>
        </div>
      ) : (
        <>
          {embedded && (
            <div className="flex items-center justify-between gap-2 pb-2 mb-2 border-b border-[var(--border)]">
              <div className="flex items-center gap-2 text-xs">
                <span className="font-bold text-[var(--gold)] tracking-wide">SCANNER AI</span>
                <span className="text-[11px] font-semibold text-[var(--text)]">{activeSymbol ?? 'GENEL'}</span>
                {livePrice != null && (
                  <span className="font-mono text-[11px] text-[var(--green)]">₺{fmtPrice(livePrice)}</span>
                )}
              </div>
              {onClose && (
                <button
                  type="button"
                  onClick={onClose}
                  className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)]"
                  aria-label="Kapat"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              )}
            </div>
          )}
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
                  type="button"
                  key={k}
                  onClick={() => setAiSubTab(k)}
                  className={`touch-target rounded px-3 py-1 text-xs font-medium ${
                    aiSubTab === k
                      ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                      : 'bg-[var(--subbar)] text-[var(--muted)]'
                  }`}
                >
                  {lbl}
                </button>
              ))}
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {!embedded && (
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    const s = symDraft.trim().toUpperCase();
                    if (!s) {
                      setScopeSymbol(null);
                    } else {
                      setScopeSymbol(s.endsWith('TRY') ? s : `${s}TRY`);
                      setSymDraft('');
                    }
                  }}
                  className="inline-flex items-center gap-1"
                >
                  <button
                    type="button"
                    onClick={() => setScopeSymbol(null)}
                    className={`touch-target rounded border px-2 py-1 text-[11px] font-semibold ${
                      activeSymbol === null
                        ? 'border-[#0ECB81] bg-[#0ECB81]/15 text-[var(--green)]'
                        : 'border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
                    }`}
                  >
                    Genel Piyasa
                  </button>
                  {activeSymbol && (
                    <span className="inline-flex items-center gap-1 rounded border border-[#F0B90B]/50 bg-[#F0B90B]/15 px-2 py-1 text-[11px] font-semibold text-[var(--gold)]">
                      {activeSymbol}
                      {livePrice != null && (
                        <span className="font-mono text-[var(--green)]">₺{fmtPrice(livePrice)}</span>
                      )}
                      <button
                        type="button"
                        onClick={() => setScopeSymbol(null)}
                        aria-label="Sembol kilidini kaldır"
                        className="hover:text-[var(--text)]"
                      >
                        <X className="w-3 h-3" />
                      </button>
                    </span>
                  )}
                  <input
                    list="ai-symbols-list"
                    value={symDraft}
                    onChange={(e) => setSymDraft(e.target.value.toUpperCase())}
                    placeholder="Sembol seç..."
                    className="w-24 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-[11px] text-[var(--text)] outline-none focus:border-[#F0B90B]"
                  />
                  <datalist id="ai-symbols-list">
                    {allSymbols.map((s) => (
                      <option key={s} value={s} />
                    ))}
                  </datalist>
                </form>
              )}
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
                type="button"
                onClick={() => void startNewChat()}
                disabled={sending}
                className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-[11px] text-[var(--text)] flex items-center gap-1"
              >
                <MessageSquarePlus className="w-3.5 h-3.5 text-[var(--gold)]" />
                Yeni Sohbet
              </button>
              <button
                type="button"
                onClick={reflectNow}
                disabled={sending}
                className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-[11px] text-[var(--gold)] flex items-center gap-1"
              >
                <Brain className="w-3.5 h-3.5" />
                Kendini Geliştir
              </button>
            </div>
          </div>
        </>
      )}

      {(floating || aiSubTab === 'chat') && (
        <>
          {aiError && (
            <div
              role="alert"
              className="mb-2 rounded-lg border border-[#F6465D]/40 bg-[#F6465D]/15 px-3 py-2 text-xs text-[var(--red)] flex items-center justify-between gap-2"
            >
              <span>{aiError}</span>
              <button type="button" onClick={() => setAiError(null)} aria-label="Hata mesajını kapat">
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          )}
          <div className="flex-1 overflow-y-auto overscroll-contain space-y-2.5 pr-1">
            {msgs.map((m, idx) => (
              <div
                key={idx}
                className={`rounded-lg px-3 py-2.5 text-xs ${
                  m.role === 'user'
                    ? 'bg-[#F0B90B]/15 text-[var(--text)] ml-8 whitespace-pre-wrap'
                    : 'bg-[var(--subbar)] text-[var(--text)] mr-2 border border-[var(--border)]'
                }`}
              >
                {m.role === 'user' ? m.content : <FormattedAiReply text={m.content} />}
              </div>
            ))}
            {sending && (
              <div
                role="status"
                className="rounded-lg px-3 py-2 text-xs bg-[var(--subbar)] text-[var(--muted)] border border-[var(--border)] mr-8"
              >
                Analiz hazırlanıyor…
              </div>
            )}
            <div ref={messagesEndRef} />
          </div>

          <div className="mt-2 pt-2 border-t border-[var(--border)] space-y-2">
            <div className="flex items-center gap-1.5 overflow-x-auto pb-0.5">
              {(activeSymbol
                ? ([
                    ['📊 Genel Durum', `${activeSymbol} için anlık genel durum ve yapı nedir?`, activeSymbol],
                    ['🎯 Tahmin Motoru', `${activeSymbol} için ML 15dk tahmin, olasılıklar ve yön beklentisi nedir?`, activeSymbol],
                    ['🧱 Likidite & Duvar', `${activeSymbol} emir defteri duvarları, spread ve alıcı/satıcı dengesi nasıl?`, activeSymbol],
                    ['🛡️ Risk & Çıkış', `${activeSymbol} için kritik destek, stop seviyesi ve çıkış riski nedir?`, activeSymbol],
                    ['🔎 Fırsat Tara', 'Fırsat panosundan en kısa sürede en hızlı ve en çok yükselecek ilk 3 sembolü 30SN + M1 PATLAMA skoruna göre sırala; her biri için gerekçe, risk ve geçersizleşme seviyesi yaz.', null],
                  ] as const)
                : ([
                    ['🔎 Fırsat Tara', 'Fırsat panosundan en kısa sürede en hızlı ve en çok yükselecek ilk 3 sembolü 30SN + M1 PATLAMA skoruna göre sırala; her biri için gerekçe, risk ve geçersizleşme seviyesi yaz.', null],
                    ['📈 Piyasa Özeti', 'Genel TRY piyasası momentumu, likidasyon akışı ve öne çıkan pariteler neler?', null],
                    ['💥 Short Liq Taraması', 'Short likidasyonu biriken ve kırılıma yakın pariteleri özetle.', null],
                    ['💼 10K Paper Durumu', '10K otonom paper portföyü ve piyasa risk iştahı şu an nasıl?', null],
                  ] as const)
              ).map(([label, prompt, sym]) => (
                <button
                  key={label}
                  type="button"
                  disabled={sending}
                  onClick={() => void sendQuestion(prompt, sym)}
                  className="shrink-0 touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1.5 text-[11px] font-medium text-[var(--text)] hover:border-[#F0B90B]/60 disabled:opacity-50"
                >
                  {label}
                </button>
              ))}
            </div>

            <form
              onSubmit={(e) => {
                e.preventDefault();
                const q = question;
                setQuestion('');
                void sendQuestion(q);
              }}
              className="flex items-center gap-2"
            >
              <input
                value={question}
                onChange={(e) => setQuestion(e.target.value)}
                placeholder={
                  activeSymbol
                    ? `${activeSymbol} hakkında bir soru sor...`
                    : 'Piyasa veya bir sembol hakkında sor (ör. BTCTRY nasıl?)...'
                }
                enterKeyHint="send"
                className="flex-1 min-w-0 rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-sm text-[var(--text)] outline-none focus:border-[#F0B90B]"
              />
              <button
                type="submit"
                disabled={sending}
                className="touch-target rounded-md bg-[#F0B90B] px-3.5 py-2 text-xs font-semibold text-[#0B0E11] flex items-center gap-1 disabled:opacity-50"
              >
                <Send className="w-3.5 h-3.5" />
                Gönder
              </button>
            </form>
          </div>
        </>
      )}

      {aiSubTab === 'memory' && (
        <div className="flex-1 flex flex-col gap-2 overflow-hidden">
          {aiError && (
            <div
              role="alert"
              className="rounded-lg border border-[#F6465D]/40 bg-[#F6465D]/15 px-3 py-2 text-xs text-[var(--red)] flex items-center justify-between gap-2"
            >
              <span>{aiError}</span>
              <button type="button" onClick={() => setAiError(null)} aria-label="Hata mesajını kapat">
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          )}
          <div className="flex gap-1.5">
            <input
              value={memQuery}
              onChange={(e) => setMemQuery(e.target.value)}
              placeholder="Vektör hafızada ara..."
              className="flex-1 rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1.5 text-sm text-[var(--text)]"
            />
            <button onClick={refreshAi} className="rounded bg-[var(--subbar)] border border-[var(--border)] px-3 text-xs">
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
              placeholder={`${activeSymbol ?? 'GENEL'} için kalıcı ders ekle...`}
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
                <span className="ml-2 text-[var(--muted)]">
                  {p.direction} ({p.pred_pct >= 0 ? '+' : ''}
                  {p.pred_pct.toFixed(2)}%)
                </span>
              </div>
              <span
                className={
                  p.hit == null
                    ? 'text-[var(--muted)]'
                    : p.hit
                      ? 'text-[var(--green)] font-semibold'
                      : 'text-[var(--red)] font-semibold'
                }
              >
                {p.hit == null ? 'Bekliyor' : p.hit ? 'İSABET' : 'KAÇTI'}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function renderInlineFormatted(raw: string) {
  const clean = raw.replace(/`([^`]+)`/g, '$1');
  const tokens = clean.split(/(\*\*[^*]+\*\*|[+-]?\d+(?:[.,]\d+)?%)/g);
  return tokens.map((tok, i) => {
    if (!tok) return null;
    if (tok.startsWith('**') && tok.endsWith('**') && tok.length > 4) {
      return (
        <strong key={i} className="font-semibold text-[var(--text)]">
          {tok.slice(2, -2)}
        </strong>
      );
    }
    if (/^\+\d+(?:[.,]\d+)?%$/.test(tok)) {
      return (
        <span key={i} className="font-mono font-semibold text-[var(--green)]">
          {tok}
        </span>
      );
    }
    if (/^-\d+(?:[.,]\d+)?%$/.test(tok)) {
      return (
        <span key={i} className="font-mono font-semibold text-[var(--red)]">
          {tok}
        </span>
      );
    }
    return <span key={i}>{tok}</span>;
  });
}

function classifySection(line: string): {
  badge?: string;
  badgeCls: string;
  borderCls: string;
  body: string;
} {
  const stripped = line.replace(/^[-•*]\s+/, '').trim();
  const m = stripped.match(/^\*{0,2}([^:*]+?)\*{0,2}:\s*\*{0,2}\s*(.+)$/);
  if (!m) {
    return { badgeCls: '', borderCls: '', body: stripped };
  }
  const label = m[1].replace(/\*\*/g, '').trim();
  let rest = m[2].replace(/^\*\*|\*\*$/g, '').trim();
  const boldCount = (rest.match(/\*\*/g) ?? []).length;
  if (boldCount % 2 === 1) {
    rest = rest.replace(/\*\*/g, '').trim();
  }
  const low = label.toLowerCase();
  if (low.includes('risk') || low.includes('çıkış') || low.includes('tehlike')) {
    return {
      badge: label,
      badgeCls: 'bg-[#F6465D]/15 text-[var(--red)]',
      borderCls: 'border-l-2 border-[#F6465D]',
      body: rest,
    };
  }
  if (low.includes('karar') || low.includes('net') || low.includes('eylem')) {
    return {
      badge: label,
      badgeCls: 'bg-[#F0B90B]/20 text-[var(--gold)]',
      borderCls: 'border-l-2 border-[#F0B90B]',
      body: rest,
    };
  }
  if (low.includes('yön') || low.includes('trend')) {
    return {
      badge: label,
      badgeCls: 'bg-[#0ECB81]/15 text-[var(--green)]',
      borderCls: 'border-l-2 border-[#0ECB81]',
      body: rest,
    };
  }
  if (low.includes('ml') || low.includes('hafıza') || low.includes('duvar') || low.includes('likidite')) {
    return {
      badge: label,
      badgeCls: 'bg-sky-500/15 text-sky-400',
      borderCls: 'border-l-2 border-sky-400',
      body: rest,
    };
  }
  return {
    badge: label,
    badgeCls: 'bg-[var(--bg)] text-[var(--muted)]',
    borderCls: 'border-l-2 border-[var(--border)]',
    body: rest,
  };
}

function FormattedAiReply({ text }: { text: string }) {
  const lines = text
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l.length > 0);

  return (
    <div className="space-y-1.5 leading-relaxed">
      {lines.map((line, i) => {
        const isBullet = /^[-•*]\s+/.test(line);
        if (i === 0 && !isBullet) {
          const titleClean = line.replace(/\*\*/g, '');
          return (
            <div
              key={i}
              className="text-xs font-bold text-[var(--gold)] border-b border-[var(--border)] pb-1 mb-1"
            >
              {titleClean}
            </div>
          );
        }
        const sec = classifySection(line);
        if (sec.badge) {
          return (
            <div key={i} className={`pl-2 py-0.5 rounded-r bg-[var(--bg)]/40 ${sec.borderCls}`}>
              <span className={`inline-block rounded px-1.5 py-0.5 text-[10px] font-bold mr-1.5 ${sec.badgeCls}`}>
                {sec.badge}
              </span>
              <span className="text-[var(--text)]">{renderInlineFormatted(sec.body)}</span>
            </div>
          );
        }
        return (
          <div key={i} className="text-[var(--text)]">
            {renderInlineFormatted(sec.body)}
          </div>
        );
      })}
    </div>
  );
}
