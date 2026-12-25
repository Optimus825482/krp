use crate::market::KlineCandleDto;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct TaSummaryDto {
    pub last_close: f64,
    pub rsi14: f64,
    pub ema9: f64,
    pub ema20: f64,
    pub ema50: f64,
    pub ribbon: String,
    pub adx14: f64,
    pub atr14_pct: f64,
    pub bb_pos: f64,
    pub macd_hist: f64,
    pub vwap: f64,
    pub dist_vwap_pct: f64,
    pub dist_high20_pct: f64,
    pub vol_zscore_20: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderbookWall {
    pub price: f64,
    pub qty: f64,
    pub notional_try: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderbookSummaryDto {
    pub spread_pct: f64,
    pub bid_total_try: f64,
    pub ask_total_try: f64,
    pub imbalance_pct: f64,
    pub top_bids: Vec<OrderbookWall>,
    pub top_asks: Vec<OrderbookWall>,
}

pub fn compute_ta(candles: &[KlineCandleDto]) -> Option<TaSummaryDto> {
    if candles.len() < 25 {
        return None;
    }
    let closes: Vec<f64> = candles.iter().map(|c| c.close).collect();
    let last_close = *closes.last()?;
    if last_close <= 0.0 {
        return None;
    }

    let ema9 = ema_last(&closes, 9);
    let ema20 = ema_last(&closes, 20);
    let ema50 = ema_last(&closes, 50);
    let ribbon = if ema9 > ema20 && ema20 > ema50 {
        "BULL".to_string()
    } else if ema9 < ema20 && ema20 < ema50 {
        "BEAR".to_string()
    } else {
        "MIXED".to_string()
    };

    let rsi14 = rsi(&closes, 14);
    let atr14 = atr(candles, 14);
    let atr14_pct = (atr14 / last_close) * 100.0;
    let adx14 = adx_approx(candles, 14);

    // Bollinger 20
    let n20 = closes.len().saturating_sub(20);
    let win20 = &closes[n20..];
    let sma20 = win20.iter().sum::<f64>() / win20.len() as f64;
    let std20 = (win20.iter().map(|v| (v - sma20).powi(2)).sum::<f64>() / win20.len() as f64).sqrt();
    let bb_pos = if std20 > 1e-12 {
        ((last_close - (sma20 - 2.0 * std20)) / (4.0 * std20)).clamp(0.0, 1.2)
    } else {
        0.5
    };

    // MACD (12, 26, 9)
    let macd_series: Vec<f64> = (0..closes.len())
        .map(|i| {
            let sl = &closes[..=i];
            ema_last(sl, 12) - ema_last(sl, 26)
        })
        .collect();
    let macd_val = *macd_series.last().unwrap_or(&0.0);
    let macd_sig = ema_last(&macd_series, 9);
    let macd_hist = macd_val - macd_sig;

    // VWAP son 50 bar
    let start_vw = candles.len().saturating_sub(50);
    let mut pv = 0.0;
    let mut vv = 0.0;
    for c in &candles[start_vw..] {
        let typ = (c.high + c.low + c.close) / 3.0;
        pv += typ * c.volume;
        vv += c.volume;
    }
    let vwap = if vv > 0.0 { pv / vv } else { last_close };
    let dist_vwap_pct = ((last_close - vwap) / vwap) * 100.0;

    let high20 = candles[n20..].iter().map(|c| c.high).fold(0.0_f64, f64::max);
    let dist_high20_pct = if high20 > 0.0 {
        ((last_close - high20) / high20) * 100.0
    } else {
        0.0
    };

    let vols: Vec<f64> = candles[n20..].iter().map(|c| c.volume).collect();
    let vmean = vols.iter().sum::<f64>() / vols.len() as f64;
    let vstd = (vols.iter().map(|v| (v - vmean).powi(2)).sum::<f64>() / vols.len() as f64).sqrt();
    let last_v = *vols.last().unwrap_or(&0.0);
    let vol_zscore_20 = if vstd > 1e-9 { (last_v - vmean) / vstd } else { 0.0 };

    Some(TaSummaryDto {
        last_close,
        rsi14,
        ema9,
        ema20,
        ema50,
        ribbon,
        adx14,
        atr14_pct,
        bb_pos,
        macd_hist,
        vwap,
        dist_vwap_pct,
        dist_high20_pct,
        vol_zscore_20,
    })
}

fn ema_last(vals: &[f64], period: usize) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut e = vals[0];
    for &v in &vals[1..] {
        e = v * k + e * (1.0 - k);
    }
    e
}

fn rsi(vals: &[f64], period: usize) -> f64 {
    if vals.len() <= period {
        return 50.0;
    }
    let mut gains = 0.0;
    let mut losses = 0.0;
    let start = vals.len() - period;
    for i in start..vals.len() {
        let diff = vals[i] - vals[i - 1];
        if diff >= 0.0 {
            gains += diff;
        } else {
            losses += -diff;
        }
    }
    if losses < 1e-12 {
        return 100.0;
    }
    let rs = (gains / period as f64) / (losses / period as f64);
    100.0 - (100.0 / (1.0 + rs))
}

fn atr(candles: &[KlineCandleDto], period: usize) -> f64 {
    if candles.len() < 2 {
        return 0.0;
    }
    let start = candles.len().saturating_sub(period).max(1);
    let mut sum = 0.0;
    let mut cnt = 0;
    for i in start..candles.len() {
        let tr = (candles[i].high - candles[i].low)
            .max((candles[i].high - candles[i - 1].close).abs())
            .max((candles[i].low - candles[i - 1].close).abs());
        sum += tr;
        cnt += 1;
    }
    if cnt > 0 { sum / cnt as f64 } else { 0.0 }
}

fn adx_approx(candles: &[KlineCandleDto], period: usize) -> f64 {
    if candles.len() <= period + 1 {
        return 20.0;
    }
    let start = candles.len() - period;
    let mut plus = 0.0;
    let mut minus = 0.0;
    let mut tr_sum = 0.0;
    for i in start..candles.len() {
        let up = candles[i].high - candles[i - 1].high;
        let dn = candles[i - 1].low - candles[i].low;
        if up > dn && up > 0.0 {
            plus += up;
        }
        if dn > up && dn > 0.0 {
            minus += dn;
        }
        tr_sum += (candles[i].high - candles[i].low)
            .max((candles[i].high - candles[i - 1].close).abs())
            .max((candles[i].low - candles[i - 1].close).abs());
    }
    if tr_sum <= 1e-12 {
        return 20.0;
    }
    let pdi = 100.0 * plus / tr_sum;
    let ndi = 100.0 * minus / tr_sum;
    if pdi + ndi <= 1e-9 {
        return 20.0;
    }
    (100.0 * (pdi - ndi).abs() / (pdi + ndi)).clamp(5.0, 95.0)
}

#[derive(Deserialize)]
struct DepthResp {
    bids: Vec<[String; 2]>,
    asks: Vec<[String; 2]>,
}

pub async fn fetch_orderbook_walls(
    client: &reqwest::Client,
    symbol: &str,
) -> Option<OrderbookSummaryDto> {
    let url = format!(
        "https://api.binance.com/api/v3/depth?symbol={}&limit=20",
        symbol.to_uppercase()
    );
    let resp: DepthResp = client.get(&url).send().await.ok()?.json().await.ok()?;
    let parse_side = |rows: &[[String; 2]]| -> Vec<OrderbookWall> {
        rows.iter()
            .filter_map(|[p, q]| {
                let price: f64 = p.parse().ok()?;
                let qty: f64 = q.parse().ok()?;
                Some(OrderbookWall {
                    price,
                    qty,
                    notional_try: price * qty,
                })
            })
            .collect()
    };
    let mut bids = parse_side(&resp.bids);
    let mut asks = parse_side(&resp.asks);
    let best_bid = bids.first().map(|w| w.price).unwrap_or(0.0);
    let best_ask = asks.first().map(|w| w.price).unwrap_or(0.0);
    let spread_pct = if best_bid > 0.0 && best_ask > best_bid {
        (best_ask - best_bid) / best_bid * 100.0
    } else {
        0.0
    };
    let bid_total_try: f64 = bids.iter().map(|w| w.notional_try).sum();
    let ask_total_try: f64 = asks.iter().map(|w| w.notional_try).sum();
    let tot = bid_total_try + ask_total_try;
    let imbalance_pct = if tot > 0.0 {
        (bid_total_try - ask_total_try) / tot * 100.0
    } else {
        0.0
    };
    bids.sort_by(|a, b| b.notional_try.partial_cmp(&a.notional_try).unwrap());
    asks.sort_by(|a, b| b.notional_try.partial_cmp(&a.notional_try).unwrap());
    bids.truncate(3);
    asks.truncate(3);
    Some(OrderbookSummaryDto {
        spread_pct,
        bid_total_try,
        ask_total_try,
        imbalance_pct,
        top_bids: bids,
        top_asks: asks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_ta_produces_valid_indicators() {
        let candles: Vec<KlineCandleDto> = (0..40)
            .map(|i| {
                let px = 10.0 + i as f64 * 0.1;
                KlineCandleDto {
                    time: 1_700_000_000 + i * 300,
                    open: px - 0.05,
                    high: px + 0.12,
                    low: px - 0.08,
                    close: px,
                    volume: 1000.0 + i as f64 * 25.0,
                }
            })
            .collect();
        let ta = compute_ta(&candles).expect("ta");
        assert_eq!(ta.ribbon, "BULL");
        assert!(ta.rsi14 > 60.0);
        assert!(ta.atr14_pct > 0.0);
    }
}
