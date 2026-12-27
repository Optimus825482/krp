import { useEffect, useState, type FormEvent } from 'react';
import { Bell, CheckCircle2, KeyRound, Moon, Pause, Play, Plus, RefreshCw, Sparkles, Sun, Trash2, Type, X, Zap } from 'lucide-react';
import type { Control } from '../Desk';
import { useAppStore, type FontScale } from '../store';
import {
  getNotificationAvailability,
  loadM1BurstSettings,
  saveM1BurstSettings,
  type M1BurstSettings,
} from './alertsCore';

interface SettingsDto {
  db_connected: boolean;
  db_error: string | null;
  binance_tr_configured: boolean;
  binance_tr_api_key_masked: string;
  binance_tr_api_secret_masked: string;
  llm_provider: string;
  llm_base_url: string;
  llm_api_key_configured: boolean;
  llm_api_key_masked: string;
  llm_model: string;
  llm_models: string[];
  elite_alerts_enabled: boolean;
}

const PRESETS: Record<string, { label: string; url: string; model: string }> = {
  openai: { label: 'OpenAI', url: 'https://api.openai.com/v1', model: 'gpt-4o-mini' },
  deepseek: { label: 'DeepSeek', url: 'https://api.deepseek.com/v1', model: 'deepseek-chat' },
  openrouter: { label: 'OpenRouter', url: 'https://openrouter.ai/api/v1', model: 'deepseek/deepseek-chat' },
  gemini: {
    label: 'Gemini (OpenAI)',
    url: 'https://generativelanguage.googleapis.com/v1beta/openai',
    model: 'gemini-2.5-flash',
  },
  custom: { label: 'Özel / 9Router', url: 'http://localhost:20128/v1', model: 'deepseek-chat' },
};

export function SettingsView({ control }: { control?: Control }) {
  const theme = useAppStore((s) => s.theme);
  const setTheme = useAppStore((s) => s.setTheme);
  const fontScale = useAppStore((s) => s.fontScale);
  const setFontScale = useAppStore((s) => s.setFontScale);
  const [dto, setDto] = useState<SettingsDto | null>(null);
  const [provider, setProvider] = useState('openai');
  const [baseUrl, setBaseUrl] = useState('https://api.openai.com/v1');
  const [llmKey, setLlmKey] = useState('');
  const [model, setModel] = useState('gpt-4o-mini');
  const [models, setModels] = useState<string[]>(['gpt-4o-mini']);
  const [newModel, setNewModel] = useState('');
  const [eliteAlerts, setEliteAlerts] = useState(true);

  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<{ ok: boolean; msg: string } | null>(null);
  const [notifPerm, setNotifPerm] = useState<string>(
    typeof Notification !== 'undefined' ? Notification.permission : 'unsupported'
  );
  const [m1Burst, setM1Burst] = useState<M1BurstSettings>(() => loadM1BurstSettings());
  const notifAvailability = getNotificationAvailability();

  function updateM1Burst(patch: Partial<M1BurstSettings>) {
    setM1Burst((prev) => {
      const saved = saveM1BurstSettings({ ...prev, ...patch });
      window.dispatchEvent(new Event('m1-burst-settings-changed'));
      return saved;
    });
  }

  useEffect(() => {
    fetch('/api/settings')
      .then((r) => (r.ok ? r.json() : null))
      .then((d: SettingsDto | null) => {
        if (!d) return;
        setDto(d);
        setProvider(d.llm_provider || 'openai');
        setBaseUrl(d.llm_base_url || 'https://api.openai.com/v1');
        setModel(d.llm_model || 'gpt-4o-mini');
        const list = Array.isArray(d.llm_models) && d.llm_models.length > 0 ? d.llm_models : [d.llm_model || 'gpt-4o-mini'];
        setModels(list);
        setEliteAlerts(d.elite_alerts_enabled);
      });
  }, []);

  function applyPreset(key: string) {
    setProvider(key);
    const p = PRESETS[key];
    if (p) {
      setBaseUrl(p.url);
      setModel(p.model);
      setModels((prev) => (prev.includes(p.model) ? prev : [p.model, ...prev]));
    }
  }

  function addModelToList() {
    const m = newModel.trim();
    if (!m) return;
    setModels((prev) => (prev.includes(m) ? prev : [...prev, m]));
    setModel(m);
    setNewModel('');
  }

  function removeModel(m: string) {
    setModels((prev) => {
      const next = prev.filter((x) => x !== m);
      if (next.length === 0) return prev;
      if (model === m) setModel(next[0]);
      return next;
    });
  }

  async function save(e: FormEvent) {
    e.preventDefault();
    if (saving) return;
    setSaving(true);
    setStatusMsg(null);
    const activeModel = model.trim() || models[0] || 'gpt-4o-mini';
    const nextModels = models.includes(activeModel) ? models : [activeModel, ...models];
    try {
      const res = await fetch('/api/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          llm_provider: provider,
          llm_base_url: baseUrl.trim(),
          llm_api_key: llmKey.trim() || undefined,
          llm_model: activeModel,
          llm_models: nextModels,
          elite_alerts_enabled: eliteAlerts,
        }),
      });
      if (res.ok) {
        const updated: SettingsDto = await res.json();
        setDto(updated);
        setModels(updated.llm_models);
        setLlmKey('');
        setStatusMsg('Ayarlar şifreli olarak PostgreSQL veritabanına kaydedildi.');
      } else {
        const err = await res.json().catch(() => ({}));
        setStatusMsg(err.error || 'Kayıt sırasında hata oluştu.');
      }
    } finally {
      setSaving(false);
    }
  }

  async function clearSecret(kind: 'tr' | 'llm') {
    const res = await fetch('/api/settings', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        clear_binance_tr: kind === 'tr',
        clear_llm_key: kind === 'llm',
      }),
    });
    if (res.ok) setDto(await res.json());
  }

  async function testLlm() {
    if (testing) return;
    setTesting(true);
    setTestResult(null);
    try {
      const res = await fetch('/api/settings/test-llm', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          llm_provider: provider,
          llm_base_url: baseUrl.trim(),
          llm_api_key: llmKey.trim() || undefined,
          llm_model: model.trim(),
          llm_models: models,
        }),
      });
      const data = await res.json().catch(() => ({ ok: false, message: 'Hata' }));
      setTestResult({ ok: Boolean(data.ok), msg: data.message ?? 'Bilinmeyen sonuç' });
      if (data.ok && data.settings) {
        setDto(data.settings);
        setModels(data.settings.llm_models);
        setLlmKey('');
      }
    } finally {
      setTesting(false);
    }
  }

  async function requestNotif() {
    if (typeof Notification === 'undefined') return;
    const perm = await Notification.requestPermission();
    setNotifPerm(perm);
  }

  return (
    <form onSubmit={save} className="min-w-0 w-full space-y-3 max-w-4xl mx-auto">
      {dto && (
        <div
          className={`rounded-lg border px-3 py-2 text-xs flex flex-wrap items-center justify-between gap-2 min-w-0 [overflow-wrap:anywhere] ${
            dto.db_connected
              ? 'border-[#0ECB81]/35 bg-[#0ECB81]/10 text-[var(--green)]'
              : 'border-[#F6465D]/40 bg-[#F6465D]/10 text-[var(--red)]'
          }`}
        >
          <span>
            {dto.db_connected
              ? 'PostgreSQL: Bağlı · Tüm API anahtarları ve modeller kalıcı saklanıyor.'
              : `PostgreSQL Bağlı Değil: ${dto.db_error || 'Geçici bellek modu (redeployda sıfırlanır)'}`}
          </span>
        </div>
      )}

      {/* Tarama Döngüsü Kontrolü */}
      {control && (
        <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-xs font-bold text-[var(--text)]">TARAMA DÖNGÜSÜ</h2>
              <p className="text-[11px] text-[var(--muted)]">
                Tur #{control.scan?.round ?? 0} ·{' '}
                {control.scan?.running
                  ? 'Tarama çalışıyor…'
                  : control.scan?.paused
                    ? 'Duraklatıldı'
                    : `Sonraki tarama ${control.scan?.left ?? 0}sn`}
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
              {([5, 10, 15, 30] as const).map((sec) => (
                <button
                  key={sec}
                  type="button"
                  disabled={control.busy}
                  onClick={() => void control.update({ seconds: sec })}
                  className={`touch-target rounded-md px-2.5 py-1.5 text-xs font-mono font-semibold ${
                    control.scan?.seconds === sec
                      ? 'bg-[#F0B90B] text-[#0B0E11]'
                      : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
                  }`}
                >
                  {sec}sn
                </button>
              ))}
              <button
                type="button"
                disabled={!control.scan || control.busy}
                onClick={() => void control.update({ paused: !control.scan?.paused })}
                className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] inline-flex items-center gap-1.5"
              >
                {control.scan?.paused ? <Play className="w-3.5 h-3.5" /> : <Pause className="w-3.5 h-3.5" />}
                {control.scan?.paused ? 'Devam Et' : 'Duraklat'}
              </button>
              <button
                type="button"
                disabled={control.busy || control.scan?.running}
                onClick={() => void control.update({ scan: true })}
                className="touch-target rounded-md bg-[#0ECB81] px-3 py-1.5 text-xs font-bold text-[#0B0E11] inline-flex items-center gap-1.5 disabled:opacity-50"
              >
                <RefreshCw className={`w-3.5 h-3.5 ${control.scan?.running ? 'animate-spin' : ''}`} />
                Şimdi Tara
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Görünüm / Tema */}
      <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-xs font-bold text-[var(--text)]">GÖRÜNÜM / TEMA</h2>
          <p className="text-[11px] text-[var(--muted)]">
            Koyu (Dark) veya Açık (Light) arayüz temasını seçin.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
          <button
            type="button"
            onClick={() => setTheme('dark')}
            className={`touch-target rounded-md px-3 py-1.5 text-xs font-semibold flex items-center gap-1.5 ${
              theme === 'dark'
                ? 'bg-[#F0B90B] text-[#0B0E11]'
                : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
            }`}
          >
            <Moon className="w-3.5 h-3.5" />
            Koyu Tema
          </button>
          <button
            type="button"
            onClick={() => setTheme('light')}
            className={`touch-target rounded-md px-3 py-1.5 text-xs font-semibold flex items-center gap-1.5 ${
              theme === 'light'
                ? 'bg-[#F0B90B] text-[#0B0E11]'
                : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
            }`}
          >
            <Sun className="w-3.5 h-3.5" />
            Açık Tema
          </button>
        </div>
      </div>

      {/* Yazı Font Boyutu */}
      <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2 min-w-0">
          <Type className="w-4 h-4 text-[var(--gold)] shrink-0" />
          <div className="min-w-0">
            <h2 className="text-xs font-bold text-[var(--text)]">YAZI FONT BOYUTU</h2>
            <p className="text-[11px] text-[var(--muted)]">
              Tüm arayüz yazı ölçeğini göz konforunuza göre ayarlayın.
            </p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
          {(
            [
              ['sm', 'Küçük'],
              ['md', 'Normal'],
              ['lg', 'Büyük'],
              ['xl', 'Çok Büyük'],
            ] as Array<[FontScale, string]>
          ).map(([key, label]) => (
            <button
              key={key}
              type="button"
              onClick={() => setFontScale(key)}
              className={`touch-target rounded-md px-3 py-1.5 text-xs font-semibold ${
                fontScale === key
                  ? 'bg-[#F0B90B] text-[#0B0E11]'
                  : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {/* Binance TR API (.env / Coolify Environment) */}
      <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <KeyRound className="w-4 h-4 text-[var(--gold)] shrink-0" />
          <div className="min-w-0 [overflow-wrap:anywhere]">
            <h2 className="text-xs font-bold text-[var(--text)]">BİNANCE TR API ANAHTARLARI</h2>
            <p className="text-[11px] text-[var(--muted)]">
              Güvenlik için yalnızca sunucu ortam değişkenlerinden (<code>BINANCE_TR_API_KEY</code> /{' '}
              <code>BINANCE_TR_API_SECRET</code>) okunur.
            </p>
          </div>
        </div>
        <span
          className={`max-w-full [overflow-wrap:anywhere] rounded px-2.5 py-1 text-[11px] font-semibold ${
            dto?.binance_tr_configured
              ? 'bg-[#0ECB81]/15 text-[var(--green)]'
              : 'bg-[var(--subbar)] text-[var(--muted)]'
          }`}
        >
          {dto?.binance_tr_configured
            ? `ENV Bağlı (${dto.binance_tr_api_key_masked})`
            : 'ENV Tanımlı Değil'}
        </span>
      </div>

      {/* LLM Provider & Model */}
      <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2 min-w-0">
          <h2 className="text-xs font-bold text-[var(--text)] flex items-center gap-1.5 min-w-0">
            <Sparkles className="w-4 h-4 text-[var(--gold)] shrink-0" />
            LLM SAĞLAYICI, BASE URL & MODEL
          </h2>
          <div className="flex flex-wrap items-center gap-2 min-w-0 max-w-full">
            <span
              className={`rounded px-2 py-0.5 text-[10px] font-semibold ${
                dto?.llm_api_key_configured
                  ? 'bg-[#0ECB81]/15 text-[var(--green)]'
                  : 'bg-[var(--subbar)] text-[var(--muted)]'
              }`}
            >
              {dto?.llm_api_key_configured ? `Key: ${dto.llm_api_key_masked}` : 'Key yok'}
            </span>
            {dto?.llm_api_key_configured && (
              <button
                type="button"
                onClick={() => clearSecret('llm')}
                className="text-[var(--red)] p-1"
                title="LLM API Key sil"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            )}
          </div>
        </div>

        <div className="flex flex-wrap gap-1.5">
          {Object.entries(PRESETS).map(([k, p]) => (
            <button
              key={k}
              type="button"
              onClick={() => applyPreset(k)}
              className={`touch-target rounded-md px-2.5 py-1 text-xs ${
                provider === k
                  ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                  : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--muted)]'
              }`}
            >
              {p.label}
            </button>
          ))}
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
          <div className="sm:col-span-2">
            <label className="block text-[11px] text-[var(--muted)] mb-1">Base URL</label>
            <input
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
              placeholder="https://api.openai.com/v1"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-sm text-[var(--text)] outline-none focus:border-[#F0B90B]"
            />
          </div>
          <div>
            <label className="block text-[11px] text-[var(--muted)] mb-1">Aktif Model</label>
            <input
              value={model}
              onChange={(e) => setModel(e.target.value)}
              placeholder="gpt-4o-mini"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-sm text-[var(--text)] outline-none focus:border-[#F0B90B]"
            />
          </div>
        </div>

        {/* Kayıtlı Modeller Listesi + Yeni Model Ekleme */}
        <div className="space-y-2">
          <div className="text-[11px] text-[var(--muted)]">
            Sağlayıcı Modelleri (tıklayarak aktif modeli seçin)
          </div>
          <div className="flex flex-wrap gap-1.5 min-w-0 max-w-full">
            {models.map((m) => (
              <div
                key={m}
                className={`inline-flex items-center gap-1 min-w-0 max-w-full rounded-md px-2.5 py-1 text-xs ${
                  model === m
                    ? 'bg-[#F0B90B] text-[#0B0E11] font-semibold'
                    : 'border border-[var(--border)] bg-[var(--subbar)] text-[var(--text)]'
                }`}
              >
                <button type="button" onClick={() => setModel(m)} className="touch-target min-w-0 [overflow-wrap:anywhere] text-left">
                  {m}
                </button>
                {models.length > 1 && (
                  <button
                    type="button"
                    onClick={() => removeModel(m)}
                    className="touch-target shrink-0 inline-flex items-center justify-center opacity-70 hover:opacity-100"
                    aria-label={`${m} sil`}
                  >
                    <X className="w-3 h-3" />
                  </button>
                )}
              </div>
            ))}
          </div>
          <div className="flex flex-wrap gap-2 min-w-0 max-w-full">
            <input
              value={newModel}
              onChange={(e) => setNewModel(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  addModelToList();
                }
              }}
              placeholder="Yeni model adı ekle (ör. deepseek-r1, claude-sonnet-4)"
              className="flex-1 min-w-[120px] max-w-full w-full sm:w-auto rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-1.5 text-sm text-[var(--text)] outline-none focus:border-[#F0B90B]"
            />
            <button
              type="button"
              onClick={addModelToList}
              className="touch-target shrink-0 max-w-full rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1"
            >
              <Plus className="w-3.5 h-3.5 shrink-0" />
              Ekle
            </button>
          </div>
        </div>

        <div>
          <label className="block text-[11px] text-[var(--muted)] mb-1">LLM API Key</label>
          <input
            type="password"
            value={llmKey}
            onChange={(e) => setLlmKey(e.target.value)}
            placeholder={dto?.llm_api_key_masked || 'sk-...'}
            className="w-full rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-sm text-[var(--text)] outline-none focus:border-[#F0B90B]"
          />
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={testLlm}
            disabled={testing}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] disabled:opacity-50"
          >
            {testing ? 'Test ediliyor...' : 'LLM Bağlantısını Test Et'}
          </button>
          {testResult && (
            <span
              className={`text-xs font-medium [overflow-wrap:anywhere] ${
                testResult.ok ? 'text-[var(--green)]' : 'text-[var(--red)]'
              }`}
            >
              {testResult.msg}
            </span>
          )}
        </div>
      </div>

      {/* M1 Patlama Uyarıları (localStorage) */}
      <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2.5 min-w-0">
            <Zap className="w-4 h-4 text-[var(--gold)] shrink-0" />
            <div className="min-w-0">
              <div className="text-xs font-bold text-[var(--text)]">M1 Patlama Uyarıları</div>
              <div className="text-[11px] text-[var(--muted)]">
                1 dakikalık sert yükselişte tekil piyasa alım önizlemesi (%50 / %100 serbest TRY, rotasyon yok).
              </div>
            </div>
          </div>
          <label className="touch-target inline-flex items-center gap-2 text-xs font-semibold text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={m1Burst.enabled}
              onChange={(e) => updateM1Burst({ enabled: e.target.checked })}
            />
            {m1Burst.enabled ? 'Aktif' : 'Kapalı'}
          </label>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 text-xs">
          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--muted)]">Uyarı Süresi (saniye, 10–300)</span>
            <input
              type="number"
              min={10}
              max={300}
              step={5}
              value={m1Burst.durationSec}
              onChange={(e) => updateM1Burst({ durationSec: Number(e.target.value) })}
              className="w-full rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-base sm:text-sm font-mono text-[var(--text)] outline-none focus:border-[#F0B90B]"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--muted)]">Minimum 1dk Artış (%)</span>
            <input
              type="number"
              min={0.5}
              max={20}
              step={0.1}
              value={m1Burst.minChg1mPct}
              onChange={(e) => updateM1Burst({ minChg1mPct: Number(e.target.value) })}
              className="w-full rounded-md border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-base sm:text-sm font-mono text-[var(--text)] outline-none focus:border-[#F0B90B]"
            />
          </label>
        </div>

        <div className="flex flex-wrap items-center gap-3 text-xs">
          <label className="touch-target inline-flex items-center gap-1.5 text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={m1Burst.sound}
              onChange={(e) => updateM1Burst({ sound: e.target.checked })}
            />
            Uyarı Sesi
          </label>
          <label className="touch-target inline-flex items-center gap-1.5 text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={m1Burst.browserNotification}
              disabled={!notifAvailability.supported}
              onChange={(e) => updateM1Burst({ browserNotification: e.target.checked })}
            />
            Tarayıcı Bildirimi
          </label>
          {notifAvailability.supported && notifPerm !== 'granted' && (
            <button
              type="button"
              onClick={requestNotif}
              className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-xs text-[var(--gold)]"
            >
              Bildirim İzni Ver
            </button>
          )}
        </div>

        {notifAvailability.fallbackMessage && (
          <p role="status" className="rounded-md border border-[#F0B90B]/35 bg-[#F0B90B]/10 px-2.5 py-1.5 text-[11px] text-[var(--gold)]">
            {notifAvailability.fallbackMessage}
          </p>
        )}
      </div>

      {/* PWA Bildirimler */}
      <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 min-w-0">
          <Bell className="w-4 h-4 text-[var(--gold)] shrink-0" />
          <div className="min-w-0">
            <div className="text-xs font-bold text-[var(--text)]">ELİT Fırsat Bildirimleri</div>
            <div className="text-[11px] text-[var(--muted)]">
              Yeni ELİT fırsat çıktığında uygulama içi şerit ve tarayıcı bildirimi göster.
            </div>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 min-w-0 max-w-full">
          <label className="flex items-center gap-1.5 text-xs text-[var(--text)] cursor-pointer">
            <input
              type="checkbox"
              checked={eliteAlerts}
              onChange={(e) => setEliteAlerts(e.target.checked)}
            />
            Aktif
          </label>
          {notifPerm !== 'granted' && notifPerm !== 'unsupported' && (
            <button
              type="button"
              onClick={requestNotif}
              className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-xs text-[var(--gold)]"
            >
              Bildirim İzni Ver
            </button>
          )}
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 min-w-0 max-w-full">
        {statusMsg ? (
          <span className="text-xs text-[var(--green)] flex items-center gap-1 min-w-0 [overflow-wrap:anywhere]">
            <CheckCircle2 className="w-3.5 h-3.5 shrink-0" />
            {statusMsg}
          </span>
        ) : (
          <span />
        )}
        <button
          type="submit"
          disabled={saving}
          className="touch-target max-w-full rounded-lg bg-[#F0B90B] px-5 py-2 text-xs font-bold text-[#0B0E11]"
        >
          {saving ? 'Kaydediliyor...' : 'Ayarları Kaydet'}
        </button>
      </div>
    </form>
  );
}
