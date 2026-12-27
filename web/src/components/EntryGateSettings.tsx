import { useEffect, useState } from 'react';
import { RotateCcw, Save } from 'lucide-react';
import type { EntryGateConfig } from '../types';

export const DEFAULT_ENTRY_GATE: EntryGateConfig = {
  min_score: 38,
  max_stop_risk: 0.18,
  max_stop_risk_fast: 0.16,
  max_climax_liq_usdt: 7500,
  min_ml15_pct: 0,
  max_spread_pct: 0.3,
  min_edge_cost_mult: 0.85,
  require_up_gt_dn: true,
};

const FIELD_BOUNDS = {
  min_score: [15, 85],
  max_stop_risk: [0.05, 0.5],
  max_stop_risk_fast: [0.05, 0.45],
  max_climax_liq_usdt: [1000, 50000],
  min_ml15_pct: [-0.5, 1],
  max_spread_pct: [0.05, 1.5],
  min_edge_cost_mult: [0, 3],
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
      ['max_climax_liq_usdt', 'Max Liq ($)', draft.max_climax_liq_usdt],
      ['min_ml15_pct', 'Min ML15 (%)', draft.min_ml15_pct],
      ['max_spread_pct', 'Max Spread (%)', draft.max_spread_pct],
      ['min_edge_cost_mult', 'Min Edge/Maliyet', draft.min_edge_cost_mult ?? 0.85],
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
      max_climax_liq_usdt: clamp(draft.max_climax_liq_usdt, ...FIELD_BOUNDS.max_climax_liq_usdt),
      min_ml15_pct: clamp(draft.min_ml15_pct, ...FIELD_BOUNDS.min_ml15_pct),
      max_spread_pct: clamp(draft.max_spread_pct, ...FIELD_BOUNDS.max_spread_pct),
      min_edge_cost_mult: clamp(draft.min_edge_cost_mult ?? 0.85, ...FIELD_BOUNDS.min_edge_cost_mult),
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
          <span className="block text-[10px] text-[var(--muted)]">Max Liq ($)</span>
          <input
            type="number"
            min={1000}
            max={50000}
            step={250}
            value={draft.max_climax_liq_usdt}
            onChange={(e) => setDraft({ ...draft, max_climax_liq_usdt: Number(e.target.value) })}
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
        <label className="space-y-1">
          <span className="block text-[10px] text-[var(--muted)]">Min Edge/Maliyet (0-3x)</span>
          <input
            type="number"
            min={0}
            max={3}
            step={0.05}
            value={draft.min_edge_cost_mult ?? 0.85}
            onChange={(e) => setDraft({ ...draft, min_edge_cost_mult: Number(e.target.value) })}
            className="w-full rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1.5 font-mono tabular-nums text-[var(--text)]"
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
    </div>
  );
}
export default EntryGateSettings;
