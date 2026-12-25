import { useEffect, useState } from 'react';
import { Download, X } from 'lucide-react';

interface BeforeInstallPromptEvent extends Event {
  prompt: () => Promise<void>;
  userChoice: Promise<{ outcome: 'accepted' | 'dismissed' }>;
}

export function PwaInstallBanner() {
  const [deferred, setDeferred] = useState<BeforeInstallPromptEvent | null>(null);
  const [iosHint, setIosHint] = useState(false);
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    const standalone =
      window.matchMedia('(display-mode: standalone)').matches ||
      (window.navigator as unknown as { standalone?: boolean }).standalone === true;
    if (standalone) return;

    const ua = window.navigator.userAgent.toLowerCase();
    const isIos = /iphone|ipad|ipod/.test(ua);
    if (isIos) setIosHint(true);

    const handler = (e: Event) => {
      e.preventDefault();
      setDeferred(e as BeforeInstallPromptEvent);
    };
    window.addEventListener('beforeinstallprompt', handler);
    return () => window.removeEventListener('beforeinstallprompt', handler);
  }, []);

  if (dismissed || (!deferred && !iosHint)) return null;

  async function install() {
    if (!deferred) return;
    await deferred.prompt();
    const res = await deferred.userChoice;
    if (res.outcome === 'accepted') setDeferred(null);
  }

  return (
    <div className="mx-3 mt-2 rounded-lg border border-[#F0B90B]/35 bg-[#F0B90B]/10 px-3 py-2 flex items-center justify-between gap-2 text-xs">
      <div className="flex items-center gap-2 text-[var(--text)]">
        <Download className="w-4 h-4 text-[var(--gold)] shrink-0" />
        {deferred ? (
          <span>Uygulamayı ana ekrana kurarak tam ekran ve anlık bildirimle kullanabilirsiniz.</span>
        ) : (
          <span>
            iPhone/iPad için Safari’de <strong>Paylaş</strong> → <strong>Ana Ekrana Ekle</strong> yapın.
          </span>
        )}
      </div>
      <div className="flex items-center gap-1.5 shrink-0">
        {deferred && (
          <button
            onClick={install}
            className="rounded-md bg-[#F0B90B] px-2.5 py-1 text-xs font-semibold text-[#0B0E11]"
          >
            Yükle
          </button>
        )}
        <button
          onClick={() => setDismissed(true)}
          aria-label="Kapat"
          className="p-1 text-[var(--muted)] hover:text-[var(--text)]"
        >
          <X className="w-4 h-4" />
        </button>
      </div>
    </div>
  );
}
