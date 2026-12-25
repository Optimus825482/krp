import { useEffect, useState } from 'react';
import { Download } from 'lucide-react';
import { useAppStore } from '../store';

interface MlStatusDto {
  meta: {
    trained_at: string;
    raw_rows: number;
    episodes: number;
    symbols: number;
    oos_auc_fast_riser: number;
    oos_auc_exit_reversal: number;
    oos_auc_15m_up: number;
    oos_auc_15m_dn: number;
    oos_rmse_15m_ret: number;
  };
  matured_total: number;
  matured_hits: number;
  hit_rate_pct: number;
  recent_forecasts: Array<{
    symbol: string;
    pred_15m_pct: number;
    actual_pct: number | null;
    hit: boolean | null;
    created_at: string;
  }>;
}

export function ReportsMlView() {
  const snapshot = useAppStore((s) => s.snapshot);
  const [ml, setMl] = useState<MlStatusDto | null>(null);
  const [scans24h, setScans24h] = useState<number>(0);

  useEffect(() => {
    fetch('/api/ml/status')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => d && setMl(d));
    fetch('/api/reports')
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => d && setScans24h(d.scans_24h ?? 0));
  }, []);

  function exportPaperCsv() {
    const trades = snapshot?.paper.closed_trades ?? [];
    const header = 'entry_wall,exit_wall,symbol,qty_try,net_pnl_try,net_pnl_pct,exit_reason\n';
    const lines = trades
      .map(
        (t) =>
          `${t.entry_wall},${t.exit_wall},${t.symbol},${t.qty_try.toFixed(2)},${t.net_pnl_try.toFixed(2)},${t.net_pnl_pct.toFixed(2)},"${t.exit_reason}"`
      )
      .join('\n');
    const blob = new Blob([header + lines], { type: 'text/csv;charset=utf-8;' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'paper_trades_rapor.csv';
    a.click();
    URL.revokeObjectURL(url);
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <div>
          <h2 className="text-sm font-bold text-[var(--text)]">Hibrit Master ML & 24 Saat Raporu</h2>
          <p className="text-xs text-[var(--muted)]">
            Son 24s PostgreSQL Tarama Kaydı: {scans24h.toLocaleString('tr-TR')} · 15dk Canlı İsabet: %
            {(ml?.hit_rate_pct ?? 0).toFixed(1)} ({ml?.matured_hits ?? 0}/{ml?.matured_total ?? 0})
          </p>
        </div>
        <button
          onClick={exportPaperCsv}
          className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
        >
          <Download className="w-3.5 h-3.5 text-[var(--gold)]" />
          CSV İndir
        </button>
      </div>

      {ml && (
        <div className="grid grid-cols-2 sm:grid-cols-5 gap-2">
          <ModelCard name="Fast-Riser" metric={`AUC ${ml.meta.oos_auc_fast_riser.toFixed(4)}`} />
          <ModelCard name="Exit-Reversal" metric={`AUC ${ml.meta.oos_auc_exit_reversal.toFixed(4)}`} />
          <ModelCard name="15m Yukarı" metric={`AUC ${ml.meta.oos_auc_15m_up.toFixed(4)}`} />
          <ModelCard name="15m Düşüş" metric={`AUC ${ml.meta.oos_auc_15m_dn.toFixed(4)}`} />
          <ModelCard name="15m Getiri" metric={`RMSE ${ml.meta.oos_rmse_15m_ret.toFixed(3)}%`} />
        </div>
      )}

      <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <div className="border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs font-semibold text-[var(--text)]">
          SON 15 DK ML TAHMİNLERİ
        </div>
        <table className="w-full text-left border-collapse text-xs">
          <thead>
            <tr className="border-b border-[var(--border)] text-[var(--muted)]">
              <th className="py-2 px-3">Saat</th>
              <th className="py-2 px-2">Sembol</th>
              <th className="py-2 px-2 text-right">Tahmin</th>
              <th className="py-2 px-2 text-right">Gerçek</th>
              <th className="py-2 px-3 text-right">Sonuç</th>
            </tr>
          </thead>
          <tbody>
            {(ml?.recent_forecasts ?? []).map((f, idx) => (
              <tr key={idx} className="border-b border-[var(--border)]/60 last:border-0">
                <td className="py-2 px-3 font-mono text-[var(--muted)]">{f.created_at}</td>
                <td className="py-2 px-2 font-semibold text-[var(--text)]">{f.symbol}</td>
                <td
                  className={`py-2 px-2 text-right font-mono ${
                    f.pred_15m_pct >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                  }`}
                >
                  {f.pred_15m_pct >= 0 ? '+' : ''}
                  {f.pred_15m_pct.toFixed(2)}%
                </td>
                <td className="py-2 px-2 text-right font-mono text-[var(--text)]">
                  {f.actual_pct == null
                    ? 'Bekliyor'
                    : `${f.actual_pct >= 0 ? '+' : ''}${f.actual_pct.toFixed(2)}%`}
                </td>
                <td className="py-2 px-3 text-right">
                  {f.hit == null ? (
                    <span className="text-[var(--muted)]">—</span>
                  ) : f.hit ? (
                    <span className="text-[var(--green)] font-semibold">İSABET</span>
                  ) : (
                    <span className="text-[var(--red)] font-semibold">KAÇTI</span>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function ModelCard({ name, metric }: { name: string; metric: string }) {
  return (
    <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2.5">
      <div className="text-[10px] text-[var(--muted)]">{name}</div>
      <div className="mt-0.5 font-mono text-xs font-bold text-[var(--green)]">{metric}</div>
    </div>
  );
}
