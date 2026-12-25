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
