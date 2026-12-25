import { useEffect, useState, type FormEvent } from 'react';
import { Send, Wallet } from 'lucide-react';
import { useAppStore } from '../store';

interface TrAccountDto {
  configured: boolean;
  free_try: number;
  balances: Array<{ asset: string; free: number; locked: number }>;
  error: string | null;
}

interface AiMsg {
  role: string;
  symbol: string | null;
  content: string;
  created_at: string;
}

export function TrAiView() {
  const selectedSymbol = useAppStore((s) => s.selectedSymbol);
  const [tr, setTr] = useState<TrAccountDto | null>(null);
  const [msgs, setMsgs] = useState<AiMsg[]>([]);
  const [question, setQuestion] = useState('');
  const [sending, setSending] = useState(false);

  useEffect(() => {
    fetch('/api/tr/account')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => d && setTr(d));
    fetch('/api/ai/messages')
      .then((r) => (r.ok ? r.json() : []))
      .then((d) => Array.isArray(d) && setMsgs(d));
  }, []);

  async function askAi(e: FormEvent) {
    e.preventDefault();
    if (!question.trim() || sending) return;
    setSending(true);
    const q = question.trim();
    setQuestion('');
    setMsgs((prev) => [
      ...prev,
      { role: 'user', symbol: selectedSymbol, content: q, created_at: 'şimdi' },
    ]);
    try {
      const res = await fetch('/api/ai/ask', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ symbol: selectedSymbol, question: q }),
      });
      const data = await res.json();
      setMsgs((prev) => [
        ...prev,
        { role: 'assistant', symbol: selectedSymbol, content: data.reply ?? 'Yanıt yok', created_at: 'şimdi' },
      ]);
    } finally {
      setSending(false);
    }
  }

  return (
    <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
      {/* Binance TR Bakiye */}
      <div className="rounded-lg border border-[#232A35] bg-[#12161C] p-3">
        <div className="flex items-center justify-between mb-2">
          <h2 className="text-xs font-bold text-[#EAECEF] flex items-center gap-1.5">
            <Wallet className="w-4 h-4 text-[#F0B90B]" />
            BİNANCE TR HESAP
          </h2>
          {tr?.configured && (
            <span className="font-mono text-xs font-semibold text-[#0ECB81]">
              Serbest TRY: {tr.free_try.toFixed(2)}
            </span>
          )}
        </div>
        {!tr?.configured ? (
          <p className="text-xs text-[#848E9C]">
            Canlı Binance TR bakiyesi için <code>.env</code> içine <code>BINANCE_TR_API_KEY</code> ve{' '}
            <code>BINANCE_TR_API_SECRET</code> ekleyin.
          </p>
        ) : tr.error ? (
          <p className="text-xs text-[#F6465D]">{tr.error}</p>
        ) : (
          <div className="space-y-1.5 max-h-72 overflow-y-auto">
            {tr.balances.map((b) => (
              <div
                key={b.asset}
                className="flex items-center justify-between rounded border border-[#232A35] bg-[#0B0E11] px-2.5 py-1.5 text-xs"
              >
                <span className="font-semibold text-[#EAECEF]">{b.asset}</span>
                <span className="font-mono text-[#848E9C]">
                  {b.free.toFixed(4)} {b.locked > 0 ? `(Kilitli: ${b.locked.toFixed(4)})` : ''}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Scanner AI */}
      <div className="rounded-lg border border-[#232A35] bg-[#12161C] p-3 flex flex-col h-[420px]">
        <div className="text-xs font-bold text-[#EAECEF] mb-2">
          SCANNER AI — Kısa Piyasa Özeti ({selectedSymbol})
        </div>
        <div className="flex-1 overflow-y-auto space-y-2 pr-1">
          {msgs.length === 0 && (
            <p className="text-xs text-[#848E9C]">
              Anlık top fırsatlar veya seçili sembol hakkında kısa ve net durum sorabilirsiniz.
            </p>
          )}
          {msgs.map((m, idx) => (
            <div
              key={idx}
              className={`rounded-lg px-3 py-2 text-xs whitespace-pre-wrap ${
                m.role === 'user'
                  ? 'bg-[#F0B90B]/15 text-[#EAECEF] ml-6'
                  : 'bg-[#171C24] text-[#EAECEF] mr-6 border border-[#232A35]'
              }`}
            >
              {m.content}
            </div>
          ))}
        </div>
        <form onSubmit={askAi} className="mt-2 flex items-center gap-2">
          <input
            value={question}
            onChange={(e) => setQuestion(e.target.value)}
            placeholder="Kısa analiz sor..."
            enterKeyHint="send"
            className="flex-1 rounded-md border border-[#232A35] bg-[#0B0E11] px-3 py-2 text-sm text-[#EAECEF] outline-none focus:border-[#F0B90B]"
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
      </div>
    </div>
  );
}
