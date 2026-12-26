# Crypto Scanner Pro — Web & PWA (Axum + PostgreSQL + React)

Masaüstü uygulamasının bağımsız, VPS üzerinde 7/24 çalışabilen, telefon ve masaüstüne kurulabilir **PWA** sürümü.

## Özellikler
- **Fırsat Taraması + Canlı Short Likidasyon WS:** Binance spot + Futures `!forceOrder@arr` ile 15 saniyede bir fırsat skorlaması.
- **5'li Hibrit Master ML + 268 Sembol DNA:** Rust içinde sıfır dış bağımlılıkla çalışan LightGBM çıkarımı.
- **10.000 TL Otonom Paper Portföy & Çıkış Radarı:** PostgreSQL üzerinde kalıcı, geliştirilmiş filtreli (pozitif ML15, mikro-fiyat/spread koruması, 30dk zarar cooldown, tepe kâr koruma).
- **Canlı Mum Grafiği:** TradingView `lightweight-charts` ile 1dk–4sa mumlar, EMA9/20 ve ML tahmin kartı.
- **VPS Güvenliği:** PIN girişi + HMAC-SHA256 `HttpOnly` oturum çerezi + IP brute-force koruması + Caddy otomatik HTTPS.

## Hızlı Başlatma (VPS / Docker Compose)
```bash
cp .env.example .env
# .env içinde APP_PIN ve SESSION_SECRET değerlerini değiştirin
docker compose up -d --build
```
Tarayıcıdan `https://alanadiniz.com` (veya `http://localhost:8080`) adresini açıp **"Ana Ekrana Ekle"** ile telefon/masaüstüne kurabilirsiniz.

## Emir ve stop güncellemesi

Sunucu ve PWA sürümlerini birlikte güncelleyin. Önceden açık bir tarayıcı sekmesinde eski sürüm görünüyorsa sayfayı yenileyin. Sunucu açılışta 0006 ve 0007 PostgreSQL geçişlerini çalıştırır. Geçiş öncesinde veritabanı yedeği alın.

**Eski akıllı stoplar yeniden kurulmalıdır.** Eski kayıtlar hesabı ve pozisyonu doğrulamaya yetmez. Uygulama bunları uyarıyla gösterir. Binance TR bölümünde ilgili açık pozisyonun miktarını ve giriş fiyatını kontrol edip istediğiniz BE ve TRL korumalarını ayrı ayrı yeniden kurun. Artık kullanılmayan kayıtları Akıllı Stop Günlüğü üzerinden kaldırabilirsiniz. Sonucu belirsiz bir satışta borsa teyidi gelene kadar ikinci satış gönderilmez.

Emir formu ve rotasyon isteklerinde her yeni işlem için benzersiz bir request_id zorunludur. Bağlantı kesilirse aynı işlem kimliği kullanılmalıdır. Bekleyen yanıtta borsa emir geçmişini kontrol edin. PostgreSQL tanımlanmamışsa tekrar koruması yalnız sunucu süreci boyunca geçerlidir ve akıllı stop kurulamaz. Yapılandırılmış veritabanına erişilemezse ilgili işlemler durdurulur.

Testler için web klasöründe Node 24 ile `node --test tests/tradeRequests.test.mjs` ve `npm run build` çalıştırın. Sunucu klasöründe `cargo test --locked` kullanın. PostgreSQL testlerini dahil etmek için DATABASE_URL değerini veritabanı oluşturma yetkili ayrı bir test sunucusuna yönlendirdikten sonra `cargo test --locked -- --include-ignored` çalıştırın.
