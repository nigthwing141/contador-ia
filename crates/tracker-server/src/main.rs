use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;
use tower_http::trace::TraceLayer;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use tracker_collectors::{default_brain_dir, spawn_antigravity_watcher, sync_antigravity_dir};
use tracker_core::TrackerDb;
use tracker_server::routes::build_router;
use tracker_server::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let db_path = std::env::var("TRACKER_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data/usage.db"));
    let bind_raw = std::env::var("TRACKER_BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8090".into());
    let addr: SocketAddr = bind_raw.parse()?;

    if !addr.ip().is_loopback() {
        anyhow::bail!(
            "Seguridad: TRACKER_BIND_ADDR debe ser localhost/127.0.0.1 (recibido: {addr})"
        );
    }

    let db = TrackerDb::connect(&db_path).await?;
    let brain_dir = default_brain_dir();

    if let Some(dir) = &brain_dir {
        if let Err(err) = sync_antigravity_dir(&db, dir).await {
            warn!("Error en escaneo inicial de Antigravity: {err}");
        }
        spawn_antigravity_watcher(db.clone(), dir.clone());

        let db_bg = db.clone();
        let dir_bg = dir.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            loop {
                interval.tick().await;
                if let Err(err) = sync_antigravity_dir(&db_bg, &dir_bg).await {
                    warn!("Error en sincronización periódica de Antigravity: {err}");
                }
            }
        });
    }

    let app = build_router(AppState { db, brain_dir }).layer(TraceLayer::new_for_http());
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!("Contador IA escuchando en http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}
