import { useState } from 'react';

type Props = {
  mode: 'Paper' | 'Gerçek';
  value: number;
  free: number;
  disabled: boolean;
  save: (pct: number) => Promise<boolean>;
};

export function AllocationControl({ mode, value, free, disabled, save }: Props) {
  const [draft, setDraft] = useState<string | null>(null);
  const [message, setMessage] = useState('');
  const text = draft ?? String(value);
  const pct = Number(text.replace(',', '.'));
  const valid = /^\d+([.,]\d+)?$/.test(text) && Number.isFinite(pct) && pct >= 5 && pct <= 90;
  const edit = (s: string) => { setDraft(s); setMessage(''); };
  const amount = (Math.floor(free * pct) / 100).toLocaleString('tr-TR', { maximumFractionDigits: 2 });

  return (
    <div className="min-w-0 w-full text-xs text-[var(--muted)]">
      <div className="flex flex-wrap items-center gap-2">
        <label className="flex flex-wrap items-center gap-2">
          {mode} V4 · Serbest TL (%)
          <input className="min-h-11 w-20 rounded border border-[var(--border)] bg-[var(--bg)] px-2 text-right font-mono text-base text-[var(--text)]"
            inputMode="decimal" value={text} disabled={disabled} aria-invalid={!valid}
            onChange={e => edit(e.target.value)} />
        </label>
        <button type="button" className="min-h-11 rounded border border-[var(--border)] px-3 disabled:opacity-50"
          disabled={disabled} onClick={() => edit('50')}>Varsayılan %50</button>
        <button type="button" className="min-h-11 rounded bg-[var(--gold)] px-3 font-semibold text-black disabled:opacity-50"
          disabled={disabled || !valid || pct === value}
          onClick={async () => {
            const ok = await save(pct);
            if (ok) setDraft(null);
            setMessage(ok ? 'Oran kaydedildi.' : 'Oran kaydedilemedi.');
          }}>Oranı kaydet</button>
        <span role="status" className="tabular-nums">
          {valid ? `≈ ${amount} TL · Kayıtlı %${value} ${message}` : '%5 ile %90 arasında bir değer girin.'}
        </span>
      </div>
      <p className="mt-1 leading-relaxed">
        Her alımda kalan bakiye esas alınır. En az 250 TL.{' '}
        Düşüş beklenmez. İlk 30 saniyede ML15 en az %0,10 olmalı veya alış derinliği satışın en az iki katına ulaşmalı.{' '}
        Net %1 kârda yarısı satılır. %2 kârdan sonra zirveden 0,90 puan düşüş, %2 zarar veya 60 dakika dolması çıkış sinyali verir.
        {mode === 'Gerçek' && ' Yeni alımları kapatsanız da açık V4 işlemlerinin satış takibi sürer.'}
      </p>
    </div>
  );
}
