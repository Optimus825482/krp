import { useEffect, useState } from 'react';
import { Download, RefreshCw } from 'lucide-react';
import { useAppStore } from '../store';
import type { DriftStatus, MlStatusResponse } from '../types';

interface ReportsDto {
  scans_24h: number;
  elite_scans_24h: number;
  fast_scans_24h: number;
  opp_eval_total: number;
  opp_eval_hits: number;
  opp_eval_hit_pct: number;
  opp_avg_ret_pct: number;
  ai_pred_total: number;
  ai_pred_hits: number;
  ai_pred_hit_pct: number;
  live_symbols: number;
  elite_now: number;
  fast_now: number;
}

export function ReportsMlView({ mode = 'all' }: { mode?: 'all' | 'ml' | 'reports' }) {
  const snapshot = useAppStore((s) => s.snapshot);
  const openChart = useAppStore((s) => s.openChart);
  const [ml, setMl] = useState<MlStatusResponse | null>(null);
  const [rep, setRep] = useState<ReportsDto | null>(null);
  const [busy, setBusy] = useState(false);

  async function refreshAll() {
    setBusy(true);
    try {
      const [mRes, rRes] = await Promise.all([fetch('/api/ml/status'), fetch('/api/reports')]);
      if (mRes.ok) setMl(await mRes.json());
      if (rRes.ok) setRep(await rRes.json());
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    refreshAll();
    const timer = window.setInterval(refreshAll, 20000);
    const onRefresh = () => void refreshAll();
    window.addEventListener('desk-refresh', onRefresh);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('desk-refresh', onRefresh);
    };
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
    downloadCsv('paper_trades_rapor.csv', header + lines);
  }

  function exportForecastsCsv() {
    const rows = ml?.recent_forecasts ?? [];
    const header = 'created_at,symbol,entry_price,actual_price,pred_15m_pct,actual_pct,hit\n';
    const lines = rows
      .map(
        (f) =>
          `${f.created_at},${f.symbol},${f.entry_price},${f.actual_price ?? ''},${f.pred_15m_pct.toFixed(3)},${f.actual_pct?.toFixed(3) ?? ''},${f.hit ?? ''}`
      )
      .join('\n');
    downloadCsv('ml_15dk_tahmin_karnesi.csv', header + lines);
  }

  function downloadCsv(filename: string, content: string) {
    const blob = new Blob([content], { type: 'text/csv;charset=utf-8;' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    a.click();
    URL.revokeObjectURL(url);
  }

  const paper = snapshot?.paper;
  const driftStatus: DriftStatus = ml?.drift_status ?? 'OK';
  const driftBadgeCls =
    driftStatus === 'DRIFT'
      ? 'bg-[#F6465D]/15 text-[var(--red)] border border-[#F6465D]/35'
      : driftStatus === 'WARN'
        ? 'bg-[#F0B90B]/15 text-[var(--gold)] border border-[#F0B90B]/35'
        : 'bg-[#0ECB81]/15 text-[var(--green)] border border-[#0ECB81]/35';
  const brierSamples = ml?.brier_samples ?? ml?.matured_total ?? 0;

  return (
    <div className="space-y-3">
      {/* Başlık & Kontrol */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <div>
          <h2 className="text-sm font-bold text-[var(--text)]">
            Fırsat Başarısı, Hibrit Master ML & 24 Saat Raporu
          </h2>
          <p className="text-xs text-[var(--muted)]">
            Süresi dolan 15dk tahminler her 15sn taramada ve sayfa yenilemede otomatik ölçülür.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            onClick={refreshAll}
            disabled={busy}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${busy ? 'animate-spin' : ''}`} />
            Yenile & Değerlendir
          </button>
          <button
            onClick={exportForecastsCsv}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <Download className="w-3.5 h-3.5 text-[var(--gold)]" />
            Tahmin CSV
          </button>
          <button
            onClick={exportPaperCsv}
            className="touch-target rounded-md border border-[var(--border)] bg-[var(--subbar)] px-3 py-1.5 text-xs font-medium text-[var(--text)] flex items-center gap-1.5"
          >
            <Download className="w-3.5 h-3.5 text-[var(--green)]" />
            Paper CSV
          </button>
        </div>
      </div>

      {/* 5 Canlı Performans KPI Kartı */}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-5 gap-2.5">
        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">15DK ML CANLI İSABET</div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--green)]">
            %{(ml?.hit_rate_pct ?? 0).toFixed(1)}
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            İsabet: {ml?.matured_hits ?? 0}/{ml?.matured_total ?? 0} · Bekleyen: {ml?.pending_total ?? 0} · MAE: %
            {(ml?.mae_pct ?? 0).toFixed(2)}
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[10px] font-semibold text-[var(--muted)] truncate">
              KALİBRASYON & DRIFT
            </span>
            <span
              className={`shrink-0 rounded px-1.5 py-0.5 font-mono text-[10px] font-bold tracking-wide ${driftBadgeCls}`}
            >
              {driftStatus}
            </span>
          </div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--text)]">
            {ml?.brier_score != null ? `BS ${ml.brier_score.toFixed(3)}` : 'BS —'}
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            {ml?.brier_skill_score != null
              ? `BSS ${ml.brier_skill_score >= 0 ? '+' : ''}${ml.brier_skill_score.toFixed(3)} · n=${brierSamples}`
              : brierSamples > 0
                ? `Yetersiz örnek (n=${brierSamples}/10)`
                : 'Olgunlaşan tahmin bekleniyor'}
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">24S FIRSAT TARAMASI</div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--text)]">
            {(rep?.scans_24h ?? 0).toLocaleString('tr-TR')} kayıt
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            ELİT: {rep?.elite_scans_24h ?? 0} · HIZLI: {rep?.fast_scans_24h ?? 0} · Ort. 15dk:{' '}
            {(rep?.opp_avg_ret_pct ?? 0) >= 0 ? '+' : ''}
            {(rep?.opp_avg_ret_pct ?? 0).toFixed(2)}%
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">10K PAPER ÖZETİ</div>
          <div
            className={`mt-1 font-mono tabular-nums text-lg font-bold ${
              (paper?.total_pnl_try ?? 0) >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
            }`}
          >
            {(paper?.total_equity_try ?? 10000).toFixed(2)} TL
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            Başarı: %{(paper?.win_rate_pct ?? 0).toFixed(1)} · PF {(paper?.profit_factor ?? 0).toFixed(2)} ·{' '}
            {paper?.wins ?? 0}K / {paper?.losses ?? 0}Z
          </div>
        </div>

        <div className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
          <div className="text-[10px] font-semibold text-[var(--muted)]">SCANNER AI KARNESİ</div>
          <div className="mt-1 font-mono tabular-nums text-lg font-bold text-[var(--gold)]">
            %{(rep?.ai_pred_hit_pct ?? 0).toFixed(1)}
          </div>
          <div className="mt-1 text-[11px] tabular-nums text-[var(--muted)]">
            Olgunlaşan AI Tahmini: {rep?.ai_pred_hits ?? 0}/{rep?.ai_pred_total ?? 0}
          </div>
        </div>
      </div>

      {/* 5 Master ML Model Kartı */}
      {ml && mode !== 'reports' && (
        <div className="grid grid-cols-2 sm:grid-cols-5 gap-2">
          <ModelCard name="Fast-Riser" metric={`AUC ${ml.meta.oos_auc_fast_riser.toFixed(4)}`} />
          <ModelCard name="Exit-Reversal" metric={`AUC ${ml.meta.oos_auc_exit_reversal.toFixed(4)}`} />
          <ModelCard name="15m Yukarı" metric={`AUC ${ml.meta.oos_auc_15m_up.toFixed(4)}`} />
          <ModelCard name="15m Düşüş" metric={`AUC ${ml.meta.oos_auc_15m_dn.toFixed(4)}`} />
          <ModelCard name="15m Getiri" metric={`RMSE ${ml.meta.oos_rmse_15m_ret.toFixed(3)}%`} />
        </div>
      )}

      {/* Kapalı Paper İşlemleri Özeti (Raporlar modunda) */}
      {mode === 'reports' && (
        <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
          <div className="border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs font-semibold text-[var(--text)]">
            KAPALI 10K PAPER İŞLEMLERİ ({paper?.closed_trades.length ?? 0})
          </div>
          <table className="w-full text-left border-collapse text-xs">
            <thead>
              <tr className="border-b border-[var(--border)] text-[var(--muted)]">
                <th className="py-2 px-3">Çıkış</th>
                <th className="py-2 px-2">Sembol</th>
                <th className="py-2 px-2 text-right">Tutar</th>
                <th className="py-2 px-2 text-right">Net K/Z</th>
                <th className="py-2 px-3 text-right">Neden</th>
              </tr>
            </thead>
            <tbody>
              {(paper?.closed_trades ?? []).slice(0, 40).map((t) => (
                <tr key={t.id} className="hover-row border-b border-[var(--border)]/60 last:border-0">
                  <td className="py-2 px-3 font-mono text-[var(--muted)]">{t.exit_wall}</td>
                  <td
                    onClick={() => openChart(t.symbol)}
                    className="py-2 px-2 font-semibold text-[var(--text)] cursor-pointer"
                  >
                    {t.symbol}
                  </td>
                  <td className="py-2 px-2 text-right font-mono text-[var(--text)]">
                    {t.qty_try.toFixed(0)} TL
                  </td>
                  <td
                    className={`py-2 px-2 text-right font-mono ${
                      t.net_pnl_try >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                    }`}
                  >
                    {t.net_pnl_try >= 0 ? '+' : ''}
                    {t.net_pnl_try.toFixed(2)} TL ({t.net_pnl_pct >= 0 ? '+' : ''}
                    {t.net_pnl_pct.toFixed(2)}%)
                  </td>
                  <td className="py-2 px-3 text-right text-[var(--muted)]">{t.exit_reason}</td>
                </tr>
              ))}
              {(paper?.closed_trades ?? []).length === 0 && (
                <tr>
                  <td colSpan={5} className="py-6 text-center text-[var(--muted)]">
                    Henüz kapanmış paper işlemi yok.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}

      {/* Son 15dk ML Tahminleri Tablosu */}
      {mode !== 'reports' && (
        <div className="overflow-x-auto rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <div className="border-b border-[var(--border)] bg-[var(--subbar)] px-3 py-2 text-xs font-semibold text-[var(--text)]">
          SON 15 DK ML TAHMİNLERİ VE DEĞERLENDİRME SONUÇLARI
        </div>
        <table className="w-full text-left border-collapse text-xs">
          <thead>
            <tr className="border-b border-[var(--border)] text-[var(--muted)]">
              <th className="py-2 px-3">Saat</th>
              <th className="py-2 px-2">Sembol</th>
              <th className="py-2 px-2 text-right">Giriş → Gerçek</th>
              <th className="py-2 px-2 text-right">Tahmin</th>
              <th className="py-2 px-2 text-right">Gerçek %</th>
              <th className="py-2 px-3 text-right">Sonuç</th>
            </tr>
          </thead>
          <tbody>
            {(ml?.recent_forecasts ?? []).map((f, idx) => (
              <tr key={idx} className="hover-row border-b border-[var(--border)]/60 last:border-0">
                <td className="py-2 px-3 font-mono text-[var(--muted)]">{f.created_at}</td>
                <td
                  onClick={() => openChart(f.symbol)}
                  className="py-2 px-2 font-semibold text-[var(--text)] cursor-pointer"
                >
                  {f.symbol}
                </td>
                <td className="py-2 px-2 text-right font-mono text-[var(--muted)]">
                  {f.entry_price.toFixed(4)} → {f.actual_price != null ? f.actual_price.toFixed(4) : '…'}
                </td>
                <td
                  className={`py-2 px-2 text-right font-mono ${
                    f.pred_15m_pct >= 0 ? 'text-[var(--green)]' : 'text-[var(--red)]'
                  }`}
                >
                  {f.pred_15m_pct >= 0 ? '+' : ''}
                  {f.pred_15m_pct.toFixed(2)}%
                </td>
                <td
                  className={`py-2 px-2 text-right font-mono ${
                    f.actual_pct == null
                      ? 'text-[var(--muted)]'
                      : f.actual_pct >= 0
                        ? 'text-[var(--green)]'
                        : 'text-[var(--red)]'
                  }`}
                >
                  {f.actual_pct == null
                    ? 'Bekliyor'
                    : `${f.actual_pct >= 0 ? '+' : ''}${f.actual_pct.toFixed(2)}%`}
                </td>
                <td className="py-2 px-3 text-right">
                  {f.hit == null ? (
                    <span className="text-[var(--muted)]">Bekliyor</span>
                  ) : f.hit ? (
                    <span className="rounded bg-[#0ECB81]/15 px-1.5 py-0.5 text-[var(--green)] font-semibold">
                      İSABET
                    </span>
                  ) : (
                    <span className="rounded bg-[#F6465D]/15 px-1.5 py-0.5 text-[var(--red)] font-semibold">
                      KAÇTI
                    </span>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      )}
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
