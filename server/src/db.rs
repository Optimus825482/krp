use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

pub async fn connect_and_migrate(database_url: Option<&str>) -> Option<PgPool> {
    let Some(url) = database_url else {
        tracing::warn!("DATABASE_URL tanımlı değil — geçici bellek modunda çalışılıyor.");
        return None;
    };

    match PgPoolOptions::new()
        .max_connections(10)
        .connect(url)
        .await
    {
        Ok(pool) => {
            if let Err(e) = sqlx::migrate!("./migrations").run(&pool).await {
                tracing::error!("PostgreSQL migration hatası: {e}");
                return None;
            }
            tracing::info!("PostgreSQL bağlantısı ve şema migrasyonu başarılı.");
            Some(pool)
        }
        Err(e) => {
            tracing::error!("PostgreSQL bağlantı hatası: {e}");
            None
        }
    }
}
