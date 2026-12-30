# Windows ve web tarama karşılaştırması · 30 Aralık 2026

## Model paketi

Her iki uygulamada aynı girdiyle yapılan kontrolde stop riski, Fast-Riser, 15 dakikalık getiri, yukarı ve aşağı olasılıkları, dönüş riski, sıralama ve Meta Gate çıktıları aynıydı. Web testinde bu değerler sayısal referans olarak saklanır. Paket özetleri [manifestte](model-manifest-20261230.json).

Dört yürüyen doğrulama penceresinden geçen V6 Stop Risk paketi etkin. 849 fırsat örneğinde AUC 0,8419’dan 0,8431’e, ortalama hassasiyet 0,4703’ten 0,4808’e çıktı. Brier 0,0734’ten 0,0727’ye indi. %16 risk sınırında 748 kabulde 40 stop etiketi yerine 750 kabulde 41 stop etiketi görüldü. Bu etiketler emir sonucu değildir. Son dönem ikinci değerlendirmede tekrar kullanıldı. Bağımsız ileri dönem performansı ve kârlılık henüz bilinmiyor.

Fast-Riser için mevcut web modeli iki platformda da kullanılıyor. Fırsat testinde en yüksek puanlı %5'in isabeti Windows’un önceki modeliyle %13,95, web modeliyle %25,58 oldu. Genel grupta web modelinin Brier hatası 0,2024’ten 0,2046’ya yükseldi.

İlk eğitim turundaki sekiz aday arka planda aynı girdilerle puanlanır. Sonuçları emir veya işlem boyutu belirlemez. Web’de 0011 ve 0012 geçişleri uygulama başlangıcında çalışır. Yeni tahminlerin karşılaştırmaları ml_forecasts_15m.comparison alanındadır. Windows’ta opp_research klasöründeki ml_challenger arşivlerinde tutulur. On beş dakikalık son fiyat tek başına süre içindeki tepe ve dipleri ölçmeye yetmez.

## Paper ve tarama

Başarı oranı ve kâr faktörü Windows gibi son 200 satış kaydından hesaplanır. Kısmi satışlar dahildir. Net portföy sonucu ise tüm bakiyeyi içerir. Bu nedenle son 200 kapanış ve açık pozisyonların toplamı, tüm zamanların net sonucundan farklı olabilir.

Sembol listesi Binance TR kaynaklıdır. Tarama bütçesi 8 likidite, 6 fırsat ve 2 rotasyon adayıdır. Güncel tarama havuzu, 180 saniye ve teknik mum kapanış yaşı sınırlarına bağlıdır. Momentum 5 saniye arayla örneklenir. H60 girdileri uygunsa doğrudan teknik kayıttan gelir.

Geçmişler ortak değildir. Windows yerel dosyalarını, web PostgreSQL kullanır. Her ikisi de kendi saatindeki fiyatları ve derinliği işler. Web gölge deneyi, bağımsız 1.000 TL V4 gözlemidir. Windows deney ligleri ve geçmişi taşınmaz. Sistemler arasında emir veya portföy senkronizasyonu yapılmaz.
