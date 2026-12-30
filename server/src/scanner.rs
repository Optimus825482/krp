#![allow(dead_code, unused_variables, unused_imports)]
use chrono::{Datelike, Timelike, Utc};
use rand_distr::{Distribution, StandardNormal};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

const BINANCE_SPOT: &str = "https://api.binance.com";
mod spot_read;
const BINANCE_FUT: &str = "https://fapi.binance.com";

// Tarama dışı base varlıklar: stablecoin/fiat, altın, yavaş majörler ve kullanıcı hariçleri.
const EXCLUDED: &[&str] = &[
    // Stablecoins & fiat
    "USDT", "FDUSD", "USDC", "TUSD", "EUR", "EURI", "AEUR", "TRY", "BRL", "GBP", "BIDR", "IDRT",
    "BKRW", "USDP", "DAI", "USDE", "RLUSD", "USD1", "XUSD", "BUSD", "BFUSD",
    // Gold / commodity-pegged
    "PAXG", "XAUT", // Slow-moving majors & wrapped/staked majors
    "BTC", "ETH", "BNB", "TRX", "LTC", "WBTC", "WETH", "BETH", "WBETH", "BNSOL",
    // User-excluded pairs
    "MAV", "SOPH", "FOGO", "TNS", "TNSR", "AI", "PARTI",
];

// UP/DOWN/BULL/BEAR eki taşısa da gerçek coin olan base'ler (ör. JUP) suffix filtresinden muaf.
const SUFFIX_ALLOW: &[&str] = &["JUP"];

/// Aşırı uzamış ("ŞİŞMİŞ") bir sembolün neden PARABOLİK sayılmadığını kısa
/// etiketlerle döndürür (rozet ipucu için). Koşullar `analyze` içindeki
/// `is_parabolic` hesabıyla aynı tutulmalıdır.
pub fn parabolic_blockers(s: &TechSnapshot) -> Vec<&'static str> {
    let mut v = Vec::new();
    if s.is_trap {
        v.push("tuzak bayrağı");
    }
    if s.spot_fut_basis_pct.map(|b| b <= -1.0).unwrap_or(false) {
        v.push("basis ≤ -%1");
    }
    if s.ob_imbalance_20.map(|o| o <= -10.0).unwrap_or(false) {
        v.push("defter satıcı ağırlıklı");
    }
    if s.upper_wick_pct >= 35.0 {
        v.push("üst fitil ≥ %35");
    } else if s.dist_high20 <= -2.5 && (!s.macd_hist_rising || s.taker_buy_pct_last < 40.0) {
        v.push("zirveye uzak + zayıf MACD/alıcı");
    }
    if !s.supertrend_bull {
        v.push("SuperTrend ayı");
    }
    if s.cvd_20_pct <= 0.0 {
        v.push("CVD ≤ 0");
    }
    if s.g_buy.map(|g| g < gbuy_min()).unwrap_or(true) {
        v.push("global alıcı eşik altı");
    }
    v
}

pub(crate) fn is_excluded_base(base: &str) -> bool {
    if EXCLUDED.contains(&base) {
        return true;
    }
    if SUFFIX_ALLOW.contains(&base) {
        return false;
    }
    base.ends_with("UP")
        || base.ends_with("DOWN")
        || base.ends_with("BULL")
        || base.ends_with("BEAR")
}

static SPOT_BAN_UNTIL_MS: AtomicI64 = AtomicI64::new(0);
static FUT_BAN_UNTIL_MS: AtomicI64 = AtomicI64::new(0);
/// Global alıcı baskısı (g_buy) alt sınırı. Varsayılan 52; kullanıcı ayarından
/// (`paper_gate_gbuy_min`) geçersiz kılınabilir.
static GBUY_MIN: RwLock<f64> = RwLock::new(52.0);

/// g_buy alt sınırını kullanıcı ayarından ayarlar.
/// Hiz Girisi H1 MA filtresi periyotlari (kullanici slider'larindan).
/// Alan adlari h1_ma30/h1_ma50 tarihsel olarak korunur; icerik fast/slow'dur.
static H1_MA_FAST: AtomicU32 = AtomicU32::new(30);
static H1_MA_SLOW: AtomicU32 = AtomicU32::new(50);

pub fn set_h1_ma_periods(fast: u32, slow: u32) {
    let f = fast.clamp(2, 200);
    let sl = slow.clamp(f + 1, 250);
    H1_MA_FAST.store(f, Ordering::Relaxed);
    H1_MA_SLOW.store(sl, Ordering::Relaxed);
}

pub fn set_gbuy_min(v: f64) {
    if let Ok(mut g) = GBUY_MIN.write() {
        *g = v.clamp(0.0, 100.0);
    }
}

fn gbuy_min() -> f64 {
    GBUY_MIN.read().map(|g| *g).unwrap_or(52.0)
}

/// Kullanıcının sembol listeleri: (muaf, yasaklı) — `storage::norm_symbol`
/// biçiminde (ör. "PEPETRY"). Yasaklı semboller tarama aday havuzuna hiç
/// girmez; muaf semboller giriş kapılarında ayrıca ele alınır.
static SYMBOL_LISTS: OnceLock<RwLock<(HashSet<String>, HashSet<String>)>> = OnceLock::new();

fn symbol_lists() -> &'static RwLock<(HashSet<String>, HashSet<String>)> {
    SYMBOL_LISTS.get_or_init(|| RwLock::new((HashSet::new(), HashSet::new())))
}

const HARD_BANNED_BASES: &[&str] = &["TNS", "TNSR", "FOGO", "SOPH", "AI", "PARTI"];

fn norm_symbol(s: &str) -> String {
    s.chars()
        .filter(|c| *c != '_' && *c != '-' && *c != '/')
        .collect::<String>()
        .to_ascii_uppercase()
}

pub(crate) fn is_hard_banned(sym: &str) -> bool {
    let n = norm_symbol(sym);
    HARD_BANNED_BASES.iter().any(|b| {
        n.as_str() == *b
            || n.strip_prefix(b)
                .map(|rest| rest == "TRY" || rest == "USDT")
                .unwrap_or(false)
    })
}

struct AdaptiveConcurrencyLimiter {
    limit: usize,
    min: usize,
    max: usize,
}

impl AdaptiveConcurrencyLimiter {
    fn new(min: usize, max: usize, _low_ms: u64, _high_ms: u64) -> Self {
        Self {
            limit: max.max(min),
            min,
            max,
        }
    }
    fn current_limit(&self) -> usize {
        self.limit
    }
    fn record_success(&mut self, _ms: u64, _weight: usize) {
        if self.limit < self.max {
            self.limit += 1;
        }
    }
    fn record_rate_limit(&mut self, _is_418: bool) {
        if self.limit > self.min {
            self.limit -= 1;
        }
    }
}

/// Muaf/yasaklı sembol listelerini ayarlar (prefs'ten veya UI'dan çağrılır).
/// Sabit yasaklar ve kullanıcı yasakları her zaman muafiyetten önceliklidir.
pub fn set_symbol_lists(exempt: &[String], banned: &[String]) {
    let norm = |v: &[String]| -> HashSet<String> {
        v.iter()
            .map(|s| norm_symbol(s))
            .filter(|s| !s.is_empty())
            .collect()
    };
    let banned_set = norm(banned);
    let exempt_set: HashSet<String> = norm(exempt)
        .into_iter()
        .filter(|s| !is_hard_banned(s) && !banned_set.contains(s))
        .collect();
    if let Ok(mut g) = symbol_lists().write() {
        *g = (exempt_set, banned_set);
    }
}

pub(crate) fn is_symbol_banned_in(sym: &str, banned: &HashSet<String>) -> bool {
    is_hard_banned(sym) || banned.contains(&norm_symbol(sym))
}

pub(crate) fn is_symbol_exempt_in(
    sym: &str,
    exempt: &HashSet<String>,
    banned: &HashSet<String>,
) -> bool {
    if is_hard_banned(sym) {
        return false;
    }
    let n = norm_symbol(sym);
    !banned.contains(&n) && exempt.contains(&n)
}

pub fn is_banned_symbol(sym: &str) -> bool {
    if is_hard_banned(sym) {
        return true;
    }
    let n = norm_symbol(sym);
    symbol_lists()
        .read()
        .map(|g| g.1.contains(&n))
        .unwrap_or(false)
}

/// `is_banned_symbol` için tutarlı adlandırılmış yardımcı.
pub fn is_symbol_banned(sym: &str) -> bool {
    is_banned_symbol(sym)
}

/// Sembolün kullanıcı `muaf` listesinde olup olmadığını döndürür.
/// Sabit yasaklar ve kullanıcı yasakları her zaman önceliklidir.
/// NOT: Muafiyet tüm kontrolleri topluca atlatmaz; yalnızca Windows ile
/// birebir eşleşen belirli kapılarda (soğuma atlama, +1 puan SL, ANLIK bekleme,
/// ML/yeşil mum istisnası) çağıran tarafından açıkça kullanılmalıdır.
pub fn is_symbol_exempt(sym: &str) -> bool {
    if is_hard_banned(sym) {
        return false;
    }
    let n = norm_symbol(sym);
    symbol_lists()
        .read()
        .map(|g| !g.1.contains(&n) && g.0.contains(&n))
        .unwrap_or(false)
}

/// Windows eşleşmesi: muaf sembollerde stop-loss +1.0 yüzde puan genişler.
pub fn exempt_sl_pct(base_sl_pct: f64, is_exempt: bool) -> f64 {
    if is_exempt {
        base_sl_pct + 1.0
    } else {
        base_sl_pct
    }
}

static HTTP_CACHE: OnceLock<RwLock<HashMap<String, (Instant, serde_json::Value)>>> =
    OnceLock::new();

pub fn now_epoch_ms_pub() -> i64 {
    now_epoch_ms()
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn parse_ban_until_ms(body: &str, retry_after_sec: Option<i64>) -> i64 {
    let now = now_epoch_ms();
    if let Some(pos) = body.find("banned until ") {
        let rest = &body[pos + "banned until ".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(ts) = digits.parse::<i64>() {
            if ts > now {
                // Add 2s safety buffer
                return ts + 2_000;
            }
        }
    }
    let wait_sec = retry_after_sec.unwrap_or(120).clamp(30, 600);
    now + wait_sec * 1000
}

fn spot_ban_remaining_ms() -> i64 {
    let until = SPOT_BAN_UNTIL_MS.load(Ordering::Relaxed);
    (until - now_epoch_ms()).max(0)
}

static MINI_IND: OnceLock<RwLock<HashMap<String, (i64, f64, f64)>>> = OnceLock::new();

/// Semboller sayfası için hafif gösterge önbelleği: (ts, chop14, atr14_pct).
pub fn mini_ind_snapshot() -> HashMap<String, (i64, f64, f64)> {
    MINI_IND
        .get_or_init(|| RwLock::new(HashMap::new()))
        .read()
        .map(|m| m.clone())
        .unwrap_or_default()
}

/// Tek sembol için 5m klines'tan chop14 + ATR14% hesaplar ve önbelleğe yazar.
/// Tarama'nın kapsamadığı sembolleri Semboller sayfası için doldurur.
pub async fn fetch_mini_ind(client: &Client, sym: &str) {
    let url = format!("{BINANCE_SPOT}/api/v3/klines?symbol={sym}&interval=5m&limit=30");
    let Some(v) = safe_get_json_cached(client, &url, false, 240).await else {
        return;
    };
    let Some(arr) = v.as_array() else { return };
    if arr.len() < 16 {
        return;
    }
    let g = |k: &serde_json::Value, i: usize| -> f64 {
        k[i].as_str()
            .and_then(|x| x.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let mut hi = Vec::with_capacity(arr.len());
    let mut lo = Vec::with_capacity(arr.len());
    let mut cl = Vec::with_capacity(arr.len());
    for k in arr {
        hi.push(g(k, 2));
        lo.push(g(k, 3));
        cl.push(g(k, 4));
    }
    let n = cl.len();
    if cl[n - 1] <= 0.0 {
        return;
    }
    let chop = compute_choppiness(&hi, &lo, &cl, 14);
    let mut atr = 0.0;
    for i in (n - 14)..n {
        let tr = (hi[i] - lo[i])
            .max((hi[i] - cl[i - 1]).abs())
            .max((lo[i] - cl[i - 1]).abs());
        atr += tr;
    }
    let atr_pct = atr / 14.0 / cl[n - 1] * 100.0;
    let ts = now_epoch_ms() / 1000;
    if let Ok(mut m) = MINI_IND.get_or_init(|| RwLock::new(HashMap::new())).write() {
        m.insert(sym.to_string(), (ts, chop, atr_pct));
    }
}

fn scan_acl() -> &'static std::sync::Mutex<AdaptiveConcurrencyLimiter> {
    static ACL: std::sync::OnceLock<std::sync::Mutex<AdaptiveConcurrencyLimiter>> =
        std::sync::OnceLock::new();
    ACL.get_or_init(|| {
        std::sync::Mutex::new(AdaptiveConcurrencyLimiter::new(1, 4, 650, 1100))
    })
}

pub(crate) async fn safe_get_json_cached(
    client: &Client,
    url: &str,
    is_futures: bool,
    ttl_sec: u64,
) -> Option<serde_json::Value> {
    let cache = HTTP_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if ttl_sec > 0 {
        if let Ok(guard) = cache.read() {
            if let Some((ts, val)) = guard.get(url) {
                if ts.elapsed() < Duration::from_secs(ttl_sec) {
                    return Some(val.clone());
                }
            }
        }
    }

    let ban_atom = if is_futures {
        &FUT_BAN_UNTIL_MS
    } else {
        &SPOT_BAN_UNTIL_MS
    };
    if now_epoch_ms() < ban_atom.load(Ordering::Relaxed) {
        return None;
    }

    // Gentle pacing to avoid per-second burst 429 when multiple apps share the same IP
    tokio::time::sleep(Duration::from_millis(65)).await;

    let t0 = Instant::now();
    let resp = if !is_futures && spot_read::eligible(url) {
        spot_read::get(client, url).await?
    } else {
        client.get(url).send().await.ok()?
    };
    let status = resp.status().as_u16();
    if status == 418 || status == 429 {
        if let Ok(mut acl) = scan_acl().lock() {
            acl.record_rate_limit(status == 418);
        }
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<i64>().ok());
        let body = resp.text().await.unwrap_or_default();
        let until = parse_ban_until_ms(&body, retry_after);
        ban_atom.fetch_max(until, Ordering::Relaxed);
        return None;
    }
    if !resp.status().is_success() {
        return None;
    }
    if let Ok(mut acl) = scan_acl().lock() {
        acl.record_success(t0.elapsed().as_millis() as u64, 1);
    }

    // Proactive X-MBX-USED-WEIGHT-1M brake: pause until next minute BEFORE hitting 429/418
    if let Some(used_w) = resp
        .headers()
        .get("x-mbx-used-weight-1m")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
    {
        let limit_brake = if is_futures { 2000 } else { 5400 };
        if used_w >= limit_brake {
            let now = now_epoch_ms();
            let rem_in_min_ms = (60_000 - (now % 60_000)).clamp(10_000, 55_000) + 2_000;
            ban_atom.fetch_max(now + rem_in_min_ms, Ordering::Relaxed);
        }
    }

    let val = resp.json::<serde_json::Value>().await.ok()?;
    if ttl_sec > 0 {
        if let Ok(mut guard) = cache.write() {
            if guard.len() > 800 {
                guard.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(7200));
            }
            guard.insert(url.to_string(), (Instant::now(), val.clone()));
        }
    }
    Some(val)
}

#[derive(Debug, Clone)]
pub struct WsTicker {
    pub symbol: String,
    pub last_price: f64,
    pub ch24: f64,
    pub high24: f64,
    pub low24: f64,
    pub quote_vol: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HorizonStat {
    pub up: f64,
    pub prob: f64,
}

/// Skor → beklenen piyasa-göreli 60 dk getiri (%).
///
/// KAYNAK: 72.063 snapshot, 2026-12-09..12 (tek rejim, P(60dk>0) = %44.2).
/// Ampirik eğri MONOTON DEĞİL (U şeklinde): 15-45 ölü bölge (negatif EV), 55-75 en iyi.
/// Bu yüzden skor olasılık olarak değil, yalnızca bu EV eşlemesiyle filtrelenir.
pub fn ev60_pct(score: i32) -> f64 {
    const PTS: &[(f64, f64)] = &[
        (0.0, -0.015),
        (15.0, 0.021),
        (25.0, -0.111),
        (35.0, -0.195),
        (45.0, -0.076),
        (55.0, 0.098),
        (65.0, 0.187),
        (75.0, 0.168),
        (85.0, 0.105),
        (100.0, 0.010),
    ];
    let s = (score as f64).clamp(0.0, 100.0);
    for w in PTS.windows(2) {
        let (x0, y0) = w[0];
        let (x1, y1) = w[1];
        if s <= x1 {
            let t = if x1 > x0 { (s - x0) / (x1 - x0) } else { 0.0 };
            return y0 + t * (y1 - y0);
        }
    }
    PTS[PTS.len() - 1].1
}

/// Ham Monte Carlo probu (0-100) → kalibre P(60dk kapanış > 0), yüzde olarak.
///
/// Ham prob sistematik olarak 5-35 puan AŞIRI GÜVENLİ (ham %80 → gerçek %52).
/// Kalibrasyon eğimi ampirik dilimlerden: p = 0.418 + 0.00145*(raw-35), tavan %50.
/// 62 üstü dilimler en güvenilir bölge (P(up) %48-49); <55 yön bilgisi yok.
pub fn calib_h60_prob(raw: f64) -> f64 {
    (41.8 + 0.145 * (raw.clamp(0.0, 100.0) - 35.0)).clamp(41.8, 50.0)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TechSnapshot {
    #[serde(default)]
    pub technical_close_ts: Option<i64>,
    // Identity & Time Context
    pub symbol: String,
    pub dir: String,
    pub score: i32,
    pub utc_hour: u32,
    pub weekday: String,

    // Price & Trend / MAs (#1, #2, #5, #6, #7, #15)
    pub last_close: f64,
    #[serde(default)]
    pub typical_price: f64,
    pub ch24: f64,
    pub up24h: f64,
    pub quote_vol_24h_try: f64,
    #[serde(default)]
    pub last_bar_vol_try: f64,
    pub ema9: f64,
    pub ema20: f64,
    pub ema50: f64,
    pub sma99: f64,
    pub ema_ribbon_bull: bool,
    #[serde(default)]
    pub ema9_20_spread_pct: f64,
    #[serde(default)]
    pub ema20_50_spread_pct: f64,
    pub dist_ema: f64,
    pub dist_ema50: f64,
    pub dist_sma99: f64,
    pub adx14: f64,
    pub plus_di14: f64,
    pub minus_di14: f64,
    pub supertrend_bull: bool,
    #[serde(default)]
    pub supertrend_dist_pct: f64,
    #[serde(default)]
    pub ichi_tenkan: f64,
    #[serde(default)]
    pub ichi_kijun: f64,
    #[serde(default)]
    pub ichi_cloud_pos: String,
    #[serde(default)]
    pub ichi_tk_bull: bool,

    // Momentum & Oscillators (#8, #9, #10, #13, #21, #22, #30)
    pub rsi14: f64,
    pub rsi7: f64,
    #[serde(default)]
    pub stoch_k: f64,
    #[serde(default)]
    pub stoch_d: f64,
    pub stoch_rsi_k: f64,
    #[serde(default)]
    pub mfi14: f64,
    #[serde(default)]
    pub cci20: f64,
    #[serde(default)]
    pub williams_r14: f64,
    #[serde(default)]
    pub cmf20: f64,
    #[serde(default)]
    pub chop14: f64,
    #[serde(default)]
    pub aroon_up: f64,
    #[serde(default)]
    pub aroon_down: f64,
    #[serde(default)]
    pub aroon_osc: f64,
    #[serde(default)]
    pub hma16: f64,
    #[serde(default)]
    pub hma16_rising: bool,
    #[serde(default)]
    pub linreg_slope_20_pct: f64,
    #[serde(default)]
    pub linreg_r2_20: f64,
    #[serde(default)]
    pub kc_pos: f64,
    #[serde(default)]
    pub donchian_breakout_up: bool,
    #[serde(default)]
    pub mom_accel: f64,
    #[serde(default)]
    pub consec_green: i32,
    #[serde(default)]
    pub avg_bar_range_pct_20: f64,
    pub macd: f64,
    pub macd_signal: f64,
    pub macd_hist: f64,
    pub macd_hist_rising: bool,
    pub r15: f64,
    pub r1h: f64,
    pub r4h: f64,

    // Volatility, Squeeze & Regime (#4, #14)
    pub atr14: f64,
    pub atr14_pct: f64,
    /// H1 MA30 (kapanmis saat kapanislari SMA30) — Hiz Girisi H1 sarti icin.
    #[serde(default)]
    pub h1_ma30: f64,
    /// H1 MA50 (kapanmis saat kapanislari SMA50).
    #[serde(default)]
    pub h1_ma50: f64,
    pub bb_width_pct: f64,
    pub bb_pos: f64,
    pub kc_squeeze: bool,
    pub vol_regime: String,
    pub volatility_sd: f64,
    pub drift_mu: f64,

    // Volume, Orderflow, VPVR & Candle Microstructure (#3, #11, #12, #20)
    pub vwap20: f64,
    pub dist_vwap_pct: f64,
    pub vol_ratio: f64,
    pub vol_zscore_20: f64,
    pub cvd_20_pct: f64,
    pub taker_buy_pct_last: f64,
    pub obv_slope_12_pct: f64,
    pub candle_body_pct: f64,
    pub upper_wick_pct: f64,
    pub lower_wick_pct: f64,
    /// Son kapanmis 5dk mum yesil mi (close > open) — FLAG girisi icin.
    #[serde(default)]
    pub last5m_green: bool,
    #[serde(default)]
    pub vpvr_poc: f64,
    #[serde(default)]
    pub vpvr_vah: f64,
    #[serde(default)]
    pub vpvr_val: f64,
    #[serde(default)]
    pub dist_poc_pct: f64,
    #[serde(default)]
    pub vpvr_pos: String,

    // Market Structure, Pivots, ZigZag, Ratio & BTC Correlation (#16, #17, #18, #19)
    pub dist_high20: f64,
    pub dist_low20: f64,
    pub range_pos_20: f64,
    #[serde(default)]
    pub pivot_p: f64,
    #[serde(default)]
    pub pivot_r1: f64,
    #[serde(default)]
    pub pivot_s1: f64,
    #[serde(default)]
    pub dist_pivot_pct: f64,
    #[serde(default)]
    pub dist_r1_pct: f64,
    #[serde(default)]
    pub zigzag_trend: String,
    #[serde(default)]
    pub zigzag_swing_pct: f64,
    #[serde(default)]
    pub zigzag_bars_since: usize,
    pub btc_ch24: f64,
    pub rs_vs_btc_24h: f64,
    #[serde(default)]
    pub btc_ratio_1h_pct: f64,
    #[serde(default)]
    pub btc_ratio_4h_pct: f64,
    #[serde(default)]
    pub corr_btc_60: f64,
    #[serde(default)]
    pub beta_btc_60: f64,
    pub market_breadth_up_pct: f64,

    // Derivatives, Funding, Basis, OI, L/S & Trap Detection
    pub has_futures: bool,
    pub g_buy: Option<f64>,
    pub f_ratio: Option<f64>,
    pub funding_rate_pct: Option<f64>,
    pub spot_fut_basis_pct: Option<f64>,
    #[serde(default)]
    pub oi_change_1h_pct: Option<f64>,
    #[serde(default)]
    pub oi_value_usdt: Option<f64>,
    #[serde(default)]
    pub top_ls_ratio: Option<f64>,
    pub is_trap: bool,

    // Multi-Timeframe Context (15m & 1h resampled from 5m, zero extra API calls)
    #[serde(default)]
    pub mtf_15m_rsi14: f64,
    #[serde(default)]
    pub mtf_15m_ema9_20_bull: bool,
    #[serde(default)]
    pub mtf_15m_supertrend_bull: bool,
    #[serde(default)]
    pub mtf_1h_ema9_above: bool,
    #[serde(default)]
    pub mtf_1h_rsi7: f64,
    #[serde(default)]
    pub mtf_aligned_bull: bool,
    // --- Giriş modeli ek MTF türevleri (5m mumlardan yeniden örneklenir) ---
    #[serde(default)]
    pub mtf_ret1_5m: f64,
    #[serde(default)]
    pub mtf_ret1_15m: f64,
    #[serde(default)]
    pub mtf_body_15m: f64,
    #[serde(default)]
    pub mtf_lin_slope_15m: f64,
    #[serde(default)]
    pub mtf_bb_width_15m: f64,
    #[serde(default)]
    pub mtf_ema_stack_15m: f64,
    /// 15dk kapanmis mumlarda EMA20 > EMA50 — FLAG girisi icin.
    #[serde(default)]
    pub mtf_ema20_gt_50_15m: bool,
    #[serde(default)]
    pub mtf_mdi_15m: f64,
    #[serde(default)]
    pub mtf_ret1_1h: f64,
    #[serde(default)]
    pub mtf_upper_wick_1h: f64,
    #[serde(default)]
    pub mtf_lower_wick_1h: f64,
    #[serde(default)]
    pub mtf_consec_green_1h: f64,
    #[serde(default)]
    pub mtf_pdi_1h: f64,
    #[serde(default)]
    pub mtf_rsi14_1h: f64,
    #[serde(default)]
    pub mtf_ret1_4h: f64,
    #[serde(default)]
    pub mtf_body_4h: f64,
    #[serde(default)]
    pub mtf_consec_green_4h: f64,
    #[serde(default)]
    pub mtf_upper_wick_4h: f64,
    #[serde(default)]
    pub mtf_lower_wick_4h: f64,
    #[serde(default)]
    pub mtf_atr_ratio_1h: f64,
    #[serde(default)]
    pub mtf_rsi_spread_1h: f64,
    #[serde(default)]
    pub mtf_ema_stack_5m: f64,
    #[serde(default)]
    pub mtf_trend_age_5m: f64,

    // L2 Orderbook Microstructure (Top 20 levels)
    #[serde(default)]
    pub spread_pct: Option<f64>,
    #[serde(default)]
    pub ob_imbalance_20: Option<f64>,
    #[serde(default)]
    pub ob_bid_try_20: Option<f64>,

    // Daily ADR(14) & Intraday/24h ADR Usage %
    #[serde(default)]
    pub adr14_pct: Option<f64>,
    #[serde(default)]
    pub adr_used_pct: Option<f64>,

    // Score Breakdown & Monte Carlo Horizons
    pub s_trend: i32,
    pub s_mom: i32,
    pub s_global: i32,
    pub s_fut: i32,
    pub s_trap: i32,
    pub s_high: i32,
    pub s_vol: i32,
    pub h5: HorizonStat,
    pub h15: HorizonStat,
    pub h30: HorizonStat,
    pub h60: HorizonStat,
}

/// Giriş modeli (entry30) özellik adları/sırası: `scripts/train_entry30.py` ile
/// BİREBİR aynı olmalı (model JSON'undaki "features" listesiyle doğrulanır).
pub const ENTRY30_FEATURES: [&str; 30] = [
    "ret1_4h",
    "ret1_1h",
    "rsi14",
    "ch24",
    "body_4h",
    "lower_wick_1h",
    "mdi_5m",
    "atr_pct_5m",
    "vwap_dist_5m",
    "upper_wick_1h",
    "range_pos_5m",
    "rsi7",
    "atr_ratio_1h",
    "lin_slope_15m",
    "ret1_5m",
    "consec_green_4h",
    "mdi_15m",
    "stoch_k",
    "bb_pos_5m",
    "bb_width_5m",
    "rsi_spread_1h",
    "consec_green_1h",
    "macd_sig_5m",
    "ema_stack_5m",
    "bb_width_15m",
    "upper_wick_4h",
    "lower_wick_4h",
    "ema_stack_15m",
    "pdi_1h",
    "trend_age_5m",
];

/// entry30 özellik vektörü (sıra `ENTRY30_FEATURES`).
pub fn entry_features_30(s: &TechSnapshot) -> [f64; 30] {
    [
        s.r4h,
        s.r1h,
        s.rsi14,
        s.ch24,
        s.mtf_body_4h,
        s.mtf_lower_wick_1h,
        s.minus_di14,
        s.atr14_pct,
        s.dist_vwap_pct,
        s.mtf_upper_wick_1h,
        s.range_pos_20,
        s.rsi7,
        s.mtf_atr_ratio_1h,
        s.mtf_lin_slope_15m,
        s.mtf_ret1_5m,
        s.mtf_consec_green_4h,
        s.mtf_mdi_15m,
        s.stoch_k,
        s.bb_pos,
        s.bb_width_pct,
        s.mtf_rsi_spread_1h,
        s.mtf_consec_green_1h,
        s.macd_signal,
        s.mtf_ema_stack_5m,
        s.mtf_bb_width_15m,
        s.mtf_upper_wick_4h,
        s.mtf_lower_wick_4h,
        s.mtf_ema_stack_15m,
        s.mtf_pdi_1h,
        s.mtf_trend_age_5m,
    ]
}

#[derive(Debug, Clone)]
pub struct ScanOutput {
    pub ui_rows: Vec<ScanRow>,
    pub all_snapshots: Vec<TechSnapshot>,
}

#[derive(Debug, Clone)]
pub struct ScanRow {
    pub rank: usize,
    pub symbol: String,
    pub dir: String,
    pub is_a_plus: bool,
    pub is_rocket: bool,
    pub is_early_ignition: bool,
    pub is_clean_trend: bool,
    pub is_elite_score: bool,
    pub is_second_wave: bool,
    pub is_parabolic: bool,
    pub is_overextended_trap: bool,
    pub is_chop_trap: bool,
    pub ml_prob: f64,
    pub ml_90d_prob: f64,
    pub rank_prob: f64,
    pub is_ml_signal: bool,
    pub ch24: f64,
    pub h5: HorizonStat,
    pub h15: HorizonStat,
    pub h30: HorizonStat,
    pub h60: HorizonStat,
    pub sort_rank: f64,
    pub snapshot: TechSnapshot,
}

#[derive(Deserialize)]
struct PremiumIndex {
    symbol: String,
    #[serde(rename = "markPrice")]
    mark_price: Option<String>,
    #[serde(rename = "lastFundingRate")]
    last_funding_rate: Option<String>,
}

#[derive(Clone)]
struct BtcContext {
    ch24: f64,
    r1h: f64,
    r4h: f64,
    log_rets: Vec<f64>,
}

#[derive(Clone)]
struct Candidate {
    sym: String,
    usd: String,
    ch24: f64,
    h24: f64,
    l24: f64,
    qv_try: f64,
    usd_last_price: f64,
    has_f: bool,
    funding_rate_pct: Option<f64>,
    mark_price: Option<f64>,
    btc: Arc<BtcContext>,
    market_breadth_up_pct: f64,
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn r4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

pub(crate) fn ema_series(v: &[f64], period: usize) -> Vec<f64> {
    if v.is_empty() {
        return Vec::new();
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut out = Vec::with_capacity(v.len());
    let mut e = v[0];
    out.push(e);
    for &x in &v[1..] {
        e = x * k + e * (1.0 - k);
        out.push(e);
    }
    out
}

fn rsi_series(cl: &[f64], period: usize) -> Vec<f64> {
    if cl.len() <= period {
        return vec![50.0; cl.len()];
    }
    let mut out = vec![50.0; cl.len()];
    let mut gain = 0.0;
    let mut loss = 0.0;
    for i in 1..=period {
        let d = cl[i] - cl[i - 1];
        if d > 0.0 {
            gain += d;
        } else {
            loss -= d;
        }
    }
    let mut avg_g = gain / period as f64;
    let mut avg_l = loss / period as f64;
    out[period] = if avg_l == 0.0 {
        100.0
    } else {
        100.0 - 100.0 / (1.0 + avg_g / avg_l)
    };
    for i in (period + 1)..cl.len() {
        let d = cl[i] - cl[i - 1];
        let g = if d > 0.0 { d } else { 0.0 };
        let l = if d < 0.0 { -d } else { 0.0 };
        avg_g = (avg_g * (period as f64 - 1.0) + g) / period as f64;
        avg_l = (avg_l * (period as f64 - 1.0) + l) / period as f64;
        out[i] = if avg_l == 0.0 {
            100.0
        } else {
            100.0 - 100.0 / (1.0 + avg_g / avg_l)
        };
    }
    out
}

pub(crate) fn compute_atr_and_adx(
    hi: &[f64],
    lo: &[f64],
    cl: &[f64],
    period: usize,
) -> (f64, Vec<f64>, f64, f64, f64) {
    let n = cl.len();
    if n < period + 2 {
        return (0.0, vec![0.0; n], 0.0, 0.0, 0.0);
    }
    let mut tr = vec![0.0; n];
    let mut pdm = vec![0.0; n];
    let mut mdm = vec![0.0; n];
    for i in 1..n {
        let h_l = hi[i] - lo[i];
        let h_pc = (hi[i] - cl[i - 1]).abs();
        let l_pc = (lo[i] - cl[i - 1]).abs();
        tr[i] = h_l.max(h_pc).max(l_pc);

        let up = hi[i] - hi[i - 1];
        let dn = lo[i - 1] - lo[i];
        if up > dn && up > 0.0 {
            pdm[i] = up;
        }
        if dn > up && dn > 0.0 {
            mdm[i] = dn;
        }
    }

    let p = period as f64;
    let mut atr = vec![0.0; n];
    let mut s_tr: f64 = tr[1..=period].iter().sum();
    let mut s_pdm: f64 = pdm[1..=period].iter().sum();
    let mut s_mdm: f64 = mdm[1..=period].iter().sum();
    atr[period] = s_tr / p;

    let mut dx_vals = Vec::with_capacity(n);
    let mut last_pdi = 0.0;
    let mut last_mdi = 0.0;

    for i in (period + 1)..n {
        s_tr = s_tr - (s_tr / p) + tr[i];
        s_pdm = s_pdm - (s_pdm / p) + pdm[i];
        s_mdm = s_mdm - (s_mdm / p) + mdm[i];
        atr[i] = s_tr / p;
        if s_tr > 0.0 {
            last_pdi = 100.0 * s_pdm / s_tr;
            last_mdi = 100.0 * s_mdm / s_tr;
            let sum_di = last_pdi + last_mdi;
            if sum_di > 0.0 {
                dx_vals.push(100.0 * (last_pdi - last_mdi).abs() / sum_di);
            }
        }
    }

    let adx = if dx_vals.len() >= period {
        let mut a: f64 = dx_vals[..period].iter().sum::<f64>() / p;
        for &d in &dx_vals[period..] {
            a = (a * (p - 1.0) + d) / p;
        }
        a
    } else if !dx_vals.is_empty() {
        dx_vals.iter().sum::<f64>() / dx_vals.len() as f64
    } else {
        0.0
    };

    let last_atr = *atr.last().unwrap_or(&0.0);
    (last_atr, atr, adx, last_pdi, last_mdi)
}

fn compute_supertrend(hi: &[f64], lo: &[f64], cl: &[f64], atr: &[f64], mult: f64) -> (bool, f64) {
    let n = cl.len();
    if n < 15 {
        return (true, 0.0);
    }
    let mut bull = true;
    let mut final_upper = (hi[14] + lo[14]) / 2.0 + mult * atr[14];
    let mut final_lower = (hi[14] + lo[14]) / 2.0 - mult * atr[14];

    for i in 15..n {
        let hl2 = (hi[i] + lo[i]) / 2.0;
        let basic_upper = hl2 + mult * atr[i];
        let basic_lower = hl2 - mult * atr[i];

        final_upper = if basic_upper < final_upper || cl[i - 1] > final_upper {
            basic_upper
        } else {
            final_upper
        };
        final_lower = if basic_lower > final_lower || cl[i - 1] < final_lower {
            basic_lower
        } else {
            final_lower
        };

        if bull && cl[i] < final_lower {
            bull = false;
        } else if !bull && cl[i] > final_upper {
            bull = true;
        }
    }
    let line = if bull { final_lower } else { final_upper };
    let dist_pct = if cl[n - 1] > 0.0 {
        (cl[n - 1] - line) / cl[n - 1] * 100.0
    } else {
        0.0
    };
    (bull, dist_pct)
}

fn compute_ichimoku(hi: &[f64], lo: &[f64], cl: &[f64]) -> (f64, f64, String, bool) {
    let n = cl.len();
    if n < 20 {
        return (0.0, 0.0, "UNKNOWN".to_string(), false);
    }
    // end: pencereye dahil edilecek son bar (0 tabanlı), period: pencere uzunluğu.
    let mid_range = |end: usize, period: usize| -> f64 {
        let start = (end + 1).saturating_sub(period);
        let h = hi[start..=end]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let l = lo[start..=end]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        (h + l) / 2.0
    };
    let tenkan = mid_range(n - 1, 9);
    let kijun = mid_range(n - 1, 26);

    // Ichimoku bulutu 26 bar İLERİ kaydırılarak çizilir: bugünkü bulut, 26 bar önce
    // hesaplanan span'lardan oluşur. Eski kod kaydırma yapmadan güncel barın
    // span'larını kullanıyordu → fiyat/bulut ilişkisi sistematik olarak yanlıştı.
    let shift = 26usize;
    let (span_a, span_b) = if n >= 26 + 52 + 1 {
        let ci = n - 1 - shift;
        let t_b = mid_range(ci, 9);
        let k_b = mid_range(ci, 26);
        ((t_b + k_b) / 2.0, mid_range(ci, 52))
    } else {
        // Yeterli geçmiş yoksa kaydırmasız yaklaşık değer (en az 79 bar gerekir).
        ((tenkan + kijun) / 2.0, mid_range(n - 1, 52.min(n)))
    };
    let top = span_a.max(span_b);
    let bot = span_a.min(span_b);
    let price = cl[n - 1];
    let pos = if price > top {
        "ABOVE"
    } else if price < bot {
        "BELOW"
    } else {
        "INSIDE"
    };
    (tenkan, kijun, pos.to_string(), tenkan > kijun)
}

fn compute_stochastic(hi: &[f64], lo: &[f64], cl: &[f64], period: usize) -> (f64, f64) {
    let n = cl.len();
    if n < period + 3 {
        return (50.0, 50.0);
    }
    let mut ks = Vec::with_capacity(3);
    for offset in (0..3).rev() {
        let end = n - offset;
        let start = end - period;
        let hh = hi[start..end]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let ll = lo[start..end].iter().copied().fold(f64::INFINITY, f64::min);
        let k = if hh > ll {
            (cl[end - 1] - ll) / (hh - ll) * 100.0
        } else {
            50.0
        };
        ks.push(k);
    }
    let k_last = *ks.last().unwrap_or(&50.0);
    let d_last = ks.iter().sum::<f64>() / ks.len() as f64;
    (k_last, d_last)
}

fn compute_mfi(hi: &[f64], lo: &[f64], cl: &[f64], vol: &[f64], period: usize) -> f64 {
    let n = cl.len();
    if n <= period {
        return 50.0;
    }
    let mut pos_mf = 0.0;
    let mut neg_mf = 0.0;
    for i in (n - period)..n {
        let tp = (hi[i] + lo[i] + cl[i]) / 3.0;
        let tp_prev = (hi[i - 1] + lo[i - 1] + cl[i - 1]) / 3.0;
        let mf = tp * vol[i];
        if tp > tp_prev {
            pos_mf += mf;
        } else if tp < tp_prev {
            neg_mf += mf;
        }
    }
    if neg_mf <= 0.0 {
        100.0
    } else {
        100.0 - (100.0 / (1.0 + pos_mf / neg_mf))
    }
}

fn compute_zigzag(hi: &[f64], lo: &[f64], cl: &[f64], thresh_pct: f64) -> (String, f64, usize) {
    let n = cl.len();
    if n < 10 {
        return ("UP".to_string(), 0.0, 0);
    }
    let start = n.saturating_sub(100);
    // Başlangıç trendi VARSAYILMAZ. Penceredeki en yüksek/en düşük barın sırasına
    // bakılır: dip zirveden önce geldiyse pencere yükselişle, tersi düşüşle kurulmuştur.
    // (Eski kod her zaman trend_up=true ve pivot=dip ile başlıyordu → düşüş trendindeki
    // sembollerde ilk dönüş noktası yanlış bulunuyordu.)
    let mut hi_idx = start;
    let mut lo_idx = start;
    for i in start..n {
        if hi[i] > hi[hi_idx] {
            hi_idx = i;
        }
        if lo[i] < lo[lo_idx] {
            lo_idx = i;
        }
    }
    let mut trend_up = hi_idx > lo_idx;
    let (mut pivot_price, mut pivot_idx) = if trend_up {
        (lo[lo_idx], lo_idx)
    } else {
        (hi[hi_idx], hi_idx)
    };
    let from = (pivot_idx + 1).min(n);

    for i in from..n {
        if trend_up {
            if hi[i] > pivot_price {
                pivot_price = hi[i];
                pivot_idx = i;
            } else if pivot_price > 0.0 && (pivot_price - lo[i]) / pivot_price * 100.0 >= thresh_pct
            {
                trend_up = false;
                pivot_price = lo[i];
                pivot_idx = i;
            }
        } else {
            if lo[i] < pivot_price {
                pivot_price = lo[i];
                pivot_idx = i;
            } else if pivot_price > 0.0 && (hi[i] - pivot_price) / pivot_price * 100.0 >= thresh_pct
            {
                trend_up = true;
                pivot_price = hi[i];
                pivot_idx = i;
            }
        }
    }

    let swing_pct = if pivot_price > 0.0 {
        (cl[n - 1] - pivot_price) / pivot_price * 100.0
    } else {
        0.0
    };
    let bars_since = (n - 1).saturating_sub(pivot_idx);
    (
        if trend_up { "UP" } else { "DOWN" }.to_string(),
        swing_pct,
        bars_since,
    )
}

fn compute_vpvr(hi: &[f64], lo: &[f64], cl: &[f64], qv: &[f64]) -> (f64, f64, f64, f64, String) {
    let n = cl.len();
    if n < 10 {
        return (cl[n - 1], cl[n - 1], cl[n - 1], 0.0, "IN_VA".to_string());
    }
    let p_min = lo.iter().copied().fold(f64::INFINITY, f64::min);
    let p_max = hi.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if p_max <= p_min {
        return (cl[n - 1], p_max, p_min, 0.0, "IN_VA".to_string());
    }

    const BINS: usize = 24;
    let step = (p_max - p_min) / BINS as f64;
    let mut bins = [0.0f64; BINS];
    for i in 0..n {
        let tp = (hi[i] + lo[i] + cl[i]) / 3.0;
        let idx = (((tp - p_min) / step).floor() as usize).min(BINS - 1);
        bins[idx] += qv[i];
    }

    let mut poc_idx = 0usize;
    let mut total_vol = 0.0;
    for (i, &v) in bins.iter().enumerate() {
        total_vol += v;
        if v > bins[poc_idx] {
            poc_idx = i;
        }
    }

    // 70% Value Area around POC
    let target_vol = total_vol * 0.70;
    let mut acc = bins[poc_idx];
    let mut lo_i = poc_idx;
    let mut hi_i = poc_idx;
    while acc < target_vol && (lo_i > 0 || hi_i + 1 < BINS) {
        let left_v = if lo_i > 0 { bins[lo_i - 1] } else { -1.0 };
        let right_v = if hi_i + 1 < BINS {
            bins[hi_i + 1]
        } else {
            -1.0
        };
        if right_v >= left_v && hi_i + 1 < BINS {
            hi_i += 1;
            acc += bins[hi_i];
        } else if lo_i > 0 {
            lo_i -= 1;
            acc += bins[lo_i];
        } else {
            break;
        }
    }

    let poc = p_min + (poc_idx as f64 + 0.5) * step;
    let vah = p_min + (hi_i as f64 + 1.0) * step;
    let val = p_min + (lo_i as f64) * step;
    let price = cl[n - 1];
    let dist_poc = if poc > 0.0 {
        (price - poc) / poc * 100.0
    } else {
        0.0
    };
    let pos = if price > vah {
        "ABOVE_VA"
    } else if price < val {
        "BELOW_VA"
    } else {
        "IN_VA"
    };
    (poc, vah, val, dist_poc, pos.to_string())
}

fn compute_corr_beta(a: &[f64], b: &[f64]) -> (f64, f64) {
    let k = a.len().min(b.len()).min(60);
    if k < 10 {
        return (0.0, 0.0);
    }
    let sa = &a[a.len() - k..];
    let sb = &b[b.len() - k..];
    let ma = sa.iter().sum::<f64>() / k as f64;
    let mb = sb.iter().sum::<f64>() / k as f64;
    let mut cov = 0.0;
    let mut va = 0.0;
    let mut vb = 0.0;
    for i in 0..k {
        let da = sa[i] - ma;
        let db = sb[i] - mb;
        cov += da * db;
        va += da * da;
        vb += db * db;
    }
    let corr = if va > 0.0 && vb > 0.0 {
        cov / (va.sqrt() * vb.sqrt())
    } else {
        0.0
    };
    let beta = if vb > 0.0 { cov / vb } else { 0.0 };
    (corr, beta)
}

fn wma_last(v: &[f64], period: usize) -> f64 {
    if v.len() < period || period == 0 {
        return *v.last().unwrap_or(&0.0);
    }
    let slice = &v[v.len() - period..];
    let mut num = 0.0;
    let mut den = 0.0;
    for (i, &val) in slice.iter().enumerate() {
        let w = (i + 1) as f64;
        num += val * w;
        den += w;
    }
    if den > 0.0 {
        num / den
    } else {
        0.0
    }
}

fn compute_hma16(cl: &[f64]) -> (f64, bool) {
    let n = cl.len();
    if n < 22 {
        let v = *cl.last().unwrap_or(&0.0);
        return (v, false);
    }
    let mut raw = Vec::with_capacity(6);
    for end in (n - 5)..=n {
        let w8 = wma_last(&cl[..end], 8);
        let w16 = wma_last(&cl[..end], 16);
        raw.push(2.0 * w8 - w16);
    }
    let cur = wma_last(&raw, 4);
    let prev = wma_last(&raw[..raw.len() - 1], 4);
    (cur, cur > prev)
}

fn compute_cci(hi: &[f64], lo: &[f64], cl: &[f64], period: usize) -> f64 {
    let n = cl.len();
    if n < period {
        return 0.0;
    }
    let tps: Vec<f64> = ((n - period)..n)
        .map(|i| (hi[i] + lo[i] + cl[i]) / 3.0)
        .collect();
    let mean = tps.iter().sum::<f64>() / period as f64;
    let mad = tps.iter().map(|x| (x - mean).abs()).sum::<f64>() / period as f64;
    if mad <= 0.0 {
        0.0
    } else {
        (tps[period - 1] - mean) / (0.015 * mad)
    }
}

fn compute_cmf(hi: &[f64], lo: &[f64], cl: &[f64], vol: &[f64], period: usize) -> f64 {
    let n = cl.len();
    if n < period {
        return 0.0;
    }
    let mut sum_mfv = 0.0;
    let mut sum_v = 0.0;
    for i in (n - period)..n {
        let rng = hi[i] - lo[i];
        let mfm = if rng > 0.0 {
            ((cl[i] - lo[i]) - (hi[i] - cl[i])) / rng
        } else {
            0.0
        };
        sum_mfv += mfm * vol[i];
        sum_v += vol[i];
    }
    if sum_v > 0.0 {
        sum_mfv / sum_v
    } else {
        0.0
    }
}

pub(crate) fn compute_choppiness(hi: &[f64], lo: &[f64], cl: &[f64], period: usize) -> f64 {
    let n = cl.len();
    if n <= period {
        return 50.0;
    }
    let mut sum_tr = 0.0;
    for i in (n - period)..n {
        let tr = (hi[i] - lo[i])
            .max((hi[i] - cl[i - 1]).abs())
            .max((lo[i] - cl[i - 1]).abs());
        sum_tr += tr;
    }
    let hh = hi[n - period..]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let ll = lo[n - period..]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let rng = hh - ll;
    if rng <= 0.0 || sum_tr <= 0.0 {
        50.0
    } else {
        (100.0 * (sum_tr / rng).log10() / (period as f64).log10()).clamp(0.0, 100.0)
    }
}

fn compute_aroon(hi: &[f64], lo: &[f64], period: usize) -> (f64, f64, f64) {
    let n = hi.len();
    if n < period {
        return (50.0, 50.0, 0.0);
    }
    let start = n - period;
    let mut hi_idx = start;
    let mut lo_idx = start;
    for i in (start + 1)..n {
        if hi[i] >= hi[hi_idx] {
            hi_idx = i;
        }
        if lo[i] <= lo[lo_idx] {
            lo_idx = i;
        }
    }
    let bars_since_hi = (n - 1 - hi_idx) as f64;
    let bars_since_lo = (n - 1 - lo_idx) as f64;
    let p = period as f64;
    let up = ((p - bars_since_hi) / p) * 100.0;
    let dn = ((p - bars_since_lo) / p) * 100.0;
    (up, dn, up - dn)
}

fn compute_linreg(cl: &[f64], period: usize) -> (f64, f64) {
    let n = cl.len();
    if n < period || period < 3 {
        return (0.0, 0.0);
    }
    let y = &cl[n - period..];
    let p = period as f64;
    let mx = (p - 1.0) / 2.0;
    let my = y.iter().sum::<f64>() / p;
    let mut sxy = 0.0;
    let mut sxx = 0.0;
    let mut syy = 0.0;
    for (i, &yi) in y.iter().enumerate() {
        let dx = i as f64 - mx;
        let dy = yi - my;
        sxy += dx * dy;
        sxx += dx * dx;
        syy += dy * dy;
    }
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    let slope_pct = if my > 0.0 { slope / my * 100.0 } else { 0.0 };
    let r2_val = if sxx > 0.0 && syy > 0.0 {
        (sxy * sxy) / (sxx * syy)
    } else {
        0.0
    };
    (slope_pct, r2_val)
}

/// 5dk barları `step`li gruplara indirger. Gruplar SAAT SINIRINA hizalıdır:
/// ilk bar `open_time % step_ms == 0` olan bardan başlar; aksi halde 15dk/1sa
/// mumları borsanın gerçek mumlarıyla örtüşmez (MTF göstergeleri kayar).
fn resample_ohlc(
    op: &[f64],
    ot: &[i64],
    hi: &[f64],
    lo: &[f64],
    cl: &[f64],
    step: usize,
    step_ms: i64,
) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let n = cl.len();
    let mut start = 0usize;
    while start < n && step_ms > 0 && ot.get(start).copied().unwrap_or(0) % step_ms != 0 {
        start += 1;
    }
    let mut ro = Vec::new();
    let mut rh = Vec::new();
    let mut rl = Vec::new();
    let mut rc = Vec::new();
    let mut i = start;
    while i + step <= n {
        let o = op[i];
        let h = hi[i..i + step]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let l = lo[i..i + step]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let c = cl[i + step - 1];
        ro.push(o);
        rh.push(h);
        rl.push(l);
        rc.push(c);
        i += step;
    }
    (ro, rh, rl, rc)
}

/// Giriş modeli için ek MTF türevleri (hepsi 5m mumlardan yeniden örneklenir).
#[derive(Clone, Copy, Default, Debug)]
pub struct MtfExtras {
    pub ret1_5m: f64,
    pub ret1_15m: f64,
    pub body_15m: f64,
    pub lin_slope_15m: f64,
    pub bb_width_15m: f64,
    pub ema_stack_15m: f64,
    pub mdi_15m: f64,
    pub ret1_1h: f64,
    pub upper_wick_1h: f64,
    pub lower_wick_1h: f64,
    pub consec_green_1h: f64,
    pub pdi_1h: f64,
    pub rsi14_1h: f64,
    pub ret1_4h: f64,
    pub body_4h: f64,
    pub consec_green_4h: f64,
    pub upper_wick_4h: f64,
    pub lower_wick_4h: f64,
    pub atr_ratio_1h: f64,
    pub rsi_spread_1h: f64,
    pub ema_stack_5m: f64,
    pub trend_age_5m: f64,
    pub ema20_gt_50_15m: bool,
}

/// OLS eğimi (son `n` değer), ortalamaya göre yüzde.
fn ols_slope_pct(v: &[f64], n: usize) -> f64 {
    if v.len() < n || n < 2 {
        return 0.0;
    }
    let w = &v[v.len() - n..];
    let m = w.iter().sum::<f64>() / n as f64;
    if m == 0.0 {
        return 0.0;
    }
    let xm = (n as f64 - 1.0) / 2.0;
    let (mut num, mut den) = (0.0, 0.0);
    for (i, y) in w.iter().enumerate() {
        let x = i as f64 - xm;
        num += x * (y - m);
        den += x * x;
    }
    if den == 0.0 {
        0.0
    } else {
        (num / den) / m * 100.0
    }
}

/// Bollinger bant genişliği (%): 4σ / ortalama × 100.
fn bb_width_pct(v: &[f64], n: usize) -> f64 {
    if v.len() < n {
        return 0.0;
    }
    let w = &v[v.len() - n..];
    let m = w.iter().sum::<f64>() / n as f64;
    if m == 0.0 {
        return 0.0;
    }
    let sd = (w.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / n as f64).sqrt();
    4.0 * sd / m * 100.0
}

/// Son mumun (gövde %, üst fitil %, alt fitil %) değerleri.
fn candle_shape(o: f64, h: f64, l: f64, c: f64) -> (f64, f64, f64) {
    let rng = (h - l).max(f64::EPSILON);
    (
        (c - o).abs() / rng * 100.0,
        (h - c.max(o)) / rng * 100.0,
        (c.min(o) - l) / rng * 100.0,
    )
}

/// Sondan geriye ardışık yeşil (kapanış > açılış) mum sayısı.
fn consec_green_count(op: &[f64], cl: &[f64]) -> f64 {
    let mut n = 0usize;
    for i in (0..cl.len().min(op.len())).rev() {
        if cl[i] > op[i] {
            n += 1;
        } else {
            break;
        }
    }
    n as f64
}

/// EMA yığını işareti: +1/+2 yukarı, -1/-2 aşağı (EMA9-EMA20, EMA20-EMA50).
fn ema_stack_of(cl: &[f64]) -> f64 {
    let e9 = *ema_series(cl, 9).last().unwrap_or(&0.0);
    let e20 = *ema_series(cl, 20).last().unwrap_or(&0.0);
    let e50 = *ema_series(cl, 50).last().unwrap_or(&0.0);
    (e9 - e20).signum() + (e20 - e50).signum()
}

/// EMA yığını yönünün kaç 5m bardır değişmediği.
fn ema_stack_age(cl: &[f64]) -> f64 {
    let e9 = ema_series(cl, 9);
    let e20 = ema_series(cl, 20);
    let n = cl.len();
    if n < 3 {
        return 0.0;
    }
    let sign_at = |i: usize| (e9[i] - e20[i]).signum();
    let last = sign_at(n - 1);
    let mut age = 0usize;
    for i in (0..n).rev() {
        if sign_at(i) == last {
            age += 1;
        } else {
            break;
        }
    }
    age as f64
}

fn compute_mtf_context(
    op: &[f64],
    hi: &[f64],
    lo: &[f64],
    cl: &[f64],
    ot: &[i64],
) -> (f64, bool, bool, bool, f64, bool, MtfExtras) {
    // 15m (3 x 5m = ~66 bars)
    let (o15, h15, l15, c15) = resample_ohlc(op, ot, hi, lo, cl, 3, 900_000);
    let rsi15 = *rsi_series(&c15, 14).last().unwrap_or(&50.0);
    let e9_15 = *ema_series(&c15, 9).last().unwrap_or(&0.0);
    let e20_15 = *ema_series(&c15, 20).last().unwrap_or(&0.0);
    let e50_15 = *ema_series(&c15, 50).last().unwrap_or(&0.0);
    let ema15_bull = c15.len() >= 20 && e9_15 > e20_15;
    // Dönüş sırası: (son ATR, ATR serisi, ADX, +DI, -DI).
    let (_, atr15, _, _, mdi15) = compute_atr_and_adx(&h15, &l15, &c15, 14);
    let (st15_bull, _) = compute_supertrend(&h15, &l15, &c15, &atr15, 3.0);

    // 1h (12 x 5m = ~16 bars): EMA9 için en az 20 bar gerekir, yoksa sinyal üretme.
    let (o1h, h1h, l1h, c1h) = resample_ohlc(op, ot, hi, lo, cl, 12, 3_600_000);
    let e9_1h = *ema_series(&c1h, 9).last().unwrap_or(&0.0);
    let c1h_last = *c1h.last().unwrap_or(&0.0);
    let ema1h_above = c1h.len() >= 20 && c1h_last > e9_1h && e9_1h > 0.0;
    let rsi1h = *rsi_series(&c1h, 7).last().unwrap_or(&50.0);

    // 4h (48 x 5m): 200 5m mum ≈ 4 bar yeter (son mumun şekli ve seri için).
    let (o4h, h4h, l4h, c4h) = resample_ohlc(op, ot, hi, lo, cl, 48, 14_400_000);

    let aligned = ema15_bull && st15_bull && ema1h_above;
    let mut x = MtfExtras::default();
    // 5m
    if cl.len() >= 2 {
        x.ret1_5m = (cl[cl.len() - 1] / cl[cl.len() - 2] - 1.0) * 100.0;
    }
    x.ema_stack_5m = ema_stack_of(cl);
    x.trend_age_5m = ema_stack_age(cl);
    // 15m
    if c15.len() >= 2 {
        x.ret1_15m = (c15[c15.len() - 1] / c15[c15.len() - 2] - 1.0) * 100.0;
    }
    if let (Some(&o), Some(&h), Some(&l), Some(&c)) =
        (o15.last(), h15.last(), l15.last(), c15.last())
    {
        x.body_15m = candle_shape(o, h, l, c).0;
    }
    x.lin_slope_15m = ols_slope_pct(&c15, 20);
    x.bb_width_15m = bb_width_pct(&c15, 20);
    x.ema_stack_15m = ema_stack_of(&c15);
    x.ema20_gt_50_15m = c15.len() >= 50 && e20_15 > e50_15 && e50_15 > 0.0;
    x.mdi_15m = mdi15;
    // 1h
    if c1h.len() >= 2 {
        x.ret1_1h = (c1h[c1h.len() - 1] / c1h[c1h.len() - 2] - 1.0) * 100.0;
    }
    if let (Some(&o), Some(&h), Some(&l), Some(&c)) =
        (o1h.last(), h1h.last(), l1h.last(), c1h.last())
    {
        let (_, uw, lw) = candle_shape(o, h, l, c);
        x.upper_wick_1h = uw;
        x.lower_wick_1h = lw;
    }
    x.consec_green_1h = consec_green_count(&o1h, &c1h);
    let (_, atr1h, _, pdi1h, _) = compute_atr_and_adx(&h1h, &l1h, &c1h, 14);
    x.pdi_1h = pdi1h;
    x.rsi14_1h = *rsi_series(&c1h, 14).last().unwrap_or(&50.0);
    x.atr_ratio_1h = if *atr1h.last().unwrap_or(&0.0) > 0.0 {
        *atr15.last().unwrap_or(&0.0) / atr1h.last().unwrap_or(&1.0)
    } else {
        0.0
    };
    x.rsi_spread_1h = rsi15 - x.rsi14_1h;
    // 4h
    if c4h.len() >= 2 {
        x.ret1_4h = (c4h[c4h.len() - 1] / c4h[c4h.len() - 2] - 1.0) * 100.0;
    }
    if let (Some(&o), Some(&h), Some(&l), Some(&c)) =
        (o4h.last(), h4h.last(), l4h.last(), c4h.last())
    {
        let (b, uw, lw) = candle_shape(o, h, l, c);
        x.body_4h = b;
        x.upper_wick_4h = uw;
        x.lower_wick_4h = lw;
    }
    x.consec_green_4h = consec_green_count(&o4h, &c4h);
    (rsi15, ema15_bull, st15_bull, ema1h_above, rsi1h, aligned, x)
}

/// Tek simülasyon geçişinde birden fazla ufku üretir.
///
/// Eski kod her ufuk (5/15/30/60 dk) için `horizon()` çağırıp ayrı ayrı 16.000 yol
/// simüle ediyordu: hem 4x maliyet hem de ufuklar arasında tutarsız yollar (her ufuk
/// farklı rastgele örneklem) demekti. Burada tek yol kümesi üretilip ara fiyatlar
/// kaydedilir; `steps_list` artan sırada olmalıdır.
fn horizon_multi(
    s0: f64,
    sig: f64,
    mu: f64,
    steps_list: &[usize],
    paths: usize,
) -> Vec<HorizonStat> {
    let max_steps = *steps_list.iter().max().unwrap_or(&1);
    let mut rng = rand::thread_rng();
    let drift = mu - 0.5 * sig * sig;
    let mut up_count = vec![0usize; steps_list.len()];
    let mut sum_up = vec![0.0f64; steps_list.len()];

    for _ in 0..paths {
        let mut p = s0;
        let mut si = 0usize;
        for step in 1..=max_steps {
            let z: f64 = StandardNormal.sample(&mut rng);
            p *= (drift + sig * z).exp();
            while si < steps_list.len() && steps_list[si] == step {
                let r = (p / s0 - 1.0) * 100.0;
                if r > 0.0 {
                    up_count[si] += 1;
                    sum_up[si] += r;
                }
                si += 1;
            }
        }
    }

    (0..steps_list.len())
        .map(|i| HorizonStat {
            prob: (up_count[i] as f64 / paths as f64) * 100.0,
            up: if up_count[i] > 0 {
                sum_up[i] / up_count[i] as f64
            } else {
                0.0
            },
        })
        .collect()
}

fn parse_kline_f64(arr: &serde_json::Value, idx: usize) -> f64 {
    arr.get(idx)
        .and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| v.as_f64())
        })
        .unwrap_or(0.0)
}

fn parse_kline_i64(arr: &serde_json::Value, idx: usize) -> i64 {
    arr.get(idx).and_then(|v| v.as_i64()).unwrap_or(0)
}

async fn analyze_candidate(client: Client, c: Candidate) -> Option<ScanRow> {
    let kl_url = format!(
        "{BINANCE_SPOT}/api/v3/klines?symbol={}&interval=5m&limit=200",
        c.sym
    );
    let kl_val = safe_get_json_cached(&client, &kl_url, false, 75).await?;
    let kl: Vec<serde_json::Value> = serde_json::from_value(kl_val).ok()?;
    if kl.len() < 65 {
        return None;
    }

    let op: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 1)).collect();
    let hl: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 2)).collect();
    let ll: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 3)).collect();
    let cl: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 4)).collect();
    let bv: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 5)).collect();
    let qv: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 7)).collect();

    // H1 MA filtresi: ayri 1h klines; son mum devam eden olabilecegi icin
    // atilir, KAPANMIS saat kapanislarinin SMA'si alinir. Periyotlar kullanici
    // slider'larindan (varsayilan 30/50; alan adlari h1_ma30/h1_ma50 korunur).
    let h1_fast = H1_MA_FAST.load(Ordering::Relaxed).max(2) as usize;
    let h1_slow = H1_MA_SLOW.load(Ordering::Relaxed).max(h1_fast as u32 + 1) as usize;
    let h1_limit = (h1_slow + 11).min(1000);
    let kl1h_url = format!(
        "{BINANCE_SPOT}/api/v3/klines?symbol={}&interval=1h&limit={}",
        c.sym, h1_limit
    );
    let kl1h_val = safe_get_json_cached(&client, &kl1h_url, false, 75)
        .await
        .unwrap_or(serde_json::json!([]));
    let kl1h: Vec<serde_json::Value> = serde_json::from_value(kl1h_val).unwrap_or_default();
    let c1h_closed: Vec<f64> = kl1h
        .iter()
        .take(kl1h.len().saturating_sub(1))
        .map(|x| parse_kline_f64(x, 4))
        .collect();
    let h1_ma30 = if c1h_closed.len() >= h1_fast {
        c1h_closed[c1h_closed.len() - h1_fast..].iter().sum::<f64>() / h1_fast as f64
    } else {
        0.0
    };
    let h1_ma50 = if c1h_closed.len() >= h1_slow {
        c1h_closed[c1h_closed.len() - h1_slow..].iter().sum::<f64>() / h1_slow as f64
    } else {
        0.0
    };
    let tbq: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 10)).collect();
    let kt: Vec<i64> = kl.iter().map(|x| parse_kline_i64(x, 0)).collect();

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    // Binance'in son kline'ı oluşmakta olan mumdur. Sinyaller yalnızca KAPANMIŞ
    // mumlardan üretilir; anlık fiyat ayrıca live_px olarak saklanır.
    let forming = kt.last().map(|&t| t + 300_000 > now_ms).unwrap_or(false);
    let keep = if forming {
        cl.len().saturating_sub(1)
    } else {
        cl.len()
    };
    if keep < 65 {
        return None;
    }
    let live_px = cl.last().copied().unwrap_or(0.0);
    let op = op[..keep].to_vec();
    let hl = hl[..keep].to_vec();
    let ll = ll[..keep].to_vec();
    let cl = cl[..keep].to_vec();
    let bv = bv[..keep].to_vec();
    let qv = qv[..keep].to_vec();
    let tbq = tbq[..keep].to_vec();
    let kt = kt[..keep].to_vec();

    let n = cl.len();
    let s0 = cl[n - 1];
    if s0 <= 0.0 {
        return None;
    }
    // Artık son bar kapanmış mumdur.
    let lc = n - 1;
    let ret = |k: usize| -> f64 {
        if n > k && cl[n - 1 - k] > 0.0 {
            (s0 - cl[n - 1 - k]) / cl[n - 1 - k] * 100.0
        } else {
            0.0
        }
    };

    // Moving Averages
    let ema9_s = ema_series(&cl, 9);
    let ema12_s = ema_series(&cl, 12);
    let ema20_s = ema_series(&cl, 20);
    let ema26_s = ema_series(&cl, 26);
    let ema50_s = ema_series(&cl, 50);
    let e9 = ema9_s[n - 1];
    let e20 = ema20_s[n - 1];
    let e50 = ema50_s[n - 1];
    let sma99 = if n >= 99 {
        cl[n - 99..].iter().sum::<f64>() / 99.0
    } else {
        cl.iter().sum::<f64>() / n as f64
    };
    let ema_ribbon_bull = e9 > e20 && e20 > e50 && e50 > sma99;
    let dist_ema = (s0 - e20) / e20 * 100.0;
    let dist_ema50 = if e50 > 0.0 {
        (s0 - e50) / e50 * 100.0
    } else {
        0.0
    };
    let dist_sma99 = if sma99 > 0.0 {
        (s0 - sma99) / sma99 * 100.0
    } else {
        0.0
    };

    // Returns
    let r15 = ret(3);
    let r1h = ret(12);
    let r4h = ret(48);
    // NOT: alan adı tarihsel "up24h" olarak korunuyor (DB/ML şeması), ama bu değer
    // 24s değişim değil, fiyatın 24s zirvesine uzaklığıdır (zirvedeyse 0).
    let dist_high24_pct = if c.h24 > 0.0 {
        (c.h24 - s0) / s0 * 100.0
    } else {
        0.0
    };

    // 20-bar Range & Structure
    let high20 = hl[n - 20..]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let low20 = ll[n - 20..].iter().copied().fold(f64::INFINITY, f64::min);
    let dist_high20 = if high20 > 0.0 {
        (s0 - high20) / high20 * 100.0
    } else {
        0.0
    };
    let dist_low20 = if low20 > 0.0 {
        (s0 - low20) / low20 * 100.0
    } else {
        0.0
    };
    let range_pos_20 = if high20 > low20 {
        (s0 - low20) / (high20 - low20) * 100.0
    } else {
        50.0
    };

    // Momentum: RSI14, RSI7, StochRSI, MACD
    let rsi14_s = rsi_series(&cl, 14);
    let rsi7_s = rsi_series(&cl, 7);
    let rsi14 = rsi14_s[n - 1];
    let rsi7 = rsi7_s[n - 1];
    let rsi_win = &rsi14_s[n - 14..];
    let r_min = rsi_win.iter().copied().fold(f64::INFINITY, f64::min);
    let r_max = rsi_win.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let stoch_rsi_k = if r_max > r_min {
        (rsi14 - r_min) / (r_max - r_min) * 100.0
    } else {
        50.0
    };

    let macd_line: Vec<f64> = (0..n).map(|i| ema12_s[i] - ema26_s[i]).collect();
    let macd_sig_s = ema_series(&macd_line, 9);
    // MACD de son KAPANMIŞ mumdan değerlendirilir (canlı mum yarım).
    let macd = macd_line[lc];
    let macd_signal = macd_sig_s[lc];
    let macd_hist = macd - macd_signal;
    let macd_hist_prev = macd_line[lc - 1] - macd_sig_s[lc - 1];
    let macd_hist_rising = macd_hist > macd_hist_prev;

    // ATR14, ADX14, Supertrend, Ichimoku, Stochastic, MFI, Pivots, ZigZag, VPVR
    let (atr14, atr_series, adx14, plus_di14, minus_di14) = compute_atr_and_adx(&hl, &ll, &cl, 14);
    let atr14_pct = if s0 > 0.0 { atr14 / s0 * 100.0 } else { 0.0 };
    let (supertrend_bull, supertrend_dist_pct) =
        compute_supertrend(&hl, &ll, &cl, &atr_series, 3.0);
    let (ichi_tenkan, ichi_kijun, ichi_cloud_pos, ichi_tk_bull) = compute_ichimoku(&hl, &ll, &cl);
    let (stoch_k, stoch_d) = compute_stochastic(&hl, &ll, &cl, 14);
    let mfi14 = compute_mfi(&hl, &ll, &cl, &bv, 14);
    let typical_price = (hl[n - 1] + ll[n - 1] + cl[n - 1]) / 3.0;
    let ema9_20_spread_pct = if e20 > 0.0 {
        (e9 - e20) / e20 * 100.0
    } else {
        0.0
    };
    let ema20_50_spread_pct = if e50 > 0.0 {
        (e20 - e50) / e50 * 100.0
    } else {
        0.0
    };

    // Standard Pivot Points from prior 48 bars (4h session)
    let p_start = n.saturating_sub(49);
    let p_end = n.saturating_sub(1);
    let p_hi = hl[p_start..p_end]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let p_lo = ll[p_start..p_end]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let p_cl = cl[p_end.saturating_sub(1)];
    let pivot_p = (p_hi + p_lo + p_cl) / 3.0;
    let pivot_r1 = 2.0 * pivot_p - p_lo;
    let pivot_s1 = 2.0 * pivot_p - p_hi;
    let dist_pivot_pct = if pivot_p > 0.0 {
        (s0 - pivot_p) / pivot_p * 100.0
    } else {
        0.0
    };
    let dist_r1_pct = if s0 > 0.0 {
        (pivot_r1 - s0) / s0 * 100.0
    } else {
        0.0
    };

    let zz_thresh = (atr14_pct * 2.0).max(1.2);
    let (zigzag_trend, zigzag_swing_pct, zigzag_bars_since) =
        compute_zigzag(&hl, &ll, &cl, zz_thresh);
    let (vpvr_poc, vpvr_vah, vpvr_val, dist_poc_pct, vpvr_pos) = compute_vpvr(&hl, &ll, &cl, &qv);

    // Extra 12 quantitative indicators (CCI20, Williams %R, CMF20, Choppiness14, Aroon14, HMA16, LinReg20, Donchian, MomAccel, ConsecGreen, AvgRange)
    let cci20 = compute_cci(&hl, &ll, &cl, 20);
    let hh14 = hl[n - 14..]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let ll14 = ll[n - 14..].iter().copied().fold(f64::INFINITY, f64::min);
    let williams_r14 = if hh14 > ll14 {
        (hh14 - s0) / (hh14 - ll14) * -100.0
    } else {
        -50.0
    };
    let cmf20 = compute_cmf(&hl, &ll, &cl, &bv, 20);
    let chop14 = compute_choppiness(&hl, &ll, &cl, 14);
    let (aroon_up, aroon_down, aroon_osc) = compute_aroon(&hl, &ll, 14);
    let (hma16, hma16_rising) = compute_hma16(&cl);
    let (linreg_slope_20_pct, linreg_r2_20) = compute_linreg(&cl, 20);
    let prev_high20 = hl[n - 21..n - 1]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let donchian_breakout_up = live_px > prev_high20;
    let mom_accel = r15 - (r1h / 4.0);
    let mut consec_green = 0i32;
    for i in (0..n).rev() {
        // Doji (kapanış ≈ açılış) "yeşil" sayılmamalı: seri doji'de kesilir.
        if cl[i] > op[i] {
            consec_green += 1;
        } else {
            break;
        }
    }
    let bar_ranges: Vec<f64> = (n - 20..n)
        .filter(|&i| cl[i] > 0.0)
        .map(|i| (hl[i] - ll[i]) / cl[i] * 100.0)
        .collect();
    let avg_bar_range_pct_20 = if bar_ranges.is_empty() {
        0.0
    } else {
        bar_ranges.iter().sum::<f64>() / bar_ranges.len() as f64
    };

    let bb_win = &cl[n - 20..];
    let bb_mid = bb_win.iter().sum::<f64>() / 20.0;
    let bb_sd = (bb_win.iter().map(|x| (x - bb_mid).powi(2)).sum::<f64>() / 20.0).sqrt();
    let bb_up = bb_mid + 2.0 * bb_sd;
    let bb_lo = bb_mid - 2.0 * bb_sd;
    let bb_width_pct = if bb_mid > 0.0 {
        (bb_up - bb_lo) / bb_mid * 100.0
    } else {
        0.0
    };
    let bb_pos = if bb_up > bb_lo {
        (s0 - bb_lo) / (bb_up - bb_lo)
    } else {
        0.5
    };

    // Keltner Channel (EMA20 +/- 1.5 * ATR14) -> Squeeze if BB inside KC
    let kc_up = e20 + 1.5 * atr14;
    let kc_lo = e20 - 1.5 * atr14;
    let kc_squeeze = bb_up < kc_up && bb_lo > kc_lo;
    let kc_pos = if kc_up > kc_lo {
        (s0 - kc_lo) / (kc_up - kc_lo)
    } else {
        0.5
    };

    // Volatility regime vs last 100 bars of ATR%
    let mut atr_pcts: Vec<f64> = (n.saturating_sub(100)..n)
        .filter(|&i| cl[i] > 0.0 && atr_series[i] > 0.0)
        .map(|i| atr_series[i] / cl[i] * 100.0)
        .collect();
    let vol_regime = if atr_pcts.len() >= 20 {
        atr_pcts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p33 = atr_pcts[atr_pcts.len() / 3];
        let p66 = atr_pcts[(atr_pcts.len() * 2) / 3];
        if atr14_pct >= p66 {
            "HIGH"
        } else if atr14_pct <= p33 {
            "LOW"
        } else {
            "NORMAL"
        }
    } else {
        "NORMAL"
    };

    // Volume, VWAP20, Z-Score, CVD20, OBV slope, Candle Microstructure
    // Hacim/akış özellikleri son KAPANMIŞ mumdan (lc) hesaplanır: canlı mum yarım
    // olduğu için hacim oranı, taker payı ve CVD'yi sistematik olarak saptırıyordu.
    let vol_ratio = if qv[lc - 1] > 0.0 {
        qv[lc] / qv[lc - 1]
    } else {
        0.0
    };
    let v_win = &qv[lc - 19..=lc];
    let v_mean = v_win.iter().sum::<f64>() / 20.0;
    let v_sd = (v_win.iter().map(|x| (x - v_mean).powi(2)).sum::<f64>() / 20.0).sqrt();
    let vol_zscore_20 = if v_sd > 0.0 {
        (qv[lc] - v_mean) / v_sd
    } else {
        0.0
    };

    let sum_qv20: f64 = qv[n - 20..].iter().sum();
    let sum_bv20: f64 = bv[n - 20..].iter().sum();
    let vwap20 = if sum_bv20 > 0.0 {
        sum_qv20 / sum_bv20
    } else {
        s0
    };
    let dist_vwap_pct = if vwap20 > 0.0 {
        (s0 - vwap20) / vwap20 * 100.0
    } else {
        0.0
    };

    let sum_qv20_closed: f64 = qv[lc - 19..=lc].iter().sum();
    let sum_tbq20: f64 = tbq[lc - 19..=lc].iter().sum();
    let cvd_20_pct = if sum_qv20_closed > 0.0 {
        (2.0 * sum_tbq20 - sum_qv20_closed) / sum_qv20_closed * 100.0
    } else {
        0.0
    };
    let taker_buy_pct_last = if qv[lc] > 0.0 {
        tbq[lc] / qv[lc] * 100.0
    } else {
        50.0
    };

    let mut obv = vec![0.0; n];
    for i in 1..n {
        obv[i] = if cl[i] > cl[i - 1] {
            obv[i - 1] + qv[i]
        } else if cl[i] < cl[i - 1] {
            obv[i - 1] - qv[i]
        } else {
            obv[i - 1]
        };
    }
    let obv_base = obv[lc - 12].abs().max(sum_qv20_closed).max(1.0);
    let obv_slope_12_pct = (obv[lc] - obv[lc - 12]) / obv_base * 100.0;

    let c_hi = hl[lc];
    let c_lo = ll[lc];
    let c_op = op[lc];
    let c_cl = cl[lc];
    let c_rng = (c_hi - c_lo).max(1e-12);
    let candle_body_pct = ((c_cl - c_op).abs() / c_rng) * 100.0;
    let upper_wick_pct = ((c_hi - c_cl.max(c_op)) / c_rng) * 100.0;
    let lower_wick_pct = ((c_cl.min(c_op) - c_lo) / c_rng) * 100.0;

    // Monte Carlo log-return stats
    let mut lr = Vec::with_capacity(n - 1);
    for i in 1..n {
        if cl[i] > 0.0 && cl[i - 1] > 0.0 {
            lr.push((cl[i] / cl[i - 1]).ln());
        }
    }
    if lr.len() < 60 {
        return None;
    }
    let samp = &lr[lr.len() - 60..];
    let mean = samp.iter().sum::<f64>() / samp.len() as f64;
    let sd = (samp.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / samp.len() as f64).sqrt();
    let mu = 0.25 * (lr[lr.len() - 12..].iter().sum::<f64>() / 12.0);

    // 5/15/30/60 dk = 1/3/6/12 bar; tek geçişte hepsi (4x daha ucuz, ufuklar tutarlı).
    let (h5, h15, h30, h60) = tokio::task::spawn_blocking(move || {
        let stats = horizon_multi(s0, sd, mu, &[1, 3, 6, 12], 16_000);
        (
            stats[0].clone(),
            stats[1].clone(),
            stats[2].clone(),
            stats[3].clone(),
        )
    })
    .await
    .ok()?;

    let mut g_buy: Option<f64> = None;
    let g_url = format!(
        "{BINANCE_SPOT}/api/v3/klines?symbol={}&interval=5m&limit=6",
        c.usd
    );
    if let Some(gv) = safe_get_json_cached(&client, &g_url, false, 75).await {
        if let Ok(g) = serde_json::from_value::<Vec<serde_json::Value>>(gv) {
            let closed: Vec<&serde_json::Value> = g
                .iter()
                .filter(|x| parse_kline_i64(x, 6) < now_ms)
                .collect();
            if closed.len() >= 2 {
                let last2 = &closed[closed.len() - 2..];
                let avg: f64 = last2
                    .iter()
                    .map(|x| {
                        let q = parse_kline_f64(x, 7);
                        let tb = parse_kline_f64(x, 10);
                        if q > 0.0 {
                            tb / q * 100.0
                        } else {
                            0.0
                        }
                    })
                    .sum::<f64>()
                    / 2.0;
                g_buy = Some(avg);
            }
        }
    }

    let mut f_ratio: Option<f64> = None;
    let mut oi_change_1h_pct: Option<f64> = None;
    let mut oi_value_usdt: Option<f64> = None;
    let mut top_ls_ratio: Option<f64> = None;

    if c.has_f {
        let fk_url = format!(
            "{BINANCE_FUT}/fapi/v1/klines?symbol={}&interval=5m&limit=6",
            c.usd
        );
        if let Some(fv) = safe_get_json_cached(&client, &fk_url, true, 45).await {
            if let Ok(g) = serde_json::from_value::<Vec<serde_json::Value>>(fv) {
                if let Some(l) = g.iter().filter(|x| parse_kline_i64(x, 6) < now_ms).last() {
                    let qv2 = parse_kline_f64(l, 7);
                    let t = parse_kline_f64(l, 10);
                    if qv2 > t {
                        f_ratio = Some(t / (qv2 - t));
                    }
                }
            }
        }

        // Futures Open Interest 1h change (5 x 15m bars) — 5-minute TTL cache to prevent /futures/data rate limits
        let oi_url = format!(
            "{BINANCE_FUT}/futures/data/openInterestHist?symbol={}&period=15m&limit=5",
            c.usd
        );
        if let Some(ov) = safe_get_json_cached(&client, &oi_url, true, 300).await {
            if let Ok(arr) = serde_json::from_value::<Vec<serde_json::Value>>(ov) {
                if arr.len() >= 2 {
                    let first_oi = arr
                        .first()
                        .and_then(|x| x.get("sumOpenInterestValue"))
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let last_oi = arr
                        .last()
                        .and_then(|x| x.get("sumOpenInterestValue"))
                        .and_then(|x| x.as_str())
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    if first_oi > 0.0 && last_oi > 0.0 {
                        oi_change_1h_pct = Some((last_oi - first_oi) / first_oi * 100.0);
                        oi_value_usdt = Some(last_oi.round());
                    }
                }
            }
        }

        // Futures Top Trader Long/Short Position Ratio — 5-minute TTL cache
        let ls_url = format!(
            "{BINANCE_FUT}/futures/data/topLongShortPositionRatio?symbol={}&period=15m&limit=1",
            c.usd
        );
        if let Some(lv) = safe_get_json_cached(&client, &ls_url, true, 300).await {
            if let Ok(arr) = serde_json::from_value::<Vec<serde_json::Value>>(lv) {
                if let Some(ls) = arr
                    .last()
                    .and_then(|x| x.get("longShortRatio"))
                    .and_then(|x| x.as_str())
                    .and_then(|s| s.parse::<f64>().ok())
                {
                    if ls > 0.0 {
                        top_ls_ratio = Some(ls);
                    }
                }
            }
        }
    }

    // L2 Orderbook Microstructure (Top 20 levels on TRY pair) — 300s (5 dk) TTL cache (cuts Spot depth weight 3x)
    let mut spread_pct: Option<f64> = None;
    let mut ob_imbalance_20: Option<f64> = None;
    let mut ob_bid_try_20: Option<f64> = None;
    let depth_url = format!("{BINANCE_SPOT}/api/v3/depth?symbol={}&limit=20", c.sym);
    if let Some(v) = safe_get_json_cached(&client, &depth_url, false, 300).await {
        let bids = v.get("bids").and_then(|x| x.as_array());
        let asks = v.get("asks").and_then(|x| x.as_array());
        if let (Some(bs), Some(as_)) = (bids, asks) {
            let mut sum_b = 0.0;
            let mut sum_a = 0.0;
            let mut best_b = 0.0;
            let mut best_a = 0.0;
            for (idx, row) in bs.iter().enumerate() {
                let p = parse_kline_f64(row, 0);
                let q = parse_kline_f64(row, 1);
                if idx == 0 {
                    best_b = p;
                }
                sum_b += p * q;
            }
            for (idx, row) in as_.iter().enumerate() {
                let p = parse_kline_f64(row, 0);
                let q = parse_kline_f64(row, 1);
                if idx == 0 {
                    best_a = p;
                }
                sum_a += p * q;
            }
            if best_b > 0.0 && best_a > 0.0 {
                spread_pct = Some((best_a - best_b) / best_b * 100.0);
            }
            if sum_b + sum_a > 0.0 {
                ob_imbalance_20 = Some((sum_b - sum_a) / (sum_b + sum_a) * 100.0);
                ob_bid_try_20 = Some(sum_b.round());
            }
        }
    }

    // Daily ADR(14)% (14 completed daily candles) — 2h TTL cache (zero practical rate-limit impact)
    let mut adr14_pct: Option<f64> = None;
    let mut adr_used_pct: Option<f64> = None;
    let adr_url = format!(
        "{BINANCE_SPOT}/api/v3/klines?symbol={}&interval=1d&limit=15",
        c.sym
    );
    if let Some(arr) = safe_get_json_cached(&client, &adr_url, false, 7200)
        .await
        .and_then(|v| v.as_array().cloned())
    {
        // Exclude last (still-forming) daily candle when 15 candles are present
        let completed = if arr.len() >= 15 {
            &arr[..arr.len() - 1]
        } else {
            &arr[..]
        };
        let mut sum_rng = 0.0;
        let mut cnt = 0usize;
        for row in completed {
            let h = parse_kline_f64(row, 2);
            let l = parse_kline_f64(row, 3);
            if h > 0.0 && l > 0.0 && h >= l {
                sum_rng += (h - l) / l * 100.0;
                cnt += 1;
            }
        }
        if cnt >= 7 {
            let adr = sum_rng / cnt as f64;
            if adr > 0.1 {
                adr14_pct = Some(adr);
                // "ADR kullanımı" = son 24 saatin GERÇEK aralığının (high-low) 14 günlük
                // ortalama günlük aralığa oranı. Eski kod 24s DEĞİŞİMİNİ (ch24) ADR'ye
                // bölüyordu: düşen günde 0'a kırpılıyor, yükselen günde aralıkla ilgisiz
                // (yön büyüklüğü) bir sayı üretiyordu.
                let rng_hi = c.h24.max(live_px);
                let rng_lo = c.l24.min(live_px);
                if rng_lo > 0.0 && rng_hi > rng_lo {
                    adr_used_pct = Some(((rng_hi - rng_lo) / rng_lo * 100.0) / adr * 100.0);
                }
            }
        }
    }

    // Multi-Timeframe 15m & 1h resampled in RAM
    let (
        mtf_15m_rsi14,
        mtf_15m_ema9_20_bull,
        mtf_15m_supertrend_bull,
        mtf_1h_ema9_above,
        mtf_1h_rsi7,
        mtf_aligned_bull,
        mtf_ext,
    ) = compute_mtf_context(&op, &hl, &ll, &cl, &kt);

    let s_trend = if dist_ema > 0.0 {
        if dist_ema < 5.0 {
            2
        } else {
            1
        }
    } else {
        -1
    };
    let ps = [r15, r1h, r4h].iter().filter(|&&x| x > 0.0).count();
    let s_mom = match ps {
        3 => 2,
        2 => 1,
        1 => -1,
        _ => -2,
    };
    let s_global = g_buy
        .map(|gb| {
            if gb >= 55.0 {
                2
            } else if gb >= 45.0 {
                1
            } else if gb >= 42.0 {
                0
            } else if gb >= 38.0 {
                -1
            } else {
                -2
            }
        })
        .unwrap_or(0);
    let s_fut = f_ratio
        .map(|fr| {
            if fr >= 1.6 {
                2
            } else if fr >= 1.3 {
                1
            } else if fr >= 0.8 {
                0
            } else if fr >= 0.6 {
                -1
            } else {
                -2
            }
        })
        .unwrap_or(0);
    let is_trap = matches!((g_buy, f_ratio), (Some(gb), Some(fr)) if fr >= 1.45 && gb < 45.0);
    let s_trap = match (g_buy, f_ratio) {
        (Some(gb), Some(fr)) => {
            if fr >= 1.45 && gb < 45.0 {
                -2
            } else if fr >= 1.3 && gb >= 52.0 {
                2
            } else {
                0
            }
        }
        _ => 0,
    };
    let s_high = if dist_high20 > -2.0 {
        2
    } else if dist_high20 > -5.0 {
        1
    } else if dist_high20 > -8.0 {
        0
    } else {
        -1
    };
    let s_vol = if vol_ratio >= 1.0 { 1 } else { 0 };

    let ch24_r = (c.ch24 * 10.0).round() / 10.0;
    let spot_fut_basis_pct = match (c.mark_price, c.usd_last_price) {
        (Some(mp), sp) if sp > 0.0 && mp > 0.0 => Some(r4((mp - sp) / sp * 100.0)),
        _ => None,
    };

    // --- Quantitative Score V2 (0..100, calibrated on 58,000+ signals.db snapshots) ---
    let mut sc_v2: i32 = 48;
    // 1) Trend & Structure
    if ema_ribbon_bull {
        sc_v2 += 4;
    } else if dist_ema > 0.0 {
        sc_v2 += 2;
    } else {
        sc_v2 -= 4;
    }
    sc_v2 += if supertrend_bull { 5 } else { -5 };
    match ichi_cloud_pos.as_str() {
        "ABOVE" => sc_v2 += 5,
        "INSIDE" => sc_v2 -= 2,
        "BELOW" => sc_v2 -= 5,
        _ => {}
    }
    if mtf_aligned_bull {
        sc_v2 += 4;
    } else if mtf_15m_supertrend_bull {
        sc_v2 += 2;
    }

    // 2) Volume Profile (VPVR) & Breakout
    match vpvr_pos.as_str() {
        "ABOVE_VA" => sc_v2 += 10,
        "BELOW_VA" => sc_v2 -= 3,
        _ => {}
    }
    if donchian_breakout_up {
        sc_v2 += 5;
    }
    if dist_high20 > -2.5 {
        sc_v2 += 2;
    } else if dist_high20 < -8.0 {
        sc_v2 -= 2;
    }
    if vol_ratio >= 1.2 {
        sc_v2 += 2;
    } else if vol_ratio < 0.25 {
        sc_v2 -= 3;
    }

    // 3) Buyer Flow & Monte Carlo Probability
    if cvd_20_pct > 5.0 {
        sc_v2 += 6;
    } else if cvd_20_pct > 0.0 {
        sc_v2 += 4;
    } else if cvd_20_pct < -12.0 {
        sc_v2 -= 8;
    } else if cvd_20_pct < -5.0 {
        sc_v2 -= 4;
    }

    // Opsiyonel veri blokları (global akış, vadeli baz/funding, L2 spread/dengesizlik)
    // yalnızca veri geldiğinde puan üretiyordu → aynı kalitedeki iki sembolden vadeli
    // verisi olmayan, cezaları da bonusları da kaçırdığı için karşılaştırılamaz skor
    // alıyordu. Bu bloklar ayrı toplanıp gözlenen ağırlığa göre ölçeklenir.
    let mut sc_opt: i32 = 0;
    let mut opt_seen: i32 = 0;

    if let Some(gb) = g_buy {
        opt_seen += 5;
        if gb >= 55.0 {
            sc_opt += 5;
        } else if gb >= 50.0 {
            sc_opt += 2;
        } else if gb < 44.0 {
            sc_opt -= 5;
        }
    }

    if (55.0..=72.0).contains(&rsi14) {
        sc_v2 += 3;
    } else if rsi14 > 78.0 {
        sc_v2 -= 2;
    } else if rsi14 < 45.0 {
        sc_v2 -= 3;
    }

    if h60.prob >= 62.0 {
        sc_v2 += 7;
    } else if h60.prob >= 58.0 {
        sc_v2 += 4;
    } else if h60.prob < 48.0 {
        sc_v2 -= 5;
    }

    // 4) Futures Smart Money & Basis (strongest clean-rally vs dump separator)
    if let Some(basis) = spot_fut_basis_pct {
        opt_seen += 10;
        if basis > 0.0 {
            sc_opt += 9;
        } else if basis > -0.10 {
            sc_opt += 7;
        } else if basis < -0.60 {
            sc_opt -= 10;
        } else if basis < -0.25 {
            sc_opt -= 6;
        }
    }
    if let Some(fund) = c.funding_rate_pct {
        opt_seen += 6;
        if (-0.03..=0.02).contains(&fund) {
            sc_opt += 3;
        } else if fund < -0.05 {
            sc_opt -= 6;
        }
    }
    if is_trap {
        opt_seen += 7;
        sc_opt -= 7;
    }
    if let (Some(fr), Some(gb)) = (f_ratio, g_buy) {
        opt_seen += 2;
        if fr >= 1.25 && gb >= 52.0 {
            sc_opt += 2;
        }
    }

    // 5) Trap, Overextension, ADR Usage & L2 Microstructure Penalties
    // Eşikler yeni "24s aralık / ADR" metriğine göre yeniden tabanlandı (normal gün ≈ %100).
    if let Some(used) = adr_used_pct {
        if used < 70.0 && c.ch24 > 0.0 {
            sc_v2 += 4; // Backtest (N=492): SL 21.7%, PnL +0.23%, R=1.52x
        } else if used >= 210.0 {
            sc_v2 -= 9; // Backtest (N=155): SL 60.6%, PnL -0.17%, MAE -3.14%
        } else if used >= 160.0 {
            sc_v2 -= 6; // Backtest (N=243): SL 57.6%, PnL -0.16%, MAE -2.85%
        }
    }
    if c.ch24 >= 15.0 && chop14 < 42.0 && atr14_pct >= 1.2 {
        sc_v2 -= 15;
    }
    if chop14 >= 62.0 {
        sc_v2 -= 12;
    } else if chop14 < 42.0 && c.ch24 < 12.0 {
        sc_v2 += 3;
    }
    if c.ch24 >= 22.0 {
        sc_v2 -= 5;
    } else if (3.0..12.0).contains(&c.ch24) {
        sc_v2 += 2;
    }
    if let Some(sp) = spread_pct {
        opt_seen += 6;
        if sp >= 0.50 {
            sc_opt -= 6;
        } else if sp >= 0.30 {
            sc_opt -= 3;
        }
    }
    if let Some(obi) = ob_imbalance_20 {
        opt_seen += 3;
        if obi <= -15.0 {
            sc_opt -= 3;
        } else if obi >= 15.0 {
            sc_opt += 2;
        }
    }
    if upper_wick_pct >= 45.0 && !hma16_rising {
        sc_v2 -= 5;
    }

    // 6) Score V2.5 Continuation Boosters & Squeeze Filter (A/B backtest on 1,761 events)
    let rs1h = r1h - c.btc.r1h;
    if rs1h >= 2.0 {
        sc_v2 += 4;
    } else if rs1h <= -2.0 {
        sc_v2 -= 2;
    }
    if linreg_r2_20 >= 0.60 && linreg_slope_20_pct > 0.0 {
        sc_v2 += 4;
    } else if linreg_r2_20 < 0.20 {
        sc_v2 -= 3;
    }
    if kc_squeeze {
        sc_v2 -= 6;
    }
    if vol_ratio >= 1.5 {
        sc_v2 += 2;
    }
    if vpvr_pos == "ABOVE_VA"
        && spot_fut_basis_pct.map(|b| b > -0.10).unwrap_or(false)
        && chop14 < 45.0
    {
        sc_v2 += 4;
    }

    // Opsiyonel kanıt normalizasyonu: gözlenen blok ağırlığı toplam ağırlığa ölçeklenir.
    // Faktör 2.0 ile sınırlı → tek bir güçlü sinyal (ör. yalnız baz) skoru şişirmez.
    const OPT_TOTAL_W: i32 = 5 + 10 + 6 + 7 + 2 + 6 + 3;
    let opt_scale = if opt_seen > 0 {
        (OPT_TOTAL_W as f64 / opt_seen as f64).min(2.0)
    } else {
        0.0
    };
    sc_v2 += (sc_opt as f64 * opt_scale).round() as i32;

    let score = sc_v2.clamp(0, 100);

    let dir = if score >= 70 {
        "YÜKSELİR"
    } else if score >= 58 {
        "YÜKSELİR*"
    } else if score >= 45 {
        "YATAY"
    } else if score >= 32 {
        "DÜŞER*"
    } else {
        "DÜŞER"
    };

    let mult = if dir == "YÜKSELİR" {
        1.0
    } else if dir == "YÜKSELİR*" {
        0.7
    } else if dir == "YATAY" {
        0.4
    } else {
        0.0
    };
    let now_utc = Utc::now();

    let (corr_btc_60, beta_btc_60) = compute_corr_beta(&lr, &c.btc.log_rets);
    let btc_ratio_1h_pct = r1h - c.btc.r1h;
    let btc_ratio_4h_pct = r4h - c.btc.r4h;

    let technical_close_ts = kl.get(lc)
        .and_then(|bar| bar.get(6))
        .and_then(serde_json::Value::as_i64)
        .filter(|&ts| ts > 0 && ts <= now_epoch_ms())
        .map(|ts| ts / 1000);
    let snapshot = TechSnapshot {
        technical_close_ts,
        symbol: c.sym.clone(),
        dir: dir.to_string(),
        score,
        utc_hour: now_utc.hour(),
        weekday: now_utc.weekday().to_string(),
        last_close: live_px,
        typical_price,
        ch24: ch24_r,
        up24h: r2(dist_high24_pct),
        quote_vol_24h_try: c.qv_try.round(),
        last_bar_vol_try: qv[lc].round(),
        ema9: e9,
        ema20: e20,
        ema50: e50,
        sma99,
        ema_ribbon_bull,
        ema9_20_spread_pct: r2(ema9_20_spread_pct),
        ema20_50_spread_pct: r2(ema20_50_spread_pct),
        dist_ema: r2(dist_ema),
        dist_ema50: r2(dist_ema50),
        dist_sma99: r2(dist_sma99),
        adx14: r2(adx14),
        plus_di14: r2(plus_di14),
        minus_di14: r2(minus_di14),
        supertrend_bull,
        supertrend_dist_pct: r2(supertrend_dist_pct),
        ichi_tenkan,
        ichi_kijun,
        ichi_cloud_pos,
        ichi_tk_bull,
        rsi14: r2(rsi14),
        rsi7: r2(rsi7),
        stoch_k: r2(stoch_k),
        stoch_d: r2(stoch_d),
        stoch_rsi_k: r2(stoch_rsi_k),
        mfi14: r2(mfi14),
        cci20: r2(cci20),
        williams_r14: r2(williams_r14),
        cmf20: r4(cmf20),
        chop14: r2(chop14),
        aroon_up: r2(aroon_up),
        aroon_down: r2(aroon_down),
        aroon_osc: r2(aroon_osc),
        hma16,
        hma16_rising,
        linreg_slope_20_pct: r4(linreg_slope_20_pct),
        linreg_r2_20: r4(linreg_r2_20),
        kc_pos: r2(kc_pos),
        donchian_breakout_up,
        mom_accel: r2(mom_accel),
        consec_green,
        avg_bar_range_pct_20: r2(avg_bar_range_pct_20),
        macd: r4(macd),
        macd_signal: r4(macd_signal),
        macd_hist: r4(macd_hist),
        macd_hist_rising,
        r15: r2(r15),
        r1h: r2(r1h),
        r4h: r2(r4h),
        atr14,
        atr14_pct: r2(atr14_pct),
        h1_ma30: r2(h1_ma30),
        h1_ma50: r2(h1_ma50),
        bb_width_pct: r2(bb_width_pct),
        bb_pos: r2(bb_pos),
        kc_squeeze,
        vol_regime: vol_regime.to_string(),
        volatility_sd: r4(sd),
        drift_mu: r4(mu),
        vwap20,
        dist_vwap_pct: r2(dist_vwap_pct),
        vol_ratio: r2(vol_ratio),
        vol_zscore_20: r2(vol_zscore_20),
        cvd_20_pct: r2(cvd_20_pct),
        taker_buy_pct_last: r2(taker_buy_pct_last),
        obv_slope_12_pct: r2(obv_slope_12_pct),
        candle_body_pct: r2(candle_body_pct),
        upper_wick_pct: r2(upper_wick_pct),
        lower_wick_pct: r2(lower_wick_pct),
        last5m_green: cl[lc] > op[lc],
        vpvr_poc,
        vpvr_vah,
        vpvr_val,
        dist_poc_pct: r2(dist_poc_pct),
        vpvr_pos,
        dist_high20: r2(dist_high20),
        dist_low20: r2(dist_low20),
        range_pos_20: r2(range_pos_20),
        pivot_p,
        pivot_r1,
        pivot_s1,
        dist_pivot_pct: r2(dist_pivot_pct),
        dist_r1_pct: r2(dist_r1_pct),
        zigzag_trend,
        zigzag_swing_pct: r2(zigzag_swing_pct),
        zigzag_bars_since,
        btc_ch24: r2(c.btc.ch24),
        rs_vs_btc_24h: r2(c.ch24 - c.btc.ch24),
        btc_ratio_1h_pct: r2(btc_ratio_1h_pct),
        btc_ratio_4h_pct: r2(btc_ratio_4h_pct),
        corr_btc_60: r2(corr_btc_60),
        beta_btc_60: r2(beta_btc_60),
        market_breadth_up_pct: r2(c.market_breadth_up_pct),
        has_futures: c.has_f,
        g_buy: g_buy.map(|v| (v * 10.0).round() / 10.0),
        f_ratio: f_ratio.map(r2),
        funding_rate_pct: c.funding_rate_pct.map(r4),
        spot_fut_basis_pct,
        oi_change_1h_pct: oi_change_1h_pct.map(r2),
        oi_value_usdt,
        top_ls_ratio: top_ls_ratio.map(r2),
        is_trap,
        mtf_15m_rsi14: r2(mtf_15m_rsi14),
        mtf_15m_ema9_20_bull,
        mtf_15m_supertrend_bull,
        mtf_ret1_5m: r2(mtf_ext.ret1_5m),
        mtf_ret1_15m: r2(mtf_ext.ret1_15m),
        mtf_body_15m: r2(mtf_ext.body_15m),
        mtf_lin_slope_15m: r4(mtf_ext.lin_slope_15m),
        mtf_bb_width_15m: r2(mtf_ext.bb_width_15m),
        mtf_ema_stack_15m: mtf_ext.ema_stack_15m,
        mtf_ema20_gt_50_15m: mtf_ext.ema20_gt_50_15m,
        mtf_mdi_15m: r2(mtf_ext.mdi_15m),
        mtf_ret1_1h: r2(mtf_ext.ret1_1h),
        mtf_upper_wick_1h: r2(mtf_ext.upper_wick_1h),
        mtf_lower_wick_1h: r2(mtf_ext.lower_wick_1h),
        mtf_consec_green_1h: mtf_ext.consec_green_1h,
        mtf_pdi_1h: r2(mtf_ext.pdi_1h),
        mtf_rsi14_1h: r2(mtf_ext.rsi14_1h),
        mtf_ret1_4h: r2(mtf_ext.ret1_4h),
        mtf_body_4h: r2(mtf_ext.body_4h),
        mtf_consec_green_4h: mtf_ext.consec_green_4h,
        mtf_upper_wick_4h: r2(mtf_ext.upper_wick_4h),
        mtf_lower_wick_4h: r2(mtf_ext.lower_wick_4h),
        mtf_atr_ratio_1h: r4(mtf_ext.atr_ratio_1h),
        mtf_rsi_spread_1h: r2(mtf_ext.rsi_spread_1h),
        mtf_ema_stack_5m: mtf_ext.ema_stack_5m,
        mtf_trend_age_5m: mtf_ext.trend_age_5m,
        mtf_1h_ema9_above,
        mtf_1h_rsi7: r2(mtf_1h_rsi7),
        mtf_aligned_bull,
        spread_pct: spread_pct.map(r4),
        ob_imbalance_20: ob_imbalance_20.map(r2),
        ob_bid_try_20,
        adr14_pct: adr14_pct.map(r2),
        adr_used_pct: adr_used_pct.map(r2),
        s_trend,
        s_mom,
        s_global,
        s_fut,
        s_trap,
        s_high,
        s_vol,
        h5: h5.clone(),
        h15: h15.clone(),
        h30: h30.clone(),
        h60: h60.clone(),
    };

    let basis_ok = snapshot
        .spot_fut_basis_pct
        .map(|b| b > -0.1)
        .unwrap_or(true);
    // Hard safety fuse against extreme negative futures basis dump traps (e.g. SAHARA -5.13%, SAPIEN -1.44%)
    let basis_safe = snapshot
        .spot_fut_basis_pct
        .map(|b| b > -1.0)
        .unwrap_or(true);
    // V3.4 Cross-Validated Failure-Prevention Gates (LIVE N=99: F 45.5%->34.8%, Avg +0.39%->+0.94%; HIST N=510: Avg +0.28%->+0.48%)
    let ob_ok = snapshot.ob_imbalance_20.map(|o| o > -10.0).unwrap_or(true);
    let adr_fresh = snapshot.adr_used_pct.map(|u| u < 130.0).unwrap_or(true);
    let adx_active = snapshot.adx14 >= 25.0;
    // V3.5 Reversal-Start Blocker (live N=112: blocks 27 reversal entries totaling -12.1%, lifts avg +0.38% -> +0.65% without missing 2nd-leg rallies)
    let is_reversal_starting = snapshot.upper_wick_pct >= 35.0
        || (snapshot.dist_high20 <= -2.5
            && (!snapshot.macd_hist_rising || snapshot.taker_buy_pct_last < 40.0));
    let no_reversal = !is_reversal_starting;
    // V3.6 Global Buyer Pressure floor (cross-validated on 110k scan_snapshots & live paper trades)
    let g_buy_ok = snapshot.g_buy.map(|g| g >= gbuy_min()).unwrap_or(true);

    let raw_overextended =
        snapshot.ch24 >= 15.0 && snapshot.chop14 < 42.0 && snapshot.atr14_pct >= 1.2;

    // Separate real parabolic continuation (ATTRY +234% pattern; backtest N=40: TP2% 55%, MFE30 +7.28%, Ret60 +5.95%, R=2.26x)
    // from distribution/dump traps (g_buy < 50 or CVD <= 0; backtest N=168: SL 60.1%, Ret60 -0.58%)
    let is_parabolic = raw_overextended
        && !snapshot.is_trap
        && basis_safe
        && ob_ok
        && no_reversal
        && snapshot.supertrend_bull
        && snapshot.cvd_20_pct > 0.0
        && snapshot.g_buy.map(|g| g >= 55.0).unwrap_or(false);

    let is_overextended_trap = raw_overextended && !is_parabolic;
    let is_chop_trap = snapshot.chop14 >= 62.0;
    let has_warn = is_overextended_trap || is_chop_trap;

    // Minimum movement gate: h60.prob = P(60dk kapanış pozitif). h60.up koşullu
    // kazanan ortalaması olduğu için "beklenen hareket" gibi kullanılmamalı
    // (backtest: en yüksek h60.up dilimi en kötü medyan getiriyi üretti).
    // Minimum hareket kapısı: h60.prob aslında bir VOLATİLİTE tahminidir (yön değil).
    // Ampirik: >=62 dilimi tek başına en iyi yön kapısı (P(up) %48.1, ort. +0.69%);
    // <55 dilimlerinde yön bilgisi yok (P(up) %42-44). Eşik bu yüzden 62.
    let active_move = h60.prob >= 62.0;

    let is_a_plus = !has_warn
        && !snapshot.is_trap
        && basis_safe
        && ob_ok
        && adr_fresh
        && adx_active
        && no_reversal
        && g_buy_ok
        // Kalibrasyon (n=72k): 58-80 bandı en iyi EV (+0.10..+0.19%); 84+ baz oranın
        // ALTINDA (P(up) %43.7) → eski 70/84 eşikleri bilgi taşımıyordu.
        && score >= 48
        && h60.prob >= 62.0
        // h60.up "kazanan senaryoların ortalaması"; tek başına eşik olarak kullanılmaz.
        // Beklenen hareket = olasılık x koşullu ortalama (eski 1.5 eşdeğeri ≈ 90).
        && h60.prob * h60.up >= 90.0
        && snapshot.rsi14 >= 62.0
        && snapshot.cvd_20_pct > 0.0
        && snapshot.supertrend_bull
        && snapshot.ichi_cloud_pos != "INSIDE";

    let raw_rocket = !has_warn
        && !snapshot.is_trap
        && basis_safe
        && ob_ok
        && adr_fresh
        && adx_active
        && no_reversal
        && g_buy_ok
        && score >= 55
        && active_move
        && snapshot.atr14_pct >= 1.4
        && snapshot.vpvr_pos == "ABOVE_VA"
        && snapshot.ema_ribbon_bull
        && basis_ok;

    // Plain ROKET (without A+) had -0.41% avg PnL in backtest; keep rocket strictly for A+ ROKET and ERKEN ROKET
    let is_rocket = raw_rocket && is_a_plus;

    let is_early_ignition = raw_rocket
        && snapshot.ch24 < 18.0
        && snapshot.ichi_cloud_pos == "ABOVE"
        && snapshot.minus_di14 < 20.0
        && snapshot.btc_ratio_4h_pct >= 3.0;

    // TEMİZ A++ keeps low-ADX pre-breakout squeeze advantage (87.5% profitable live), so only ob_ok + adr_fresh + no_reversal + g_buy_ok apply
    let is_clean_trend = !has_warn
        && !snapshot.is_trap
        && basis_safe
        && ob_ok
        && adr_fresh
        && no_reversal
        && g_buy_ok
        && score >= 62
        && active_move
        && snapshot.vpvr_pos == "ABOVE_VA"
        && basis_ok
        && (snapshot.ch24 < 12.0 || h60.prob >= 58.0);

    // V3.6 ELİT SKOR: requires active volatility (ATR >= 1.0%) & live 15m momentum (r15 >= 1.0%) + global buyer pressure (g_buy >= 52%)
    let is_elite_score = !has_warn
        && !snapshot.is_trap
        && basis_safe
        && ob_ok
        && adr_fresh
        && adx_active
        && no_reversal
        && g_buy_ok
        && score >= 72
        && active_move
        && snapshot.atr14_pct >= 1.0
        && snapshot.r15 >= 1.0;

    // High-Tight Bull Flag / 2nd Leg Breakout (PORTAL & ACT pattern; backtest N=36: MFE60 +4.52%, MAE60 -1.46%, R=3.10x, Ret60 +1.32%)
    let is_second_wave = !has_warn
        && !snapshot.is_trap
        && basis_safe
        && ob_ok
        && adr_fresh
        && adx_active
        && no_reversal
        && g_buy_ok
        && score >= 62
        && active_move
        && snapshot.r4h >= 4.0
        && snapshot.ema_ribbon_bull
        && snapshot.supertrend_bull
        && snapshot.dist_high20 >= -3.5
        && snapshot.dist_ema >= 0.0
        && snapshot.dist_ema <= 3.0
        && snapshot.ch24 < 18.0
        && snapshot.vpvr_pos == "ABOVE_VA"
        && snapshot.macd_hist_rising;

    let primary_badge_tag = if is_parabolic {
        "PARABOLİK"
    } else if is_second_wave {
        "2.DALGA"
    } else if is_early_ignition {
        "ERKEN"
    } else if is_clean_trend {
        "TEMİZ"
    } else if is_rocket && is_a_plus {
        "A+ ROKET"
    } else if is_elite_score {
        "ELİT"
    } else if is_a_plus {
        "A+"
    } else {
        ""
    };
    let _ = primary_badge_tag;
    let ml_prob = 0.0_f64;
    let ml_90d_prob = 0.0_f64;
    let rank_prob = 0.0_f64;
    let (ml_gate_thr, ml_direct_thr) = (0.55_f64, 0.70_f64);
    let spread_liquid = snapshot.spread_pct.map(|sp| sp <= 0.40).unwrap_or(false);
    // V4.3 Dual-ML Volume Booster (48h backtest: n=78, Win 56.4%, +13.8% net, PF 1.17):
    // Fires when (90d-ML >= 30% AND Meta-Hakem >= 50%) OR (Meta-Hakem >= 60%) on clean liquid pairs
    let is_ml_signal = !has_warn
        && !snapshot.is_trap
        && ob_ok
        && no_reversal
        && active_move
        && spread_liquid
        && snapshot.last_bar_vol_try >= 25_000.0
        && ((ml_90d_prob >= 30.0 && ml_prob >= ml_gate_thr) || ml_prob >= ml_direct_thr);

    Some(ScanRow {
        rank: 0,
        symbol: c.sym,
        dir: dir.to_string(),
        is_a_plus,
        is_rocket,
        is_early_ignition,
        is_clean_trend,
        is_elite_score,
        is_second_wave,
        is_parabolic,
        is_overextended_trap,
        is_chop_trap,
        ml_prob,
        ml_90d_prob,
        rank_prob,
        is_ml_signal,
        ch24: ch24_r,
        h5,
        h15,
        h30,
        h60: h60.clone(),
        // Sıralama: skorun ham değeri değil, kalibre EV'si (n=72k). Ham skor 84+ bilgi
        // taşımıyordu; EV eğrisi U şeklinde olduğu için sıralamayı monotonlaştırır.
        sort_rank: ev60_pct(score) * mult,
        snapshot,
    })
}

/// Aşama-1 ön tarama sonucu: 5m mumlardan hızlı trend kalitesi.
#[derive(Clone, Copy, Debug)]
struct TrendScreen {
    adx: f64,
    rsi: f64,
    above_ema20: bool,
    move_30m: f64,
}

/// Geniş aday havuzu için ucuz trend ön taraması (5m, 48 mum, tek istek).
///
/// Neden gerekli: aday havuzu yalnızca 24s istatistikleriyle seçildiğinde,
/// 24s sıralamasında geride kalan ama **şu anda** güçlü trendde olan coinler
/// (ör. 5m ADX 48 / RSI 80) tam analize hiç girmiyordu. Bu ekran 24s bilgisine
/// bağımlı değildir; trendin bugünkü halini ölçer.
async fn pre_screen_trend(client: &Client, sym: &str) -> Option<TrendScreen> {
    let url = format!("{BINANCE_SPOT}/api/v3/klines?symbol={sym}&interval=5m&limit=48");
    let val = safe_get_json_cached(client, &url, false, 60).await?;
    let kl: Vec<serde_json::Value> = serde_json::from_value(val).ok()?;
    if kl.len() < 24 {
        return None;
    }
    let mut hi: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 2)).collect();
    let mut lo: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 3)).collect();
    let mut cl: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 4)).collect();
    // Son mum oluşmakta olan mumdur; trend ölçümünde kullanılmaz.
    hi.pop();
    lo.pop();
    cl.pop();
    if cl.len() < 20 {
        return None;
    }
    let (_, _, adx, _, _) = compute_atr_and_adx(&hi, &lo, &cl, 14);
    let rsi = *rsi_series(&cl, 14).last().unwrap_or(&50.0);
    let ema20 = *ema_series(&cl, 20).last().unwrap_or(&cl[cl.len() - 1]);
    let close = *cl.last()?;
    let n = cl.len();
    let move_30m = if n >= 7 && cl[n - 7] > 0.0 {
        (close / cl[n - 7] - 1.0) * 100.0
    } else {
        0.0
    };
    Some(TrendScreen {
        adx,
        rsi,
        above_ema20: close >= ema20,
        move_30m,
    })
}

/// Trend kalitesi 0..1: ADX gücü, RSI bandı, EMA20 üzerinde tutunma ve son
/// 30 dk'lık ilerleme. Isınmış/bitmiş trendi (ADX yüksek ama RSI < 52 veya
/// fiyat EMA20 altı) cezalandırır.
fn trend_quality(t: &TrendScreen) -> f64 {
    let norm = |v: f64, lo: f64, hi: f64| -> f64 {
        if hi > lo {
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    0.40 * norm(t.adx, 15.0, 45.0)
        + 0.25 * norm(t.rsi, 52.0, 72.0)
        + 0.20 * if t.above_ema20 { 1.0 } else { 0.0 }
        + 0.15 * norm(t.move_30m, 0.0, 3.0)
}

/// BTCUSDT 5m bağlamı (60 sn önbellekli). Hem tam tarama hem de M1 patlama
/// için talep üzerine tek sembol analizi aynı bağlamı kullanır.
async fn load_btc_context(
    client: &Client,
    ws_tickers: &HashMap<String, WsTicker>,
) -> Arc<BtcContext> {
    let btc_ch24: f64 = ws_tickers.get("BTCUSDT").map(|t| t.ch24).unwrap_or(0.0);
    let mut btc_r1h = 0.0;
    let mut btc_r4h = 0.0;
    let mut btc_lr = Vec::new();
    let btc_url = format!("{BINANCE_SPOT}/api/v3/klines?symbol=BTCUSDT&interval=5m&limit=70");
    if let Some(bv) = safe_get_json_cached(client, &btc_url, false, 60).await {
        if let Ok(kl) = serde_json::from_value::<Vec<serde_json::Value>>(bv) {
            let bcl: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 4)).collect();
            let bn = bcl.len();
            if bn >= 50 && bcl[bn - 1] > 0.0 {
                let b0 = bcl[bn - 1];
                if bcl[bn - 13] > 0.0 {
                    btc_r1h = (b0 - bcl[bn - 13]) / bcl[bn - 13] * 100.0;
                }
                if bcl[bn - 49] > 0.0 {
                    btc_r4h = (b0 - bcl[bn - 49]) / bcl[bn - 49] * 100.0;
                }
                for i in 1..bn {
                    if bcl[i] > 0.0 && bcl[i - 1] > 0.0 {
                        btc_lr.push((bcl[i] / bcl[i - 1]).ln());
                    }
                }
            }
        }
    }
    Arc::new(BtcContext {
        ch24: btc_ch24,
        r1h: btc_r1h,
        r4h: btc_r4h,
        log_rets: btc_lr,
    })
}

/// Talep üzerine tek sembol analizi (M1 patlama ML onayı).
/// Tarama aday havuzu yalnızca 16 slot olduğundan patlayan sembol çoğu zaman
/// taranmamıştır; burada aynı `analyze_candidate` hattı o sembol için çalıştırılır.
pub async fn analyze_symbol_now(
    client: &Client,
    ws_tickers: &HashMap<String, WsTicker>,
    symbol: &str,
) -> Option<ScanRow> {
    // Yasaklı sembol gecikmeli talep analizinde de taranmaz.
    if is_banned_symbol(symbol) {
        return None;
    }
    if spot_ban_remaining_ms() > 0 {
        return None;
    }
    if !symbol.ends_with("TRY") || symbol.len() <= 3 {
        return None;
    }
    let base = &symbol[..symbol.len() - 3];
    if is_excluded_base(base) {
        return None;
    }
    let t = ws_tickers.get(symbol)?;
    let usd = format!("{base}USDT");
    let usd_t = ws_tickers.get(&usd)?;

    let btc_ctx = load_btc_context(client, ws_tickers).await;

    // Piyasa genişliği: likit TRY evreninde 24s yükselenlerin oranı.
    let mut liquid_total = 0usize;
    let mut liquid_up = 0usize;
    for (s, tk) in ws_tickers {
        if !s.ends_with("TRY") || s.len() <= 3 {
            continue;
        }
        let b = &s[..s.len() - 3];
        if is_excluded_base(b) || tk.quote_vol < 5_000_000.0 {
            continue;
        }
        liquid_total += 1;
        if tk.ch24 > 0.0 {
            liquid_up += 1;
        }
    }
    let breadth = if liquid_total > 0 {
        liquid_up as f64 / liquid_total as f64 * 100.0
    } else {
        50.0
    };

    // Tek sembol vadeli funding/mark (varsa); 60 sn önbellekli.
    let mut has_f = false;
    let mut fr = None;
    let mut mp = None;
    let prem_url = format!("{BINANCE_FUT}/fapi/v1/premiumIndex?symbol={usd}");
    if let Some(pv) = safe_get_json_cached(client, &prem_url, true, 60).await {
        if let Ok(p) = serde_json::from_value::<PremiumIndex>(pv) {
            has_f = true;
            fr = p
                .last_funding_rate
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .map(|v| v * 100.0);
            mp = p.mark_price.as_deref().and_then(|s| s.parse::<f64>().ok());
        }
    }

    let candidate = Candidate {
        sym: symbol.to_string(),
        usd,
        has_f,
        ch24: t.ch24,
        h24: t.high24,
        l24: t.low24,
        qv_try: t.quote_vol,
        usd_last_price: usd_t.last_price,
        funding_rate_pct: fr,
        mark_price: mp,
        btc: btc_ctx,
        market_breadth_up_pct: breadth,
    };
    analyze_candidate(client.clone(), candidate).await
}


// --- Gerçek defter OFI (Order Flow Imbalance) — ardışık orderbook anlık görüntülerinden ---
struct BookOfiState {
    bids: Vec<(f64, f64)>,
    asks: Vec<(f64, f64)>,
    history: VecDeque<(i64, f64)>,
    last_ms: i64,
    updates: u64,
}

static OFI_STATE: OnceLock<Mutex<HashMap<String, BookOfiState>>> = OnceLock::new();
static OFI_SYMBOLS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static OFI_LATEST: OnceLock<Mutex<HashMap<String, serde_json::Value>>> = OnceLock::new();

pub(crate) fn note_ofi_symbol(symbol: &str) {
    let sym = symbol.trim().to_uppercase();
    if sym.is_empty() {
        return;
    }
    if let Ok(mut list) = OFI_SYMBOLS.get_or_init(|| Mutex::new(Vec::new())).lock() {
        if let Some(pos) = list.iter().position(|x| x == &sym) {
            list.remove(pos);
        }
        list.push(sym);
        while list.len() > 6 {
            list.remove(0);
        }
    }
}

pub(crate) fn ofi_symbols() -> Vec<String> {
    OFI_SYMBOLS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default()
}

pub(crate) fn compute_live_ofi(
    symbol: &str,
    bids: &[(f64, f64)],
    asks: &[(f64, f64)],
    now_ms: i64,
) -> serde_json::Value {
    let levels = 10usize;
    let mut map = OFI_STATE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let entry = map.get_mut(symbol);
    let (ofi, pressure, span_ms, updates, prev_notional) = match entry {
        Some(st) if !st.bids.is_empty() && !st.asks.is_empty() => {
            let n = levels.min(st.bids.len().max(st.asks.len()));
            let mut ofi_notional = 0.0f64;
            let mut total_notional = 0.0f64;
            for i in 0..n {
                let cur_b = bids.get(i).copied().unwrap_or((0.0, 0.0));
                let prev_b = st.bids.get(i).copied().unwrap_or((0.0, 0.0));
                let cur_a = asks.get(i).copied().unwrap_or((0.0, 0.0));
                let prev_a = st.asks.get(i).copied().unwrap_or((0.0, 0.0));
                let e_bid = if prev_b.0 == 0.0 || cur_b.0 > prev_b.0 {
                    cur_b.0 * cur_b.1
                } else if (cur_b.0 - prev_b.0).abs() < 1e-12 {
                    (cur_b.1 - prev_b.1) * cur_b.0
                } else {
                    -prev_b.0 * prev_b.1
                };
                let e_ask = if prev_a.0 == 0.0 || cur_a.0 < prev_a.0 {
                    cur_a.0 * cur_a.1
                } else if (cur_a.0 - prev_a.0).abs() < 1e-12 {
                    (cur_a.1 - prev_a.1) * cur_a.0
                } else {
                    -prev_a.0 * prev_a.1
                };
                ofi_notional += e_bid - e_ask;
                total_notional += cur_b.0 * cur_b.1 + prev_b.0 * prev_b.1 + cur_a.0 * cur_a.1 + prev_a.0 * prev_a.1;
            }
            let base_notional = (total_notional / (n.max(1) as f64 * 4.0)).max(1.0);
            let pressure = (ofi_notional / base_notional) * 100.0;
            let span = (now_ms - st.last_ms).max(0);
            st.history.push_back((now_ms, ofi_notional));
            while st.history.len() > 180 {
                st.history.pop_front();
            }
            let cutoff = now_ms - 120_000;
            while st.history.front().map(|(t, _)| *t < cutoff).unwrap_or(false) {
                st.history.pop_front();
            }
            st.updates += 1;
            (ofi_notional, pressure, span, st.updates, base_notional)
        }
        _ => (0.0, 0.0, 0, 0, 1.0),
    };
    if let Some(st) = map.get_mut(symbol) {
        st.bids = bids.iter().take(20).copied().collect();
        st.asks = asks.iter().take(20).copied().collect();
        st.last_ms = now_ms;
    } else {
        let mut history = VecDeque::new();
        history.push_back((now_ms, 0.0));
        map.insert(
            symbol.to_string(),
            BookOfiState {
                bids: bids.iter().take(20).copied().collect(),
                asks: asks.iter().take(20).copied().collect(),
                history,
                last_ms: now_ms,
                updates: 0,
            },
        );
    }
    let (z, cum60, n_hist, avg_abs) = {
        let st = map.get(symbol);
        if let Some(st) = st {
            let vals: Vec<f64> = st.history.iter().map(|(_, v)| *v).collect();
            let n = vals.len();
            let mean = if n > 0 { vals.iter().sum::<f64>() / n as f64 } else { 0.0 };
            let var = if n > 1 {
                vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / (n - 1) as f64
            } else {
                0.0
            };
            let sd = var.sqrt();
            let z = if sd > 0.0 && n >= 4 { (ofi - mean) / sd } else { 0.0 };
            let cum = st
                .history
                .iter()
                .filter(|(t, _)| now_ms - *t <= 60_000)
                .map(|(_, v)| *v)
                .sum::<f64>();
            let avg = if n > 0 {
                vals.iter().map(|v| v.abs()).sum::<f64>() / n as f64
            } else {
                0.0
            };
            (z, cum, n, avg)
        } else {
            (0.0, 0.0, 0, 0.0)
        }
    };
    let ready = updates > 0 && spans_ok(span_ms);
    let bid10: f64 = bids.iter().take(10).map(|(p, q)| p * q).sum();
    let ask10: f64 = asks.iter().take(10).map(|(p, q)| p * q).sum();
    let imbalance_pct = if bid10 + ask10 > 0.0 {
        (bid10 - ask10) / (bid10 + ask10) * 100.0
    } else {
        0.0
    };
    let out = serde_json::json!({
        "available": updates > 0,
        "source": "live_depth_poll_15_20_levels",
        "method": "Cont-Kukanov-Stoikov notional OFI (bid/ask price+size changes, top 10 levels)",
        "ofi_notional_try": ofi,
        "ofi_pressure_pct": pressure,
        "book_imbalance_pct": imbalance_pct,
        "ofi_z": z,
        "cum_60s_notional": cum60,
        "avg_abs_ofi": avg_abs,
        "updates": updates,
        "history_points": n_hist,
        "span_ms": span_ms,
        "ready": ready,
        "note": "Ardışık orderbook anlık görüntüleri arasındaki gerçek defter OFI'si (polling); bid notional artışı +, ask notional artışı -."
    });
    if let Ok(mut latest) = OFI_LATEST.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        latest.insert(symbol.to_string(), out.clone());
    }
    out
}

pub(crate) fn live_ofi_snapshot(symbol: &str) -> Option<serde_json::Value> {
    OFI_LATEST
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()
        .and_then(|m| m.get(symbol).cloned())
}

fn spans_ok(span_ms: i64) -> bool {
    span_ms > 0 && span_ms <= 60_000
}

pub(crate) async fn poll_live_ofi(client: &Client, symbol: &str) {
    note_ofi_symbol(symbol);
    let url = format!("{BINANCE_SPOT}/api/v3/depth?symbol={symbol}&limit=20");
    let Some(v) = safe_get_json_cached(client, &url, false, 2).await else {
        return;
    };
    let bids = parse_book_side(v.get("bids"));
    let asks = parse_book_side(v.get("asks"));
    if bids.is_empty() || asks.is_empty() {
        return;
    }
    let now_ms = chrono::Local::now().timestamp_millis();
    let _ = compute_live_ofi(symbol, &bids, &asks, now_ms);
}

fn parse_book_side(v: Option<&serde_json::Value>) -> Vec<(f64, f64)> {
    v.and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|l| {
                    let p = l.get(0)?.as_str()?.parse::<f64>().ok()?;
                    let q = l.get(1)?.as_str()?.parse::<f64>().ok()?;
                    if p > 0.0 && q > 0.0 { Some((p, q)) } else { None }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn book_side_json(levels: &[(f64, f64)]) -> serde_json::Value {
    serde_json::Value::Array(
        levels.iter().take(5).map(|(p, q)| {
            serde_json::json!({"price": p, "qty": q, "notional_usdt": p * q})
        }).collect(),
    )
}

fn orderbook_stats(depth: &serde_json::Value, side_name: &str) -> serde_json::Value {
    let bids = parse_book_side(depth.get("bids"));
    let asks = parse_book_side(depth.get("asks"));
    let bid_notional: f64 = bids.iter().map(|(p, q)| p * q).sum();
    let ask_notional: f64 = asks.iter().map(|(p, q)| p * q).sum();
    let total = bid_notional + ask_notional;
    let imbalance = if total > 0.0 { (bid_notional - ask_notional) / total * 100.0 } else { 0.0 };
    let best_bid = bids.first().map(|x| x.0).unwrap_or(0.0);
    let best_ask = asks.first().map(|x| x.0).unwrap_or(0.0);
    let mid = if best_bid > 0.0 && best_ask > 0.0 { (best_bid + best_ask) / 2.0 } else { 0.0 };
    let spread_pct = if mid > 0.0 { (best_ask - best_bid) / mid * 100.0 } else { 0.0 };
    let slip = |levels: &[(f64, f64)]| -> f64 {
        if mid <= 0.0 || levels.is_empty() { return 0.0; }
        let mut left = 1000.0f64;
        let mut qty = 0.0f64;
        let mut cost = 0.0f64;
        for (p, q) in levels {
            let notional = p * q;
            let take = notional.min(left);
            if take <= 0.0 { break; }
            cost += take;
            qty += take / p;
            left -= take;
            if left <= 0.0 { break; }
        }
        if qty <= 0.0 || left > 1.0 { return 0.0; }
        (cost / qty / mid - 1.0) * 100.0
    };
    serde_json::json!({
        "market": side_name,
        "best_bid": best_bid,
        "best_ask": best_ask,
        "mid": mid,
        "spread_pct": spread_pct,
        "bid_notional": bid_notional,
        "ask_notional": ask_notional,
        "imbalance_pct": imbalance,
        "slippage_buy_1000_pct": slip(&asks),
        "slippage_sell_1000_pct": slip(&bids),
        "top_bids": book_side_json(&bids),
        "top_asks": book_side_json(&asks)
    })
}

/// Scanner AI için tek sembolün tam `TechSnapshot` + vade olasılıklarını (h5..h60)
/// JSON olarak üretir. REST ticker listesinden geçici WsTicker haritası kurar.
fn compute_ext2_json(k5: &[serde_json::Value]) -> serde_json::Value {
    use std::io::Write;
    let script = "D:/PROJECTS/binance-tr-app/scripts/indicators_ext2_bridge.py";
    if !std::path::Path::new(script).is_file() {
        return serde_json::json!({"available": false, "error": "bridge script yok"});
    }
    let mut cmd = std::process::Command::new("python");
    cmd.arg("-u")
        .arg(script)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(mut child) = cmd.spawn() else {
        return serde_json::json!({"available": false, "error": "python baslatilamadi"});
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(serde_json::to_string(k5).unwrap_or_default().as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout);
            s.trim()
                .lines()
                .last()
                .and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .unwrap_or_else(|| serde_json::json!({"available": false, "error": "ext2 bos cikti"}))
        }
        Ok(out) => serde_json::json!({
            "available": false,
            "error": format!("ext2 python exit {:?}: {}", out.status.code(), String::from_utf8_lossy(&out.stderr).chars().take(200).collect::<String>())
        }),
        Err(e) => serde_json::json!({"available": false, "error": format!("ext2 bekleme: {e}")}),
    }
}

pub async fn rich_snapshot_json(_symbol: &str) -> Option<String> {
    None
}

pub fn rotation_pick(
    pool: &[String],
    last_analyzed: &HashMap<String, i64>,
    count: usize,
) -> Vec<String> {
    let mut v: Vec<&String> = pool.iter().collect();
    v.sort_by(|a, b| {
        let la = last_analyzed.get(*a).copied().unwrap_or(0);
        let lb = last_analyzed.get(*b).copied().unwrap_or(0);
        la.cmp(&lb).then_with(|| a.cmp(b))
    });
    v.into_iter().take(count).cloned().collect()
}

pub async fn run_scan(
    client: &Client,
    ws_tickers: &HashMap<String, WsTicker>,
    mom: &HashMap<String, (f64, f64)>,
) -> Result<ScanOutput, String> {
    if ws_tickers.is_empty() {
        return Err(
            "WebSocket piyasa verisi bekleniyor (birkaç saniye içinde otomatik taranacak)..."
                .to_string(),
        );
    }

    let rem_ms = spot_ban_remaining_ms();
    if rem_ms > 0 {
        let rem_s = (rem_ms + 999) / 1000;
        return Err(format!(
            "Binance Spot hız limiti aktif — ban uzamaması için {}dk {:02}sn bekleniyor.",
            rem_s / 60,
            rem_s % 60
        ));
    }

    // 1 single BTCUSDT 5m kline fetch (60s cache) for Ratio (ALT/BTC) & Pearson Correlation / Beta
    let btc_ctx = load_btc_context(client, ws_tickers).await;

    // 1 single bulk call on Futures domain (60s cache) — gracefully skipped if Futures is rate-limited
    let mut fut_prem: HashMap<String, (Option<f64>, Option<f64>)> = HashMap::new();
    let prem_url = format!("{BINANCE_FUT}/fapi/v1/premiumIndex");
    if let Some(pv) = safe_get_json_cached(client, &prem_url, true, 60).await {
        if let Ok(list) = serde_json::from_value::<Vec<PremiumIndex>>(pv) {
            for p in list {
                let fr = p
                    .last_funding_rate
                    .as_deref()
                    .and_then(|s| s.parse::<f64>().ok())
                    .map(|v| v * 100.0);
                let mp = p.mark_price.as_deref().and_then(|s| s.parse::<f64>().ok());
                fut_prem.insert(p.symbol, (fr, mp));
            }
        }
    }

    let mut liquid_total = 0usize;
    let mut liquid_up = 0usize;
    let mut candidates: Vec<Candidate> = Vec::new();

    // Binance TR evreni (10 dk süreç içi önbellek, ban katmanı korunur).
    // Neden: Binance Global TRY listesinde olup TR'de işlem görmeyen pariteler için
    // sinyal üretmek yanlış güven veriyordu (emir gönderilemiyor). TR listesi alınamazsa
    // filtre uygulanmaz — tarama hiçbir koşulda TR yüzünden durmaz.
    let tr_global_set: Option<HashSet<String>> =
        crate::binance_tr::get_tr_try_global_set(client).await;

    for (sym, t) in ws_tickers {
        if !sym.ends_with("TRY") || sym.len() <= 3 {
            continue;
        }
        let b = &sym[..sym.len() - 3];
        if is_excluded_base(b) || is_banned_symbol(sym) {
            continue;
        }
        if t.quote_vol < 5_000_000.0 {
            continue;
        }
        let usd = format!("{b}USDT");
        if let Some(ref tr_set) = tr_global_set {
            if !tr_set.contains(&usd) {
                continue;
            }
        }

        liquid_total += 1;
        if t.ch24 > 0.0 {
            liquid_up += 1;
        }

        let Some(usd_t) = ws_tickers.get(&usd) else {
            continue;
        };

        let (fr, mp) = fut_prem.get(&usd).copied().unwrap_or((None, None));
        candidates.push(Candidate {
            sym: sym.clone(),
            has_f: fut_prem.contains_key(&usd),
            usd,
            ch24: t.ch24,
            h24: t.high24,
            l24: t.low24,
            qv_try: t.quote_vol,
            usd_last_price: usd_t.last_price,
            funding_rate_pct: fr,
            mark_price: mp,
            btc: btc_ctx.clone(),
            market_breadth_up_pct: 0.0,
        });
    }

    let breadth = if liquid_total > 0 {
        liquid_up as f64 / liquid_total as f64 * 100.0
    } else {
        50.0
    };
    for c in &mut candidates {
        c.market_breadth_up_pct = breadth;
    }

    // Aday seçimi: eskiden yalnız 24s değişime (ch24) göre ilk 16 seçiliyordu → tarama
    // ve ML eğitimi en çok şişen coinlere yanlıydı, sığ tahtalar da listeye giriyordu.
    // Artık likidite + oynaklık (24s aralık) + sınırlı momentum bileşimi, her biri
    // 0-1 normalize edilerek kullanılır.
    let norm01 = |v: f64, lo: f64, hi: f64| -> f64 {
        if hi > lo {
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    let ln_q = |v: f64| v.max(1.0).ln();
    let rng_pct = |c: &Candidate| -> f64 {
        if c.l24 > 0.0 && c.h24 > c.l24 {
            ((c.h24 - c.l24) / c.l24 * 100.0).min(60.0)
        } else {
            0.0
        }
    };
    let (mut q_lo, mut q_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut r_lo, mut r_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut c_lo, mut c_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for c in &candidates {
        let q = ln_q(c.qv_try);
        let r = rng_pct(c);
        q_lo = q_lo.min(q);
        q_hi = q_hi.max(q);
        r_lo = r_lo.min(r);
        r_hi = r_hi.max(r);
        c_lo = c_lo.min(c.ch24);
        c_hi = c_hi.max(c.ch24);
    }
    let base_score = |c: &Candidate| -> f64 {
        let q = norm01(ln_q(c.qv_try), q_lo, q_hi);
        let r = norm01(rng_pct(c), r_lo, r_hi);
        let m = norm01(c.ch24.clamp(0.0, 15.0), 0.0, 15.0);
        0.50 * q + 0.25 * r + 0.25 * m
    };
    // "Sıcak" puan: son 5 dk ve 15 dk yükselişi. Ani hareket eden ama 24s
    // istatistiği henüz parlamamış coinlerin (ör. yeni pump başlayan) aday
    // havuzuna girmesini sağlar.
    let hot_score = |c: &Candidate| -> f64 {
        let (m5, m15) = mom.get(&c.sym).copied().unwrap_or((0.0, 0.0));
        (0.4 * m5 + 0.6 * m15).clamp(-20.0, 20.0)
    };
    let mut scored: Vec<(f64, Candidate)> = candidates
        .into_iter()
        .map(|c| (base_score(&c), c))
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    // Aşama 1: geniş havuzun ucuz trend ön taraması (5m, tek istek/sembol).
    // Neden: 24s istatistikleri "geç" bir sinyaldir; bugün güçlü trendde olan
    // bir coin 24s sıralamasında 60. sırada kalıp tam analize hiç girmiyordu.
    // İstek bütçesi sabit kalsın diye yalnızca 24s değişimi en olumlu 96 parite
    // taranır (düşen coinler zaten aday havuzunda öncelikli değil).
    const SCREEN_SLOTS: usize = 96;
    let mut by_ch24: Vec<&Candidate> = scored.iter().map(|(_, c)| c).collect();
    by_ch24.sort_by(|a, b| {
        b.ch24
            .partial_cmp(&a.ch24)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let screen_syms: Vec<String> = by_ch24
        .iter()
        .take(SCREEN_SLOTS)
        .map(|c| c.sym.clone())
        .collect();
    let lim_s = scan_acl()
        .lock()
        .map(|a| a.current_limit().clamp(1, 4))
        .unwrap_or(4);
    let sem_s = Arc::new(Semaphore::new(lim_s));
    let mut screen_handles = Vec::with_capacity(screen_syms.len());
    for sym in screen_syms {
        let cl = client.clone();
        let sem_c = sem_s.clone();
        screen_handles.push(tokio::spawn(async move {
            let _permit = sem_c.acquire_owned().await.ok()?;
            pre_screen_trend(&cl, &sym).await.map(|t| (sym, t))
        }));
    }
    let mut screens: HashMap<String, TrendScreen> = HashMap::new();
    for h in screen_handles {
        if let Ok(Some((sym, t))) = h.await {
            screens.insert(sym, t);
        }
    }
    // Trend kalitesi 0..1: ADX gücü, RSI bandı, EMA20 üzerinde tutunma ve
    // son 30 dk'lık ilerleme (bkz. `trend_quality`).
    // Fırsat puanı: trend ön taraması (ağırlıklı) + WebSocket kısa vadeli ivmesi.
    // WS momentumu ücretsizdir ve trend henüz 5m mumlara yansımadan yeni
    // başlayan pump'ları yakalar.
    let opp_score = |c: &Candidate| -> f64 {
        let hot = norm01(hot_score(c), 0.0, 5.0);
        match screens.get(&c.sym) {
            Some(t) => 0.70 * trend_quality(t) + 0.30 * hot,
            None => 0.30 * hot,
        }
    };

    // Match the desktop selection budget. Rotation broadens the rolling scan universe.
    static LAST_ANALYZED: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    let mut picked: Vec<Candidate> = scored.drain(..8.min(scored.len())).map(|(_, c)| c).collect();
    scored.sort_by(|a, b| opp_score(&b.1).total_cmp(&opp_score(&a.1)));
    picked.extend(scored.drain(..6.min(scored.len())).map(|(_, c)| c));
    {
        let now = chrono::Utc::now().timestamp();
        let mut last = LAST_ANALYZED.get_or_init(Default::default).lock()
            .unwrap_or_else(|e| e.into_inner());
        let pool: Vec<_> = scored.iter().map(|(_, c)| c.sym.clone()).collect();
        let rotation = rotation_pick(&pool, &last, 2);
        picked.extend(scored.into_iter().filter(|(_, c)| rotation.contains(&c.sym)).map(|(_, c)| c));
        for c in &picked { last.insert(c.sym.clone(), now); }
    }
    let candidates = picked;

    let lim = scan_acl()
        .lock()
        .map(|a| a.current_limit().clamp(1, 3))
        .unwrap_or(2);
    let sem = Arc::new(Semaphore::new(lim));
    let mut handles = Vec::with_capacity(candidates.len());
    for c in candidates {
        let cl = client.clone();
        let sem_c = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem_c.acquire_owned().await.ok()?;
            analyze_candidate(cl, c).await
        }));
    }

    let mut all_rows = Vec::new();
    for h in handles {
        if let Ok(Some(row)) = h.await {
            all_rows.push(row);
        }
    }

    if all_rows.is_empty() {
        let rem_ms = spot_ban_remaining_ms();
        if rem_ms > 0 {
            let rem_s = (rem_ms + 999) / 1000;
            return Err(format!(
                "Binance Spot hız limiti (418/429) — ban uzamaması için {}dk {:02}sn bekleniyor.",
                rem_s / 60,
                rem_s % 60
            ));
        }
    }

    let all_snapshots: Vec<TechSnapshot> = all_rows.iter().map(|r| r.snapshot.clone()).collect();

    let mut ui_rows: Vec<ScanRow> = all_rows
        .into_iter()
        .filter(|r| r.dir.starts_with("YÜKSELİR"))
        .collect();

    ui_rows.sort_by(|a, b| {
        b.sort_rank
            .partial_cmp(&a.sort_rank)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (idx, r) in ui_rows.iter_mut().enumerate() {
        r.rank = idx + 1;
    }

    Ok(ScanOutput {
        ui_rows,
        all_snapshots,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitLevel {
    Hold,
    TakeProfit,
    UrgentExit,
}

#[derive(Debug, Clone)]
pub struct PositionExitSignal {
    pub symbol: String,
    pub level: ExitLevel,
    pub label: String,
    pub reasons: Vec<String>,
    pub updated_at: String,
}

/// Çıkış kararı: model varsa karar modelindir (risk ≥ eşik → ACİL).
/// Model yoksa eski kural tabanlı mantık uygulanır.
fn exit_decision(
    ml: Option<(f64, f64)>,
    hits_5m: usize,
    hits_1m: usize,
) -> (ExitLevel, &'static str) {
    match ml {
        Some((risk, thr)) if risk >= thr => (ExitLevel::UrgentExit, "⛔ ML ÇIKIŞ"),
        Some(_) => {
            if hits_5m >= 1 || hits_1m >= 1 {
                (ExitLevel::TakeProfit, "▲ KÂR AL")
            } else {
                (ExitLevel::Hold, "● TUT")
            }
        }
        None => {
            if hits_5m >= 2 || (hits_5m >= 1 && hits_1m >= 1) {
                (ExitLevel::UrgentExit, "⛔ ACİL ÇIK")
            } else if hits_5m >= 1 || hits_1m >= 1 {
                (ExitLevel::TakeProfit, "▲ KÂR AL")
            } else {
                (ExitLevel::Hold, "● TUT")
            }
        }
    }
}

/// Hybrid 5m (backtest-verified 71-79.5% accuracy rules) + 1m (fast scalp reflex) exit analyzer
/// for open Binance TR positions (>= 50 TRY).
pub async fn analyze_position_exit(
    client: &Client,
    ws_tickers: &HashMap<String, WsTicker>,
    symbol: &str,
    pnl_pct: Option<f64>,
    existing_5m: Option<TechSnapshot>,
) -> Option<PositionExitSignal> {
    // 1. Obtain 5m TechSnapshot (zero extra API weight if already in latest scan)
    let snap5 = if let Some(s) = existing_5m {
        Some(s)
    } else if symbol.ends_with("TRY") && symbol.len() > 3 {
        let base = &symbol[..symbol.len() - 3];
        let usd = format!("{base}USDT");
        let t = ws_tickers.get(symbol)?;
        let usd_last = ws_tickers.get(&usd).map(|u| u.last_price).unwrap_or(0.0);

        // Fetch single-symbol futures premiumIndex (60s cache, skipped if Futures is banned)
        let (mut fr, mut mp, mut has_f) = (None, None, false);
        let fp_url = format!("{BINANCE_FUT}/fapi/v1/premiumIndex?symbol={usd}");
        if let Some(pv) = safe_get_json_cached(client, &fp_url, true, 60).await {
            if let Ok(p) = serde_json::from_value::<PremiumIndex>(pv) {
                has_f = true;
                fr = p
                    .last_funding_rate
                    .as_deref()
                    .and_then(|s| s.parse::<f64>().ok())
                    .map(|v| v * 100.0);
                mp = p.mark_price.as_deref().and_then(|s| s.parse::<f64>().ok());
            }
        }

        let btc_ch24 = ws_tickers.get("BTCUSDT").map(|b| b.ch24).unwrap_or(0.0);
        let btc_ctx = Arc::new(BtcContext {
            ch24: btc_ch24,
            r1h: 0.0,
            r4h: 0.0,
            log_rets: Vec::new(),
        });

        let cand = Candidate {
            sym: symbol.to_string(),
            has_f,
            usd,
            ch24: t.ch24,
            h24: t.high24,
            l24: t.low24,
            qv_try: t.quote_vol,
            usd_last_price: usd_last,
            funding_rate_pct: fr,
            mark_price: mp,
            btc: btc_ctx,
            market_breadth_up_pct: 50.0,
        };
        analyze_candidate(client.clone(), cand)
            .await
            .map(|r| r.snapshot)
    } else {
        None
    };

    // 2. Fetch 1m klines (25 bars = 2 weight) for fast scalp peak/reversal reflex
    let mut m1_upper_wick_pct = 0.0_f64;
    let mut m1_vol_ratio = 1.0_f64;
    let mut m1_taker_buy_pct = 50.0_f64;
    let mut m1_below_ema9 = false;
    let mut m1_red_streak = 0usize;
    let mut m1_drop_from_15m_high = 0.0_f64;
    let mut has_1m = false;

    let m1_url = format!("{BINANCE_SPOT}/api/v3/klines?symbol={symbol}&interval=1m&limit=25");
    if let Some(mv) = safe_get_json_cached(client, &m1_url, false, 15).await {
        if let Ok(kl) = serde_json::from_value::<Vec<serde_json::Value>>(mv) {
            let n = kl.len();
            if n >= 16 {
                has_1m = true;
                let op: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 1)).collect();
                let hi: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 2)).collect();
                let lo: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 3)).collect();
                let cl: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 4)).collect();
                let qv: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 7)).collect();
                let tbq: Vec<f64> = kl.iter().map(|x| parse_kline_f64(x, 10)).collect();

                let last = n - 1;
                let prev = n - 2;
                // Evaluate both current live bar and last closed bar for upper wick / selling burst
                for idx in [prev, last] {
                    let rng = (hi[idx] - lo[idx]).max(1e-12);
                    let top_body = op[idx].max(cl[idx]);
                    let uw = ((hi[idx] - top_body).max(0.0) / rng) * 100.0;
                    let tb = if qv[idx] > 0.0 {
                        (tbq[idx] / qv[idx]) * 100.0
                    } else {
                        50.0
                    };
                    let avg_v: f64 = qv[..prev].iter().rev().take(20).sum::<f64>()
                        / 20.0_f64.min(prev as f64).max(1.0);
                    let vr = if avg_v > 0.0 { qv[idx] / avg_v } else { 1.0 };
                    if uw > m1_upper_wick_pct {
                        m1_upper_wick_pct = uw;
                        m1_vol_ratio = vr;
                        m1_taker_buy_pct = tb;
                    }
                }

                let ema9 = ema_series(&cl, 9);
                let last_c = cl[last];
                let last_ema9 = ema9[last];
                m1_below_ema9 = last_ema9 > 0.0 && last_c < last_ema9;

                // Consecutive red 1m bars (looking back from last closed or live)
                let mut streak = 0usize;
                for i in (0..n).rev() {
                    if cl[i] < op[i] {
                        streak += 1;
                    } else {
                        break;
                    }
                }
                m1_red_streak = streak;

                // Drop from 15m high
                let high15 = hi[n.saturating_sub(15)..n]
                    .iter()
                    .copied()
                    .fold(0.0_f64, f64::max);
                if high15 > 0.0 && last_c > 0.0 {
                    m1_drop_from_15m_high = (last_c / high15 - 1.0) * 100.0;
                }
            }
        }
    }

    if snap5.is_none() && !has_1m {
        return None;
    }

    let mut hits_5m = 0usize;
    let mut hits_1m = 0usize;
    let mut reasons: Vec<String> = Vec::new();

    // --- 5m Backtest-Verified Rules ---
    if let Some(ref s) = snap5 {
        let fund = s.funding_rate_pct.unwrap_or(0.0);
        let basis = s.spot_fut_basis_pct.unwrap_or(0.0);

        if !s.hma16_rising && s.upper_wick_pct >= 40.0 && s.ch24 >= 15.0 {
            hits_5m += 1;
            reasons.push(format!(
                "5dk Tepe Fitili (%{:.0}) + HMA↓ (24s +{:.1}%)",
                s.upper_wick_pct, s.ch24
            ));
        }
        if s.upper_wick_pct >= 40.0 && s.ch24 >= 15.0 && s.score < 58 {
            hits_5m += 1;
            reasons.push(format!(
                "5dk Tepe Fitili (%{:.0}) + Skor zayıf ({}/100)",
                s.upper_wick_pct, s.score
            ));
        }
        if s.rsi14 >= 68.0 && fund < -0.03 && basis < -0.20 {
            hits_5m += 1;
            reasons.push(format!(
                "5dk Vadeli Dağıtım: RSI {:.1}, Fon %{:.3}, Basis %{:.2}",
                s.rsi14, fund, basis
            ));
        }
        if !s.macd_hist_rising && s.upper_wick_pct >= 40.0 && s.score < 58 {
            hits_5m += 1;
            reasons.push(format!(
                "5dk MACD↓ + Üst Fitil (%{:.0}) + Skor {}/100",
                s.upper_wick_pct, s.score
            ));
        }
        if s.mom_accel < -1.0 && s.ch24 >= 15.0 && s.dist_vwap_pct < 0.0 {
            hits_5m += 1;
            reasons.push(format!(
                "5dk VWAP altı ({:+.2}%) + İvme kaybı ({:+.2})",
                s.dist_vwap_pct, s.mom_accel
            ));
        }
    }

    // --- 1m Fast Scalp Reflex Rules ---
    if has_1m {
        let in_profit = pnl_pct.map(|p| p >= 1.0).unwrap_or(false);
        let high_rsi = snap5.as_ref().map(|s| s.rsi14 >= 65.0).unwrap_or(false);

        if m1_upper_wick_pct >= 50.0
            && m1_vol_ratio >= 2.2
            && m1_taker_buy_pct < 38.0
            && (in_profit || high_rsi)
        {
            hits_1m += 1;
            reasons.push(format!(
                "1dk Tepe Fitili (%{:.0}) + Hacim {:.1}x + Alıcı %{:.0}",
                m1_upper_wick_pct, m1_vol_ratio, m1_taker_buy_pct
            ));
        }
        if m1_red_streak >= 3 && m1_below_ema9 && m1_drop_from_15m_high <= -1.2 {
            hits_1m += 1;
            reasons.push(format!(
                "1dk {} kırmızı mum + EMA9 altı (15dk zirveden {:+.2}%)",
                m1_red_streak, m1_drop_from_15m_high
            ));
        } else if in_profit && m1_below_ema9 && m1_drop_from_15m_high <= -1.0 {
            hits_1m += 1;
            reasons.push(format!(
                "1dk Kâr Koruma: 15dk zirveden {:+.2}% dönüş + EMA9 altı",
                m1_drop_from_15m_high
            ));
        }
    }

    // --- ML Çıkış Kararı (model eğitildiyse) ---
    // Model artık yalnızca "ek kanıt" değil, kararın kendisidir:
    // 60 dk içinde -%1,5 (MAE) olasılığı eşiği geçerse pozisyon için
    // doğrudan ACİL ÇIK sinyali üretilir. Kural isabetleri gerekçe/bağlam
    // olarak kalır. Model yoksa eski kural tabanlı karar korunur.
    let mut ml_risk: Option<f64> = None;
    let mut ml_thr: Option<f64> = None;
    let _ = &snap5;
    if let (Some(risk), Some(thr)) = (ml_risk, ml_thr) {
        if risk >= thr {
            reasons.insert(
                0,
                format!(
                    "ML çıkış kararı: risk %{risk:.0} ≥ eşik %{thr:.0} — 60 dk içinde -%1,5 düşüş olasılığı yüksek"
                ),
            );
        } else if risk >= thr - 12.0 {
            reasons.push(format!(
                "ML çıkış riski %{risk:.0} — eşik %{thr:.0}, izlemede"
            ));
        } else {
            reasons.push(format!("ML çıkış riski %{risk:.0} — eşik %{thr:.0}, düşük"));
        }
    }

    let (level, label) = match exit_decision(ml_risk.zip(ml_thr), hits_5m, hits_1m) {
        (ExitLevel::Hold, _) => {
            // Add concise healthy summary to tooltip
            if let Some(ref s) = snap5 {
                reasons.push(format!(
                    "5dk: RSI {:.1} • HMA {} • VWAP {:+.2}% • Skor {}",
                    s.rsi14,
                    if s.hma16_rising { "↑" } else { "↓" },
                    s.dist_vwap_pct,
                    s.score
                ));
            }
            if has_1m {
                reasons.push(format!(
                    "1dk: EMA9 {} • 15dk zirveden {:+.2}%",
                    if m1_below_ema9 { "altı" } else { "üstü" },
                    m1_drop_from_15m_high
                ));
            }
            (ExitLevel::Hold, "● TUT".to_string())
        }
        (lvl, label) => (lvl, label.to_string()),
    };

    Some(PositionExitSignal {
        symbol: symbol.to_string(),
        level,
        label,
        reasons,
        updated_at: chrono::Local::now().format("%H:%M:%S").to_string(),
    })
}

#[derive(Debug, Clone)]
pub struct ChartCandle {
    pub open_time_ms: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub quote_vol: f64,
}

/// Fetches up to 160 OHLCV candles for the native in-app candlestick chart (5s TTL cache + 418/429 guard).
pub async fn fetch_chart_candles(
    client: &Client,
    raw_symbol: &str,
    interval: &str,
) -> Result<Vec<ChartCandle>, String> {
    let spot_sym = raw_symbol.replace('_', "").to_uppercase();
    let rem_ms = spot_ban_remaining_ms();
    if rem_ms > 0 {
        let rem_s = (rem_ms + 999) / 1000;
        return Err(format!(
            "Binance Spot hız limiti aktif — {}dk {:02}sn bekleniyor.",
            rem_s / 60,
            rem_s % 60
        ));
    }

    let url =
        format!("{BINANCE_SPOT}/api/v3/klines?symbol={spot_sym}&interval={interval}&limit=160");
    let val = safe_get_json_cached(client, &url, false, 5)
        .await
        .ok_or_else(|| format!("{spot_sym} ({interval}) mum verisi alınamadı."))?;
    let arr: Vec<serde_json::Value> =
        serde_json::from_value(val).map_err(|_| "Mum JSON verisi okunamadı.".to_string())?;

    let mut out = Vec::with_capacity(arr.len());
    for row in &arr {
        let open_time_ms = parse_kline_i64(row, 0);
        let open = parse_kline_f64(row, 1);
        let high = parse_kline_f64(row, 2);
        let low = parse_kline_f64(row, 3);
        let close = parse_kline_f64(row, 4);
        let quote_vol = parse_kline_f64(row, 7);
        if close > 0.0 && open > 0.0 {
            out.push(ChartCandle {
                open_time_ms,
                open,
                high,
                low,
                close,
                quote_vol,
            });
        }
    }
    if out.is_empty() {
        return Err(format!("{spot_sym} için mum verisi bulunamadı."));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Birim testleri: yalnızca crate içi saf/deterministik fonksiyonlar.
// Ağ, dosya sistemi ve gerçek Monte Carlo rastgeleliği dışarıda tutulur;
// `horizon_multi` sadece aralık/invariant ve sıfır-volatilite ile sınanır.
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    /// Düz (sabit) high/low/close serisi üretir.
    fn flat_ohlc(n: usize, px: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        (vec![px; n], vec![px; n], vec![px; n])
    }

    /// Saat sınırına hizalı 5 dakikalık OHLC serisi üretir.
    fn build_mtf(n: usize, offset_ms: i64) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<i64>) {
        let base = 3_600_000i64 * 1000 + offset_ms;
        let mut hi = Vec::with_capacity(n);
        let mut lo = Vec::with_capacity(n);
        let mut cl = Vec::with_capacity(n);
        let mut ot = Vec::with_capacity(n);
        for i in 0..n {
            ot.push(base + i as i64 * 300_000);
            let c = 100.0 + i as f64 * 0.05;
            cl.push(c);
            hi.push(c + 0.1);
            lo.push(c - 0.1);
        }
        (hi, lo, cl, ot)
    }

    // ---------------- ev60_pct ----------------

    /// ev60_pct tablodaki düğüm noktalarını ±1e-9 içinde döndürmeli.
    #[test]
    fn ev60_pct_matches_table_knots() {
        const PTS: &[(i32, f64)] = &[
            (0, -0.015),
            (15, 0.021),
            (25, -0.111),
            (35, -0.195),
            (45, -0.076),
            (55, 0.098),
            (65, 0.187),
            (75, 0.168),
            (85, 0.105),
            (100, 0.010),
        ];
        for &(score, want) in PTS {
            let got = ev60_pct(score);
            assert!(
                approx(got, want, 1e-9),
                "score {score}: got {got}, want {want}"
            );
        }
    }

    /// 0-100 dışındaki skorlar uç düğümlere clamp edilmeli.
    #[test]
    fn ev60_pct_clamps_out_of_range_scores() {
        assert!(approx(ev60_pct(-100), -0.015, 1e-9));
        assert!(approx(ev60_pct(1000), 0.010, 1e-9));
    }

    /// Ara skorlar iki düğüm arasında parçalı-doğrusal olmalı.
    #[test]
    fn ev60_pct_interpolates_between_knots() {
        let mid = ev60_pct(30); // 25 → -0.111, 35 → -0.195
        assert!(approx(mid, -0.153, 1e-9), "30 → {mid}");
        assert!(mid < ev60_pct(25) && mid > ev60_pct(35));
        assert!(approx(ev60_pct(60), 0.1425, 1e-9)); // 55 → 0.098, 65 → 0.187
        assert!(approx(ev60_pct(20), -0.045, 1e-9)); // 15 → 0.021, 25 → -0.111
    }

    // ---------------- trend_quality (aşama-1 ön tarama) ----------------

    /// Taze ve güçlü trend, ısınmış/bitmiş trendden belirgin şekilde yüksek
    /// puan almalı (VANA/LAZIO tipi 5m ADX 48 + RSI 80 durumu üst sıraya çıkar).
    #[test]
    fn trend_quality_rewards_fresh_trend_over_exhausted_one() {
        let fresh = TrendScreen {
            adx: 48.0,
            rsi: 80.0,
            above_ema20: true,
            move_30m: 3.0,
        };
        let exhausted = TrendScreen {
            adx: 48.0,
            rsi: 45.0,
            above_ema20: false,
            move_30m: -1.0,
        };
        let cooling = TrendScreen {
            adx: 47.0,
            rsi: 47.0,
            above_ema20: false,
            move_30m: -0.6,
        };
        let s_fresh = trend_quality(&fresh);
        let s_ex = trend_quality(&exhausted);
        let s_cool = trend_quality(&cooling);
        assert!(s_fresh >= 0.85, "taze trend: {s_fresh}");
        assert!(s_ex <= 0.45, "bitmiş trend: {s_ex}");
        assert!(s_cool <= 0.45, "soğuyan trend: {s_cool}");
        assert!(s_fresh > s_cool + 0.4);
    }

    /// Ön tarama verisi yoksa trend puanı 0 olmalı (uydurma değer üretilmemeli).
    #[test]
    fn trend_quality_zero_adx_stays_low() {
        let t = TrendScreen {
            adx: 0.0,
            rsi: 40.0,
            above_ema20: false,
            move_30m: -2.0,
        };
        assert!(trend_quality(&t) <= 0.05, "{}", trend_quality(&t));
    }

    // ---------------- calib_h60_prob ----------------

    /// calib_h60_prob bilinen noktaları ve alt clamp'i doğru vermeli.
    #[test]
    fn calib_h60_prob_known_points() {
        assert!(approx(calib_h60_prob(35.0), 41.8, 1e-9));
        assert!(approx(calib_h60_prob(0.0), 41.8, 1e-9));
        assert!(approx(calib_h60_prob(55.0), 44.7, 0.1));
        assert!(approx(calib_h60_prob(100.0), 50.0, 1e-9));
    }

    /// Üst tavan 50.0'dır; gerçek kodda eşik ~91.55'tir (85 değil).
    #[test]
    fn calib_h60_prob_caps_at_fifty() {
        assert!(approx(calib_h60_prob(85.0), 49.05, 1e-3));
        assert!(calib_h60_prob(91.5) < 50.0);
        assert!(approx(calib_h60_prob(92.0), 50.0, 1e-9));
        assert!(approx(calib_h60_prob(95.0), 50.0, 1e-9));
    }

    /// Kalibrasyon eğrisi monoton artan ve [41.8, 50.0] aralığında kalmalı.
    #[test]
    fn calib_h60_prob_is_monotonic_and_bounded() {
        let mut prev = f64::NEG_INFINITY;
        let mut raw = 0.0;
        while raw <= 100.0 {
            let v = calib_h60_prob(raw);
            assert!(v >= prev - 1e-12, "raw {raw}: {v} < {prev}");
            assert!((41.8..=50.0).contains(&v), "raw {raw}: {v} aralık dışı");
            prev = v;
            raw += 0.5;
        }
    }

    // ---------------- ema_series ----------------

    /// Sabit seride EMA tüm barlarda sabit kalmalı.
    #[test]
    fn ema_series_constant_series_stays_constant() {
        let out = ema_series(&[7.5; 60], 9);
        assert_eq!(out.len(), 60);
        assert!(out.iter().all(|&v| approx(v, 7.5, 1e-12)));
    }

    /// Artan seride EMA'nın son değeri ilk değerden büyük olmalı.
    #[test]
    fn ema_series_increasing_series_ends_higher() {
        let v: Vec<f64> = (1..=50).map(|i| i as f64).collect();
        let out = ema_series(&v, 9);
        assert_eq!(out.len(), v.len());
        assert!(out.iter().all(|x| x.is_finite()));
        assert!(*out.last().unwrap() > out[0]);
        assert!(out[0] == 1.0);
    }

    /// Boş seri boş vektör, tek elemanlı seri kendisini döndürmeli; panik yok.
    #[test]
    fn ema_series_handles_empty_and_single() {
        assert!(ema_series(&[], 9).is_empty());
        assert_eq!(ema_series(&[42.0], 9), vec![42.0]);
    }

    // ---------------- rsi_series ----------------

    /// Sürekli artan seride RSI aşırı alım bölgesinde (>90) olmalı.
    #[test]
    fn rsi_series_rising_is_overbought() {
        let v: Vec<f64> = (1..=40).map(|i| i as f64).collect();
        let rsi = rsi_series(&v, 14);
        assert_eq!(rsi.len(), v.len());
        assert!(*rsi.last().unwrap() > 90.0, "rsi = {}", rsi.last().unwrap());
    }

    /// Sürekli azalan seride RSI aşırı satım bölgesinde (<10) olmalı.
    #[test]
    fn rsi_series_falling_is_oversold() {
        let v: Vec<f64> = (1..=40).rev().map(|i| i as f64).collect();
        let rsi = rsi_series(&v, 14);
        assert!(*rsi.last().unwrap() < 10.0, "rsi = {}", rsi.last().unwrap());
    }

    /// Dalgalı ve kısa serilerde RSI 0-100 aralığında kalmalı.
    #[test]
    fn rsi_series_stays_in_bounds() {
        let v: Vec<f64> = (0..80)
            .map(|i| 100.0 + (i % 7) as f64 - (i % 3) as f64)
            .collect();
        let rsi = rsi_series(&v, 14);
        assert!(rsi.iter().all(|&r| (0.0..=100.0).contains(&r)));
        // period'dan kısa seri nötr 50 döndürür.
        let short = rsi_series(&[1.0, 2.0, 3.0], 14);
        assert_eq!(short, vec![50.0, 50.0, 50.0]);
        assert!(rsi_series(&[], 14).is_empty());
    }

    // ---------------- compute_atr_and_adx ----------------

    // ---------------- entry30 yardımcıları ----------------

    #[test]
    fn entry30_feature_list_is_unique_and_matches_vector() {
        use std::collections::HashSet;
        let set: HashSet<&str> = ENTRY30_FEATURES.iter().copied().collect();
        assert_eq!(set.len(), 30);
        // Vektör uzunluğu sözleşmeyle aynı olmalı (içerik alanlardan gelir).
        assert_eq!(ENTRY30_FEATURES.len(), 30);
    }

    #[test]
    fn ols_slope_and_bb_width_sane() {
        // Doğrusal artan seri: eğim pozitif, BB genişliği 0 (sabit sapma yok → sd>0 ama oran).
        let v: Vec<f64> = (0..40).map(|i| 100.0 + i as f64).collect();
        assert!(ols_slope_pct(&v, 20) > 0.0);
        let rev: Vec<f64> = v.iter().rev().copied().collect();
        assert!(ols_slope_pct(&rev, 20) < 0.0);
        assert!(bb_width_pct(&v, 20) > 0.0);
        assert_eq!(bb_width_pct(&[], 20), 0.0);
    }

    #[test]
    fn candle_shape_and_streak() {
        // O=100 H=110 L=90 C=105 (rng=20): gövde %25, üst fitil %25, alt fitil %50.
        let (b, uw, lw) = candle_shape(100.0, 110.0, 90.0, 105.0);
        assert!((b - 25.0).abs() < 1e-9);
        assert!((uw - 25.0).abs() < 1e-9);
        assert!((lw - 50.0).abs() < 1e-9);
        // Düz seride bölme yok.
        let (_b, _u, _l) = candle_shape(1.0, 1.0, 1.0, 1.0);
        let op = vec![1.0, 2.0, 3.0, 4.0];
        let cl = vec![2.0, 1.5, 4.0, 5.0];
        assert_eq!(consec_green_count(&op, &cl), 2.0);
        assert_eq!(consec_green_count(&op[..1], &cl[..1]), 1.0);
    }

    /// Sabit high-low farkı olan seride ATR o farka eşit olmalı.
    #[test]
    fn compute_atr_constant_true_range() {
        let n = 60usize;
        let hi = vec![105.0; n];
        let lo = vec![95.0; n];
        let cl = vec![100.0; n];
        let (last_atr, atr, adx, _pdi, _mdi) = compute_atr_and_adx(&hi, &lo, &cl, 14);
        assert_eq!(atr.len(), n);
        assert!(approx(last_atr, 10.0, 1e-9), "atr = {last_atr}");
        assert!(approx(atr[14], 10.0, 1e-9));
        assert!(approx(adx, 0.0, 1e-9), "adx = {adx}");
    }

    /// Tüm fiyatlar sıfırken bölme yapılmamalı; ATR/ADX 0 dönmeli.
    #[test]
    fn compute_atr_zero_prices_no_panic() {
        let (hi, lo, cl) = flat_ohlc(40, 0.0);
        let (last_atr, atr, adx, _pdi, _mdi) = compute_atr_and_adx(&hi, &lo, &cl, 14);
        assert_eq!(atr.len(), 40);
        assert_eq!(last_atr, 0.0);
        assert_eq!(adx, 0.0);
    }

    /// NaN içeren seride panik olmamalı (NaN ATR'ye yayılır, indeks taşmaz).
    #[test]
    fn compute_atr_nan_prices_no_panic() {
        let n = 40usize;
        let mut hi = vec![105.0; n];
        let mut lo = vec![95.0; n];
        let mut cl = vec![100.0; n];
        hi[5] = f64::NAN;
        lo[5] = f64::NAN;
        cl[5] = f64::NAN;
        let (last_atr, atr, _adx, _pdi, _mdi) = compute_atr_and_adx(&hi, &lo, &cl, 14);
        assert_eq!(atr.len(), n);
        assert!(last_atr.is_nan(), "NaN girdi NaN ATR üretmeli");
    }

    // ---------------- compute_ichimoku ----------------

    /// Düz fiyat serisinde fiyat bulutun içinde (INSIDE) ve tenkan≈kijun≈fiyat olmalı.
    #[test]
    fn compute_ichimoku_flat_series_inside() {
        let n = 120usize;
        let (hi, lo, cl) = flat_ohlc(n, 100.0);
        let (tenkan, kijun, pos, bull) = compute_ichimoku(&hi, &lo, &cl);
        assert_eq!(pos, "INSIDE");
        assert!(approx(tenkan, 100.0, 1.0), "tenkan = {tenkan}");
        assert!(approx(kijun, 100.0, 1.0), "kijun = {kijun}");
        assert!(!bull);
    }

    /// 20 bardan kısa seride "UNKNOWN" dönmeli ve sıfır değerlerle panik olmamalı.
    #[test]
    fn compute_ichimoku_short_series_unknown() {
        let (hi, lo, cl) = flat_ohlc(10, 100.0);
        let (tenkan, kijun, pos, bull) = compute_ichimoku(&hi, &lo, &cl);
        assert_eq!(pos, "UNKNOWN");
        assert_eq!(tenkan, 0.0);
        assert_eq!(kijun, 0.0);
        assert!(!bull);
        assert!(compute_ichimoku(&[], &[], &[]).2 == "UNKNOWN");
    }

    // ---------------- compute_zigzag ----------------

    /// Monoton artan seride trend "UP", monoton azalan seride "DOWN" olmalı.
    #[test]
    fn compute_zigzag_monotonic_series() {
        let n = 30usize;
        let hi_up: Vec<f64> = (0..n).map(|i| 101.0 + i as f64).collect();
        let lo_up: Vec<f64> = (0..n).map(|i| 99.0 + i as f64).collect();
        let cl_up: Vec<f64> = (0..n).map(|i| 100.0 + i as f64).collect();
        let (dir_up, swing_up, bars_up) = compute_zigzag(&hi_up, &lo_up, &cl_up, 3.0);
        assert_eq!(dir_up, "UP");
        assert!(swing_up.is_finite());
        assert!(bars_up < n);

        let hi_dn: Vec<f64> = (0..n).map(|i| 101.0 - i as f64).collect();
        let lo_dn: Vec<f64> = (0..n).map(|i| 99.0 - i as f64).collect();
        let cl_dn: Vec<f64> = (0..n).map(|i| 100.0 - i as f64).collect();
        let (dir_dn, swing_dn, _bars_dn) = compute_zigzag(&hi_dn, &lo_dn, &cl_dn, 3.0);
        assert_eq!(dir_dn, "DOWN");
        assert!(swing_dn.is_finite());
    }

    // ---------------- resample_ohlc ----------------

    /// resample_ohlc grupları saat sınırına hizalar ve OHLC'yi doğru toplar.
    #[test]
    fn resample_ohlc_groups_and_alignment() {
        let n = 24usize;
        let base = 3_600_000i64 * 1000;
        let ot: Vec<i64> = (0..n).map(|i| base + i as i64 * 300_000).collect();
        let hi: Vec<f64> = (0..n).map(|i| i as f64 + 0.5).collect();
        let lo: Vec<f64> = (0..n).map(|i| i as f64 - 0.5).collect();
        let cl: Vec<f64> = (0..n).map(|i| i as f64).collect();

        let op: Vec<f64> = (0..n).map(|i| i as f64 - 0.2).collect();
        let (_ro, rh, rl, rc) = resample_ohlc(&op, &ot, &hi, &lo, &cl, 12, 3_600_000);
        assert_eq!((rh.len(), rl.len(), rc.len()), (2, 2, 2));
        assert!(approx(rh[0], 11.5, 1e-12));
        assert!(approx(rl[0], -0.5, 1e-12));
        assert!(approx(rc[0], 11.0, 1e-12));
        assert!(approx(rc[1], 23.0, 1e-12));

        // Bir bar kaydırılmış veri: hizalama ilk 11 barı atlar, tek grup kalır.
        let ot_mis: Vec<i64> = (0..n)
            .map(|i| base + 300_000 + i as i64 * 300_000)
            .collect();
        let (_ro2, _rh2, _rl2, rc2) = resample_ohlc(&op, &ot_mis, &hi, &lo, &cl, 12, 3_600_000);
        assert_eq!(rc2.len(), 1);
        assert!(approx(rc2[0], 22.0, 1e-12));
    }

    // ---------------- horizon_multi ----------------

    /// Sıfır volatilite ve sıfır drift'te getiri 0'dır: prob ve up 0 olmalı.
    #[test]
    fn horizon_multi_zero_volatility_is_zero() {
        let out = horizon_multi(100.0, 0.0, 0.0, &[1, 3], 200);
        assert_eq!(out.len(), 2);
        for st in &out {
            assert_eq!(st.prob, 0.0);
            assert_eq!(st.up, 0.0);
        }
    }

    /// Volatilite varken ufuk sayısı korunmalı, olasılık 0..=100 ve up >= 0 olmalı.
    #[test]
    fn horizon_multi_invariants_with_volatility() {
        let out = horizon_multi(100.0, 0.02, 0.0, &[5, 15, 30], 400);
        assert_eq!(out.len(), 3);
        for st in &out {
            assert!(
                (-1e-12..=100.0 + 1e-12).contains(&st.prob),
                "prob = {}",
                st.prob
            );
            assert!(st.up >= 0.0 && st.up.is_finite(), "up = {}", st.up);
        }
    }

    /// s0 = 0 iken bölme NaN üretse bile panik olmamalı ve sayaç artmamalı.
    #[test]
    fn horizon_multi_zero_spot_no_panic() {
        let out = horizon_multi(0.0, 0.01, 0.0, &[1], 50);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].prob, 0.0);
        assert_eq!(out[0].up, 0.0);
    }

    // ---------------- is_excluded_base ----------------

    /// Bilinen stablecoin/majör/kullanıcı hariçleri ve JUP istisnası doğru olmalı.
    #[test]
    fn rotation_uses_oldest_then_symbol() {
        let pool = ["D","B","A","C"].map(String::from);
        let last = HashMap::from([("D".into(), 13), ("B".into(), 14)]);
        assert_eq!(rotation_pick(&pool, &last, 3), ["A","C","D"]);
    }
    #[test]
    fn is_excluded_base_known_bases() {
        assert!(is_excluded_base("USDT"));
        assert!(is_excluded_base("BTC"));
        assert!(is_excluded_base("MAV"));
        assert!(!is_excluded_base("JUP")); // SUFFIX_ALLOW istisnası
        assert!(!is_excluded_base("ADA"));
        assert!(!is_excluded_base("SOL"));
    }

    /// UP/DOWN/BULL/BEAR eki taşıyan türev base'ler hariç tutulmalı.
    #[test]
    fn is_excluded_base_suffix_filter() {
        assert!(is_excluded_base("XRPUP"));
        assert!(is_excluded_base("FOODOWN"));
        assert!(is_excluded_base("XBULL"));
        assert!(is_excluded_base("XBEAR"));
        assert!(!is_excluded_base("UPSTANDING"));
    }

    // ---------------- compute_corr_beta ----------------

    /// Aynı seride korelasyon ve beta 1; ters seride -1 olmalı.
    #[test]
    fn compute_corr_beta_same_and_inverse() {
        let a: Vec<f64> = (0..60)
            .map(|i| 10.0 + i as f64 * 0.25 + ((i * 7) % 11) as f64 * 0.5)
            .collect();
        let (corr, beta) = compute_corr_beta(&a, &a);
        assert!(approx(corr, 1.0, 1e-6), "corr = {corr}");
        assert!(approx(beta, 1.0, 1e-6), "beta = {beta}");

        let inv: Vec<f64> = a.iter().map(|x| 1000.0 - x).collect();
        let (corr_inv, beta_inv) = compute_corr_beta(&a, &inv);
        assert!(approx(corr_inv, -1.0, 1e-6), "corr = {corr_inv}");
        assert!(approx(beta_inv, -1.0, 1e-6), "beta = {beta_inv}");
    }

    /// Farklı uzunluklarda son 60/ortak pencereyle çalışmalı; 10'dan kısa seri (0,0).
    #[test]
    fn compute_corr_beta_mismatched_lengths() {
        let a: Vec<f64> = (0..80).map(|i| 50.0 + ((i * 13) % 17) as f64).collect();
        let b: Vec<f64> = (0..25).map(|i| 20.0 + ((i * 5) % 9) as f64).collect();
        let (corr, beta) = compute_corr_beta(&a, &b);
        assert!(corr.is_finite() && beta.is_finite());
        assert!(corr >= -1.0 - 1e-6 && corr <= 1.0 + 1e-6, "corr = {corr}");
        assert_eq!(
            compute_corr_beta(&[1.0, 2.0, 3.0], &[3.0, 2.0, 1.0]),
            (0.0, 0.0)
        );
    }

    // ---------------- compute_mtf_context ----------------

    /// Saat sınırına hizalı ve bir bar kaydırılmış 5m verisinde RSI'lar 0..=100 olmalı.
    #[test]
    fn compute_mtf_context_aligned_and_offset() {
        let (hi, lo, cl, ot) = build_mtf(320, 0);
        let op = cl.clone();
        let (rsi15, ema15_bull, _st15, _e1h, rsi1h, _aligned, _x) =
            compute_mtf_context(&op, &hi, &lo, &cl, &ot);
        assert!((0.0..=100.0).contains(&rsi15), "rsi15 = {rsi15}");
        assert!((0.0..=100.0).contains(&rsi1h), "rsi1h = {rsi1h}");
        assert!(ema15_bull, "artan seride EMA9 > EMA20 beklenir");

        let (hi2, lo2, cl2, ot2) = build_mtf(320, 300_000);
        let op2 = cl2.clone();
        let (rsi15b, _e15b, _stb, _e1hb, rsi1hb, _ab, _xb) =
            compute_mtf_context(&op2, &hi2, &lo2, &cl2, &ot2);
        assert!(rsi15b.is_finite() && (0.0..=100.0).contains(&rsi15b));
        assert!(rsi1hb.is_finite() && (0.0..=100.0).contains(&rsi1hb));
    }

    /// Boş girdide panik olmamalı; RSI'lar nötr 50, hizalama false dönmeli.
    #[test]
    fn compute_mtf_context_empty_input() {
        let (rsi15, ema15_bull, _st15, _e1h, rsi1h, aligned, _x) =
            compute_mtf_context(&[], &[], &[], &[], &[]);
        assert_eq!(rsi15, 50.0);
        assert_eq!(rsi1h, 50.0);
        assert!(!ema15_bull);
        assert!(!aligned);
    }

    // ---------------- compute_linreg / compute_stochastic ----------------

    /// Doğrusal seride r2≈1 ve pozitif eğim; düz seride ikisi de 0 olmalı.
    #[test]
    fn compute_linreg_linear_and_flat() {
        let lin: Vec<f64> = (0..20).map(|i| 100.0 + i as f64).collect();
        let (slope_pct, r2_val) = compute_linreg(&lin, 20);
        assert!(slope_pct > 0.0, "slope_pct = {slope_pct}");
        assert!(approx(r2_val, 1.0, 1e-9), "r2 = {r2_val}");

        let flat = vec![50.0; 20];
        let (slope_flat, r2_flat) = compute_linreg(&flat, 20);
        assert!(approx(slope_flat, 0.0, 1e-12));
        assert!(approx(r2_flat, 0.0, 1e-12));

        // Yetersiz veri erken çıkış yapar.
        assert_eq!(compute_linreg(&lin, 30), (0.0, 0.0));
    }

    /// Düz seride stokastik bölme yapmadan 50/50 dönmeli.
    #[test]
    fn compute_stochastic_flat_series() {
        let (hi, lo, cl) = flat_ohlc(30, 100.0);
        let (k, d) = compute_stochastic(&hi, &lo, &cl, 14);
        assert!(approx(k, 50.0, 1e-12), "k = {k}");
        assert!(approx(d, 50.0, 1e-12), "d = {d}");
    }

    // ---------------- exit_decision ----------------

    #[test]
    fn cikis_karari_model_esigi_asinca_acil() {
        let (lvl, label) = exit_decision(Some((70.0, 69.0)), 0, 0);
        assert_eq!(lvl, ExitLevel::UrgentExit);
        assert!(label.contains("ML"));
    }

    #[test]
    fn cikis_karari_model_altinda_kural_tek_basina_acil_etmez() {
        // Model aktif ve risk eşiğin altında: 2 kural isabeti bile ACİL değil.
        let (lvl, _) = exit_decision(Some((10.0, 69.0)), 3, 2);
        assert_eq!(lvl, ExitLevel::TakeProfit);
    }

    #[test]
    fn cikis_karari_modelsiz_kural_tabanli_calisir() {
        assert_eq!(
            exit_decision(None, 2, 0).0,
            ExitLevel::UrgentExit,
            "model yokken 2 5dk kuralı ACİL olmalı"
        );
        assert_eq!(exit_decision(None, 1, 0).0, ExitLevel::TakeProfit);
        assert_eq!(exit_decision(None, 0, 0).0, ExitLevel::Hold);
    }

    // ---------------- exempt / banned rules ----------------

    #[test]
    fn symbol_exempt_and_ban_precedence_with_normalization() {
        // Global static yarışlarını önlemek için saf yardımcılar ve global senkron tek testte doğrulanır.
        let exempt: HashSet<String> = ["PEPETRY", "FOO_TRY", "TNSRTRY", "DUALTRY"]
            .into_iter()
            .map(norm_symbol)
            .collect();
        let banned: HashSet<String> = ["BAR-TRY", "DUALTRY"]
            .into_iter()
            .map(norm_symbol)
            .collect();

        // Normal sembol
        assert!(!is_symbol_exempt_in("AVAXTRY", &exempt, &banned));
        assert!(!is_symbol_banned_in("AVAXTRY", &banned));

        // Muaf sembol (alt çizgi / küçük harf normalizasyonu)
        assert!(is_symbol_exempt_in("pepe_try", &exempt, &banned));
        assert!(is_symbol_exempt_in("FOOTRY", &exempt, &banned));
        assert!(!is_symbol_banned_in("pepe_try", &banned));

        // Kullanıcı yasaklı sembol
        assert!(is_symbol_banned_in("bartry", &banned));
        assert!(!is_symbol_exempt_in("BAR_TRY", &exempt, &banned));

        // Hem yasaklı hem muaf -> yasak öncelikli
        assert!(is_symbol_banned_in("DUAL_TRY", &banned));
        assert!(!is_symbol_exempt_in("DUALTRY", &exempt, &banned));

        // Sabit yasak -> muaf listesinde olsa bile yasak öncelikli
        assert!(is_hard_banned("tnsr_try"));
        assert!(is_symbol_banned_in("TNSRTRY", &banned));
        assert!(!is_symbol_exempt_in("TNSR_TRY", &exempt, &banned));

        // Muaf SL genişletme (+1.0 puan)
        assert!(approx(exempt_sl_pct(3.0, false), 3.0, 1e-12));
        assert!(approx(exempt_sl_pct(3.0, true), 4.0, 1e-12));

        // Global set_symbol_lists yolu
        set_symbol_lists(
            &["pepe_try".into(), "TNSRTRY".into(), "DUALTRY".into()],
            &["bar-try".into(), "DUAL_TRY".into()],
        );
        assert!(is_symbol_exempt("PEPETRY"));
        assert!(!is_symbol_banned("PEPETRY"));
        assert!(is_symbol_banned("BARTRY"));
        assert!(is_symbol_banned("DUALTRY"));
        assert!(!is_symbol_exempt("DUALTRY"));
        assert!(is_symbol_banned("TNSR_TRY"));
        assert!(!is_symbol_exempt("TNSR_TRY"));
    }
}
