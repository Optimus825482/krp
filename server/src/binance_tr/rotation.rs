use super::*;
use futures_util::{stream, StreamExt, TryStreamExt};
use std::time::Duration;

type Balances = HashMap<String, (f64, f64)>;

fn balances(body: &Value) -> Result<Balances, String> {
    let rows = body
        .pointer("/data/accountAssets")
        .and_then(Value::as_array)
        .ok_or("Bakiye listesi alınamadı.")?;
    let mut result = Balances::new();
    for row in rows {
        let asset = row["asset"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Varlık kodu eksik.")?;
        let free = number(&row["free"])
            .filter(|x| *x >= 0.)
            .ok_or("Bakiye doğrulanamadı.")?;
        let locked = number(&row["locked"])
            .filter(|x| *x >= 0.)
            .ok_or("Kilitli bakiye doğrulanamadı.")?;
        if free + locked > 0. && result.insert(asset.into(), (free, locked)).is_some() {
            return Err("Tekrarlanan bakiye satırı.".into());
        }
    }
    if result.is_empty() {
        return Err("Kullanılabilir bakiye yok.".into());
    }
    Ok(result)
}

fn markets(body: &Value, target: &str) -> Result<HashMap<String, f64>, String> {
    let mut result = HashMap::new();
    let list = body
        .pointer("/data/list")
        .and_then(Value::as_array)
        .ok_or("Parite listesi alınamadı.")?;
    for row in list {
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
        let step = row["filters"]
            .as_array()
            .and_then(|fs| fs.iter().find(|f| f["filterType"] == "LOT_SIZE"))
            .and_then(|f| number(&f["stepSize"]))
            .filter(|s| *s > 0.);
        if let Some(step) = step {
            result.insert(base.to_owned(), step);
        }
    }
    if !result.contains_key(target) {
        return Err("Hedef TRY paritesi aktif değil. İşlem yapılmadı.".into());
    }
    Ok(result)
}

fn unchanged(before: &Balances, after: &Balances) -> bool {
    before.len() == after.len()
        && before.iter().all(|(k, (free, locked))| {
            after.get(k).is_some_and(|(actual, hold)| {
                *hold == 0. && (free + locked - actual).abs() <= 1e-10
            })
        })
}

fn remaining(bal: &Balances, asset: &str, original: f64) -> Result<f64, String> {
    let (free, locked) = bal.get(asset).copied().unwrap_or_default();
    if locked > 0. || free > original {
        return Err(format!("{asset} kalan bakiye doğrulanamadı."));
    }
    Ok(free)
}

pub async fn quick_rotate_buy(
    client: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    target_symbol: &str,
    live_prices: &HashMap<String, f64>,
) -> Result<String, String> {
    if api_key.trim().is_empty() || api_secret.trim().is_empty() {
        return Err("Binance TR anahtarları eksik.".into());
    }
    let symbol = to_tr_symbol(target_symbol);
    let target = symbol.strip_suffix("_TRY").ok_or("Geçersiz TRY hedefi.")?;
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
    let steps = markets(&catalog, target)?;
    let account = || async {
        balances(
            &signed_request(
                client,
                api_key,
                api_secret,
                false,
                "/open/v1/account/spot",
                &[],
            )
            .await?,
        )
    };
    let initial = account().await?;
    let mut sales = Vec::new();
    for (asset, (free, locked)) in &initial {
        if asset == "TRY" || asset == target {
            continue;
        }
        let price = live_prices
            .get(&format!("{asset}TRY"))
            .copied()
            .or_else(|| {
                Some(live_prices.get(&format!("{asset}USDT"))? * live_prices.get("USDTTRY")?)
            })
            .filter(|p| p.is_finite() && *p > 0.)
            .ok_or_else(|| format!("{asset} fiyatı doğrulanamadı."))?;
        if (free + locked) * price < 10. {
            continue;
        }
        let step = *steps
            .get(asset)
            .ok_or_else(|| format!("{asset} satış paritesi doğrulanamadı."))?;
        sales.push((asset.clone(), free + locked, price, step));
    }
    // TRY locked by a bid can belong to a market the user does not hold.
    let scan: Vec<_> = if initial.get("TRY").is_some_and(|x| x.1 > 0.) {
        steps.keys().cloned().collect()
    } else {
        initial
            .iter()
            .filter(|(_, b)| b.1 > 0.)
            .map(|(k, _)| k.clone())
            .collect()
    };
    let mut queries = stream::iter(scan)
        .map(|base| async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let sym = format!("{base}_TRY");
            let orders = list_open_orders(client, api_key, api_secret, Some(&sym)).await?;
            if orders
                .iter()
                .any(|o| o.order_id.is_empty() || to_tr_symbol(&o.symbol) != sym)
            {
                return Err("Açık emir kimliği doğrulanamadı.".to_string());
            }
            Ok(orders)
        })
        .buffer_unordered(3);
    let mut orders = Vec::new();
    while let Some(batch) = queries.try_next().await? {
        orders.extend(batch);
    }
    for ord in &orders {
        cancel_order(client, api_key, api_secret, &ord.symbol, &ord.order_id).await?;
    }
    for sym in orders
        .iter()
        .map(|o| &o.symbol)
        .collect::<std::collections::HashSet<_>>()
    {
        if !list_open_orders(client, api_key, api_secret, Some(sym))
            .await?
            .is_empty()
        {
            return Err(format!("{sym} iptali doğrulanamadı."));
        }
    }
    let mut current = account().await?;
    if !unchanged(&initial, &current) {
        return Err("Kilit çözülmedi veya portföy değişti. Satış yapılmadı.".into());
    }
    let mut sold = Vec::new();
    for (asset, qty, price, step) in &sales {
        let cash = current.get("TRY").map_or(0., |x| x.0);
        let pair = format!("{asset}_TRY");
        let receipt = limit_sell(client, api_key, api_secret, &pair, *qty, price * 0.996).await?;
        let id = integer(&receipt["data"]["orderId"])
            .filter(|n| *n > 0)
            .ok_or("Limit satış kimliği doğrulanamadı.")?
            .to_string();
        tokio::time::sleep(Duration::from_secs(2)).await;
        let open = || list_open_orders(client, api_key, api_secret, Some(&pair));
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
            .filter(|x| *x >= 0. && *x <= *qty)
            .ok_or("Dolum miktarı belirsiz.")?;
        if integer(&order["orderId"]).map(|v| v.to_string()) != Some(id)
            || order["symbol"] != pair
            || !matches!(integer(&order["status"]), Some(2 | 3 | 6))
            || integer(&order["side"]) != Some(1)
        {
            return Err(format!("{pair} limit satış sonucu doğrulanamadı."));
        }
        current = account().await?;
        let rest = remaining(&current, asset, *qty)?;
        if (rest + filled - qty).abs() >= *step {
            return Err(format!("{asset} dolum ile bakiye uyuşmuyor."));
        }
        if rest >= *step {
            market_sell(client, api_key, api_secret, &pair, rest).await?;
            for _ in 0..6 {
                tokio::time::sleep(Duration::from_millis(450)).await;
                current = account().await?;
                if remaining(&current, asset, *qty)? < *step {
                    break;
                }
            }
        }
        if remaining(&current, asset, *qty)? >= *step
            || current.get("TRY").is_none_or(|x| x.0 <= cash)
        {
            return Err(format!(
                "{asset} satışı doğrulanamadı. Yeni alış gönderilmedi."
            ));
        }
        sold.push(asset.as_str());
    }
    let final_balances = account().await?;
    if !unchanged(&current, &final_balances)
        || sales
            .iter()
            .any(|(asset, _, _, step)| final_balances.get(asset).is_some_and(|x| x.0 >= *step))
    {
        return Err("Hesap değişti. Yeni alış gönderilmedi.".into());
    }
    let spend = (final_balances.get("TRY").map_or(0., |x| x.0) * 0.992 * 100.).floor() / 100.;
    if spend < 15. {
        return Err("Yeterli serbest TRY yok.".into());
    }
    let buy = market_buy(client, api_key, api_secret, &symbol, spend).await?;
    if !integer(&buy["data"]["orderId"]).is_some_and(|id| id > 0) {
        return Err(UNCERTAIN_ORDER.into());
    }
    Ok(format!(
        "{symbol} için {spend:.2} TL alış emri iletildi. Satılanlar: {}",
        if sold.is_empty() {
            "yok".into()
        } else {
            sold.join(", ")
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
