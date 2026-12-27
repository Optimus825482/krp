//! Server-side paginated reporting & ML forecast history module.
//!
//! Exports Axum handlers for `server/src/main.rs`:
//! - `GET /api/reports/paper` -> `crate::reports::api_reports_paper`
//! - `GET /api/reports/ml`    -> `crate::reports::api_reports_ml`
//!
//! Both endpoints use `Europe/Istanbul` (`UTC+3`) day boundaries (`YYYY-MM-DD`)
//! and deterministic tie-breaking (`exit_ts DESC, id DESC` for paper trades,
//! `created_at_ms DESC, id DESC` for ML 15m forecasts).

use crate::ServerState;
use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, FixedOffset, Utc};
use serde::{Deserialize, Serialize};

pub const DEFAULT_PAGE_SIZE: usize = 40;
pub const MAX_PAGE_SIZE: usize = 200;
pub const ISTANBUL_OFFSET_SECS: i32 = 3 * 3600;
pub const ISTANBUL_TZ_LABEL: &str = "UTC+3 (Europe/Istanbul)";
/// Matches `COMMISSION_RATE` in `paper.rs` (0.10% per side).
/// `paper_closed_trades` does not store a fee column, so round-trip fees are estimated.
pub const PAPER_COMMISSION_RATE: f64 = 0.0010;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PaperReportQuery {
    pub page: Option<usize>,
    pub page_size: Option<usize>,
    /// `YYYY-MM-DD` in Istanbul time (`UTC+3`).
    pub day: Option<String>,
    /// Case-insensitive substring match against `symbol`, `entry_reason`, or `exit_reason`.
    pub symbol: Option<String>,
    /// Case-insensitive substring match against `entry_reason`, `size_reason`, or `exit_reason`.
    pub badge: Option<String>,
    /// `all` | `win` | `loss`.
    pub pnl: Option<String>,
    /// When `true`, returns every matching row without pagination slicing (for CSV/XLSX export).
    pub all: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct MlReportQuery {
    pub page: Option<usize>,
    pub page_size: Option<usize>,
    /// `YYYY-MM-DD` in Istanbul time (`UTC+3`).
    pub day: Option<String>,
    /// Case-insensitive substring match against `symbol`.
    pub symbol: Option<String>,
    /// `all` | `hit` | `miss` | `pending`.
    pub outcome: Option<String>,
    /// When `true`, returns every matching row without pagination slicing (for CSV/XLSX export).
    pub all: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DateRangeDto {
    pub min: Option<String>,
    pub max: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PaperReportItem {
    /// DB primary key `paper_closed_trades.seq` (used for deterministic tie-breaking).
    pub id: i64,
    pub pos_id: i64,
    pub symbol: String,
    pub entry_wall: String,
    pub exit_wall: String,
    pub exit_ts: i64,
    /// Derived `YYYY-MM-DD` date in Istanbul (`UTC+3`).
    pub day: String,
    pub entry_price: f64,
    pub exit_price: f64,
    pub qty_try: f64,
    pub net_pnl_try: f64,
    pub net_pnl_pct: f64,
    pub hold_sec: i64,
    pub is_partial: bool,
    pub entry_reason: String,
    pub size_reason: String,
    pub exit_reason: String,
    pub exit_score: f64,
    /// Estimated round-trip commission in TRY (0.10% entry + 0.10% exit).
    pub fees_try: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PaperFilteredSummary {
    pub count: usize,
    pub wins: usize,
    pub losses: usize,
    pub net_pnl_try: f64,
    pub fees_try: f64,
    pub win_rate_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PaperReportResponse {
    pub items: Vec<PaperReportItem>,
    pub total_filtered: usize,
    pub total_all: usize,
    pub page: usize,
    pub page_size: usize,
    pub timezone: String,
    pub date_range: DateRangeDto,
    pub filtered_summary: PaperFilteredSummary,
    pub all_summary: PaperFilteredSummary,
    pub fees_estimated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MlReportItem {
    /// DB primary key `ml_forecasts_15m.id` (used for deterministic tie-breaking).
    pub id: i64,
    pub symbol: String,
    pub entry_price: f64,
    pub actual_price: Option<f64>,
    pub pred_15m_pct: f64,
    pub pred_up: f64,
    pub pred_dn: f64,
    pub actual_pct: Option<f64>,
    pub hit: Option<bool>,
    /// Formatted Istanbul time (`HH:MM:SS`) for UI compatibility.
    pub created_at: String,
    /// Full ISO-8601 UTC timestamp for exports/debugging.
    pub created_at_iso: String,
    /// Unix epoch milliseconds (used for deterministic ordering).
    pub created_at_ms: i64,
    /// Derived `YYYY-MM-DD` date in Istanbul (`UTC+3`).
    pub day: String,
    /// ISO-8601 UTC target timestamp.
    pub target_at_iso: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MlFilteredSummary {
    pub total: usize,
    pub resolved: usize,
    pub pending: usize,
    pub hits: usize,
    pub misses: usize,
    /// Calculated strictly as `hits / resolved * 100.0` (pending excluded).
    pub hit_rate_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MlReportResponse {
    pub items: Vec<MlReportItem>,
    pub total_filtered: usize,
    pub total_all: usize,
    pub page: usize,
    pub page_size: usize,
    pub timezone: String,
    pub date_range: DateRangeDto,
    pub filtered_summary: MlFilteredSummary,
    pub all_summary: MlFilteredSummary,
}

fn istanbul_offset() -> FixedOffset {
    FixedOffset::east_opt(ISTANBUL_OFFSET_SECS).expect("valid UTC+3 offset")
}

pub fn format_istanbul_day_from_epoch_secs(epoch_secs: i64) -> String {
    DateTime::<Utc>::from_timestamp(epoch_secs, 0)
        .map(|dt| dt.with_timezone(&istanbul_offset()).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

pub fn format_istanbul_day(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&istanbul_offset()).format("%Y-%m-%d").to_string()
}

pub fn format_istanbul_hms(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&istanbul_offset()).format("%H:%M:%S").to_string()
}

/// Estimates round-trip commission matching `paper.rs` (`COMMISSION_RATE = 0.0010` per side).
pub fn estimate_round_trip_fee_try(qty_try: f64, net_pnl_try: f64) -> f64 {
    if !qty_try.is_finite() || qty_try <= 0.0 {
        return 0.0;
    }
    let entry_fee = qty_try * PAPER_COMMISSION_RATE;
    let net_proceeds = (qty_try + if net_pnl_try.is_finite() { net_pnl_try } else { 0.0 }).max(0.0);
    let gross_exit = net_proceeds / (1.0 - PAPER_COMMISSION_RATE);
    let exit_fee = gross_exit * PAPER_COMMISSION_RATE;
    entry_fee + exit_fee
}

fn normalize_page(page: Option<usize>) -> usize {
    page.unwrap_or(1).max(1)
}

fn normalize_page_size(page_size: Option<usize>) -> usize {
    page_size.unwrap_or(DEFAULT_PAGE_SIZE).clamp(1, MAX_PAGE_SIZE)
}

fn tr_fold_upper(raw: &str) -> String {
    raw.replace('İ', "I")
        .replace('ı', "I")
        .to_uppercase()
}

fn normalize_filter_str(raw: &Option<String>) -> Option<String> {
    raw.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(tr_fold_upper)
}

fn compute_date_range<'a>(days: impl Iterator<Item = &'a str>) -> DateRangeDto {
    let mut min_day: Option<&'a str> = None;
    let mut max_day: Option<&'a str> = None;
    for d in days {
        if d.is_empty() {
            continue;
        }
        min_day = Some(match min_day {
            Some(cur) if cur <= d => cur,
            _ => d,
        });
        max_day = Some(match max_day {
            Some(cur) if cur >= d => cur,
            _ => d,
        });
    }
    DateRangeDto {
        min: min_day.map(str::to_owned),
        max: max_day.map(str::to_owned),
    }
}

pub fn summarize_paper(items: &[&PaperReportItem]) -> PaperFilteredSummary {
    let count = items.len();
    let mut wins = 0usize;
    let mut losses = 0usize;
    let mut net_pnl_try = 0.0_f64;
    let mut fees_try = 0.0_f64;

    for t in items {
        if t.net_pnl_try.is_finite() {
            net_pnl_try += t.net_pnl_try;
        }
        if t.fees_try.is_finite() {
            fees_try += t.fees_try;
        }
        if t.net_pnl_try > 0.0 {
            wins += 1;
        } else {
            losses += 1;
        }
    }

    let win_rate_pct = if count > 0 {
        wins as f64 / count as f64 * 100.0
    } else {
        0.0
    };

    PaperFilteredSummary {
        count,
        wins,
        losses,
        net_pnl_try,
        fees_try,
        win_rate_pct,
    }
}

pub fn filter_and_paginate_paper(
    mut rows: Vec<PaperReportItem>,
    query: &PaperReportQuery,
) -> PaperReportResponse {
    // Deterministic ordering: newest exit_ts first, tie-broken by seq/id descending.
    rows.sort_by(|a, b| b.exit_ts.cmp(&a.exit_ts).then_with(|| b.id.cmp(&a.id)));

    let total_all = rows.len();
    let date_range = compute_date_range(rows.iter().map(|r| r.day.as_str()));
    let all_refs: Vec<&PaperReportItem> = rows.iter().collect();
    let all_summary = summarize_paper(&all_refs);

    let day_filter = query
        .day
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sym_filter = normalize_filter_str(&query.symbol);
    let badge_filter = normalize_filter_str(&query.badge);
    let pnl_filter = query
        .pnl
        .as_deref()
        .map(str::trim)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "all".to_string());

    let filtered: Vec<&PaperReportItem> = rows
        .iter()
        .filter(|r| {
            if let Some(d) = day_filter {
                if r.day != d {
                    return false;
                }
            }
            if let Some(ref sym) = sym_filter {
                let matched = tr_fold_upper(&r.symbol).contains(sym)
                    || tr_fold_upper(&r.exit_reason).contains(sym)
                    || tr_fold_upper(&r.entry_reason).contains(sym);
                if !matched {
                    return false;
                }
            }
            if let Some(ref badge) = badge_filter {
                let matched = tr_fold_upper(&r.entry_reason).contains(badge)
                    || tr_fold_upper(&r.exit_reason).contains(badge)
                    || tr_fold_upper(&r.size_reason).contains(badge);
                if !matched {
                    return false;
                }
            }
            match pnl_filter.as_str() {
                "win" => {
                    if r.net_pnl_try <= 0.0 {
                        return false;
                    }
                }
                "loss" => {
                    if r.net_pnl_try > 0.0 {
                        return false;
                    }
                }
                _ => {}
            }
            true
        })
        .collect();

    let total_filtered = filtered.len();
    let filtered_summary = summarize_paper(&filtered);

    let return_all = query.all.unwrap_or(false);
    let page_size = normalize_page_size(query.page_size);
    let page = if return_all {
        1
    } else {
        let total_pages = total_filtered.max(1).div_ceil(page_size);
        normalize_page(query.page).min(total_pages)
    };

    let items = if return_all {
        filtered.into_iter().cloned().collect()
    } else {
        let start = (page - 1) * page_size;
        filtered
            .into_iter()
            .skip(start)
            .take(page_size)
            .cloned()
            .collect()
    };

    PaperReportResponse {
        items,
        total_filtered,
        total_all,
        page,
        page_size,
        timezone: ISTANBUL_TZ_LABEL.to_string(),
        date_range,
        filtered_summary,
        all_summary,
        fees_estimated: true,
    }
}

pub fn summarize_ml(items: &[&MlReportItem]) -> MlFilteredSummary {
    let total = items.len();
    let mut resolved = 0usize;
    let mut pending = 0usize;
    let mut hits = 0usize;
    let mut misses = 0usize;

    for f in items {
        match f.hit {
            Some(true) => {
                resolved += 1;
                hits += 1;
            }
            Some(false) => {
                resolved += 1;
                misses += 1;
            }
            None => {
                pending += 1;
            }
        }
    }

    // Explicitly exclude pending forecasts from the hit-rate denominator.
    let hit_rate_pct = if resolved > 0 {
        hits as f64 / resolved as f64 * 100.0
    } else {
        0.0
    };

    MlFilteredSummary {
        total,
        resolved,
        pending,
        hits,
        misses,
        hit_rate_pct,
    }
}

pub fn filter_and_paginate_ml(
    mut rows: Vec<MlReportItem>,
    query: &MlReportQuery,
) -> MlReportResponse {
    // Deterministic ordering: newest created_at_ms first, tie-broken by id descending.
    rows.sort_by(|a, b| {
        b.created_at_ms
            .cmp(&a.created_at_ms)
            .then_with(|| b.id.cmp(&a.id))
    });

    let total_all = rows.len();
    let date_range = compute_date_range(rows.iter().map(|r| r.day.as_str()));
    let all_refs: Vec<&MlReportItem> = rows.iter().collect();
    let all_summary = summarize_ml(&all_refs);

    let day_filter = query
        .day
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sym_filter = normalize_filter_str(&query.symbol);
    let outcome_filter = query
        .outcome
        .as_deref()
        .map(str::trim)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "all".to_string());

    let filtered: Vec<&MlReportItem> = rows
        .iter()
        .filter(|r| {
            if let Some(d) = day_filter {
                if r.day != d {
                    return false;
                }
            }
            if let Some(ref sym) = sym_filter {
                if !tr_fold_upper(&r.symbol).contains(sym) {
                    return false;
                }
            }
            match outcome_filter.as_str() {
                "hit" => {
                    if r.hit != Some(true) {
                        return false;
                    }
                }
                "miss" => {
                    if r.hit != Some(false) {
                        return false;
                    }
                }
                "pending" => {
                    if r.hit.is_some() {
                        return false;
                    }
                }
                _ => {}
            }
            true
        })
        .collect();

    let total_filtered = filtered.len();
    let filtered_summary = summarize_ml(&filtered);

    let return_all = query.all.unwrap_or(false);
    let page_size = normalize_page_size(query.page_size);
    let page = if return_all {
        1
    } else {
        let total_pages = total_filtered.max(1).div_ceil(page_size);
        normalize_page(query.page).min(total_pages)
    };

    let items = if return_all {
        filtered.into_iter().cloned().collect()
    } else {
        let start = (page - 1) * page_size;
        filtered
            .into_iter()
            .skip(start)
            .take(page_size)
            .cloned()
            .collect()
    };

    MlReportResponse {
        items,
        total_filtered,
        total_all,
        page,
        page_size,
        timezone: ISTANBUL_TZ_LABEL.to_string(),
        date_range,
        filtered_summary,
        all_summary,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReportErrorResponse {
    pub error: String,
}

pub type ReportResult<T> = Result<Json<T>, (StatusCode, Json<ReportErrorResponse>)>;

fn db_error_response(scope: &str, err: impl std::fmt::Display) -> (StatusCode, Json<ReportErrorResponse>) {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(ReportErrorResponse {
            error: format!("{scope} veritabanı sorgusu başarısız: {err}"),
        }),
    )
}

fn escape_like_pattern(upper_text: &str) -> String {
    let mut out = String::with_capacity(upper_text.len() + 2);
    out.push('%');
    for ch in upper_text.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('%');
    out
}

fn normalize_day_filter(raw: &Option<String>) -> Option<String> {
    raw.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn push_paper_where<'args>(
    qb: &mut sqlx::QueryBuilder<'args, sqlx::Postgres>,
    day_filter: &'args Option<String>,
    sym_pattern: &'args Option<String>,
    badge_pattern: &'args Option<String>,
    pnl_filter: &str,
) {
    let mut has_where = false;
    let mut push_sep = |qb: &mut sqlx::QueryBuilder<'args, sqlx::Postgres>| {
        if has_where {
            qb.push(" AND ");
        } else {
            qb.push(" WHERE ");
            has_where = true;
        }
    };

    if let Some(day) = day_filter {
        push_sep(qb);
        qb.push("to_char(to_timestamp(exit_ts) AT TIME ZONE 'UTC' + INTERVAL '3 hours', 'YYYY-MM-DD') = ");
        qb.push_bind(day.as_str());
    }

    if let Some(sym) = sym_pattern {
        push_sep(qb);
        qb.push("(UPPER(TRANSLATE(symbol, 'İı', 'II')) LIKE ");
        qb.push_bind(sym.as_str());
        qb.push(" ESCAPE '\\' OR UPPER(TRANSLATE(exit_reason, 'İı', 'II')) LIKE ");
        qb.push_bind(sym.as_str());
        qb.push(" ESCAPE '\\' OR UPPER(TRANSLATE(entry_reason, 'İı', 'II')) LIKE ");
        qb.push_bind(sym.as_str());
        qb.push(" ESCAPE '\\')");
    }

    if let Some(badge) = badge_pattern {
        push_sep(qb);
        qb.push("(UPPER(TRANSLATE(entry_reason, 'İı', 'II')) LIKE ");
        qb.push_bind(badge.as_str());
        qb.push(" ESCAPE '\\' OR UPPER(TRANSLATE(exit_reason, 'İı', 'II')) LIKE ");
        qb.push_bind(badge.as_str());
        qb.push(" ESCAPE '\\' OR UPPER(TRANSLATE(size_reason, 'İı', 'II')) LIKE ");
        qb.push_bind(badge.as_str());
        qb.push(" ESCAPE '\\')");
    }

    match pnl_filter {
        "win" => {
            push_sep(qb);
            qb.push("net_pnl_try > 0.0");
        }
        "loss" => {
            push_sep(qb);
            qb.push("net_pnl_try <= 0.0");
        }
        _ => {}
    }
}

fn push_ml_where<'args>(
    qb: &mut sqlx::QueryBuilder<'args, sqlx::Postgres>,
    day_filter: &'args Option<String>,
    sym_pattern: &'args Option<String>,
    outcome_filter: &str,
) {
    let mut has_where = false;
    let mut push_sep = |qb: &mut sqlx::QueryBuilder<'args, sqlx::Postgres>| {
        if has_where {
            qb.push(" AND ");
        } else {
            qb.push(" WHERE ");
            has_where = true;
        }
    };

    if let Some(day) = day_filter {
        push_sep(qb);
        qb.push("to_char(created_at AT TIME ZONE 'UTC' + INTERVAL '3 hours', 'YYYY-MM-DD') = ");
        qb.push_bind(day.as_str());
    }

    if let Some(sym) = sym_pattern {
        push_sep(qb);
        qb.push("UPPER(TRANSLATE(symbol, 'İı', 'II')) LIKE ");
        qb.push_bind(sym.as_str());
        qb.push(" ESCAPE '\\'");
    }

    match outcome_filter {
        "hit" => {
            push_sep(qb);
            qb.push("hit IS TRUE");
        }
        "miss" => {
            push_sep(qb);
            qb.push("hit IS FALSE");
        }
        "pending" => {
            push_sep(qb);
            qb.push("hit IS NULL");
        }
        _ => {}
    }
}

/// Handler for `GET /api/reports/paper`.
pub async fn api_reports_paper(
    State(st): State<ServerState>,
    Query(query): Query<PaperReportQuery>,
) -> ReportResult<PaperReportResponse> {
    #[derive(sqlx::FromRow)]
    struct PaperClosedDbRow {
        seq: i64,
        pos_id: i64,
        symbol: String,
        entry_wall: String,
        exit_wall: String,
        exit_ts: i64,
        entry_price: f64,
        exit_price: f64,
        qty_try: f64,
        net_pnl_try: f64,
        net_pnl_pct: f64,
        hold_sec: i64,
        is_partial: bool,
        entry_reason: String,
        size_reason: String,
        exit_reason: String,
        exit_score: f64,
    }

    #[derive(sqlx::FromRow)]
    struct PaperAggRow {
        count: i64,
        wins: i64,
        losses: i64,
        net_pnl_try: f64,
        fees_try: f64,
        min_day: Option<String>,
        max_day: Option<String>,
    }

    if let Some(pool) = &st.rt.pool {
        let day_filter = normalize_day_filter(&query.day);
        let sym_pattern = normalize_filter_str(&query.symbol).map(|s| escape_like_pattern(&s));
        let badge_pattern = normalize_filter_str(&query.badge).map(|s| escape_like_pattern(&s));
        let pnl_filter = query
            .pnl
            .as_deref()
            .map(str::trim)
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "all".to_string());

        const PAPER_FEE_SQL: &str = "COALESCE(SUM(CASE WHEN qty_try > 0.0 THEN \
            (qty_try * 0.0010::DOUBLE PRECISION) + \
            (GREATEST(0.0::DOUBLE PRECISION, qty_try + COALESCE(net_pnl_try, 0.0::DOUBLE PRECISION)) / (1.0::DOUBLE PRECISION - 0.0010::DOUBLE PRECISION)) * 0.0010::DOUBLE PRECISION \
            ELSE 0.0::DOUBLE PRECISION END), 0.0::DOUBLE PRECISION)::DOUBLE PRECISION";

        let all_sql = format!(
            "SELECT \
             COUNT(*)::BIGINT AS count, \
             COUNT(*) FILTER (WHERE net_pnl_try > 0.0)::BIGINT AS wins, \
             COUNT(*) FILTER (WHERE net_pnl_try <= 0.0)::BIGINT AS losses, \
             COALESCE(SUM(net_pnl_try), 0.0)::DOUBLE PRECISION AS net_pnl_try, \
             {PAPER_FEE_SQL} AS fees_try, \
             MIN(to_char(to_timestamp(exit_ts) AT TIME ZONE 'UTC' + INTERVAL '3 hours', 'YYYY-MM-DD')) AS min_day, \
             MAX(to_char(to_timestamp(exit_ts) AT TIME ZONE 'UTC' + INTERVAL '3 hours', 'YYYY-MM-DD')) AS max_day \
             FROM paper_closed_trades"
        );
        let all_agg = sqlx::query_as::<_, PaperAggRow>(&all_sql)
            .fetch_one(pool)
            .await
            .map_err(|e| db_error_response("Paper rapor özeti", e))?;

        let mut filtered_qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(format!(
            "SELECT \
             COUNT(*)::BIGINT AS count, \
             COUNT(*) FILTER (WHERE net_pnl_try > 0.0)::BIGINT AS wins, \
             COUNT(*) FILTER (WHERE net_pnl_try <= 0.0)::BIGINT AS losses, \
             COALESCE(SUM(net_pnl_try), 0.0)::DOUBLE PRECISION AS net_pnl_try, \
             {PAPER_FEE_SQL} AS fees_try, \
             NULL::TEXT AS min_day, \
             NULL::TEXT AS max_day \
             FROM paper_closed_trades"
        ));
        push_paper_where(&mut filtered_qb, &day_filter, &sym_pattern, &badge_pattern, &pnl_filter);
        let filtered_agg = filtered_qb
            .build_query_as::<PaperAggRow>()
            .fetch_one(pool)
            .await
            .map_err(|e| db_error_response("Paper filtreli özeti", e))?;

        let total_all = all_agg.count.max(0) as usize;
        let total_filtered = filtered_agg.count.max(0) as usize;
        let return_all = query.all.unwrap_or(false);
        let page_size = normalize_page_size(query.page_size);
        let page = if return_all {
            1
        } else {
            let total_pages = total_filtered.max(1).div_ceil(page_size);
            normalize_page(query.page).min(total_pages)
        };

        let mut rows_qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(
            "SELECT seq, pos_id, symbol, entry_wall, exit_wall, exit_ts, entry_price, exit_price, \
             qty_try, net_pnl_try, net_pnl_pct, hold_sec, is_partial, entry_reason, size_reason, \
             exit_reason, exit_score \
             FROM paper_closed_trades",
        );
        push_paper_where(&mut rows_qb, &day_filter, &sym_pattern, &badge_pattern, &pnl_filter);
        rows_qb.push(" ORDER BY exit_ts DESC, seq DESC");
        if !return_all {
            let offset = ((page - 1) * page_size) as i64;
            rows_qb.push(" LIMIT ");
            rows_qb.push_bind(page_size as i64);
            rows_qb.push(" OFFSET ");
            rows_qb.push_bind(offset);
        }

        let db_rows = rows_qb
            .build_query_as::<PaperClosedDbRow>()
            .fetch_all(pool)
            .await
            .map_err(|e| db_error_response("Paper rapor satırları", e))?;

        let items = db_rows
            .into_iter()
            .map(|r| PaperReportItem {
                id: r.seq,
                pos_id: r.pos_id,
                symbol: r.symbol,
                entry_wall: r.entry_wall,
                exit_wall: r.exit_wall,
                exit_ts: r.exit_ts,
                day: format_istanbul_day_from_epoch_secs(r.exit_ts),
                entry_price: r.entry_price,
                exit_price: r.exit_price,
                qty_try: r.qty_try,
                net_pnl_try: r.net_pnl_try,
                net_pnl_pct: r.net_pnl_pct,
                hold_sec: r.hold_sec,
                is_partial: r.is_partial,
                entry_reason: r.entry_reason,
                size_reason: r.size_reason,
                exit_reason: r.exit_reason,
                exit_score: r.exit_score,
                fees_try: estimate_round_trip_fee_try(r.qty_try, r.net_pnl_try),
            })
            .collect();

        let to_summary = |agg: PaperAggRow| {
            let count = agg.count.max(0) as usize;
            let wins = agg.wins.max(0) as usize;
            let losses = agg.losses.max(0) as usize;
            let win_rate_pct = if count > 0 {
                wins as f64 / count as f64 * 100.0
            } else {
                0.0
            };
            PaperFilteredSummary {
                count,
                wins,
                losses,
                net_pnl_try: agg.net_pnl_try,
                fees_try: agg.fees_try,
                win_rate_pct,
            }
        };

        let date_range = DateRangeDto {
            min: all_agg.min_day.clone(),
            max: all_agg.max_day.clone(),
        };

        return Ok(Json(PaperReportResponse {
            items,
            total_filtered,
            total_all,
            page,
            page_size,
            timezone: ISTANBUL_TZ_LABEL.to_string(),
            date_range,
            filtered_summary: to_summary(filtered_agg),
            all_summary: to_summary(all_agg),
            fees_estimated: true,
        }));
    }

    // In-memory fallback ONLY when PostgreSQL pool is not configured (`None`).
    let paper = st.rt.paper.read().await.summary();
    let rows = paper
        .closed_trades
        .into_iter()
        .enumerate()
        .map(|(idx, t)| PaperReportItem {
            id: if t.id > 0 { t.id } else { (idx as i64) + 1 },
            pos_id: t.id,
            symbol: t.symbol,
            entry_wall: t.entry_wall,
            exit_wall: t.exit_wall,
            exit_ts: t.exit_ts,
            day: format_istanbul_day_from_epoch_secs(t.exit_ts),
            entry_price: t.entry_price,
            exit_price: t.exit_price,
            qty_try: t.qty_try,
            net_pnl_try: t.net_pnl_try,
            net_pnl_pct: t.net_pnl_pct,
            hold_sec: t.hold_sec,
            is_partial: t.is_partial,
            entry_reason: t.entry_reason,
            size_reason: t.size_reason,
            exit_reason: t.exit_reason,
            exit_score: t.exit_score,
            fees_try: estimate_round_trip_fee_try(t.qty_try, t.net_pnl_try),
        })
        .collect();

    Ok(Json(filter_and_paginate_paper(rows, &query)))
}

/// Handler for `GET /api/reports/ml`.
pub async fn api_reports_ml(
    State(st): State<ServerState>,
    Query(query): Query<MlReportQuery>,
) -> ReportResult<MlReportResponse> {
    #[derive(sqlx::FromRow)]
    struct MlAggRow {
        total: i64,
        resolved: i64,
        pending: i64,
        hits: i64,
        misses: i64,
        min_day: Option<String>,
        max_day: Option<String>,
    }

    #[derive(sqlx::FromRow)]
    struct MlDbRow {
        id: i64,
        created_at: DateTime<Utc>,
        symbol: String,
        entry_price: f64,
        pred_15m_pct: f64,
        pred_up: f64,
        pred_dn: f64,
        target_at: DateTime<Utc>,
        actual_price: Option<f64>,
        actual_pct: Option<f64>,
        hit: Option<bool>,
    }

    if let Some(pool) = &st.rt.pool {
        let day_filter = normalize_day_filter(&query.day);
        let sym_pattern = normalize_filter_str(&query.symbol).map(|s| escape_like_pattern(&s));
        let outcome_filter = query
            .outcome
            .as_deref()
            .map(str::trim)
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "all".to_string());

        let all_agg = sqlx::query_as::<_, MlAggRow>(
            "SELECT \
             COUNT(*)::BIGINT AS total, \
             COUNT(*) FILTER (WHERE hit IS NOT NULL)::BIGINT AS resolved, \
             COUNT(*) FILTER (WHERE hit IS NULL)::BIGINT AS pending, \
             COUNT(*) FILTER (WHERE hit IS TRUE)::BIGINT AS hits, \
             COUNT(*) FILTER (WHERE hit IS FALSE)::BIGINT AS misses, \
             MIN(to_char(created_at AT TIME ZONE 'UTC' + INTERVAL '3 hours', 'YYYY-MM-DD')) AS min_day, \
             MAX(to_char(created_at AT TIME ZONE 'UTC' + INTERVAL '3 hours', 'YYYY-MM-DD')) AS max_day \
             FROM ml_forecasts_15m",
        )
        .fetch_one(pool)
        .await
        .map_err(|e| db_error_response("ML rapor özeti", e))?;

        let mut filtered_qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(
            "SELECT \
             COUNT(*)::BIGINT AS total, \
             COUNT(*) FILTER (WHERE hit IS NOT NULL)::BIGINT AS resolved, \
             COUNT(*) FILTER (WHERE hit IS NULL)::BIGINT AS pending, \
             COUNT(*) FILTER (WHERE hit IS TRUE)::BIGINT AS hits, \
             COUNT(*) FILTER (WHERE hit IS FALSE)::BIGINT AS misses, \
             NULL::TEXT AS min_day, \
             NULL::TEXT AS max_day \
             FROM ml_forecasts_15m",
        );
        push_ml_where(&mut filtered_qb, &day_filter, &sym_pattern, &outcome_filter);
        let filtered_agg = filtered_qb
            .build_query_as::<MlAggRow>()
            .fetch_one(pool)
            .await
            .map_err(|e| db_error_response("ML filtreli özeti", e))?;

        let total_all = all_agg.total.max(0) as usize;
        let total_filtered = filtered_agg.total.max(0) as usize;
        let return_all = query.all.unwrap_or(false);
        let page_size = normalize_page_size(query.page_size);
        let page = if return_all {
            1
        } else {
            let total_pages = total_filtered.max(1).div_ceil(page_size);
            normalize_page(query.page).min(total_pages)
        };

        let mut rows_qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(
            "SELECT id, created_at, symbol, entry_price, pred_15m_pct, pred_up, pred_dn, \
             target_at, actual_price, actual_pct, hit \
             FROM ml_forecasts_15m",
        );
        push_ml_where(&mut rows_qb, &day_filter, &sym_pattern, &outcome_filter);
        rows_qb.push(" ORDER BY created_at DESC, id DESC");
        if !return_all {
            let offset = ((page - 1) * page_size) as i64;
            rows_qb.push(" LIMIT ");
            rows_qb.push_bind(page_size as i64);
            rows_qb.push(" OFFSET ");
            rows_qb.push_bind(offset);
        }

        let db_rows = rows_qb
            .build_query_as::<MlDbRow>()
            .fetch_all(pool)
            .await
            .map_err(|e| db_error_response("ML rapor satırları", e))?;

        let items = db_rows
            .into_iter()
            .map(|r| MlReportItem {
                id: r.id,
                symbol: r.symbol,
                entry_price: r.entry_price,
                actual_price: r.actual_price,
                pred_15m_pct: r.pred_15m_pct,
                pred_up: r.pred_up,
                pred_dn: r.pred_dn,
                actual_pct: r.actual_pct,
                hit: r.hit,
                created_at: format_istanbul_hms(r.created_at),
                created_at_iso: r.created_at.to_rfc3339(),
                created_at_ms: r.created_at.timestamp_millis(),
                day: format_istanbul_day(r.created_at),
                target_at_iso: r.target_at.to_rfc3339(),
            })
            .collect();

        let to_summary = |agg: MlAggRow| {
            let total = agg.total.max(0) as usize;
            let resolved = agg.resolved.max(0) as usize;
            let pending = agg.pending.max(0) as usize;
            let hits = agg.hits.max(0) as usize;
            let misses = agg.misses.max(0) as usize;
            let hit_rate_pct = if resolved > 0 {
                hits as f64 / resolved as f64 * 100.0
            } else {
                0.0
            };
            MlFilteredSummary {
                total,
                resolved,
                pending,
                hits,
                misses,
                hit_rate_pct,
            }
        };

        let date_range = DateRangeDto {
            min: all_agg.min_day.clone(),
            max: all_agg.max_day.clone(),
        };

        return Ok(Json(MlReportResponse {
            items,
            total_filtered,
            total_all,
            page,
            page_size,
            timezone: ISTANBUL_TZ_LABEL.to_string(),
            date_range,
            filtered_summary: to_summary(filtered_agg),
            all_summary: to_summary(all_agg),
        }));
    }

    Ok(Json(filter_and_paginate_ml(Vec::new(), &query)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_paper_row(
        id: i64,
        exit_ts: i64,
        symbol: &str,
        entry_reason: &str,
        exit_reason: &str,
        net_pnl_try: f64,
    ) -> PaperReportItem {
        PaperReportItem {
            id,
            pos_id: id,
            symbol: symbol.to_string(),
            entry_wall: "12:00:00".to_string(),
            exit_wall: "12:15:00".to_string(),
            exit_ts,
            day: format_istanbul_day_from_epoch_secs(exit_ts),
            entry_price: 100.0,
            exit_price: if net_pnl_try >= 0.0 { 101.0 } else { 99.0 },
            qty_try: 1000.0,
            net_pnl_try,
            net_pnl_pct: net_pnl_try / 10.0,
            hold_sec: 900,
            is_partial: false,
            entry_reason: entry_reason.to_string(),
            size_reason: "BASE".to_string(),
            exit_reason: exit_reason.to_string(),
            exit_score: 55.0,
            fees_try: estimate_round_trip_fee_try(1000.0, net_pnl_try),
        }
    }

    fn make_ml_row(
        id: i64,
        created_at_ms: i64,
        symbol: &str,
        hit: Option<bool>,
    ) -> MlReportItem {
        let dt = DateTime::<Utc>::from_timestamp_millis(created_at_ms).unwrap();
        MlReportItem {
            id,
            symbol: symbol.to_string(),
            entry_price: 10.0,
            actual_price: hit.map(|_| 10.2),
            pred_15m_pct: 1.5,
            pred_up: 0.72,
            pred_dn: 0.18,
            actual_pct: hit.map(|h| if h { 1.2 } else { -0.8 }),
            hit,
            created_at: format_istanbul_hms(dt),
            created_at_iso: dt.to_rfc3339(),
            created_at_ms,
            day: format_istanbul_day(dt),
            target_at_iso: dt.to_rfc3339(),
        }
    }

    #[test]
    fn paper_pagination_boundaries_40_41_120_121_500_501_1000_1001_2000_2001() {
        let cases = [
            (40usize, 1usize, 40usize),
            (41, 2, 1),
            (120, 3, 40),
            (121, 4, 1),
            (500, 13, 20),
            (501, 13, 21),
            (1000, 25, 40),
            (1001, 26, 1),
            (2000, 50, 40),
            (2001, 51, 1),
        ];

        for (total, last_page, expected_last_len) in cases {
            let rows: Vec<PaperReportItem> = (1..=total)
                .map(|i| {
                    make_paper_row(
                        i as i64,
                        1_700_000_000 + i as i64,
                        "BTCTRY",
                        "ELİT",
                        "TP",
                        if i % 2 == 0 { 25.0 } else { -10.0 },
                    )
                })
                .collect();

            let p1 = filter_and_paginate_paper(
                rows.clone(),
                &PaperReportQuery {
                    page: Some(1),
                    page_size: Some(40),
                    ..Default::default()
                },
            );
            assert_eq!(p1.total_all, total);
            assert_eq!(p1.total_filtered, total);
            assert_eq!(p1.items.len(), 40.min(total));
            assert_eq!(p1.items[0].id, total as i64);

            let plast = filter_and_paginate_paper(
                rows.clone(),
                &PaperReportQuery {
                    page: Some(last_page),
                    page_size: Some(40),
                    ..Default::default()
                },
            );
            assert_eq!(plast.page, last_page);
            assert_eq!(plast.items.len(), expected_last_len);
            assert_eq!(plast.items.last().unwrap().id, 1);

            let pall = filter_and_paginate_paper(
                rows,
                &PaperReportQuery {
                    all: Some(true),
                    ..Default::default()
                },
            );
            assert_eq!(pall.items.len(), total);
            assert_eq!(pall.page, 1);
        }
    }

    #[test]
    fn paper_deterministic_tie_break_on_identical_exit_ts() {
        let ts = 1_700_000_500;
        let rows = vec![
            make_paper_row(10, ts, "ATRY", "ELİT", "TP", 5.0),
            make_paper_row(42, ts, "BTRY", "ELİT", "TP", 6.0),
            make_paper_row(7, ts, "CTRY", "HIZLI", "STOP", -2.0),
            make_paper_row(99, ts, "DTRY", "ELİT", "TP", 8.0),
        ];
        let res = filter_and_paginate_paper(rows, &PaperReportQuery::default());
        let ids: Vec<i64> = res.items.into_iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![99, 42, 10, 7]);
    }

    #[test]
    fn paper_filters_day_symbol_badge_pnl_and_istanbul_tz() {
        // 2026-01-10 22:30:00 UTC == 2026-01-11 01:30:00 UTC+3
        let day_11_utc3 = DateTime::parse_from_rfc3339("2026-01-10T22:30:00Z")
            .unwrap()
            .timestamp();
        // 2026-01-10 10:00:00 UTC == 2026-01-10 13:00:00 UTC+3
        let day_10_utc3 = DateTime::parse_from_rfc3339("2026-01-10T10:00:00Z")
            .unwrap()
            .timestamp();

        let rows = vec![
            make_paper_row(1, day_10_utc3, "BTCTRY", "ELİT skoru", "TP", 120.0),
            make_paper_row(2, day_10_utc3, "ETHTRY", "HIZLI giriş", "STOP", -45.0),
            make_paper_row(3, day_11_utc3, "BTCTRY", "ELİT skoru", "STOP", -30.0),
            make_paper_row(4, day_11_utc3, "SOLTRY", "ELİT skoru", "TP", 80.0),
        ];

        // Day boundary in UTC+3
        let by_day = filter_and_paginate_paper(
            rows.clone(),
            &PaperReportQuery {
                day: Some("2026-01-11".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(by_day.total_filtered, 2);
        assert_eq!(by_day.total_all, 4);
        assert_eq!(by_day.date_range.min.as_deref(), Some("2026-01-10"));
        assert_eq!(by_day.date_range.max.as_deref(), Some("2026-01-11"));
        assert_eq!(by_day.filtered_summary.wins, 1);
        assert_eq!(by_day.filtered_summary.losses, 1);
        assert!((by_day.filtered_summary.net_pnl_try - 50.0).abs() < 1e-9);
        assert!((by_day.all_summary.net_pnl_try - 125.0).abs() < 1e-9);

        // Symbol + pnl
        let by_sym_win = filter_and_paginate_paper(
            rows.clone(),
            &PaperReportQuery {
                symbol: Some("btc".to_string()),
                pnl: Some("win".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(by_sym_win.total_filtered, 1);
        assert_eq!(by_sym_win.items[0].id, 1);
        assert_eq!(by_sym_win.filtered_summary.win_rate_pct, 100.0);

        // Badge + loss (handles Turkish/ASCII case folding: 'hizli' and 'hızlı' both match 'HIZLI')
        let by_badge_loss = filter_and_paginate_paper(
            rows,
            &PaperReportQuery {
                badge: Some("hizli".to_string()),
                pnl: Some("loss".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(by_badge_loss.total_filtered, 1);
        assert_eq!(by_badge_loss.items[0].id, 2);
        assert_eq!(by_badge_loss.filtered_summary.losses, 1);
    }

    #[test]
    fn ml_excludes_pending_from_hit_rate_denominator_and_handles_empty_filter() {
        let base_ms = DateTime::parse_from_rfc3339("2026-01-11T10:00:00Z")
            .unwrap()
            .timestamp_millis();
        let rows = vec![
            make_ml_row(1, base_ms, "BTCTRY", Some(true)),
            make_ml_row(2, base_ms, "BTCTRY", Some(true)),
            make_ml_row(3, base_ms, "BTCTRY", Some(false)),
            make_ml_row(4, base_ms, "BTCTRY", None),
            make_ml_row(5, base_ms, "ETHTRY", None),
        ];

        let all_res = filter_and_paginate_ml(rows.clone(), &MlReportQuery::default());
        assert_eq!(all_res.total_filtered, 5);
        assert_eq!(all_res.filtered_summary.resolved, 3);
        assert_eq!(all_res.filtered_summary.pending, 2);
        assert_eq!(all_res.filtered_summary.hits, 2);
        assert_eq!(all_res.filtered_summary.misses, 1);
        // 2 / 3 = 66.666...%, NOT 2 / 5 = 40%
        assert!((all_res.filtered_summary.hit_rate_pct - (2.0 / 3.0 * 100.0)).abs() < 1e-9);
        // Tie-break by id DESC
        assert_eq!(all_res.items[0].id, 5);

        let pending_only = filter_and_paginate_ml(
            rows.clone(),
            &MlReportQuery {
                outcome: Some("pending".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(pending_only.total_filtered, 2);
        assert_eq!(pending_only.filtered_summary.resolved, 0);
        assert_eq!(pending_only.filtered_summary.hit_rate_pct, 0.0);

        let empty = filter_and_paginate_ml(
            rows,
            &MlReportQuery {
                symbol: Some("DOESNOTEXIST".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(empty.total_filtered, 0);
        assert_eq!(empty.items.len(), 0);
        assert_eq!(empty.filtered_summary.hit_rate_pct, 0.0);
        assert_eq!(empty.total_all, 5);
    }

    #[test]
    fn paper_empty_input_and_page_size_clamping() {
        let res = filter_and_paginate_paper(
            Vec::new(),
            &PaperReportQuery {
                page: Some(99),
                page_size: Some(9999),
                ..Default::default()
            },
        );
        assert_eq!(res.total_all, 0);
        assert_eq!(res.total_filtered, 0);
        assert_eq!(res.page, 1);
        assert_eq!(res.page_size, MAX_PAGE_SIZE);
        assert_eq!(res.date_range.min, None);
        assert_eq!(res.date_range.max, None);
        assert_eq!(res.filtered_summary.win_rate_pct, 0.0);
    }
}
