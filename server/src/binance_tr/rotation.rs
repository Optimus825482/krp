use super::*;
use futures_util::{stream, StreamExt, TryStreamExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const MIN_SALE_TRY: f64 = 10.;
const SPEND_MULTIPLIER: f64 = 0.992;
const MIN_BUY_TRY: f64 = 15.;
const ORDER_QUERY_LIMIT: usize = 1000;
const BALANCE_TOLERANCE: f64 = 1e-10;

type Balances = BTreeMap<String, (f64, f64)>;

#[derive(Clone, Debug, PartialEq, Serialize)]
struct OpenOrder {
    order_id: String,
    symbol: String,
    side: &'static str,
    price: f64,
    orig_qty: f64,
    executed_qty: f64,
    remaining_qty: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Sale {
    asset: String,
    free: f64,
    locked: f64,
    qty: f64,
    price: f64,
    try_value: f64,
    #[serde(skip)]
    step: f64,
    #[serde(skip)]
    tick: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExcludedAsset {
    asset: String,
    free: f64,
    locked: f64,
    qty: f64,
    try_value: f64,
    reason: &'static str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RotationPlan {
    symbol: String,
    tr_symbol: String,
    target_base: String,
    open_orders: Vec<OpenOrder>,
    sell_assets: Vec<Sale>,
    excluded_target_asset: Option<ExcludedAsset>,
    skipped_assets: Vec<ExcludedAsset>,
    free_try: f64,
    locked_try: f64,
    sell_try_estimate: f64,
    estimated_total_try: f64,
    estimated_spend_try: f64,
    pub(crate) below_min_buy: bool,
    #[serde(skip)]
    initial: Balances,
    #[serde(skip)]
    target_step: f64,
}

impl RotationPlan {
    pub(crate) fn matches_scope(&self, current: &Self) -> bool {
        self.tr_symbol == current.tr_symbol
            && self.target_step == current.target_step
            && self.initial == current.initial
            && self.open_orders == current.open_orders
            && self.below_min_buy == current.below_min_buy
            // A quote refresh may change the estimate. Execute at the approved limit
            // prices and within the approved TRY cap, provided eligibility is unchanged.
            && self
                .sell_assets
                .iter()
                .map(|sale| (&sale.asset, sale.qty, sale.step, sale.tick))
                .eq(current
                    .sell_assets
                    .iter()
                    .map(|sale| (&sale.asset, sale.qty, sale.step, sale.tick)))
    }
}

fn valid_code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub(crate) fn rotation_symbol(input: &str) -> Result<String, String> {
    let symbol = to_tr_symbol(input);
    if !symbol.strip_suffix("_TRY").is_some_and(valid_code) || symbol == "TRY_TRY" {
        return Err("Geçersiz TRY hedefi.".into());
    }
    Ok(symbol)
}

fn balances(body: &Value) -> Result<Balances, String> {
    let rows = body
        .pointer("/data/accountAssets")
        .and_then(Value::as_array)
        .ok_or("Bakiye listesi alınamadı.")?;
    let mut result = Balances::new();
    for row in rows {
        let asset = row["asset"]
            .as_str()
            .filter(|s| valid_code(s))
            .ok_or("Varlık kodu doğrulanamadı.")?;
        let free = number(&row["free"])
            .filter(|x| *x >= 0.)
            .ok_or("Bakiye doğrulanamadı.")?;
        let locked = number(&row["locked"])
            .filter(|x| *x >= 0.)
            .ok_or("Kilitli bakiye doğrulanamadı.")?;
        if !(free + locked).is_finite() || result.insert(asset.into(), (free, locked)).is_some() {
            return Err("Bakiye listesi geçersiz.".into());
        }
    }
    result.retain(|_, (free, locked)| *free > 0. || *locked > 0.);
    Ok(result)
}

#[derive(Clone, Copy)]
struct Market {
    step: f64,
    tick: Option<f64>,
}

fn symbol_rows(body: &Value) -> Result<&Vec<Value>, String> {
    body.pointer("/data/list")
        .and_then(Value::as_array)
        .ok_or_else(|| "Parite listesi alınamadı.".into())
}

fn markets(body: &Value, target: &str) -> Result<HashMap<String, Market>, String> {
    let mut result = HashMap::new();
    for row in symbol_rows(body)? {
        let Some(base) = row["baseAsset"].as_str() else {
            continue;
        };
        if row["symbol"] != format!("{base}_TRY")
            || row["quoteAsset"] != "TRY"
            || row.get("status").is_some_and(|s| s != "TRADING")
            || !(integer(&row["spotTradingEnable"]) == Some(1) || row["spotTradingEnable"] == true)
            || !row["orderTypes"].as_array().is_some_and(|types| {
                types.iter().any(|t| t == "MARKET")
                    && (base == target || types.iter().any(|t| t == "LIMIT"))
            })
        {
            continue;
        }
        let filter = |kind: &str, field: &str| {
            row["filters"]
                .as_array()?
                .iter()
                .find(|item| item["filterType"] == kind)
                .and_then(|item| number(&item[field]))
                .filter(|value| *value > 0.)
        };
        if let Some(step) = filter("LOT_SIZE", "stepSize") {
            let market = Market {
                step,
                tick: filter("PRICE_FILTER", "tickSize"),
            };
            if result.insert(base.to_owned(), market).is_some() {
                return Err("Parite listesinde tekrarlanan kayıt var.".into());
            }
        }
    }
    if !result.contains_key(target) {
        return Err("Hedef TRY paritesi aktif değil.".into());
    }
    Ok(result)
}

fn order_scan_symbols(
    catalog: &Value,
    initial: &Balances,
    target: &str,
) -> Result<BTreeSet<String>, String> {
    // Active orders reserve the base (sell) or quote (buy). Include each
    // listed market involving a locked asset, including quotes other than TRY.
    let locked = |asset: &str| initial.get(asset).is_some_and(|entry| entry.1 > 0.);
    let mut result = BTreeSet::new();
    for row in symbol_rows(catalog)? {
        let Some(base) = row["baseAsset"].as_str().filter(|s| valid_code(s)) else {
            continue;
        };
        let Some(quote) = row["quoteAsset"].as_str().filter(|s| valid_code(s)) else {
            continue;
        };
        let symbol = format!("{base}_{quote}");
        let relevant_try_pair = quote == "TRY" && (base == target || initial.contains_key(base));
        if (locked(base) || locked(quote) || relevant_try_pair) && row["symbol"] == symbol {
            result.insert(symbol);
        }
    }
    Ok(result)
}

fn parse_open_orders(body: &Value, symbol: &str) -> Result<Vec<OpenOrder>, String> {
    let rows = body
        .pointer("/data/list")
        .and_then(Value::as_array)
        .ok_or("Açık emir listesi doğrulanamadı.")?;
    if rows.len() >= ORDER_QUERY_LIMIT {
        return Err(format!("{symbol} açık emir listesi sınırı dolu."));
    }
    rows.iter()
        .map(|row| {
            let invalid = || format!("{symbol} açık emir bilgisi doğrulanamadı.");
            let id = integer(&row["orderId"])
                .filter(|n| *n > 0)
                .ok_or_else(invalid)?;
            if row["symbol"] != symbol {
                return Err(invalid());
            }
            let side = match integer(&row["side"]) {
                Some(0) => "ALIŞ",
                Some(1) => "SATIŞ",
                _ => return Err(invalid()),
            };
            let non_negative = |field: &str| {
                number(&row[field])
                    .filter(|value| *value >= 0.)
                    .ok_or_else(invalid)
            };
            let price = non_negative("price")?;
            let orig_qty = non_negative("origQty")?;
            let executed_qty = non_negative("executedQty")?;
            if executed_qty > orig_qty {
                return Err(invalid());
            }
            Ok(OpenOrder {
                order_id: id.to_string(),
                symbol: symbol.to_owned(),
                side,
                price,
                orig_qty,
                executed_qty,
                remaining_qty: orig_qty - executed_qty,
            })
        })
        .collect()
}

async fn open_orders(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
) -> Result<Vec<OpenOrder>, String> {
    let body = signed_request(
        client,
        api_key,
        api_secret,
        false,
        "/open/v1/orders",
        &[
            ("symbol", symbol.to_owned()),
            ("type", "1".into()),
            ("limit", ORDER_QUERY_LIMIT.to_string()),
        ],
    )
    .await?;
    parse_open_orders(&body, symbol)
}

async fn load_balances(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
) -> Result<Balances, String> {
    let body = signed_request(
        client,
        api_key,
        api_secret,
        false,
        "/open/v1/account/spot",
        &[],
    )
    .await?;
    if body
        .pointer("/data/canTrade")
        .is_some_and(|can_trade| integer(can_trade) != Some(1) && can_trade != true)
    {
        return Err("Binance TR hesabında işlem izni yok.".into());
    }
    balances(&body)
}

fn spend_amount(free_try: f64) -> f64 {
    (free_try * SPEND_MULTIPLIER * 100.).floor() / 100.
}

fn make_plan(
    symbol: String,
    initial: Balances,
    mut orders: Vec<OpenOrder>,
    markets: &HashMap<String, Market>,
    live_prices: &HashMap<String, f64>,
) -> Result<RotationPlan, String> {
    let target = symbol.strip_suffix("_TRY").ok_or("Geçersiz TRY hedefi.")?;
    let target_step = markets
        .get(target)
        .ok_or("Hedef TRY paritesi aktif değil.")?
        .step;
    let (free_try, locked_try) = initial.get("TRY").copied().unwrap_or_default();
    orders.sort_unstable_by(|a, b| (&a.symbol, &a.order_id).cmp(&(&b.symbol, &b.order_id)));
    if orders
        .windows(2)
        .any(|pair| pair[0].symbol == pair[1].symbol && pair[0].order_id == pair[1].order_id)
    {
        return Err("Açık emir listesinde tekrarlanan kayıt var.".into());
    }
    let mut reserved_assets = BTreeSet::new();
    for order in &orders {
        let (base, quote) = order
            .symbol
            .split_once('_')
            .ok_or("Geçersiz emir paritesi.")?;
        reserved_assets.insert(if order.side == "ALIŞ" { quote } else { base });
    }
    if initial
        .iter()
        .any(|(asset, &(_, locked))| locked > 0. && !reserved_assets.contains(asset.as_str()))
        || reserved_assets
            .iter()
            .any(|asset| initial.get(*asset).is_none_or(|entry| entry.1 == 0.))
    {
        return Err("Kilitli bakiyeler ile açık emirler uyuşmuyor.".into());
    }

    let mut sell_assets = Vec::new();
    let mut skipped_assets = Vec::new();
    let mut excluded_target_asset = None;
    for (asset, &(free, locked)) in &initial {
        if asset == "TRY" {
            continue;
        }
        let qty = free + locked;
        let price = live_prices
            .get(&format!("{asset}TRY"))
            .copied()
            .or_else(|| {
                Some(live_prices.get(&format!("{asset}USDT"))? * live_prices.get("USDTTRY")?)
            })
            .filter(|p| *p > 0. && (qty * p).is_finite());
        let try_value = price.map_or(0., |p| p * qty);
        if asset == target {
            excluded_target_asset = Some(ExcludedAsset {
                asset: asset.clone(),
                free,
                locked,
                qty,
                try_value,
                reason: "target",
            });
            continue;
        }

        let price = price.ok_or_else(|| format!("{asset} fiyatı doğrulanamadı."))?;
        if try_value < MIN_SALE_TRY {
            skipped_assets.push(ExcludedAsset {
                asset: asset.clone(),
                free,
                locked,
                qty,
                try_value,
                reason: "below_min",
            });
            continue;
        }
        let market = markets
            .get(asset)
            .ok_or_else(|| format!("{asset} satış paritesi doğrulanamadı."))?;
        let tick = market
            .tick
            .ok_or_else(|| format!("{asset} fiyat adımı doğrulanamadı."))?;
        if qty < market.step || price * 0.996 < tick / 2. {
            return Err(format!(
                "{asset} satış miktarı veya fiyatı parite sınırının altında."
            ));
        }
        sell_assets.push(Sale {
            asset: asset.clone(),
            free,
            locked,
            qty,
            price,
            try_value,
            step: market.step,
            tick,
        });
    }

    let sell_try_estimate = sell_assets.iter().map(|sale| sale.try_value).sum::<f64>();
    let estimated_total_try = free_try + locked_try + sell_try_estimate;
    let estimated_spend_try = spend_amount(estimated_total_try);
    if !estimated_spend_try.is_finite() {
        return Err("Rotasyon harcaması doğrulanamadı.".into());
    }
    Ok(RotationPlan {
        symbol: format!("{target}TRY"),
        target_base: target.to_owned(),
        tr_symbol: symbol,
        open_orders: orders,
        sell_assets,
        excluded_target_asset,
        skipped_assets,
        free_try,
        locked_try,
        sell_try_estimate,
        estimated_total_try,
        estimated_spend_try,
        below_min_buy: estimated_spend_try < MIN_BUY_TRY,
        initial,
        target_step,
    })
}

pub(crate) async fn prepare_rotation(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    target_symbol: &str,
    live_prices: &HashMap<String, f64>,
) -> Result<RotationPlan, String> {
    if api_key.trim().is_empty() || api_secret.trim().is_empty() {
        return Err("Binance TR anahtarları eksik.".into());
    }
    let symbol = rotation_symbol(target_symbol)?;
    let catalog = client
        .get("https://www.binance.tr/open/v1/common/symbols")
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| "Pariteler doğrulanamadı.")?
        .json::<Value>()
        .await
        .map_err(|_| "Parite yanıtı geçersiz.")?;
    let target = symbol.strip_suffix("_TRY").ok_or("Geçersiz TRY hedefi.")?;
    let markets = markets(&catalog, target)?;
    let initial = load_balances(client, api_key, api_secret).await?;
    let scan = order_scan_symbols(&catalog, &initial, target)?;
    let batches = stream::iter(scan)
        .map(|symbol| async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            open_orders(client, api_key, api_secret, &symbol).await
        })
        .buffer_unordered(3)
        .try_collect::<Vec<_>>()
        .await?;
    let orders = batches.into_iter().flatten().collect();
    if load_balances(client, api_key, api_secret).await? != initial {
        return Err("Plan hazırlanırken hesap değişti.".into());
    }
    make_plan(symbol, initial, orders, &markets, live_prices)
}

fn unchanged(before: &Balances, after: &Balances) -> bool {
    before.len() == after.len()
        && before.iter().all(|(k, (free, locked))| {
            after.get(k).is_some_and(|(actual, hold)| {
                *hold == 0. && (free + locked - actual).abs() <= BALANCE_TOLERANCE
            })
        })
}

fn remaining(bal: &Balances, asset: &str, original: f64) -> Result<f64, String> {
    let (free, locked) = bal.get(asset).copied().unwrap_or_default();
    if locked > 0. || free > original + BALANCE_TOLERANCE {
        return Err(format!("{asset} kalan bakiye doğrulanamadı."));
    }
    Ok(free)
}

fn unaffected_balances_match(before: &Balances, after: &Balances, sold_asset: &str) -> bool {
    let unaffected = |asset: &str| asset != "TRY" && asset != sold_asset;
    before
        .iter()
        .filter(|(asset, _)| unaffected(asset))
        .eq(after.iter().filter(|(asset, _)| unaffected(asset)))
        && after.get("TRY").is_none_or(|entry| entry.1 == 0.)
}

async fn submit_sale(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    quantity: String,
    price: Option<String>,
) -> Result<Value, String> {
    let mut params = vec![
        ("symbol", symbol.to_owned()),
        ("side", "1".into()),
        ("type", if price.is_some() { "1" } else { "2" }.into()),
        ("quantity", quantity),
    ];
    if let Some(price) = price {
        params.push(("price", price));
    }
    signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &params,
    )
    .await
}

pub(crate) enum RotationExecutionError {
    PlanChanged,
    Trading(String),
}

pub(crate) async fn execute_rotation(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    approved: &RotationPlan,
    current: RotationPlan,
) -> Result<String, RotationExecutionError> {
    if !approved.matches_scope(&current) || approved.below_min_buy {
        return Err(RotationExecutionError::PlanChanged);
    }
    execute_approved(client, api_key, api_secret, approved, current.initial)
        .await
        .map_err(RotationExecutionError::Trading)
}

async fn execute_approved(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    approved: &RotationPlan,
    initial: Balances,
) -> Result<String, String> {
    let account = || load_balances(client, api_key, api_secret);
    for order in &approved.open_orders {
        cancel_order(client, api_key, api_secret, &order.symbol, &order.order_id).await?;
    }
    let order_symbols: BTreeSet<_> = approved.open_orders.iter().map(|o| &o.symbol).collect();
    for symbol in order_symbols {
        if !open_orders(client, api_key, api_secret, symbol)
            .await?
            .is_empty()
        {
            return Err(format!("{symbol} iptali doğrulanamadı."));
        }
    }
    let mut current = account().await?;
    if !unchanged(&initial, &current) {
        return Err("Kilit çözülmedi veya portföy değişti. Satış yapılmadı.".into());
    }
    let mut sold = Vec::new();
    for sale in &approved.sell_assets {
        if (remaining(&current, &sale.asset, sale.qty)? - sale.qty).abs() > BALANCE_TOLERANCE {
            return Err(format!("{} bakiyesi değişti. Satış yapılmadı.", sale.asset));
        }
        let before_sale = current.clone();
        let cash = current.get("TRY").map_or(0., |x| x.0);
        let pair = format!("{}_TRY", sale.asset);
        let receipt = submit_sale(
            client,
            api_key,
            api_secret,
            &pair,
            format_step(sale.qty, sale.step, true),
            Some(format_step(sale.price * 0.996, sale.tick, false)),
        )
        .await?;
        let id = integer(&receipt["data"]["orderId"])
            .filter(|n| *n > 0)
            .ok_or(UNCERTAIN_ORDER)?
            .to_string();
        tokio::time::sleep(Duration::from_secs(2)).await;
        let open = || open_orders(client, api_key, api_secret, &pair);
        if open().await?.iter().any(|o| o.order_id == id) {
            cancel_order(client, api_key, api_secret, &pair, &id).await?;
        }
        if !open().await?.is_empty() {
            return Err(format!("{pair} açık emir kaldı."));
        }
        let detail = signed_request(
            client,
            api_key,
            api_secret,
            false,
            "/open/v1/orders/detail",
            &[("orderId", id.clone())],
        )
        .await?;
        let order = &detail["data"];
        let filled = number(&order["executedQty"])
            .filter(|x| *x >= 0. && *x <= sale.qty)
            .ok_or("Dolum miktarı belirsiz.")?;
        if integer(&order["orderId"]).map(|v| v.to_string()) != Some(id)
            || order["symbol"] != pair
            || !matches!(integer(&order["status"]), Some(2 | 3 | 6))
            || integer(&order["side"]) != Some(1)
        {
            return Err(format!("{pair} limit satış sonucu doğrulanamadı."));
        }
        current = account().await?;
        if !unaffected_balances_match(&before_sale, &current, &sale.asset) {
            return Err("Satış sırasında portföy değişti. Sonraki emir gönderilmedi.".into());
        }
        let rest = remaining(&current, &sale.asset, sale.qty)?;
        if (rest + filled - sale.qty).abs() >= sale.step {
            return Err(format!("{} dolum ile bakiye uyuşmuyor.", sale.asset));
        }
        if rest >= sale.step {
            submit_sale(
                client,
                api_key,
                api_secret,
                &pair,
                format_step(rest, sale.step, true),
                None,
            )
            .await?;
            for _ in 0..6 {
                tokio::time::sleep(Duration::from_millis(450)).await;
                current = account().await?;
                if remaining(&current, &sale.asset, sale.qty)? < sale.step {
                    break;
                }
            }
        }
        if !unaffected_balances_match(&before_sale, &current, &sale.asset)
            || remaining(&current, &sale.asset, sale.qty)? >= sale.step
            || current.get("TRY").is_none_or(|x| x.0 <= cash)
        {
            return Err(format!(
                "{} satışı doğrulanamadı. Yeni alış gönderilmedi.",
                sale.asset,
            ));
        }
        sold.push(sale.asset.as_str());
    }
    let final_balances = account().await?;
    if !unchanged(&current, &final_balances)
        || approved.sell_assets.iter().any(|sale| {
            final_balances
                .get(&sale.asset)
                .is_some_and(|x| x.0 >= sale.step)
        })
    {
        return Err("Hesap değişti. Yeni alış gönderilmedi.".into());
    }
    let available = final_balances.get("TRY").map_or(0., |x| x.0);
    let spend = spend_amount(available).min(approved.estimated_spend_try);
    if spend < MIN_BUY_TRY {
        return Err("Yeterli serbest TRY yok.".into());
    }
    let buy = signed_request(
        client,
        api_key,
        api_secret,
        true,
        "/open/v1/orders",
        &[
            ("symbol", approved.tr_symbol.clone()),
            ("side", "0".into()),
            ("type", "2".into()),
            ("quoteOrderQty", format!("{spend:.2}")),
        ],
    )
    .await?;
    if !integer(&buy["data"]["orderId"]).is_some_and(|id| id > 0) {
        return Err(UNCERTAIN_ORDER.into());
    }
    Ok(format!(
        "{} için {spend:.2} TL alış emri iletildi. Satılanlar: {}",
        approved.tr_symbol,
        if sold.is_empty() {
            "yok".into()
        } else {
            sold.join(", ")
        }
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn sample_markets() -> HashMap<String, Market> {
        ["ETH", "HOME"]
            .into_iter()
            .map(|asset| {
                (
                    asset.into(),
                    Market {
                        step: 0.01,
                        tick: Some(0.01),
                    },
                )
            })
            .collect()
    }

    fn sample_order(filled: f64) -> OpenOrder {
        parse_open_orders(
            &json!({"data":{"list":[{"symbol":"HOME_TRY","orderId":"42","side":1,
                "price":"60","origQty":"2","executedQty":filled}]}}),
            "HOME_TRY",
        )
        .unwrap()
        .remove(0)
    }

    fn plan(home: (f64, f64), free_try: f64, orders: Vec<OpenOrder>, price: f64) -> RotationPlan {
        make_plan(
            "ETH_TRY".to_string(),
            Balances::from([("HOME".into(), home), ("TRY".into(), (free_try, 0.))]),
            orders,
            &sample_markets(),
            &HashMap::from([("HOMETRY".into(), price)]),
        )
        .unwrap()
    }

    pub(crate) fn sample_plan() -> RotationPlan {
        plan((10., 0.), 1000., vec![], 60.)
    }

    #[test]
    fn rotation_unchanged_scope_and_preview_match_execution() {
        let approved = sample_plan();
        assert!(approved.matches_scope(&sample_plan()));
        let body = serde_json::to_value(&approved).unwrap();
        assert_eq!(body["symbol"], "ETHTRY");
        assert_eq!(body["trSymbol"], "ETH_TRY");
        assert_eq!(body["sellAssets"][0]["qty"], 10.);
        assert_eq!(body["estimatedSpendTry"], 1587.20);
        assert_eq!(body["belowMinBuy"], false);
        // Quotes can move within the same scope. Approved order prices and
        // maximum spend remain fixed.
        assert!(approved.matches_scope(&plan((10., 0.), 1000., vec![], 61.)));
    }

    #[tokio::test]
    async fn rotation_rejects_changed_orders_balances_and_thresholds_before_side_effects() {
        let no_order = sample_plan();
        let with_order = plan((8., 2.), 1000., vec![sample_order(0.)], 60.);
        let client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:1").unwrap())
            .build()
            .unwrap();
        let changed = [
            (&no_order, with_order.clone()),
            (&with_order, plan((10., 0.), 1000., vec![], 60.)),
            (
                &with_order,
                plan((8., 1.), 1060., vec![sample_order(1.)], 60.),
            ),
            (
                &with_order,
                plan((8., 2.), 1000., vec![sample_order(1.)], 60.),
            ),
            (&no_order, plan((10., 0.), 999.99, vec![], 60.)),
            (&no_order, plan((9.9, 0.), 1000., vec![], 60.)),
            (&no_order, plan((10., 0.), 1000., vec![], 0.99)),
        ];
        for (approved, current) in changed {
            assert!(matches!(
                execute_rotation(&client, "fixture", "fixture", approved, current).await,
                Err(RotationExecutionError::PlanChanged)
            ));
        }
        let body =
            serde_json::to_value(plan((8., 1.), 1060., vec![sample_order(1.)], 60.)).unwrap();
        assert_eq!(body["openOrders"][0]["remaining_qty"], 1.);
    }

    #[test]
    fn rotation_queries_orders_against_all_locked_quote_and_base_assets() {
        let catalog = json!({"data":{"list":[
            {"symbol":"ETH_TRY","baseAsset":"ETH","quoteAsset":"TRY"},
            {"symbol":"SOL_USDT","baseAsset":"SOL","quoteAsset":"USDT"},
            {"symbol":"HOME_USDT","baseAsset":"HOME","quoteAsset":"USDT"},
            {"symbol":"SOL_BNB","baseAsset":"SOL","quoteAsset":"BNB"}
        ]}});
        let initial = Balances::from([("USDT".into(), (5., 5.)), ("TRY".into(), (1000., 0.))]);
        assert_eq!(
            order_scan_symbols(&catalog, &initial, "ETH").unwrap(),
            BTreeSet::from(["ETH_TRY".into(), "HOME_USDT".into(), "SOL_USDT".into()])
        );
    }
    #[test]
    fn target_must_be_listed_and_trading() {
        let mut catalog = json!({"data":{"list":[{"symbol":"ADA_TRY","baseAsset":"ADA","quoteAsset":"TRY","spotTradingEnable":1,"orderTypes":["LIMIT","MARKET"],"filters":[{"filterType":"LOT_SIZE","stepSize":"0.1"}]}]}});
        assert!(markets(&catalog, "ADA").is_ok());
        assert!(markets(&catalog, "ETH").is_err());
        catalog["data"]["list"][0]["spotTradingEnable"] = json!(0);
        assert!(markets(&catalog, "ADA").is_err());
        catalog["data"]["list"][0]["spotTradingEnable"] = json!(1);
        catalog["data"]["list"][0]["status"] = json!("HALT");
        assert!(markets(&catalog, "ADA").is_err());
    }
    #[test]
    fn incomplete_or_changed_balances_stop_rotation() {
        assert!(balances(&json!({})).is_err());
        assert!(balances(&json!({"data":{"accountAssets":[{"asset":"ADA","free":"1"}]}})).is_err());
        let mut before = Balances::from([("ADA".into(), (2., 3.))]);
        assert!(remaining(&before, "ADA", 5.).is_err());
        let after = Balances::from([("ADA".into(), (5., 0.))]);
        assert!(unchanged(&before, &after));
        before.insert("ADA".into(), (2., 1.));
        assert!(!unchanged(&before, &after));
        assert!(remaining(&after, "ADA", 3.).is_err());
    }
}
