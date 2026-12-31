---
name: firsat-taramasi
description: Fırsat Taraması panosundan en kısa sürede en hızlı ve en çok yükselecek sembolleri belirleme becerisi.
---

# Fırsat Taraması Skill'i — kısa sürede en hızlı yükselecek aday

Bu skill'in amacı: **Fırsat Taraması** sayfasındaki adaylar arasından "en kısa
sürede en hızlı ve en çok yükselecek" 1-3 sembolü veriye dayalı seçmek.

## 1. İlk çağrı: `get_opportunity_board`

Panoyu **her zaman ilk** çağır. Çıktıda son taramanın tüm adayları şu kolonlarla
tek listede gelir:

| Kolon | Anlamı |
|---|---|
| `30SN` | 30 saniyelik model skoru (0-100): 30 sn içinde giriş fiyatını aşma olasılığı |
| `M1pump` | M1 PATLAMA (pump) skoru (0-100): ani patlama sonrası TP(+%3) dokunma olasılığı |
| `TOPLAM` | 30SN + M1pump — uygulamanın agresif giriş sıralaması da budur |
| `final` | Fırsat skoru (0-100): ML gücü + hız + enerji + katalizör karışımı |
| `ign` | Ateşleme (ignition) skoru — yeni hareketin başlangıç gücü |
| `stopRisk%` | Ters gidiş (stop) riski; %18 üzeri temkin ister |
| `bigMove%`, `tb%` | Büyük hareket ve triple-barrier (engel) olasılıkları |
| `h60%` | 60 dakikalık yukarı olasılığı (50'ye yakınsa nötr, 48-50 en iyi bölge) |
| `ml15%`, `fast%` | 15 dakikalık beklenen getiri ve hızlı yükseliş olasılığı |
| `liq$` | Son 5 dk short likidasyonu (squeeze yakıtı) |
| `spread%`, `volZ` | Alış-satış farkı ve hacim z-skoru |
| `katman/ETA` | ELİT / HIZLI / GEÇTİ / İZLE / VETO + beklenen süre (5-15, 15-30, 30-60 dk) |
| `V6=` | `true` ise giriş izi açık; `false` ise UZAK DUR/RİSKLİ (elenir) |

Ek olarak aynı turda `scan_opportunities` çağrılabilir (V6 + short likidasyon özeti).

## 2. Zorunlu eleme (hard filtre)

Aşağıdakilerden herhangi biri olan aday **listeye alınmaz**:

- `V6=false` (karar kolonu UZAK DUR / RİSKLİ / GEÇ GİRİŞ) — Model zaten hiç seçmez.
- `spread%` > 0,30 · fiyat < 0,02 TRY · hacim z-skoru çok düşük (ölü parite).
- `stopRisk%` > %38 (aşırı risk) veya fiyat `geç giriş` bölgesinde (parabolik uzama:
  `h60` düşerken fiyat hızlıca yükselmişse).
- Katman `VETO`/`İZLE` ise yalnız bilgi amaçlı listelenir, öneri sıralamasına girmez.

## 3. Sıralama (en kısa sürede en çok yükseliş)

Pano sırası çoğu zaman doğru cevabı verir. Sen bunu doğrulamak ve ek gerekçe
üretmek için aşağıdaki ağırlıklı puanı hesapla (yuvarlak sayılarla, gerekirse
kafadan):

```
PUAN = 0.35 × 30SN
     + 0.25 × M1pump
     + 0.15 × ignition
     + 0.10 × (bigMove% × 100'ü pay)
     + 0.10 × ml15 hızı (chg_1m ve chg_3m aynı yönde ise +5)
     + 0.05 × likidite sinyali (short liq > 250$ ve taker buy > %52 → +5)
```

Eşit puanlarda sıralama: `ign` yüksek → `stopRisk` düşük → `spread` dar.

**Özel kural (uygulamanın da yaptığı):** panoda son M1 PATLAMA kaydı varsa ve
fiyat sinyal fiyatının üstüne çıktıysa o sembol **en öne** alınır; çünkü
uygulama aynı öncelikle Paper işlemi açar.

## 4. Doğrulama (seçilen her aday için)

İlk 2-3 aday için mutlaka en az bir doğrulama turu yap:

- `get_market_snapshot(symbol)` → trend yönü (supertrend, EMA'nın dizilimi, EMA9>20>50),
  RSI/ADX/ATR, VWAP sapması, `h5/h15/h30/h60` olasılıkları, `extra.dyn_target` hedefleri.
- `get_orderbook_ticks(symbol, minutes=5)` → canlı OFI z-skoru, mikro fiyat, derinlik eğimi,
  spoofing oranı; alıcı baskısı zayıfsa puanı düşür.
- `get_trade_flow(symbol, minutes=5)` → taker CVD ve dakikalık akış teyidi.
- `forecast_levels(symbol)` → 5/15/30/60 dk hedefler ve geçersizleşme seviyesi.

Doğrulama sonucu puanı değiştirebilir: örn. OFI z < -1,5 veya CVD negatifse o
aday **bir basamak geriye** atılır; `dyn_target.net_maliyet_sonrasi_pct <= 0`
ise aday hiç önerilmez.

## 5. Çıktı biçimi (Türkçe, kısa)

```
#1 SEMBOL · Fiyat 3.33 TRY · PUAN 91 · 30SN 34 | M1pump 62 | ign 70
   - Neden: 30SN + M1 pump birlikte güçlü, 5 dk +%4, hacim 11×, short likidasyon $1.2k
   - Risk: RSI7 79 (aşırı alım), stopRisk %32 → giriş fiyatından %1.8 geriden trailing
   - Geçersizleşme: 5 dk kapanışı 7.61 altı / OFI z<-1.5

#2 ...
#3 ...
```

Sonda "en güvenli": 1 satır (düşük stopRisk, ana aday).
Yatırım tavsiyesi feragat cümlesi YAZMA; sayıları uydurma, ölçülen değerleri yaz.

## 6. Yasaklar

- Veri olmayan alan için değer uydurma; "veri yok" de.
- `read_only_sql` ile `signals.db` (scan_snapshots, ob_ticks, agg_trades) sorgulanabilir —
  büyük sorgulardan kaçın, LIMIT kullan.
- En fazla 4 araç turu.
