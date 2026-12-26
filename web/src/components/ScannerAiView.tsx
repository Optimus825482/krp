import { useEffect, useState, type FormEvent } from 'react';
import { Brain, Send, Trash2, X } from 'lucide-react';
import { useAppStore } from '../store';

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
  symbolOverride,
  onClose,
}: {
  embedded?: boolean;
  symbolOverride?: string;
  onClose?: () => void;
} = {}) {
  const storeSymbol = useAppStore((s) => s.selectedSymbol);
  const selectedSymbol = symbolOverride ?? storeSymbol;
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
    refreshAi();
  }, [selectedSymbol]);

  useEffect(() => {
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
      body: JSON.stringify({
        layer: 'semantic',
        kind: 'lesson',
        symbol: selectedSymbol,
        content: newLesson.trim(),
      }),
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
    <div
      className={`min-w-0 w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 flex flex-col ${
        embedded ? 'h-full min-h-[460px]' : 'h-[calc(100dvh-160px)] min-h-[460px]'
      }`}
    >
      {embedded && (
        <div className="flex items-center justify-between gap-2 pb-2 mb-2 border-b border-[var(--border)]">
          <div className="flex items-center gap-2 text-xs">
            <span className="font-bold text-[var(--gold)] tracking-wide">SCANNER AI</span>
            <span className="text-[11px] text-[var(--muted)]">{selectedSymbol}</span>
          </div>
          {onClose && (
            <button
              type="button"
              onClick={onClose}
              className="rounded border border-[var(--border)] bg-[var(--subbar)] p-1 text-[var(--muted)] hover:text-[var(--text)]"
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
            className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-[11px] text-[var(--gold)] flex items-center gap-1"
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
              onClick={() =>
                sendQuestion(`${selectedSymbol} için anlık kısa durum ve çıkış riski nedir?`, selectedSymbol)
              }
              className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-[11px] text-[var(--text)]"
            >
              ⚡ Anlık Analiz ({selectedSymbol})
            </button>
            <button
              onClick={() =>
                sendQuestion('Şu an en hızlı yükselme potansiyeli taşıyan top fırsatları kısaca özetle.')
              }
              className="rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-[11px] text-[var(--text)]"
            >
              🔎 Fırsat Tara
            </button>
          </div>
          <div className="flex-1 overflow-y-auto space-y-2.5 pr-1">
            {msgs.map((m, idx) => (
              <div
                key={idx}
                className={`rounded-lg px-3 py-2.5 text-xs ${
                  m.role === 'user'
                    ? 'bg-[#F0B90B]/15 text-[var(--text)] ml-8 whitespace-pre-wrap'
                    : 'bg-[var(--subbar)] text-[var(--text)] mr-4 border border-[var(--border)]'
                }`}
              >
                {m.role === 'user' ? m.content : <FormattedAiReply text={m.content} />}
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
              className="touch-target rounded-md bg-[#F0B90B] px-3.5 py-2 text-xs font-semibold text-[#0B0E11] flex items-center gap-1"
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
