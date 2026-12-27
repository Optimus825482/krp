export type ChartLayout = 1 | 2 | 4;
export const CHART_INTERVALS = ['1m', '5m', '15m', '1h', '4h'] as const;
export type ChartInterval = (typeof CHART_INTERVALS)[number];

/** Windows `src/tech.rs::intervals_for` ile birebir aynı periyot dağılımı. */
export function intervalsForLayout(layout: ChartLayout): ReadonlyArray<ChartInterval> {
  if (layout === 1) return ['1m'];
  if (layout === 4) return ['1m', '5m', '15m', '1h'];
  return ['1m', '5m'];
}

export function isFiniteNum(v: unknown): v is number {
  return typeof v === 'number' && Number.isFinite(v);
}

export function fmtPriceOrDash(v: number | null | undefined): string {
  if (!isFiniteNum(v) || v <= 0) return '—';
  if (v >= 100) return v.toFixed(2);
  if (v >= 1) return v.toFixed(4);
  return v.toFixed(6);
}

export function fmtNumOrDash(v: number | null | undefined, digits = 2, suffix = ''): string {
  if (!isFiniteNum(v)) return '—';
  return `${v.toFixed(digits)}${suffix}`;
}

export function fmtSignedPctOrDash(v: number | null | undefined, digits = 2): string {
  if (!isFiniteNum(v)) return '—';
  const sign = v >= 0 ? '+' : '';
  return `${sign}${v.toFixed(digits)}%`;
}

export function fmtTryOrDash(v: number | null | undefined): string {
  if (!isFiniteNum(v)) return '—';
  return `${Math.round(v).toLocaleString('tr-TR')} TL`;
}

/** Açık pozisyon için efektif stop fiyatı (BE floor varsa öncelikli). */
export function computeEffectiveStopPrice(
  entryPrice: number | null | undefined,
  hardStopPct: number | null | undefined,
  beFloorPrice: number | null | undefined
): number | null {
  if (isFiniteNum(beFloorPrice) && beFloorPrice > 0) return beFloorPrice;
  if (isFiniteNum(entryPrice) && entryPrice > 0 && isFiniteNum(hardStopPct) && hardStopPct > 0) {
    const computed = entryPrice * (1 - hardStopPct / 100);
    return computed > 0 ? computed : null;
  }
  return null;
}

export interface TaCommentaryInput {
  ribbon?: string | null;
  rsi14?: number | null;
  adx14?: number | null;
  macd_hist?: number | null;
  dist_vwap_pct?: number | null;
  bb_pos?: number | null;
  vol_zscore_20?: number | null;
}

export interface ObCommentaryInput {
  spread_pct?: number | null;
  imbalance_pct?: number | null;
  microprice_dev_bps?: number | null;
  book_slope_ratio?: number | null;
}

export type SignalBias = 'UP' | 'DOWN' | 'SIDEWAYS';

export interface SignalCommentary {
  bias: SignalBias;
  label: string;
  score: number;
  summary: string;
  reasons: string[];
}

export function deriveSignalCommentary(
  ta: TaCommentaryInput | null | undefined,
  ob: ObCommentaryInput | null | undefined
): SignalCommentary | null {
  if (!ta && !ob) return null;

  let score = 0;
  const reasons: string[] = [];

  if (ta) {
    const ribbon = (ta.ribbon ?? '').toUpperCase();
    if (ribbon === 'BULL') {
      score += 2;
      reasons.push('EMA Ribbon (9/20/50) yükseliş diziliminde.');
    } else if (ribbon === 'BEAR') {
      score -= 2;
      reasons.push('EMA Ribbon (9/20/50) düşüş diziliminde.');
    } else if (ribbon) {
      reasons.push(`EMA Ribbon yatay/karışık (${ribbon}).`);
    }

    if (isFiniteNum(ta.rsi14)) {
      if (ta.rsi14 >= 70) {
        score -= 0.5;
        reasons.push(`RSI ${ta.rsi14.toFixed(1)} ile aşırı alım bölgesinde; düzeltme riski var.`);
      } else if (ta.rsi14 <= 30) {
        score += 1;
        reasons.push(`RSI ${ta.rsi14.toFixed(1)} ile aşırı satım bölgesinde; tepki olasılığı artıyor.`);
      } else if (ta.rsi14 >= 55) {
        score += 0.5;
        reasons.push(`RSI ${ta.rsi14.toFixed(1)} pozitif momentumu destekliyor.`);
      } else if (ta.rsi14 <= 45) {
        score -= 0.5;
        reasons.push(`RSI ${ta.rsi14.toFixed(1)} zayıf momentum gösteriyor.`);
      }
    }

    if (isFiniteNum(ta.macd_hist)) {
      if (ta.macd_hist > 0) {
        score += 1;
        reasons.push('MACD histogramı pozitif bölgede.');
      } else if (ta.macd_hist < 0) {
        score -= 1;
        reasons.push('MACD histogramı negatif bölgede.');
      }
    }

    if (isFiniteNum(ta.dist_vwap_pct)) {
      if (ta.dist_vwap_pct >= 0.1) {
        score += 0.5;
        reasons.push(`Fiyat VWAP üzerinde (+${ta.dist_vwap_pct.toFixed(2)}%).`);
      } else if (ta.dist_vwap_pct <= -0.1) {
        score -= 0.5;
        reasons.push(`Fiyat VWAP altında (${ta.dist_vwap_pct.toFixed(2)}%).`);
      }
    }

    if (isFiniteNum(ta.adx14)) {
      if (ta.adx14 >= 25) {
        reasons.push(`ADX ${ta.adx14.toFixed(1)}: trend gücü belirgin.`);
      } else {
        reasons.push(`ADX ${ta.adx14.toFixed(1)}: zayıf/yatay trend.`);
      }
    }

    if (isFiniteNum(ta.vol_zscore_20) && ta.vol_zscore_20 >= 1.5) {
      reasons.push(`Hacim Z-Skoru ${ta.vol_zscore_20.toFixed(2)}: ortalamanın belirgin üzerinde hacim.`);
    }
  }

  if (ob) {
    if (isFiniteNum(ob.imbalance_pct)) {
      if (ob.imbalance_pct >= 12) {
        score += 1;
        reasons.push(`Emir defteri alış ağırlıklı (+${ob.imbalance_pct.toFixed(1)}%).`);
      } else if (ob.imbalance_pct <= -12) {
        score -= 1;
        reasons.push(`Emir defteri satış ağırlıklı (${ob.imbalance_pct.toFixed(1)}%).`);
      }
    }
    if (isFiniteNum(ob.microprice_dev_bps) && Math.abs(ob.microprice_dev_bps) >= 1) {
      reasons.push(
        `Micro-price sapması ${ob.microprice_dev_bps >= 0 ? '+' : ''}${ob.microprice_dev_bps.toFixed(2)} bps.`
      );
    }
    if (isFiniteNum(ob.spread_pct) && ob.spread_pct >= 0.35) {
      reasons.push(`Spread geniş (%${ob.spread_pct.toFixed(2)}); kayma riskine dikkat.`);
    }
  }

  if (score >= 2) {
    return {
      bias: 'UP',
      label: 'YUKARI',
      score,
      summary: 'Mevcut göstergeler ve defter dengesi kısa vadede alım yönlü ivmeyi destekliyor.',
      reasons: reasons.slice(0, 6),
    };
  }
  if (score <= -2) {
    return {
      bias: 'DOWN',
      label: 'AŞAĞI',
      score,
      summary: 'Mevcut göstergeler ve defter dengesi kısa vadede satış baskısına işaret ediyor.',
      reasons: reasons.slice(0, 6),
    };
  }
  return {
    bias: 'SIDEWAYS',
    label: 'YATAY',
    score,
    summary: 'Sinyaller karışık veya dengeli; yön teyidi için kırılım ve hacim takibi önerilir.',
    reasons: reasons.slice(0, 6),
  };
}
