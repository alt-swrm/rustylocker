mod accounts;
mod admin;
mod assets;
mod auth;
mod changes;
mod client;
mod devices;
mod error;
mod failures;
mod files;
mod limiter;
mod reader;
mod store;
mod validate;

use std::{path::Path, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{HeaderValue, header},
    middleware,
    routing::{delete, get, patch, post, put},
};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use tokio::sync::Semaphore;
use tower_http::{set_header::SetResponseHeaderLayer, trace::TraceLayer};

use changes::Changes;
use error::ApiError;
use failures::Failures;
use limiter::Limiter;
use reader::Reader;
pub use reader::ReaderConfig;
use store::Store;

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    db: SqlitePool,
    cookie_secure: bool,
    trust_proxy: bool,
    store: Arc<Store>,
    changes: Arc<Changes>,
    limiter: Arc<Limiter>,
    failures: Arc<Failures>,
    reader: Arc<Reader>,
    /// Argon2 is deliberately expensive; bound how many hashes run at once.
    hashing: Arc<Semaphore>,
}

pub struct Config<'a> {
    /// Holds `rustylocker.db`, `blobs/` and `tmp/`.
    pub data: &'a Path,
    pub cookie_secure: bool,
    /// Take client addresses from `X-Forwarded-For`. Only for a server that clients cannot
    /// reach except through a proxy, because otherwise they can make the address up.
    pub trust_proxy: bool,
    /// Largest single file, in bytes.
    pub max_file: u64,
    /// The model that reads pictures; without one, the server has no reader.
    pub reader: Option<ReaderConfig>,
}

impl AppState {
    /// Opens or creates the database and the file store.
    pub async fn open(config: Config<'_>) -> Result<Self, Error> {
        std::fs::create_dir_all(config.data)?;
        let options = SqliteConnectOptions::new()
            .filename(config.data.join("rustylocker.db"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        let db = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await?;
        sqlx::migrate!().run(&db).await?;
        Ok(Self {
            store: Arc::new(Store::open(config.data, config.max_file)?),
            changes: Arc::new(Changes::load(&db).await?),
            db,
            cookie_secure: config.cookie_secure,
            trust_proxy: config.trust_proxy,
            limiter: Arc::new(Limiter::default()),
            failures: Arc::default(),
            reader: Reader::start(config.reader)?,
            hashing: Arc::new(Semaphore::new(2)),
        })
    }

    pub fn db(&self) -> &SqlitePool {
        &self.db
    }

    /// Logs the repeated failed sign-ins whose collecting time is over. Call it regularly.
    pub fn report_failures(&self) {
        self.failures.report(failures::WINDOW);
    }

    /// Logs all that are still being collected, before the process ends.
    pub fn report_all_failures(&self) {
        self.failures.report(Duration::ZERO);
    }

    /// Ends waiting requests, so that a graceful shutdown does not wait for them.
    pub fn stop(&self) {
        self.changes.stop();
        self.reader.stop();
    }
}

pub fn app(state: AppState) -> Router {
    // For the web UI: cookie sessions, so writes must come from the same site.
    let web = Router::new()
        .route("/status", get(accounts::status))
        .route("/setup", post(accounts::setup))
        .route("/login", post(accounts::login))
        .route("/logout", post(accounts::logout))
        .route("/me", get(accounts::me))
        .route("/me/password", post(accounts::change_password))
        .route("/folders", get(accounts::folders))
        .route("/folders/{name}", delete(accounts::delete_folder))
        .route("/devices", get(devices::list))
        .route("/devices/{id}", delete(devices::revoke))
        .route("/reader", get(reader::web_info))
        .route("/reader/jobs", get(reader::queue))
        .route("/admin/users", get(admin::list_users).post(admin::create_user))
        .route(
            "/admin/users/{id}",
            patch(admin::update_user).delete(admin::delete_user),
        )
        .layer(middleware::from_fn(auth::require_same_origin));

    // For apps: bearer tokens, which a browser never sends on its own.
    let apps = Router::new()
        .route("/sign-in", post(devices::sign_in))
        .route("/sign-out", post(devices::sign_out))
        .route("/account", get(files::account))
        .route("/changes", get(changes::changes))
        .route("/list", get(files::list_root))
        .route("/list/", get(files::list_root))
        .route("/list/{*path}", get(files::list))
        .route(
            "/files/{*path}",
            get(files::get).put(files::put).delete(files::delete),
        )
        .route("/dirs/{*path}", put(files::make_dir))
        .route("/reader", get(reader::info))
        .route(
            "/reader/jobs",
            post(reader::submit).layer(DefaultBodyLimit::max(reader::MAX_PICTURE)),
        )
        .route("/reader/jobs/{id}", get(reader::job).delete(reader::delete))
        .layer(DefaultBodyLimit::disable());

    let api = Router::new()
        .merge(web)
        .nest("/v1", apps)
        .fallback(async || ApiError::NotFound)
        .method_not_allowed_fallback(async || ApiError::NotFound)
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    let fixed =
        |name, value| SetResponseHeaderLayer::overriding(name, HeaderValue::from_static(value));
    Router::new()
        .nest("/api", api)
        .fallback(assets::serve)
        .layer(fixed(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
             object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ))
        .layer(fixed(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(fixed(header::REFERRER_POLICY, "same-origin"))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
