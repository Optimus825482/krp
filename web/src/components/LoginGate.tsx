import { useState, type FormEvent } from 'react';
import { Lock } from 'lucide-react';

interface Props {
  onSuccess: () => void;
}

export function LoginGate({ onSuccess }: Props) {
  const [pin, setPin] = useState('');
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!pin.trim() || busy) return;
    setBusy(true);
    setErr(null);
    try {
      const res = await fetch('/api/auth/login', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ pin: pin.trim() }),
      });
      if (!res.ok) {
        const data = await res.json().catch(() => ({}));
        setErr(data.error || 'Geçersiz PIN');
        return;
      }
      onSuccess();
    } catch {
      setErr('Sunucuya bağlanılamadı');
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="app-shell flex items-center justify-center p-4 bg-[var(--bg)]">
      <form
        onSubmit={submit}
        className="w-full max-w-sm rounded-xl border border-[var(--border)] bg-[var(--surface)] p-6 shadow-2xl"
      >
        <div className="flex items-center gap-3 mb-4">
          <div className="h-10 w-10 rounded-lg bg-[#F0B90B]/15 text-[var(--gold)] flex items-center justify-center">
            <Lock className="w-5 h-5" />
          </div>
          <div>
            <h1 className="text-base font-bold text-[var(--text)]">Crypto Scanner Pro</h1>
            <p className="text-xs text-[var(--muted)]">VPS Erişim PIN Doğrulaması</p>
          </div>
        </div>

        <label className="block text-xs font-medium text-[var(--muted)] mb-1.5" htmlFor="pin-input">
          Erişim PIN Kodu
        </label>
        <input
          id="pin-input"
          type="password"
          inputMode="numeric"
          autoComplete="current-password"
          enterKeyHint="go"
          value={pin}
          onChange={(e) => setPin(e.target.value)}
          placeholder="••••"
          className="w-full rounded-lg border border-[var(--border)] bg-[var(--bg)] px-3.5 py-2.5 text-base text-[var(--text)] outline-none focus:border-[#F0B90B]"
        />

        {err && <p className="mt-2.5 text-xs font-medium text-[var(--red)]">{err}</p>}

        <button
          type="submit"
          disabled={busy}
          className="touch-target mt-4 w-full rounded-lg bg-[#F0B90B] px-4 py-2.5 text-sm font-semibold text-[#0B0E11] disabled:opacity-50"
        >
          {busy ? 'Doğrulanıyor...' : 'Giriş Yap'}
        </button>
      </form>
    </div>
  );
}
