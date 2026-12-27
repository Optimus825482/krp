export interface M1BurstSettings {
  enabled: boolean;
  sound: boolean;
  browserNotification: boolean;
  durationSec: number;
  minChg1mPct: number;
}

export const M1_BURST_STORAGE_KEY = 'csp_m1_burst_settings_v1';

export const DEFAULT_M1_BURST_SETTINGS: M1BurstSettings = {
  enabled: true,
  sound: true,
  browserNotification: false,
  durationSec: 45,
  minChg1mPct: 2.5,
};

export function clampM1BurstSettings(raw: Partial<M1BurstSettings> | null | undefined): M1BurstSettings {
  const durationNum = Number(raw?.durationSec);
  const minChgNum = Number(raw?.minChg1mPct);
  return {
    enabled: typeof raw?.enabled === 'boolean' ? raw.enabled : DEFAULT_M1_BURST_SETTINGS.enabled,
    sound: typeof raw?.sound === 'boolean' ? raw.sound : DEFAULT_M1_BURST_SETTINGS.sound,
    browserNotification:
      typeof raw?.browserNotification === 'boolean'
        ? raw.browserNotification
        : DEFAULT_M1_BURST_SETTINGS.browserNotification,
    durationSec: Number.isFinite(durationNum)
      ? Math.min(300, Math.max(10, Math.round(durationNum)))
      : DEFAULT_M1_BURST_SETTINGS.durationSec,
    minChg1mPct: Number.isFinite(minChgNum)
      ? Math.min(20, Math.max(0.5, Math.round(minChgNum * 10) / 10))
      : DEFAULT_M1_BURST_SETTINGS.minChg1mPct,
  };
}

export function loadM1BurstSettings(storage?: Pick<Storage, 'getItem'> | null): M1BurstSettings {
  const store = storage !== undefined ? storage : (typeof window !== 'undefined' ? window.localStorage : null);
  if (!store) return { ...DEFAULT_M1_BURST_SETTINGS };
  try {
    const raw = store.getItem(M1_BURST_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_M1_BURST_SETTINGS };
    const parsed = JSON.parse(raw) as Partial<M1BurstSettings>;
    return clampM1BurstSettings(parsed);
  } catch {
    return { ...DEFAULT_M1_BURST_SETTINGS };
  }
}

export function saveM1BurstSettings(
  next: M1BurstSettings,
  storage?: Pick<Storage, 'setItem'> | null,
): M1BurstSettings {
  const clamped = clampM1BurstSettings(next);
  const store = storage !== undefined ? storage : (typeof window !== 'undefined' ? window.localStorage : null);
  if (!store) return clamped;
  try {
    store.setItem(M1_BURST_STORAGE_KEY, JSON.stringify(clamped));
  } catch {
    // storage quota or privacy mode fallback
  }
  return clamped;
}

export interface M1BurstRowInput {
  symbol: string;
  last_price: number;
  chg_1m: number | null;
  pred_15m_pct?: number;
  final_score?: number;
  candle_ts?: number | string | null;
  updated_at_ms?: number | null;
  ts?: number | string | null;
}

export interface M1BurstEvent {
  candleTs?: number | null;
  eventId: string;
  symbol: string;
  chg1mPct: number;
  price: number;
  mlScorePct: number | null;
  detectedAtMs: number;
  detectedAtWall: string;
  expiresAtMs: number;
}

export const M1_BURST_STATE_STORAGE_KEY = 'csp_m1_burst_state_v1';
export const M1_BURST_RECORD_TTL_MS = 24 * 60 * 60 * 1000;
export const M1_BURST_MAX_RECORDS = 500;

export type M1BurstEventStatus = 'seen' | 'dismissed' | 'consumed';

export interface M1BurstEventRecord {
  eventId: string;
  symbol: string;
  firstSeenMs: number;
  expiresAtMs: number;
  status: M1BurstEventStatus;
}

type SessionStorageLike = Pick<Storage, 'getItem' | 'setItem'>;

function getDefaultSessionStorage(): SessionStorageLike | null {
  if (typeof window === 'undefined') return null;
  try {
    return window.sessionStorage ?? null;
  } catch {
    return null;
  }
}

const m1BurstMemoryMap = new Map<string, M1BurstEventRecord>();
let m1BurstHydrated = false;

export function clearM1BurstMemoryCache(): void {
  m1BurstMemoryMap.clear();
  m1BurstHydrated = false;
}

function normalizeBurstTimestamp(raw: unknown): number | string | null {
  if (typeof raw === 'number' && Number.isFinite(raw) && raw > 0) {
    const intVal = Math.floor(raw);
    if (intVal >= 1_000_000_000_000) {
      return Math.floor(intVal / 60_000) * 60_000;
    }
    if (intVal >= 1_000_000_000) {
      return Math.floor(intVal / 60) * 60_000;
    }
    return intVal;
  }
  if (typeof raw === 'string') {
    const trimmed = raw.trim();
    if (trimmed.length > 0) return trimmed;
  }
  return null;
}

function pruneM1BurstMap(map: Map<string, M1BurstEventRecord>, nowMs: number): boolean {
  let changed = false;
  const minKeepMs = nowMs - M1_BURST_RECORD_TTL_MS;
  for (const [key, rec] of map) {
    if (!rec || !Number.isFinite(rec.firstSeenMs) || rec.firstSeenMs < minKeepMs) {
      map.delete(key);
      changed = true;
    }
  }
  if (map.size > M1_BURST_MAX_RECORDS) {
    const sorted = Array.from(map.entries()).sort((a, b) => a[1].firstSeenMs - b[1].firstSeenMs);
    const excess = sorted.length - M1_BURST_MAX_RECORDS;
    for (let i = 0; i < excess; i += 1) {
      map.delete(sorted[i][0]);
      changed = true;
    }
  }
  return changed;
}

function mergeSerializedM1BurstRecords(raw: string | null, target: Map<string, M1BurstEventRecord>): void {
  if (!raw) return;
  try {
    const parsed = JSON.parse(raw) as unknown;
    const entries: unknown[] = Array.isArray(parsed)
      ? parsed
      : (parsed && typeof parsed === 'object' ? Object.values(parsed as Record<string, unknown>) : []);
    for (const item of entries) {
      if (!item || typeof item !== 'object') continue;
      const rec = item as Partial<M1BurstEventRecord>;
      if (typeof rec.eventId !== 'string' || !rec.eventId) continue;
      if (typeof rec.firstSeenMs !== 'number' || !Number.isFinite(rec.firstSeenMs)) continue;
      if (typeof rec.expiresAtMs !== 'number' || !Number.isFinite(rec.expiresAtMs)) continue;
      const status: M1BurstEventStatus =
        rec.status === 'consumed' || rec.status === 'dismissed' ? rec.status : 'seen';
      const existing = target.get(rec.eventId);
      if (!existing) {
        target.set(rec.eventId, {
          eventId: rec.eventId,
          symbol: typeof rec.symbol === 'string' ? rec.symbol.trim().toUpperCase() : '',
          firstSeenMs: rec.firstSeenMs,
          expiresAtMs: rec.expiresAtMs,
          status,
        });
      } else {
        const rank = { seen: 1, dismissed: 2, consumed: 3 };
        const mergedStatus = rank[status] > rank[existing.status] ? status : existing.status;
        target.set(rec.eventId, {
          eventId: existing.eventId,
          symbol: existing.symbol || (typeof rec.symbol === 'string' ? rec.symbol.trim().toUpperCase() : ''),
          firstSeenMs: Math.min(existing.firstSeenMs, rec.firstSeenMs),
          expiresAtMs: Math.min(existing.expiresAtMs, rec.expiresAtMs),
          status: mergedStatus,
        });
      }
    }
  } catch {
    // ignore corrupt sessionStorage payload
  }
}

function persistM1BurstMap(map: Map<string, M1BurstEventRecord>, storage?: SessionStorageLike | null): void {
  const store = storage !== undefined ? storage : getDefaultSessionStorage();
  if (!store) return;
  try {
    store.setItem(M1_BURST_STATE_STORAGE_KEY, JSON.stringify(Array.from(map.values())));
  } catch {
    // storage quota or privacy mode fallback
  }
}

export function loadM1BurstRecords(
  storage?: SessionStorageLike | null,
  nowMs = Date.now(),
): Map<string, M1BurstEventRecord> {
  const store = storage !== undefined ? storage : getDefaultSessionStorage();
  if (!m1BurstHydrated || storage !== undefined) {
    if (storage !== undefined) {
      m1BurstMemoryMap.clear();
    }
    if (store) {
      try {
        mergeSerializedM1BurstRecords(store.getItem(M1_BURST_STATE_STORAGE_KEY), m1BurstMemoryMap);
      } catch {
        // ignore storage read error
      }
    }
    m1BurstHydrated = true;
  }
  if (pruneM1BurstMap(m1BurstMemoryMap, nowMs)) {
    persistM1BurstMap(m1BurstMemoryMap, store);
  }
  return m1BurstMemoryMap;
}

export function recordM1BurstEvent(
  event: Pick<M1BurstEvent, 'eventId' | 'symbol' | 'detectedAtMs' | 'expiresAtMs'>,
  status: M1BurstEventStatus,
  storage?: SessionStorageLike | null,
  nowMs = Date.now(),
): M1BurstEventRecord {
  const map = loadM1BurstRecords(storage, nowMs);
  const existing = map.get(event.eventId);
  const rank = { seen: 1, dismissed: 2, consumed: 3 };
  const next: M1BurstEventRecord = existing
    ? {
        eventId: existing.eventId,
        symbol: existing.symbol || event.symbol.trim().toUpperCase(),
        firstSeenMs: Math.min(existing.firstSeenMs, event.detectedAtMs),
        expiresAtMs: Math.min(existing.expiresAtMs, event.expiresAtMs),
        status: rank[status] > rank[existing.status] ? status : existing.status,
      }
    : {
        eventId: event.eventId,
        symbol: event.symbol.trim().toUpperCase(),
        firstSeenMs: event.detectedAtMs,
        expiresAtMs: event.expiresAtMs,
        status,
      };
  map.set(event.eventId, next);
  pruneM1BurstMap(map, nowMs);
  persistM1BurstMap(map, storage);
  return next;
}

export function markM1BurstEventDismissed(
  event: Pick<M1BurstEvent, 'eventId' | 'symbol' | 'detectedAtMs' | 'expiresAtMs'>,
  storage?: SessionStorageLike | null,
  nowMs = Date.now(),
): M1BurstEventRecord {
  return recordM1BurstEvent(event, 'dismissed', storage, nowMs);
}

export function tryConsumeM1BurstEvent(
  event: Pick<M1BurstEvent, 'eventId' | 'symbol' | 'detectedAtMs' | 'expiresAtMs'>,
  storage?: SessionStorageLike | null,
  nowMs = Date.now(),
): boolean {
  const map = loadM1BurstRecords(storage, nowMs);
  const existing = map.get(event.eventId);
  if (existing && (existing.status === 'consumed' || existing.status === 'dismissed')) {
    return false;
  }
  const expiresAtMs = existing ? existing.expiresAtMs : event.expiresAtMs;
  if (nowMs >= expiresAtMs) {
    return false;
  }
  recordM1BurstEvent(event, 'consumed', storage, nowMs);
  return true;
}

export function getConsumedM1BurstEventIds(
  storage?: SessionStorageLike | null,
  nowMs = Date.now(),
): Set<string> {
  const map = loadM1BurstRecords(storage, nowMs);
  const consumed = new Set<string>();
  for (const [id, rec] of map) {
    if (rec.status === 'consumed') consumed.add(id);
  }
  return consumed;
}

function burstSymbol(symbol: string): string {
  return symbol.trim().toUpperCase().replace(/_TRY$/, 'TRY');
}

export function makeBurstEventId(
  symbol: string,
  rowOrTs?: Pick<M1BurstRowInput, 'chg_1m' | 'last_price' | 'candle_ts' | 'updated_at_ms' | 'ts'> | number | string | null,
  fallbackTimestamp?: number | string | null,
): string {
  const sym = burstSymbol(symbol);
  if (rowOrTs != null && typeof rowOrTs === 'object') {
    const dataTs =
      normalizeBurstTimestamp(rowOrTs.candle_ts) ??
      normalizeBurstTimestamp(rowOrTs.updated_at_ms) ??
      normalizeBurstTimestamp(rowOrTs.ts) ??
      normalizeBurstTimestamp(fallbackTimestamp);
    if (dataTs !== null) {
      return `${sym}:ts:${dataTs}`;
    }
    const chgKey = typeof rowOrTs.chg_1m === 'number' && Number.isFinite(rowOrTs.chg_1m)
      ? (Math.round(rowOrTs.chg_1m * 10) / 10).toFixed(1)
      : 'na';
    return `${sym}:no-ts:${chgKey}`;
  }
  const directTs = normalizeBurstTimestamp(rowOrTs) ?? normalizeBurstTimestamp(fallbackTimestamp);
  if (directTs !== null) {
    return `${sym}:ts:${directTs}`;
  }
  return `${sym}:no-ts:na`;
}

export function formatTimeWall(nowMs: number): string {
  try {
    return new Date(nowMs).toLocaleTimeString('tr-TR', {
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    });
  } catch {
    return '';
  }
}

export function isBurstExpired(event: Pick<M1BurstEvent, 'expiresAtMs'>, nowMs: number): boolean {
  return nowMs >= event.expiresAtMs;
}

export function remainingBurstSec(event: Pick<M1BurstEvent, 'expiresAtMs'>, nowMs: number): number {
  return Math.max(0, Math.ceil((event.expiresAtMs - nowMs) / 1000));
}

export function detectM1BurstEvents(
  rows: ReadonlyArray<M1BurstRowInput>,
  settings: M1BurstSettings,
  seenEventIds: Set<string>,
  nowMs: number,
  options?: {
    allowedSymbols?: ReadonlySet<string> | null;
    maxEvents?: number;
    snapshotTimestamp?: number | string | null;
    eventRecords?: Map<string, M1BurstEventRecord>;
    storage?: SessionStorageLike | null;
  },
): M1BurstEvent[] {
  if (!settings.enabled || !Array.isArray(rows) || rows.length === 0) return [];
  const allowed = options?.allowedSymbols ?? null;
  const maxEvents = options?.maxEvents ?? 3;
  const snapshotTs = options?.snapshotTimestamp ?? null;
  const records = options?.eventRecords ?? null;
  const detected: M1BurstEvent[] = [];

  for (const row of rows) {
    const symbol = burstSymbol(String(row.symbol || ''));
    if (!/^[A-Z0-9]{1,32}TRY$/.test(symbol)) continue;
    if (allowed && !allowed.has(symbol)) continue;
    const chg1m = row.chg_1m;
    if (typeof chg1m !== 'number' || !Number.isFinite(chg1m) || chg1m < settings.minChg1mPct) continue;
    if (typeof row.last_price !== 'number' || !Number.isFinite(row.last_price) || row.last_price <= 0) continue;

    const eventId = makeBurstEventId(symbol, row, snapshotTs);
    if (seenEventIds.has(eventId)) continue;
    const existingRecord = records?.get(eventId);
    if (existingRecord) {
      seenEventIds.add(eventId);
      continue;
    }

    const firstSeenMs = nowMs;
    const expiresAtMs = firstSeenMs + settings.durationSec * 1000;
    seenEventIds.add(eventId);

    const event: M1BurstEvent = {
      candleTs: typeof row.candle_ts === 'number' ? row.candle_ts : null,
      eventId,
      symbol,
      chg1mPct: chg1m,
      price: row.last_price,
      mlScorePct: typeof row.pred_15m_pct === 'number' && Number.isFinite(row.pred_15m_pct)
        ? row.pred_15m_pct
        : null,
      detectedAtMs: firstSeenMs,
      detectedAtWall: formatTimeWall(firstSeenMs),
      expiresAtMs,
    };

    if (records) {
      records.set(eventId, {
        eventId,
        symbol,
        firstSeenMs,
        expiresAtMs,
        status: 'seen',
      });
      if (options?.storage !== null) {
        persistM1BurstMap(records, options?.storage);
      }
    }

    detected.push(event);
  }

  return detected
    .sort((a, b) => b.chg1mPct - a.chg1mPct)
    .slice(0, maxEvents);
}

export function calculateBurstBuyAmount(freeTry: number, ratio: 0.5 | 1): number {
  if (!Number.isFinite(freeTry) || freeTry <= 0) return 0;
  const raw = freeTry * ratio;
  return Math.floor(raw * 100) / 100;
}

export interface BurstBuyValidationInput {
  event: M1BurstEvent | null;
  nowMs: number;
  amountTry: number;
  freeTry: number;
  isOffline: boolean;
  authVerified: boolean;
  reconciling: boolean;
  reconciled: boolean;
  accountVerified: boolean;
  accountError: string | null;
  submittedEventIds: ReadonlySet<string>;
  allowedSymbols?: ReadonlySet<string> | null;
  minTryAmount?: number;
}

export function getBurstBuyBlockReason(input: BurstBuyValidationInput): string | null {
  const minTry = input.minTryAmount ?? 15;
  if (!input.event) return 'Aktif M1 Patlama uyarısı yok.';
  if (input.isOffline) return 'Çevrimdışı: İnternet bağlantısı yok. Alım kilitli.';
  if (!input.authVerified) return 'Oturum henüz doğrulanmadı. Alım kilitli.';
  if (input.reconciling) return 'Hesap ve oturum yeniden doğrulanıyor. Alım kilitli.';
  if (!input.reconciled) return 'Bağlantı sonrası hesap doğrulaması tamamlanmadı. Alım kilitli.';
  if (input.accountError) return `Hesap hatası (${input.accountError}). Alım kilitli.`;
  if (!input.accountVerified) return 'Gerçek hesap henüz doğrulanmadı. Alım kilitli.';

  const sym = input.event.symbol.trim().toUpperCase();
  if (!sym.endsWith('TRY') || sym === 'TRY') {
    return 'Geçersiz sembol: Yalnızca TRY paritelerinde alım yapılabilir.';
  }
  if (input.allowedSymbols && !input.allowedSymbols.has(sym)) {
    return `${sym} sembolü Binance TR işlem listesinde doğrulanamadı.`;
  }
  if (isBurstExpired(input.event, input.nowMs)) {
    return `${sym} M1 Patlama uyarısının süresi doldu.`;
  }
  const candle = input.event.candleTs;
  if (!candle || candle % 60_000 !== 0 || input.event.eventId !== `${sym}:ts:${candle}` ||
      candle > input.nowMs || input.nowMs - candle >= 360_000) {
    return 'Güncel M1 mumu doğrulanamadı. Alım kilitli.';
  }
  if (input.submittedEventIds.has(input.event.eventId)) {
    return `${sym} için bu M1 Patlama uyarısından zaten emir gönderildi.`;
  }
  if (!Number.isFinite(input.amountTry) || input.amountTry <= 0) {
    return 'Serbest TRY bakiyesi yetersiz.';
  }
  if (input.amountTry < minTry) {
    return `Tutar minimum ${minTry} TRY altında.`;
  }
  if (input.amountTry > input.freeTry + 1e-6) {
    return 'Girilen tutar serbest TRY bakiyesini aşıyor.';
  }
  return null;
}

export function getNotificationAvailability(): {
  supported: boolean;
  permission: NotificationPermission | 'unsupported';
  fallbackMessage: string | null;
} {
  if (typeof window === 'undefined' || typeof Notification === 'undefined') {
    return {
      supported: false,
      permission: 'unsupported',
      fallbackMessage: 'Bu tarayıcı/cihaz masaüstü bildirimlerini desteklemiyor. Uygulama içi uyarı şeridi aktif.',
    };
  }
  const perm = Notification.permission;
  if (perm === 'denied') {
    return {
      supported: true,
      permission: perm,
      fallbackMessage: 'Tarayıcı bildirim izni reddedildi. Tarayıcı ayarlarından izin verebilirsiniz; uygulama içi uyarılar çalışmaya devam eder.',
    };
  }
  return {
    supported: true,
    permission: perm,
    fallbackMessage: null,
  };
}

export interface RealAccountPositionInput {
  asset: string;
  free: number;
  locked: number;
  try_value: number;
  live_price: number;
  avg_cost?: number | null;
}

export interface ExitRadarMarketRow {
  symbol: string;
  last_price: number;
  chg_5m?: number | null;
  pred_15m_pct?: number;
  pred_15m_rev: number;
}

export interface ExitRadarStopInput {
  symbol: string;
  stop_price: number;
  needs_rearm?: boolean;
  price_stale?: boolean;
  price_age_ms?: number | null;
  exit_reason?: string | null;
  sale_client_id?: string | null;
}

export type ExitRadarSeverity = 'critical' | 'warning' | 'info';

export interface ExitRadarWarning {
  id: string;
  symbol: string;
  asset: string;
  severity: ExitRadarSeverity;
  score: number;
  reason: string;
  detail: string;
  timeWall: string;
  livePrice: number;
  pnlPct: number | null;
}

export const EXIT_RADAR_STATE_STORAGE_KEY = 'csp_exit_radar_state_v1';

export interface ExitRadarPersistedState {
  peaks: Record<string, number>;
  alertTimes: Record<string, string>;
  alertTimestamps: Record<string, number>;
}

const exitRadarPeakMap = new Map<string, number>();
const exitRadarAlertTimeMap = new Map<string, string>();
const exitRadarAlertTsMap = new Map<string, number>();
let exitRadarHydrated = false;

export function clearExitRadarMemoryCache(): void {
  exitRadarPeakMap.clear();
  exitRadarAlertTimeMap.clear();
  exitRadarAlertTsMap.clear();
  exitRadarHydrated = false;
}

function hydrateExitRadarFromRaw(raw: string | null): void {
  if (!raw) return;
  try {
    const parsed = JSON.parse(raw) as Partial<ExitRadarPersistedState>;
    if (parsed.peaks && typeof parsed.peaks === 'object') {
      for (const [k, v] of Object.entries(parsed.peaks)) {
        const num = Number(v);
        if (k && Number.isFinite(num) && num > 0) {
          const prev = exitRadarPeakMap.get(k) ?? 0;
          exitRadarPeakMap.set(k, Math.max(prev, num));
        }
      }
    }
    if (parsed.alertTimes && typeof parsed.alertTimes === 'object') {
      for (const [k, v] of Object.entries(parsed.alertTimes)) {
        if (k && typeof v === 'string' && v.trim()) {
          exitRadarAlertTimeMap.set(k, v);
        }
      }
    }
    if (parsed.alertTimestamps && typeof parsed.alertTimestamps === 'object') {
      for (const [k, v] of Object.entries(parsed.alertTimestamps)) {
        const num = Number(v);
        if (k && Number.isFinite(num) && num > 0) {
          exitRadarAlertTsMap.set(k, num);
        }
      }
    }
  } catch {
    // ignore corrupt sessionStorage payload
  }
}

export function loadExitRadarState(storage?: SessionStorageLike | null): ExitRadarPersistedState {
  const store = storage !== undefined ? storage : getDefaultSessionStorage();
  if (!exitRadarHydrated || storage !== undefined) {
    if (storage !== undefined) {
      exitRadarPeakMap.clear();
      exitRadarAlertTimeMap.clear();
      exitRadarAlertTsMap.clear();
    }
    if (store) {
      try {
        hydrateExitRadarFromRaw(store.getItem(EXIT_RADAR_STATE_STORAGE_KEY));
      } catch {
        // ignore storage read error
      }
    }
    exitRadarHydrated = true;
  }
  return {
    peaks: Object.fromEntries(exitRadarPeakMap.entries()),
    alertTimes: Object.fromEntries(exitRadarAlertTimeMap.entries()),
    alertTimestamps: Object.fromEntries(exitRadarAlertTsMap.entries()),
  };
}

export function saveExitRadarState(
  next: ExitRadarPersistedState,
  storage?: SessionStorageLike | null,
): void {
  exitRadarPeakMap.clear();
  for (const [k, v] of Object.entries(next.peaks)) {
    if (k && Number.isFinite(v) && v > 0) exitRadarPeakMap.set(k, v);
  }
  exitRadarAlertTimeMap.clear();
  for (const [k, v] of Object.entries(next.alertTimes)) {
    if (k && typeof v === 'string' && v.trim()) exitRadarAlertTimeMap.set(k, v);
  }
  exitRadarAlertTsMap.clear();
  for (const [k, v] of Object.entries(next.alertTimestamps)) {
    if (k && Number.isFinite(v) && v > 0) exitRadarAlertTsMap.set(k, v);
  }
  exitRadarHydrated = true;

  const store = storage !== undefined ? storage : getDefaultSessionStorage();
  if (!store) return;
  try {
    store.setItem(
      EXIT_RADAR_STATE_STORAGE_KEY,
      JSON.stringify({
        peaks: Object.fromEntries(exitRadarPeakMap.entries()),
        alertTimes: Object.fromEntries(exitRadarAlertTimeMap.entries()),
        alertTimestamps: Object.fromEntries(exitRadarAlertTsMap.entries()),
      }),
    );
  } catch {
    // storage quota or privacy mode fallback
  }
}

export function evaluateExitRadarWarnings(params: {
  positions: ReadonlyArray<RealAccountPositionInput>;
  livePrices: Record<string, number>;
  marketRows: ReadonlyMap<string, ExitRadarMarketRow>;
  stops: ReadonlyMap<string, ExitRadarStopInput>;
  peakMap: Record<string, number>;
  alertTimes?: Record<string, string>;
  alertTimestamps?: Record<string, number>;
  nowWall: string;
  nowMs?: number;
}): {
  warnings: ExitRadarWarning[];
  nextPeakMap: Record<string, number>;
  nextAlertTimes: Record<string, string>;
  nextAlertTimestamps: Record<string, number>;
} {
  const activeSymbols = new Set<string>();
  const nextPeakMap: Record<string, number> = {};
  const nextAlertTimes: Record<string, string> = {};
  const nextAlertTimestamps: Record<string, number> = {};
  const prevAlertTimes = params.alertTimes ?? {};
  const prevAlertTimestamps = params.alertTimestamps ?? {};
  const nowMs = params.nowMs ?? Date.now();
  const warnings: ExitRadarWarning[] = [];

  const pushWarning = (w: Omit<ExitRadarWarning, 'timeWall'>) => {
    const firstWall = prevAlertTimes[w.id] ?? params.nowWall;
    const firstTs = prevAlertTimestamps[w.id] ?? nowMs;
    nextAlertTimes[w.id] = firstWall;
    nextAlertTimestamps[w.id] = firstTs;
    warnings.push({ ...w, timeWall: firstWall });
  };

  for (const pos of params.positions) {
    const asset = pos.asset.trim().toUpperCase();
    if (!asset || asset === 'TRY') continue;
    const held = pos.free + pos.locked;
    if (!(held > 0)) continue;
    const symbol = `${asset}TRY`;
    const market = params.marketRows.get(symbol);
    const livePrice =
      params.livePrices[symbol] ??
      (pos.live_price > 0 ? pos.live_price : (market?.last_price ?? 0));
    const tryValue = livePrice > 0 ? held * livePrice : pos.try_value;
    if (tryValue < 50 && pos.live_price > 0) continue;

    activeSymbols.add(symbol);
    const prevPeak = params.peakMap[symbol] ?? 0;
    const peak = livePrice > 0 ? Math.max(prevPeak, livePrice) : prevPeak;
    if (peak > 0) nextPeakMap[symbol] = peak;

    const pnlPct =
      pos.avg_cost && pos.avg_cost > 0 && livePrice > 0
        ? ((livePrice - pos.avg_cost) / pos.avg_cost) * 100
        : null;
    const revScore = market ? Math.round(market.pred_15m_rev * 100) : 0;
    const stop = params.stops.get(symbol);
    const hasActiveStop = Boolean(stop && !stop.needs_rearm && stop.stop_price > 0);
    const pullbackFromPeakPct =
      peak > 0 && livePrice > 0 ? ((peak - livePrice) / peak) * 100 : 0;

    if (stop?.exit_reason || stop?.sale_client_id) {
      pushWarning({
        id: `${symbol}:stop_exit`,
        symbol,
        asset,
        severity: 'critical',
        score: Math.max(85, revScore),
        reason: 'Akıllı stop çıkışı bekleniyor',
        detail: stop.exit_reason ? `Neden: ${stop.exit_reason}` : 'Satış emri takip ediliyor.',
        livePrice,
        pnlPct,
      });
    }

    if (stop?.needs_rearm) {
      pushWarning({
        id: `${symbol}:stop_rearm`,
        symbol,
        asset,
        severity: 'warning',
        score: Math.max(60, revScore),
        reason: 'Akıllı stop yeniden kurulmalı',
        detail: 'Pozisyon miktarı veya piyasa durumu değişti; BE/TRL kontrol edin.',
        livePrice,
        pnlPct,
      });
    } else if (stop?.price_stale) {
      pushWarning({
        id: `${symbol}:stop_stale`,
        symbol,
        asset,
        severity: 'warning',
        score: Math.max(55, revScore),
        reason: 'Stop fiyatı güncel değil',
        detail: stop.price_age_ms != null
          ? `Son veri ${Math.floor(stop.price_age_ms / 1000).toLocaleString('tr-TR')} sn önce alındı.`
          : 'Canlı fiyat akışı doğrulanamıyor.',
        livePrice,
        pnlPct,
      });
    }

    if (revScore >= 64) {
      pushWarning({
        id: `${symbol}:rev_critical`,
        symbol,
        asset,
        severity: 'critical',
        score: revScore,
        reason: `Güçlü dönüş baskısı (${revScore}/100)`,
        detail:
          pnlPct != null
            ? `Gerçek pozisyon K/Z ${pnlPct >= 0 ? '+' : ''}${pnlPct.toFixed(2)}% · Kâr alma/çıkış değerlendirin.`
            : 'ML dönüş skoru kritik eşik üstünde.',
        livePrice,
        pnlPct,
      });
    } else if (revScore >= 45) {
      pushWarning({
        id: `${symbol}:rev_warn`,
        symbol,
        asset,
        severity: 'warning',
        score: revScore,
        reason: `Çıkış sıkılaştırma (${revScore}/100)`,
        detail: hasActiveStop
          ? 'Stop aktif; tepe kaybına karşı BE/TRL takip edin.'
          : 'Aktif akıllı stop yok; BE veya TRL eklemeyi değerlendirin.',
        livePrice,
        pnlPct,
      });
    }

    if (pullbackFromPeakPct >= 1.5 && (pnlPct == null || pnlPct > 0)) {
      pushWarning({
        id: `${symbol}:peak_fade`,
        symbol,
        asset,
        severity: pullbackFromPeakPct >= 3.0 ? 'critical' : 'warning',
        score: Math.min(99, Math.round(pullbackFromPeakPct * 20)),
        reason: `Tepeden geri çekilme (-%${pullbackFromPeakPct.toFixed(2)})`,
        detail: 'İzlenen canlı tepe fiyatından geri dönüş tespit edildi.',
        livePrice,
        pnlPct,
      });
    } else if (pnlPct != null && pnlPct <= -3.0 && !hasActiveStop) {
      pushWarning({
        id: `${symbol}:drawdown_no_stop`,
        symbol,
        asset,
        severity: 'warning',
        score: Math.min(95, Math.round(Math.abs(pnlPct) * 12)),
        reason: `Zarar eşiği (${pnlPct.toFixed(2)}%) · Stop yok`,
        detail: 'Pozisyonda aktif BE/TRL akıllı stop bulunmuyor.',
        livePrice,
        pnlPct,
      });
    }
  }

  // Ensure closed positions leave no residual peaks or alert history
  for (const key of Object.keys(nextPeakMap)) {
    if (!activeSymbols.has(key)) delete nextPeakMap[key];
  }
  for (const key of Object.keys(nextAlertTimes)) {
    const sym = key.split(':')[0];
    if (!activeSymbols.has(sym)) delete nextAlertTimes[key];
  }
  for (const key of Object.keys(nextAlertTimestamps)) {
    const sym = key.split(':')[0];
    if (!activeSymbols.has(sym)) delete nextAlertTimestamps[key];
  }

  warnings.sort((a, b) => {
    const rank = { critical: 3, warning: 2, info: 1 };
    if (rank[b.severity] !== rank[a.severity]) return rank[b.severity] - rank[a.severity];
    return b.score - a.score;
  });

  return { warnings, nextPeakMap, nextAlertTimes, nextAlertTimestamps };
}
