import { parseRotationPreview, type RotationPreview } from './lib/rotationPlan.ts';

export function getAccountPayloadError(d: unknown): string | null {
  if (!d || typeof d !== 'object' || Array.isArray(d)) {
    return 'hesap (geçersiz JSON)';
  }
  const acct = d as {
    configured?: unknown;
    error?: unknown;
    balances?: unknown;
    open_orders?: unknown;
  };
  if (acct.configured !== true) {
    return 'hesap yapılandırılmamış';
  }
  if (typeof acct.error === 'string' && acct.error.trim().length > 0) {
    return `hesap hatası: ${acct.error.trim()}`;
  }
  if (!Array.isArray(acct.balances) || !Array.isArray(acct.open_orders)) {
    return 'hesap (eksik bakiye/emir verisi)';
  }
  return null;
}

type TradePath =
  | '/api/tr/buy'
  | '/api/tr/sell'
  | '/api/tr/limit-buy'
  | '/api/tr/limit-sell'
  | '/api/tr/stop-limit-sell'
  | '/api/tr/oco-sell'
  | '/api/tr/rotate';

type TradePayload = { symbol: string } & Record<string, string | number>;

interface ApiResult {
  ok?: boolean;
  pending?: boolean;
  terminal?: boolean;
  plan_changed?: boolean;
  message?: string;
  error?: string;
  order_status?: string;
  status?: string;
  executed_qty?: number | string;
  order_remaining_qty?: number | string;
  remaining_qty?: number | string;
  order_id?: string | number;
  request_id?: string;
  data?: {
    orderId?: string | number;
    order_id?: string | number;
    status?: string;
    orderStatus?: string;
    executedQty?: number | string;
    executed_qty?: number | string;
    origQty?: number | string;
    orig_qty?: number | string;
    orderRemainingQty?: number | string;
    order_remaining_qty?: number | string;
    remainingQty?: number | string;
    remaining_qty?: number | string;
    requestId?: string;
    request_id?: string;
    [key: string]: unknown;
  };
}

export interface PendingTradeRequest {
  requestId: string;
  symbol: string;
  action?: string;
  orderId?: string | number;
  message?: string;
  text: string;
}

export interface TradeResult {
  ok: boolean;
  pending?: boolean;
  terminal?: boolean;
  planChanged?: boolean;
  httpStatus?: number;
  errorRetryable?: boolean;
  text: string;
  orderStatus?: string;
  executedQty?: number;
  orderRemainingQty?: number;
  remainingQty?: number;
  orderId?: string | number;
  requestId?: string;
}

export const OFFLINE_TRADE_ERROR =
  'Çevrimdışı: İnternet bağlantısı yok. İşlem gönderilmedi.';

export const RECONCILING_TRADE_ERROR =
  'Bağlantı sonrası hesap/oturum yeniden doğrulanıyor. İşlem gönderilmedi.';

export const AUTH_UNVERIFIED_TRADE_ERROR =
  'Oturum henüz doğrulanmadı. İşlem gönderilmedi.';

export const RECONCILE_FAILED_TRADE_ERROR =
  'Bağlantı sonrası hesap/fırsat verileri doğrulanamadı. İşlemler kilitli; tekrar doğrulayın.';

export const ACCOUNT_UNVERIFIED_TRADE_ERROR =
  'Hesap henüz doğrulanmadı. Yeni işlem ve rotasyon kilitli.';

let onlineState = true;
let onlineChecker: (() => boolean) | null = null;
let guardChecker: (() => string | null) | null = null;
let statusQueryGuardChecker: (() => string | null) | null = null;

export function setTradeOnlineChecker(checker: (() => boolean) | null) {
  onlineChecker = checker;
}

export function setTradeGuardChecker(checker: (() => string | null) | null) {
  guardChecker = checker;
}

export function setStatusQueryGuardChecker(checker: (() => string | null) | null) {
  statusQueryGuardChecker = checker;
}

export function setTradeOnline(online: boolean) {
  onlineState = online;
}

export function getStatusQueryBlockReason(): string | null {
  if (typeof navigator !== 'undefined' && navigator.onLine === false) return OFFLINE_TRADE_ERROR;
  if (!onlineState) return OFFLINE_TRADE_ERROR;
  if (statusQueryGuardChecker) {
    return statusQueryGuardChecker();
  }
  return null;
}

export function getTradeBlockReason(): string | null {
  if (typeof navigator !== 'undefined' && navigator.onLine === false) return OFFLINE_TRADE_ERROR;
  if (!onlineState) return OFFLINE_TRADE_ERROR;
  if (guardChecker) {
    const reason = guardChecker();
    if (reason) return reason;
  }
  if (onlineChecker && !onlineChecker()) return OFFLINE_TRADE_ERROR;
  return null;
}

function toFiniteNumber(value: unknown): number | undefined {
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value === 'string' && value.trim() !== '') {
    const n = Number(value);
    if (Number.isFinite(n)) return n;
  }
  return undefined;
}

function extractTradeDetails(result: ApiResult | null, fallbackRequestId?: string) {
  const data = result?.data;
  const orderId = data?.orderId ?? data?.order_id ?? result?.order_id;
  const requestId = data?.requestId ?? data?.request_id ?? result?.request_id ?? fallbackRequestId;
  const orderStatus =
    typeof data?.orderStatus === 'string'
      ? data.orderStatus
      : typeof data?.status === 'string'
        ? data.status
        : typeof result?.order_status === 'string'
          ? result.order_status
          : typeof result?.status === 'string'
            ? result.status
            : undefined;
  const executedQty = toFiniteNumber(data?.executedQty ?? data?.executed_qty ?? result?.executed_qty);
  const origQty = toFiniteNumber(data?.origQty ?? data?.orig_qty);
  const rawOrderRemainingQty = toFiniteNumber(
    data?.orderRemainingQty ?? data?.order_remaining_qty ?? result?.order_remaining_qty,
  );
  const rawRemainingQty = toFiniteNumber(
    data?.remainingQty ?? data?.remaining_qty ?? result?.remaining_qty,
  );
  const orderRemainingQty =
    rawOrderRemainingQty !== undefined
      ? rawOrderRemainingQty
      : origQty !== undefined && executedQty !== undefined
        ? Math.max(0, origQty - executedQty)
        : undefined;
  const remainingQty = rawRemainingQty !== undefined ? rawRemainingQty : orderRemainingQty;
  return {
    orderStatus,
    executedQty,
    orderRemainingQty,
    remainingQty,
    hasPositionRemaining: rawRemainingQty !== undefined,
    orderId,
    requestId,
  };
}

function formatTradeStatusDetail(details: ReturnType<typeof extractTradeDetails>): string | null {
  const { orderStatus, executedQty, orderRemainingQty, remainingQty, hasPositionRemaining } = details;
  if (executedQty !== undefined && orderRemainingQty !== undefined && hasPositionRemaining && remainingQty !== undefined) {
    const statusLabel = orderStatus || (orderRemainingQty > 0 ? 'PARTIALLY_FILLED' : 'FILLED');
    return `${statusLabel}: ${executedQty} gerçekleşti, emirde kalan ${orderRemainingQty}, pozisyonda kalan ${remainingQty}`;
  }
  if (executedQty !== undefined && orderRemainingQty !== undefined) {
    const statusLabel = orderStatus || (orderRemainingQty > 0 ? 'PARTIALLY_FILLED' : 'FILLED');
    return `${statusLabel}: ${executedQty} gerçekleşti, emirde kalan ${orderRemainingQty}`;
  }
  if (executedQty !== undefined && hasPositionRemaining && remainingQty !== undefined) {
    const statusLabel = orderStatus || (remainingQty > 0 ? 'PARTIALLY_FILLED' : 'FILLED');
    return `${statusLabel}: ${executedQty} gerçekleşti, pozisyonda kalan ${remainingQty}`;
  }
  if (executedQty !== undefined && orderStatus) {
    return `${orderStatus}: ${executedQty} gerçekleşti`;
  }
  return null;
}

const REQUEST_KEY_PREFIX = 'tr:request:';
const PENDING_REQUEST_STORAGE_KEY = 'tr:pending-request';
const TERMINAL_ORDER_STATUSES = new Set([
  'FILLED',
  'PARTIAL_FILLED',
  'REJECTED',
  'CANCELED',
  'CANCELLED',
  'EXPIRED',
]);
const NON_TERMINAL_ORDER_STATUSES = new Set([
  'NEW',
  'PENDING',
  'ACCEPTED',
  'OPEN',
  'PARTIALLY_FILLED',
]);
const pendingIds = new Map<string, string>();
let sending = false;
let pendingRequestFallback: PendingTradeRequest | null = null;

export function savePendingTradeRequest(req: PendingTradeRequest | null) {
  pendingRequestFallback = req;
  try {
    if (!req) {
      sessionStorage.removeItem(PENDING_REQUEST_STORAGE_KEY);
      return;
    }
    sessionStorage.setItem(PENDING_REQUEST_STORAGE_KEY, JSON.stringify(req));
  } catch {
    // Ignore storage errors (e.g. private browsing / SSR).
  }
}

export function loadPendingTradeRequest(): PendingTradeRequest | null {
  try {
    const raw = sessionStorage.getItem(PENDING_REQUEST_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<PendingTradeRequest> | null;
    if (!parsed || typeof parsed.requestId !== 'string' || !parsed.requestId.trim()) return null;
    return {
      requestId: parsed.requestId,
      symbol: typeof parsed.symbol === 'string' && parsed.symbol.trim() ? parsed.symbol : 'EMİR',
      action: typeof parsed.action === 'string' ? parsed.action : undefined,
      orderId: parsed.orderId,
      message: typeof parsed.message === 'string' ? parsed.message : undefined,
      text:
        typeof parsed.text === 'string' && parsed.text.trim()
          ? parsed.text
          : 'İşlem bekliyor / işleniyor. Durumu sorgulayarak sonucu kontrol edin.',
    };
  } catch {
    return pendingRequestFallback;
  }
}

export function clearPendingTradeRequest() {
  savePendingTradeRequest(null);
}

export async function postTrAction(path: string, body: object) {
  const blockReason = getTradeBlockReason();
  if (blockReason) {
    throw new Error(blockReason);
  }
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

function clearRequestById(requestId: string) {
  for (const [key, value] of pendingIds.entries()) {
    if (value === requestId) {
      pendingIds.delete(key);
    }
  }
  try {
    const keysToRemove: string[] = [];
    for (let i = 0; i < sessionStorage.length; i += 1) {
      const k = sessionStorage.key(i);
      if (k && k.startsWith(REQUEST_KEY_PREFIX) && sessionStorage.getItem(k) === requestId) {
        keysToRemove.push(k);
      }
    }
    for (const k of keysToRemove) {
      sessionStorage.removeItem(k);
    }
  } catch {
    // In-memory IDs have already been cleared.
  }
}

function publicTradeDetails(details: ReturnType<typeof extractTradeDetails>) {
  const { hasPositionRemaining: _ignored, ...rest } = details;
  return rest;
}

function unverifiedRequest(path: TradePath, symbol: string, requestId: string): TradeResult {
  const label = path === '/api/tr/rotate' ? 'Rotasyon' : 'M1 Patlama alımı';
  const text = `${label} sonucu doğrulanamadı. Binance TR ekranından işlem durumunu sorgulayın.`;
  savePendingTradeRequest({ requestId, symbol, action: path, text });
  return { ok: false, pending: true, terminal: false, errorRetryable: true, requestId, text };
}

export async function sendTrade(
  path: TradePath,
  body: TradePayload,
  successMessage: string,
): Promise<TradeResult> {
  const blockReason = getTradeBlockReason();
  if (blockReason) {
    return { ok: false, text: blockReason };
  }
  if (path === '/api/tr/rotate') {
    if (typeof body.expected_plan_fingerprint !== 'string' || !body.expected_plan_fingerprint.trim()) {
      return { ok: false, text: 'Rotasyon için güncel önizlemeyi açıp planı onaylayın.' };
    }
    if (loadPendingTradeRequest()?.action === path) {
      return { ok: false, text: 'Önce Binance TR ekranından bekleyen rotasyonun durumunu sorgulayın.' };
    }
  }
  if (sending) return { ok: false, text: 'Bir işlem gönderiliyor. Sonucu bekleyin.' };
  const reconcileByStatus = path === '/api/tr/rotate' ||
    (path === '/api/tr/buy' && typeof body.event_id === 'string');
  sending = true;
  const key = `${REQUEST_KEY_PREFIX}${path}:${JSON.stringify(body)}`;
  const unknownText = 'İşlem sonucu doğrulanamadı. Aynı emirle tekrar deneyerek sonucu kontrol edin.';
  let requestId: string | undefined;
  try {
    const request_id = rememberRequest(key);
    requestId = request_id;
    const { response, result } = await postTrAction(path, { ...body, request_id });
    const details = extractTradeDetails(result, request_id);
    const detailSummary = formatTradeStatusDetail(details);
    const pubDetails = publicTradeDetails(details);
    if (response.status === 202 || result?.pending) {
      const pendingText =
        result?.message ||
        result?.error ||
        (details.orderId != null
          ? `Emir bekliyor / işleniyor (Emir #${details.orderId}). Durumu sorgulayarak sonucu kontrol edin.`
          : 'İşlem bekliyor / işleniyor. Durumu sorgulayarak sonucu kontrol edin.');
      const text = detailSummary ? `${pendingText} (${detailSummary})` : pendingText;
      savePendingTradeRequest({
        requestId: pubDetails.requestId || request_id,
        symbol: body.symbol,
        action: path,
        orderId: pubDetails.orderId,
        message: text,
        text,
      });
      return {
        ok: false,
        pending: true,
        terminal: false,
        errorRetryable: true,
        text,
        ...pubDetails,
      };
    }
    if (response.status >= 500 || typeof result?.ok !== 'boolean' || (reconcileByStatus && response.status === 408)) {
      if (reconcileByStatus) return unverifiedRequest(path, body.symbol, request_id);
      return {
        ok: false,
        terminal: false,
        errorRetryable: true,
        text: result?.error || unknownText,
        ...pubDetails,
      };
    }
    clearRequest(key);
    if (response.ok && result.ok) {
      const baseText = result.message || successMessage;
      const text =
        detailSummary && !baseText.includes(detailSummary)
          ? `${baseText} (${detailSummary})`
          : baseText;
      return { ok: true, terminal: true, errorRetryable: false, text, ...pubDetails };
    }
    const planChanged = result?.plan_changed === true;
    return {
      ok: false,
      terminal: true,
      errorRetryable: false,
      ...(planChanged ? { planChanged: true } : {}),
      httpStatus: response.status,
      text:
        result.error ||
        (planChanged
          ? 'Rotasyon planı değişti. Güncel planı inceleyip yeniden onaylayın.'
          : 'İşlem başarısız.'),
      ...pubDetails,
    };
  } catch (err) {
    if (reconcileByStatus && requestId) return unverifiedRequest(path, body.symbol, requestId);
    const reason = getTradeBlockReason();
    if (reason) return { ok: false, text: reason };
    if (
      err instanceof Error &&
      (err.message === OFFLINE_TRADE_ERROR ||
        err.message === RECONCILING_TRADE_ERROR ||
        err.message === AUTH_UNVERIFIED_TRADE_ERROR ||
        err.message === RECONCILE_FAILED_TRADE_ERROR ||
        err.message === ACCOUNT_UNVERIFIED_TRADE_ERROR)
    ) {
      return { ok: false, text: err.message };
    }
    return { ok: false, text: unknownText };
  } finally {
    sending = false;
  }
}

export async function queryTradeRequestStatus(requestId: string): Promise<TradeResult> {
  const blockReason = getStatusQueryBlockReason();
  if (blockReason) {
    return { ok: false, terminal: false, errorRetryable: true, text: blockReason, requestId };
  }
  const cleanId = requestId.trim();
  if (!cleanId) {
    return {
      ok: false,
      terminal: true,
      errorRetryable: false,
      text: 'Sorgulanacak istek kimliği bulunamadı.',
    };
  }
  try {
    const response = await fetch(`/api/tr/requests/${encodeURIComponent(cleanId)}`, {
      method: 'GET',
      cache: 'no-store',
    });
    const result: ApiResult | null = await response.json().catch(() => null);
    const details = extractTradeDetails(result, cleanId);
    const detailSummary = formatTradeStatusDetail(details);
    const pubDetails = publicTradeDetails(details);
    const upperStatus = details.orderStatus?.toUpperCase();
    const isTerminalStatus = upperStatus ? TERMINAL_ORDER_STATUSES.has(upperStatus) : false;

    if (response.status === 202 || result?.pending) {
      const baseText =
        result?.message ||
        (details.orderId != null
          ? `Emir bekliyor / işleniyor (Emir #${details.orderId}).`
          : 'İşlem bekliyor / işleniyor.');
      return {
        ok: false,
        pending: true,
        terminal: false,
        errorRetryable: true,
        text: detailSummary ? `${baseText} (${detailSummary})` : baseText,
        ...pubDetails,
      };
    }
    if (!response.ok) {
      if (response.status === 401 || response.status === 403) {
        return {
          ok: false,
          terminal: false,
          errorRetryable: true,
          text:
            result?.error ||
            `Oturum doğrulanamadı (HTTP ${response.status}). Yeniden giriş yapıp durumu sorgulayın.`,
          ...pubDetails,
        };
      }
      // Only treat non-2xx as terminal when the server returns explicit proof of a terminal order outcome.
      // Ambiguous 404 (e.g. missing/unreplicated record), 408, 429, and 5xx stay non-terminal and preserve request_id.
      const hasVerifiedTerminalProof =
        response.status >= 400 &&
        response.status < 500 &&
        response.status !== 404 &&
        response.status !== 408 &&
        response.status !== 429 &&
        isTerminalStatus &&
        result?.pending !== true;
      if (hasVerifiedTerminalProof) {
        clearRequestById(cleanId);
        clearPendingTradeRequest();
        return {
          ok: false,
          terminal: true,
          errorRetryable: false,
          text:
            detailSummary
              ? `${result?.error || result?.message || 'Emir reddedildi.'} (${detailSummary})`
              : result?.error || result?.message || `Emir reddedildi (HTTP ${response.status}).`,
          ...pubDetails,
        };
      }
      return {
        ok: false,
        terminal: false,
        errorRetryable: true,
        text:
          result?.error ||
          `Emir durumu doğrulanamadı (HTTP ${response.status}). Kimlik korundu; tekrar sorgulayın.`,
        ...pubDetails,
      };
    }
    if (!result || (typeof result.ok !== 'boolean' && !isTerminalStatus)) {
      return {
        ok: false,
        terminal: false,
        errorRetryable: true,
        text: 'Emir durumu doğrulanamadı. Lütfen tekrar sorgulayın.',
        ...pubDetails,
      };
    }
    if (result.ok === false) {
      clearRequestById(cleanId);
      clearPendingTradeRequest();
      return {
        ok: false,
        terminal: true,
        errorRetryable: false,
        text: result.error || result.message || 'İşlem başarısız.',
        ...pubDetails,
      };
    }
    const explicitTerminal = result.terminal === true || result.data?.terminal === true;
    const isNonTerminalStatus = upperStatus ? NON_TERMINAL_ORDER_STATUSES.has(upperStatus) : false;
    if (!explicitTerminal && (isNonTerminalStatus || !isTerminalStatus)) {
      const baseText =
        result.message ||
        (details.orderId != null
          ? `Emir bekliyor / kesinleşmedi (Emir #${details.orderId}).`
          : 'Emir henüz kesinleşmedi; kimlik korundu.');
      const text =
        detailSummary && !baseText.includes(detailSummary)
          ? `${baseText} (${detailSummary})`
          : baseText;
      return {
        ok: false,
        pending: true,
        terminal: false,
        errorRetryable: true,
        text,
        ...pubDetails,
      };
    }
    clearRequestById(cleanId);
    clearPendingTradeRequest();
    const baseText = result.message || 'Emir durumu güncellendi.';
    const text =
      detailSummary && !baseText.includes(detailSummary)
        ? `${baseText} (${detailSummary})`
        : baseText;
    return { ok: true, terminal: true, errorRetryable: false, text, ...pubDetails };
  } catch {
    const reason = getTradeBlockReason();
    return {
      ok: false,
      terminal: false,
      errorRetryable: true,
      text: reason || 'Emir durumu sunucudan sorgulanamadı.',
      requestId: cleanId,
    };
  }
}

export async function fetchRotationPreview(
  symbol: string,
  signal?: AbortSignal,
): Promise<{ ok: true; preview: RotationPreview } | { ok: false; text: string }> {
  const blockReason = getTradeBlockReason();
  if (blockReason) return { ok: false, text: blockReason };

  try {
    const response = await fetch(`/api/tr/rotate/preview?symbol=${encodeURIComponent(symbol)}`, {
      method: 'GET',
      cache: 'no-store',
      signal,
    });
    const result: unknown = await response.json().catch(() => null);
    const currentBlockReason = getTradeBlockReason();
    if (currentBlockReason) return { ok: false, text: currentBlockReason };

    if (!response.ok) {
      const error = (result as { error?: unknown } | null)?.error;
      const text = typeof error === 'string' && error.trim()
        ? error
        : `Rotasyon önizlemesi alınamadı (HTTP ${response.status}).`;
      return { ok: false, text };
    }
    const preview = parseRotationPreview(result, symbol);
    return preview
      ? { ok: true, preview }
      : { ok: false, text: 'Rotasyon önizlemesi doğrulanamadı.' };
  } catch {
    return { ok: false, text: getTradeBlockReason() ?? 'Rotasyon önizlemesi alınamadı. Bağlantınızı kontrol edin.' };
  }
}

export function sendRotation(symbol: string, expectedPlanFingerprint: string) {
  return sendTrade(
    '/api/tr/rotate',
    { symbol, expected_plan_fingerprint: expectedPlanFingerprint },
    `${symbol} rotasyonu tamamlandı.`,
  );
}
