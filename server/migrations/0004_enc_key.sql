-- Ayarlar şifreleme anahtarının redeploy'lar arası kalıcı tutulması için meta tablosu
CREATE TABLE IF NOT EXISTS app_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
