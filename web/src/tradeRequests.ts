type TradePath =
  | '/api/tr/buy'
  | '/api/tr/limit-buy'
  | '/api/tr/limit-sell'
  | '/api/tr/stop-limit-sell'
  | '/api/tr/oco-sell'
  | '/api/tr/rotate';

type TradePayload = { symbol: string } & Record<string, string | number>;

interface ApiResult {
  ok?: boolean;
  pending?: boolean;
  message?: string;
  error?: string;
}

const pendingIds = new Map<string, string>();
let sending = false;

export async function postTrAction(path: string, body: object) {
  const response = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  const result: ApiResult | null = await response.json().catch(() => null);
  return { response, result };
}

function rememberRequest(key: string): string {
  let id = pendingIds.get(key);
  try {
    id ??= sessionStorage.getItem(key) ?? undefined;
  } catch {
    // Use the in-memory ID if session storage is unavailable.
  }
  id ??= Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('');
  pendingIds.set(key, id);
  try {
    sessionStorage.setItem(key, id);
  } catch {
    // A browser without storage still shares the ID between views.
  }
  return id;
}

function clearRequest(key: string) {
  pendingIds.delete(key);
  try {
    sessionStorage.removeItem(key);
  } catch {
    // The in-memory ID has already been cleared.
  }
}

export async function sendTrade(path: TradePath, body: TradePayload, successMessage: string) {
  if (sending) return { ok: false, text: 'Bir işlem gönderiliyor. Sonucu bekleyin.' };
  sending = true;
  const key = `tr:request:${path}:${JSON.stringify(body)}`;
  const unknownText = 'İşlem sonucu doğrulanamadı. Aynı emirle tekrar deneyerek sonucu kontrol edin.';
  try {
    const request_id = rememberRequest(key);
    const { response, result } = await postTrAction(path, { ...body, request_id });
    if (result?.pending || response.status >= 500 || typeof result?.ok !== 'boolean') {
      return { ok: false, text: result?.error || unknownText };
    }
    clearRequest(key);
    return response.ok && result.ok
      ? { ok: true, text: result.message || successMessage }
      : { ok: false, text: result.error || 'İşlem başarısız.' };
  } catch {
    return { ok: false, text: unknownText };
  } finally {
    sending = false;
  }
}

export function confirmRotation(symbol: string): boolean {
  if (sending) return false;
  return window.confirm(
    `${symbol} için rotasyon yapılsın mı? Açık emirler iptal edilecek, mevcut pozisyonlar satılacak ve kullanılabilir TRY ile ${symbol} alınacak.`,
  );
}

export function sendRotation(symbol: string) {
  return sendTrade('/api/tr/rotate', { symbol }, `${symbol} rotasyonu tamamlandı.`);
}
