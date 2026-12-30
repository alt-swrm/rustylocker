use std::{env, net::SocketAddr, path::PathBuf, time::Duration};

use rustylocker::{AppState, Config, ReaderConfig, app};
use tracing_subscriber::EnvFilter;

type Error = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), Error> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();

    let listen: SocketAddr = env_or("RL_LISTEN", "127.0.0.1:8490").parse()?;
    let data = PathBuf::from(env_or("RL_DATA", "data"));
    let cookie_secure: bool = env_or("RL_COOKIE_SECURE", "false").parse()?;
    let trust_proxy: bool = env_or("RL_TRUST_PROXY", "false").parse()?;
    let max_file_mb: u64 = env_or("RL_MAX_FILE_MB", "1024").parse()?;

    let reader = match env_or("RL_READER_URL", "") {
        url if url.is_empty() => None,
        url if url.starts_with("http://") => Some(ReaderConfig {
            url,
            model: env_or("RL_READER_MODEL", "glm-ocr"),
            threads: env_or("RL_READER_THREADS", "6").parse()?,
        }),
        _ => return Err("RL_READER_URL must start with http://".into()),
    };
    if let Some(reader) = &reader {
        tracing::info!("reading pictures with {} at {}", reader.model, reader.url);
    }

    let state = AppState::open(Config {
        data: &data,
        cookie_secure,
        trust_proxy,
        max_file: max_file_mb << 20,
        reader,
    })
    .await?;

    let db = state.db().clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            if let Err(error) = sqlx::query("DELETE FROM sessions WHERE expires_at <= unixepoch()")
                .execute(&db)
                .await
            {
                tracing::warn!(%error, "could not remove expired sessions");
            }
        }
    });

    let reporting = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            reporting.report_failures();
        }
    });

    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!("listening on http://{listen}, data in {}", data.display());
    let stopping = state.clone();
    let service = app(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            shutdown().await;
            stopping.stop();
        })
        .await?;
    state.report_all_failures();
    state.db().close().await;
    Ok(())
}

fn env_or(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_owned())
}

async fn shutdown() {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
