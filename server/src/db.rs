use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

pub async fn connect_and_migrate(database_url: Option<&str>) -> (Option<PgPool>, Option<String>) {
    let Some(url) = database_url else {
        let msg = "DATABASE_URL tanımlı değil — geçici bellek modunda çalışılıyor.".to_string();
        tracing::warn!("{msg}");
        return (None, Some(msg));
    };

    let mut last_err = String::new();
    for attempt in 1..=5 {
        match PgPoolOptions::new().max_connections(10).connect(url).await {
            Ok(pool) => {
                if let Err(e) = sqlx::migrate!("./migrations").run(&pool).await {
                    let msg = format!("PostgreSQL migration hatası: {e}");
                    tracing::error!("{msg}");
                    return (None, Some(msg));
                }
                tracing::info!("PostgreSQL bağlantısı ve şema migrasyonu başarılı.");
                return (Some(pool), None);
            }
            Err(e) => {
                last_err = format!("PostgreSQL bağlantı hatası (deneme {attempt}/5): {e}");
                tracing::warn!("{last_err}");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        }
    }

    tracing::error!("{last_err}");
    (None, Some(last_err))
}
