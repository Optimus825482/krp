# Windows ↔ Web / Mobil PWA Eşleştirme Teslim Raporu

Tarih: 27 Aralık 2026  
Hedef depo: `D:\PROJECTS\binance-tr-web` (HEAD: `ccf9e15` üzerine yerel değişiklikler; commit/push/dağıtım yapılmadı)  
Referans depo: `D:\PROJECTS\binance-tr-app` (salt-okunur, değiştirilmedi)

## Doğrulama Özeti

| Kontrol | Komut | Sonuç |
|---|---|---|
| İstemci birim testleri | `cd web && node --test tests/*.test.mjs` | **28 geçti, 0 başarısız** (`225ms`) |
| Üretim derlemesi & PWA | `cd web && npm run build` | **0 uyarı, 0 hata** (`2.92s`, `vite v7.3.8`, `PWA v2.0.0`, `15` precache girdisi; `/^\/api\//` → `NetworkOnly`) |
| Sunucu birim testleri | `cd server && cargo test --locked --quiet` | **99 geçti, 0 başarısız, 3 atlandı** (`2.04s`, 3 test geçici `DATABASE_URL` gerektirir) |
| Fark hijyeni | `git diff --check` | **Çıkış kodu 0** (temiz) |

> **Sınır:** Geçici test PostgreSQL sunucusu verilmediği için 3 `#[ignore]` sunucu testi çalıştırılmadı. Canlı tarayıcıda aynı anonim veriyle yan yana Windows ↔ web ekran görüntüleri, gerçek telefon donanım testi ve `docs/web-pwa-kontrol-*` betiklerinin son build üzerinde tekrar koşumu ortam sınırı nedeniyle bu teslimde çalıştırılmadı.

## Görev ve K-01–K-07 Durum Tablosu

| Kimlik | Durum | Windows kaynağı | Web karşılığı | Test / Kanıt | Beklenen / Gözlenen | Kalan fark / Not |
|---|---|---|---|---|---|---|
| **P0-01** | geçti (birim + build) | `src/worker.rs` | `web/src/store.ts`, `App.tsx`, `Desk.tsx`, `tradeRequests.ts`, `BinanceTrView.tsx` | `tradeRequests.test.mjs` (18 toplam istemci testi içinde offline, `reconciling`, `!reconciled`, `accountError`, `accountVerified: false`, HTTP 200 error testleri) | Çevrimdışı / doğrulanmamış hesapta **0 POST**; `accountData` + `accountSeq` tek işlemde güncellenir; çıkış/offline sonrası geç yanıt reddedilir | `late-check.mjs`, `exact.mjs` son derlemede yeniden koşturulacak |
| **P0-02** | geçti (birim + HTTP guard) | `src/worker.rs` | `server/src/trade_requests.rs`, `market.rs`, `main.rs`, `web/src/tradeRequests.ts`, `BinanceTrView.tsx` | `sell_http_pending_202_reconciles_to_200_and_allows_new_request_id`, `order_fill_status_distinguishes_order_vs_position_remaining`, `resolve_pending_sale_distinguishes_auto_exit_and_missing_manual_record`, `tradeRequests.test.mjs` (`401/403/404/408/429/503`, `NEW`/`PARTIALLY_FILLED`, `4 gerçekleşti, emirde kalan 0, pozisyonda kalan 6`) | Stop silinmeden önce `trade_requests` yazılır; manuel satışta eksik kayıt `Err(...)` döner; salt-okunur `GET /api/tr/requests/{id}` yeni emir kilidinden ayrıdır; sonuç bandı `!tr?.configured` dışındadır | Gerçek süreç kesintisiyle PostgreSQL kurtarma testi açık |
| **P0-03** | geçti (kod + build) | `src/rotation_dialog.rs`, `src/worker/rotation.rs` | `web/src/components/RotationConfirmDialog.tsx`, `store.ts`, `App.tsx`, `OpportunityView.tsx`, `ChartView.tsx`, `BinanceTrView.tsx` | `npm run build` + `tradeRequests.test.mjs` | Elit Fırsat, OpportunityView, ChartView ve Binance TR tek ortak `<RotationConfirmDialog />` önizlemesini kullanır; iptal/Escape = 0 POST, hesap değişiminde yeniden onay ister | — |
| **P0-04** | geçti (birim) | `src/main.rs:5645-5650` | `server/src/scanner.rs`, `desktop.rs`, `paper.rs`, `SymbolsView.tsx` | `symbol_exempt_and_ban_precedence_with_normalization`, `resolve_mode_prioritizes_hard_ban_and_normalizes_symbols` | Sabit yasak ve kullanıcı yasağı muafiyetten önceliklidir; `paper.rs` soğuma atlama + `+1.0` puan SL uygular; `SymbolsView` Pump ön filtresi `muaf`ı hariç tutar | — |
| **P1-01** | geçti (birim + build) | `src/tech.rs:607`, `src/chart.rs` | `web/src/components/ChartView.tsx`, `web/src/lib/technicalAnalysis.ts` | `tests/technicalChart.test.mjs` (5/5) | `1/2/4` düzenleri (`1m`, `1m+5m`, `1m+5m+15m+1h`, tekli `4h`), `SubChartPane` dahil her panelde kendi mumlarından göstergeler ve giriş/stop çizgileri, tam ekran, zoom/pan, `AbortController` | Görsel tarayıcı kontrolü açık |
| **P1-02** | geçti (kod + build) | `src/main.rs:8165-8227` | `web/src/components/SymbolsView.tsx` | `npm run build` | `HIZ/FLAG/H1` ve `Pump adayları` + `Marj %` (`muaf` hariç) görünür; liste filtresi paper girişlerini değiştirmez | API'de `dd30`, `EMA20>50 (15m)`, `5m yeşil` alanları olmadığından FLAG proxy alanlarıyla çalışıyor |
| **P1-03** | geçti (birim + build) | `src/main.rs:10532`, `src/exit_radar.rs` | `web/src/components/BinanceTrView.tsx`, `ExitRadarPanel.tsx`, `alertsCore.ts` | `tests/alerts.test.mjs` (4/4) | Gerçek **Çift Grafik** modu (`Grafik + Scanner AI` korundu) ve paper'dan izole gerçek hesap **Çıkış Radarı** eklendi; kapanan pozisyonun uyarısı temizlenir | Görsel tarayıcı kontrolü açık |
| **P1-04** | geçti (birim + build) | `src/main.rs:4734,4911,21479,21613` | `web/src/components/M1BurstAlert.tsx`, `SettingsView.tsx`, `alertsCore.ts`, `BinanceTrView.tsx` | `tests/alerts.test.mjs` (4/4) | Ayrı olay, 60sn dedupe, süre sayacı, `%50`/`%100` serbest TRY, açık önizleme + onaylı tekil `POST /api/tr/buy` (rotasyon yapmaz), bildirim izni reddi fallback'i | — |
| **P1-05** | geçti (birim + build) | `src/reports_page.rs`, `src/ml_models.rs` | `server/src/reports.rs`, `server/src/main.rs`, `web/src/components/ReportsMlView.tsx`, `xlsxExport.ts` | `reports.rs` birim testleri + `tests/reportsExport.test.mjs` (4/4, `2001` satır OOXML) | `/api/reports/paper` & `/api/reports/ml` kalıcı PostgreSQL'den sayfalar (`UTC+3`, kararlı sıralama, `day`/`symbol`/`badge`/`pnl`/`outcome` filtreleri, bekleyenler başarı paydasından hariç, `all=true` CSV/Excel aktarımı) | Gerçek PostgreSQL ile `2001` satır entegrasyon koşumu açık |
| **P1-06** | geçti (CSS + build) | — | `web/src/index.css`, `TechnicalView.tsx`, `ChartView.tsx`, `SettingsView.tsx`, `BinanceTrView.tsx` | `npm run build` | `overflow-x: clip` gizlemesi kaldırıldı; `flex-wrap`/`min-w-0` ile `%200` zoom kırpılması ve `44×44px` / `16px` yatay telefon kuralları uygulandı | Canlı cihaz/32px root font görsel doğrulaması açık |
| **K-01** | denenmedi (görsel) | `src/main.rs` | `Desk.tsx`, `App.tsx`, `index.css` | `npm run build` | Sekme sırası, `F5`/`R`/`Space` çevrimdışı koruması, `ML Takip` drift uyarısı ve PiP destek dışı açıklaması mevcut | Karşılıklı Windows/web ekran görüntüleri açık |
| **K-02** | geçti (birim + kod) | `src/opportunity_page.rs` | `server/src/opportunity.rs`, `OpportunityView.tsx` | `sort_opportunities_orders_by_v6_allow_then_score_desc`, `quarter_hour_vol_mult_dampens_first_minute`, `rank_and_meta_adjustments_match_windows` | `qh_vol_mult`, `market_breadth_up_pct < 35` (`-6`), `meta_soft_veto` (`< 0.12`), `Short Liq` öncelikli sıralama ve `80+` tümünü göster mevcut | Aynı sabit girdiyle Windows ↔ web sayısal diff tablosu açık |
| **K-03** | geçti (birim + build) | `src/main.rs::render_technical_tab` | `TechnicalView.tsx`, `technicalAnalysis.ts` | `tests/technicalChart.test.mjs` (5/5) | Eksik veriler `—` olarak gösteriliyor; sinyal yorumu, duvarlar, derinlik, `AbortController` mevcut | Aynı mum/defterle canlı karşılaştırma açık |
| **K-04** | denenmedi | `src/scanner_ai.rs` | `ScannerAiView.tsx` | — | Hata bandı ve silme onayı eklendi | Sahte servis/ses izni/gizlilik testi açık |
| **K-05** | geçti (birim) | `src/opp_paper.rs` | `server/src/paper.rs`, `PaperView.tsx`, `EntryGateSettings.tsx` | `closed_trades_preserve_beyond_120_and_track_total` | `round_trip_cost_pct`, `EntryGateSettings` çapraz doğrulama, çevrimdışı `postAction` kilidi ve `10K Sıfırla` onayı mevcut | Aynı işlem dizisiyle Windows ↔ web karşılaştırması açık |
| **K-06** | geçti (build) | — | `web/vite.config.ts` | `dist/sw.js` (`NetworkOnly`) | `/^\/api\//` yanıtları SW cache'ine yazılmıyor | Gerçek cihaz kurulum/güncelleme testi açık |
| **K-07** | denenmedi (cihaz) | — | `web/src/index.css` | — | CSS kuralları eklendi | Fiziksel telefon/ekran okuyucu testi açık |

## Yeni / Öne Çıkan Dosyalar
- `server/src/reports.rs` (yeni kalıcı sayfalama ve rapor özet modülü)
- `web/src/components/RotationConfirmDialog.tsx` (yeni ortak rotasyon önizleme ve onay modalı)
- `web/src/components/ExitRadarPanel.tsx` & `M1BurstAlert.tsx` & `alertsCore.ts` (yeni gerçek hesap çıkış radarı ve M1 patlama uyarısı)
- `web/src/lib/technicalAnalysis.ts` & `web/src/lib/xlsxExport.ts`
- `web/tests/tradeRequests.test.mjs`, `reportsExport.test.mjs`, `alerts.test.mjs`, `technicalChart.test.mjs`
