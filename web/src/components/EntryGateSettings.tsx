import { useEffect, useState } from 'react';
import { RotateCcw, Save } from 'lucide-react';
import type { EntryGateConfig } from '../types';

export const DEFAULT_ENTRY_GATE: EntryGateConfig = {
  min_score: 38,
  max_stop_risk: 0.18,
  max_stop_risk_fast: 0.16,
  min_ml15_pct: 0,
  min_rise15_prob: 0,
  max_spread_pct: 1.5,
  require_up_gt_dn: false,
  aggressive: false,
  aggressive_alloc_pct: 100,
  aggressive_hold_sec: 60,
  aggressive_min_score: 30,
  aggressive_m1_min_pct: 0.5,
  paper_be_trigger_pct: 1.8,
  paper_be_floor_mult: 1.003,
  paper_trail_trigger_pct: 1.9,
  paper_trail_dist_pct: 0.8,
};

/** Agresif kâra geçme süresi seçenekleri (sn). */
const AGGRESSIVE_HOLD_OPTIONS = [15, 30, 45, 60, 90, 120];

const holdSec = (sec?: number) =>
  AGGRESSIVE_HOLD_OPTIONS.reduce(
    (best, o) => (Math.abs(o - (sec ?? 60)) < Math.abs(best - (sec ?? 60)) ? o : best),
    60,
  );

/** Agresif dilim seçenekleri: işlem sayısı ve girişler arası bekleme. */
const AGGRESSIVE_SLOTS: Array<{ pct: number; label: string; slots: number; stagger: number }> = [
  { pct: 100, label: '%100 · tek işlem', slots: 1, stagger: 0 },
  { pct: 50, label: '%50 · 2 işlem', slots: 2, stagger: 10 },
  { pct: 25, label: '%25 · 4 işlem', slots: 4, stagger: 5 },
];

const aggressivePct = (pct?: number) =>
  AGGRESSIVE_SLOTS.find((o) => Math.abs(o.pct - (pct ?? 100)) < 1)?.pct ?? 100;

const FIELD_BOUNDS = {
  min_score: [15, 85],
  max_stop_risk: [0.05, 0.5],
  max_stop_risk_fast: [0.05, 0.45],
  min_ml15_pct: [-0.5, 1],
  min_rise15_prob: [0, 1],
  max_spread_pct: [0.05, 1.5],
} as const;

function clamp(val: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, val));
}

export function EntryGateSettings({
  title,
  value,
  saving,
  onSave,
}: {
  title: string;
  value?: EntryGateConfig;
  saving?: boolean;
  onSave: (cfg: EntryGateConfig) => Promise<void> | void;
}) {
  const [draft, setDraft] = useState<EntryGateConfig>(value ?? DEFAULT_ENTRY_GATE);
  const [validationError, setValidationError] = useState<string | null>(null);

  useEffect(() => {
    if (value) {
      setDraft(value);
      setValidationError(null);
    }
  }, [value]);

  function handleSave() {
    const rawFields: Array<[keyof typeof FIELD_BOUNDS, string, number]> = [
      ['min_score', 'Min Skor', draft.min_score],
      ['max_stop_risk', 'Max StopRisk', draft.max_stop_risk],
      ['max_stop_risk_fast', 'Hızlı StopRisk', draft.max_stop_risk_fast],
      ['min_ml15_pct', 'Min ML15 (%)', draft.min_ml15_pct],
      ['min_rise15_prob', 'Min Rise15', draft.min_rise15_prob ?? 0],
      ['max_spread_pct', 'Max Spread (%)', draft.max_spread_pct],
    ];
    for (const [, label, val] of rawFields) {
      if (!Number.isFinite(val)) {
        setValidationError(`${label} geçerli bir sayı olmalıdır.`);
        return;
      }
    }
    const sanitized: EntryGateConfig = {
      ...draft,
      min_score: Math.round(clamp(draft.min_score, ...FIELD_BOUNDS.min_score)),
      max_stop_risk: clamp(draft.max_stop_risk, ...FIELD_BOUNDS.max_stop_risk),
      max_stop_risk_fast: clamp(draft.max_stop_risk_fast, ...FIELD_BOUNDS.max_stop_risk_fast),
      min_ml15_pct: clamp(draft.min_ml15_pct, ...FIELD_BOUNDS.min_ml15_pct),
      min_rise15_prob: clamp(draft.min_rise15_prob ?? 0, ...FIELD_BOUNDS.min_rise15_prob),
      max_spread_pct: clamp(draft.max_spread_pct, ...FIELD_BOUNDS.max_spread_pct),
      aggressive_alloc_pct: aggressivePct(draft.aggressive_alloc_pct),
      aggressive_hold_sec: holdSec(draft.aggressive_hold_sec),
    };
    if (sanitized.max_stop_risk_fast > sanitized.max_stop_risk) {
      setDraft(sanitized);
      setValidationError(
        `Hızlı StopRisk (${sanitized.max_stop_risk_fast}), Max StopRisk (${sanitized.max_stop_risk}) değerinden büyük olamaz.`
      );
      return;
    }
    setValidationError(null);
    setDraft(sanitized);
    void onSave(sanitized);
  }

  return (
    <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-2.5 text-xs">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="font-bold text-[var(--gold)]">{title}</span>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={saving}
            onClick={() => {
              setDraft(DEFAULT_ENTRY_GATE);
              setValidationError(null);
            }}
            className="touch-target rounded border border-[var(--border)] bg-[var(--subbar)] px-2.5 py-1 text-[11px] text-[var(--text)] inline-flex items-center gap-1"
          >
            <RotateCcw className="w-3 h-3" />
            Varsayılan
          </button>
          <button
            type="button"
            disabled={saving}
            onClick={handleSave}
            className="touch-target rounded bg-[#F0B90B] px-3 py-1 text-[11px] font-bold text-[#0B0E11] inline-flex items-center gap-1 disabled:opacity-50"
          >
            <Save className="w-3 h-3" />
            {saving ? 'Kaydediliyor...' : 'Eşikleri Kaydet'}
          </button>
        </div>
      </div>

      {validationError && (
        <div
          role="alert"
          className="rounded border border-[#F6465D]/40 bg-[#F6465D]/15 px-2.5 py-1.5 text-[11px] text-[var(--red)]"
        >
          {validationError}
        </div>
      )}

      <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-2">
        <label className="space-y-1">
          <span className="block text-[10px] text-[var(--muted)]">Min Skor (15-85)</span>
          <input
            type="number"
            min={15}
            max={85}
            step={1}
            value={draft.min_score}
            onChange={(e) => setDraft({ ...draft, min_score: Number(e.target.value) })}
            className="w-full rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1.5 font-mono text-[var(--text)]"
          />
        </label>
        <label className="space-y-1">
          <span className="block text-[10px] text-[var(--muted)]">Max StopRisk (0.05-0.50)</span>
          <input
            type="number"
            min={0.05}
            max={0.5}
            step={0.01}
            value={draft.max_stop_risk}
            onChange={(e) => setDraft({ ...draft, max_stop_risk: Number(e.target.value) })}
            className="w-full rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1.5 font-mono text-[var(--text)]"
          />
        </label>
        <label className="space-y-1">
          <span className="block text-[10px] text-[var(--muted)]">Hızlı StopRisk (0.05-0.45)</span>
          <input
            type="number"
            min={0.05}
            max={0.45}
            step={0.01}
            value={draft.max_stop_risk_fast}
            onChange={(e) => setDraft({ ...draft, max_stop_risk_fast: Number(e.target.value) })}
            className="w-full rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1.5 font-mono text-[var(--text)]"
          />
        </label>
        <label className="space-y-1">
          <span className="block text-[10px] text-[var(--muted)]">Min ML15 (%)</span>
          <input
            type="number"
            min={-0.5}
            max={1}
            step={0.01}
            value={draft.min_ml15_pct}
            onChange={(e) => setDraft({ ...draft, min_ml15_pct: Number(e.target.value) })}
            className="w-full rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1.5 font-mono text-[var(--text)]"
          />
        </label>
        <label className="space-y-1">
          <span className="block text-[10px] text-[var(--muted)]">Min Rise15 (0 = kapalı)</span>
          <input
            type="number"
            min={0}
            max={1}
            step={0.01}
            value={draft.min_rise15_prob ?? 0}
            onChange={(e) => setDraft({ ...draft, min_rise15_prob: Number(e.target.value) })}
            className="w-full rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1.5 font-mono text-[var(--text)]"
          />
        </label>
        <label className="space-y-1">
          <span className="block text-[10px] text-[var(--muted)]">Max Spread (%)</span>
          <input
            type="number"
            min={0.05}
            max={1.5}
            step={0.01}
            value={draft.max_spread_pct}
            onChange={(e) => setDraft({ ...draft, max_spread_pct: Number(e.target.value) })}
            className="w-full rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1.5 font-mono text-[var(--text)]"
          />
        </label>
      </div>

      <label className="inline-flex items-center gap-2 text-[11px] text-[var(--text)] cursor-pointer">
        <input
          type="checkbox"
          checked={draft.require_up_gt_dn}
          onChange={(e) => setDraft({ ...draft, require_up_gt_dn: e.target.checked })}
        />
        p_up &gt; p_dn (15dk yukarı olasılığı aşağıdan büyük) zorunlu
      </label>
      <label className="flex items-start gap-2 text-[11px] text-[var(--text)] cursor-pointer">
        <input
          type="checkbox"
          className="mt-0.5"
          checked={draft.aggressive}
          onChange={(e) => setDraft({ ...draft, aggressive: e.target.checked })}
        />
        <span>
          Agresif mod · alıcı desteği (bid derinliği) beklenmez; 60 sn içinde net kâra geçmezse (%0 ve altında) çıkış;
          net %1.5'e ulaşınca %0.8 kâr kilitlenir; net %1.8'de fiyatın %1 gerisinden trailing. Önce son M1 patlama
          sembolü (artıyorsa), değilse fırsat taramasının en hızlı artan sembolü. Paper ve gerçek otonom aynı ayarlarla
          ve aynı kurallarla çalışır.
        </span>
      </label>
      {draft.aggressive && (
        <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--text)]">
          {AGGRESSIVE_SLOTS.map((opt) => {
            const selected = aggressivePct(draft.aggressive_alloc_pct) === opt.pct;
            return (
              <button
                key={opt.pct}
                type="button"
                aria-pressed={selected}
                onClick={() => setDraft({ ...draft, aggressive_alloc_pct: opt.pct })}
                className={`rounded border px-2 py-1 ${
                  selected
                    ? 'border-[var(--gold)] bg-[#F0B90B]/15 text-[var(--gold)]'
                    : 'border-[var(--border)] text-[var(--muted)]'
                }`}
              >
                {opt.label}
              </button>
            );
          })}
          <span className="text-[10px] text-[var(--muted)]">
            · giriş arası {AGGRESSIVE_SLOTS.find((o) => o.pct === aggressivePct(draft.aggressive_alloc_pct))?.stagger ?? 0} sn
            {' '}· maks {AGGRESSIVE_SLOTS.find((o) => o.pct === aggressivePct(draft.aggressive_alloc_pct))?.slots ?? 1} açık işlem
          </span>
          <div className="flex w-full flex-wrap items-center gap-2 pt-1">
            <span className="text-[10px] text-[var(--muted)]">Kâra geçme süresi:</span>
            {AGGRESSIVE_HOLD_OPTIONS.map((sec) => {
              const selected = holdSec(draft.aggressive_hold_sec) === sec;
              return (
                <button
                  key={sec}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => setDraft({ ...draft, aggressive_hold_sec: sec })}
                  className={`rounded border px-2 py-1 ${
                    selected
                      ? 'border-[var(--gold)] bg-[#F0B90B]/15 text-[var(--gold)]'
                      : 'border-[var(--border)] text-[var(--muted)]'
                  }`}
                >
                  {sec} sn
                </button>
              );
            })}
            <span className="text-[10px] text-[var(--muted)]">içinde net kâra geçmezse çıkış</span>
          </div>
          <div className="flex w-full flex-wrap items-center gap-2 pt-1">
            <span className="text-[10px] text-[var(--muted)]">30 SN min skor:</span>
            <input
              type="number"
              min={0}
              max={100}
              step={1}
              value={Number.isFinite(draft.aggressive_min_score) ? draft.aggressive_min_score : 30}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  aggressive_min_score: Math.max(0, Math.min(100, Number(e.target.value) || 0)),
                })
              }
              aria-label="30 SN modeli minimum skoru"
              className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-right font-mono text-[11px]"
            />
            <span className="text-[10px] text-[var(--muted)]">
              /100 altındaki adaylara agresif giriş açılmaz (0 = kapalı)
            </span>
          </div>
          <div className="flex w-full flex-wrap items-center gap-2 pt-1">
            <span className="text-[10px] text-[var(--muted)]">M1 mum eşiği:</span>
            <input
              type="number"
              min={0}
              max={10}
              step={0.1}
              value={Number.isFinite(draft.aggressive_m1_min_pct) ? draft.aggressive_m1_min_pct : 0.5}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  aggressive_m1_min_pct: Math.max(0, Math.min(10, Number(e.target.value) || 0)),
                })
              }
              aria-label="M1 mum eşiği yüzdesi"
              className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-right font-mono text-[11px]"
            />
            <span className="text-[10px] text-[var(--muted)]">
              % ve üzeri artmış semboller; M1 PATLAMA + 30 SN toplamı en yüksek olan seçilir
            </span>
          </div>
          <div className="flex w-full flex-wrap items-center gap-2 pt-1">
            <span className="text-[10px] text-[var(--muted)]">Paper BE eşiği:</span>
            <input
              type="number"
              min={0.2}
              max={20}
              step={0.1}
              value={Number.isFinite(draft.paper_be_trigger_pct) ? draft.paper_be_trigger_pct : 1.8}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  paper_be_trigger_pct: Math.max(0.2, Math.min(20, Number(e.target.value) || 1.8)),
                })
              }
              className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-right font-mono text-[11px]"
            />
            <span className="text-[10px] text-[var(--muted)]">% · taban ×</span>
            <input
              type="number"
              min={1.0005}
              max={1.02}
              step={0.0005}
              value={Number.isFinite(draft.paper_be_floor_mult) ? draft.paper_be_floor_mult : 1.003}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  paper_be_floor_mult: Math.max(
                    1.0005,
                    Math.min(1.02, Number(e.target.value) || 1.003),
                  ),
                })
              }
              className="w-20 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-right font-mono text-[11px]"
            />
            <span className="text-[10px] text-[var(--muted)]">· Trailing eşiği</span>
            <input
              type="number"
              min={0.2}
              max={20}
              step={0.1}
              value={
                Number.isFinite(draft.paper_trail_trigger_pct) ? draft.paper_trail_trigger_pct : 1.9
              }
              onChange={(e) =>
                setDraft({
                  ...draft,
                  paper_trail_trigger_pct: Math.max(
                    0.2,
                    Math.min(20, Number(e.target.value) || 1.9),
                  ),
                })
              }
              className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-right font-mono text-[11px]"
            />
            <span className="text-[10px] text-[var(--muted)]">% · mesafe</span>
            <input
              type="number"
              min={0.1}
              max={5}
              step={0.1}
              value={Number.isFinite(draft.paper_trail_dist_pct) ? draft.paper_trail_dist_pct : 0.8}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  paper_trail_dist_pct: Math.max(0.1, Math.min(5, Number(e.target.value) || 0.8)),
                })
              }
              className="w-16 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1 text-right font-mono text-[11px]"
            />
            <span className="text-[10px] text-[var(--muted)]">%</span>
          </div>
        </div>
      )}
    </div>
  );
}
export default EntryGateSettings;
