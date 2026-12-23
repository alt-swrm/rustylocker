//! Two kinds of sign-in: the web UI uses a cookie session, apps use a per-device bearer token.

use std::sync::LazyLock;

use argon2::{Argon2, PasswordHasher, PasswordVerifier, password_hash::phc::PasswordHash};
use axum::{
    extract::{FromRequestParts, Request},
    http::{HeaderMap, HeaderValue, Method, Uri, header, request::Parts},
    middleware::Next,
    response::Response,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use crate::{
    AppState,
    client::ClientIp,
    error::ApiError,
    limiter::{PER_ACCOUNT, PER_ADDRESS},
};

const COOKIE: &str = "rl_session";
pub const SESSION_SECONDS: i64 = 30 * 24 * 3600;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
    pub quota_bytes: Option<i64>,
}

/// Signed in to the web UI.
pub struct Session {
    pub user: User,
    pub token: String,
}

pub struct Admin(pub User);

/// An app install, authenticated by its bearer token.
pub struct Device {
    pub id: i64,
    pub user: User,
}

impl FromRequestParts<AppState> for Session {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let token = session_token(&parts.headers).ok_or(ApiError::Unauthenticated)?;
        let user: User = sqlx::query_as(
            "SELECT u.id, u.username, u.is_admin, u.quota_bytes
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ? AND s.expires_at > unixepoch() AND u.disabled = 0",
        )
        .bind(hash_token(&token))
        .fetch_optional(&state.db)
        .await?
        .ok_or(ApiError::Unauthenticated)?;
        Ok(Self { user, token })
    }
}

impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let Session { user, .. } = Session::from_request_parts(parts, state).await?;
        if !user.is_admin {
            return Err(ApiError::Forbidden("admin_only"));
        }
        Ok(Self(user))
    }
}

impl FromRequestParts<AppState> for Device {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        #[derive(sqlx::FromRow)]
        struct Row {
            device_id: i64,
            last_seen_at: i64,
            #[sqlx(flatten)]
            user: User,
        }
        let token = bearer_token(&parts.headers).ok_or(ApiError::Unauthenticated)?;
        let row: Row = sqlx::query_as(
            "SELECT d.id AS device_id, d.last_seen_at, u.id, u.username, u.is_admin, u.quota_bytes
             FROM devices d JOIN users u ON u.id = d.user_id
             WHERE d.token_hash = ? AND u.disabled = 0",
        )
        .bind(hash_token(token))
        .fetch_optional(&state.db)
        .await?
        .ok_or(ApiError::Unauthenticated)?;
        // Coarse, so that a sync's many requests do not each write to the database.
        if row.last_seen_at < now() - 300 {
            sqlx::query("UPDATE devices SET last_seen_at = unixepoch() WHERE id = ?")
                .bind(row.device_id)
                .execute(&state.db)
                .await?;
        }
        Ok(Self {
            id: row.device_id,
            user: row.user,
        })
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value.to_owned())
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub fn new_token() -> Result<String, ApiError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(ApiError::internal)?;
    Ok(hex::encode(bytes))
}

/// Starts a web session and returns the cookie that carries it.
pub async fn start_session(state: &AppState, user_id: i64) -> Result<HeaderValue, ApiError> {
    let token = new_token()?;
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, unixepoch() + ?)",
    )
    .bind(hash_token(&token))
    .bind(user_id)
    .bind(SESSION_SECONDS)
    .execute(&state.db)
    .await?;
    cookie(state, &token, SESSION_SECONDS)
}

pub async fn end_session(db: &SqlitePool, token: &str) -> Result<(), ApiError> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
        .bind(hash_token(token))
        .execute(db)
        .await?;
    Ok(())
}

pub fn cookie(state: &AppState, token: &str, max_age: i64) -> Result<HeaderValue, ApiError> {
    let secure = if state.cookie_secure { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
        .parse()
        .map_err(ApiError::internal)
}

pub async fn hash_password(state: &AppState, password: String) -> Result<String, ApiError> {
    let _permit = state.hashing.acquire().await.map_err(ApiError::internal)?;
    tokio::task::spawn_blocking(move || hash_blocking(&password))
        .await
        .map_err(ApiError::internal)?
}

fn hash_blocking(password: &str) -> Result<String, ApiError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(ApiError::internal)
}

/// With no stored hash, still does the work, so timing does not reveal whether a user exists.
pub async fn verify_password(
    state: &AppState,
    password: String,
    stored: Option<String>,
) -> Result<bool, ApiError> {
    static DUMMY: LazyLock<String> =
        LazyLock::new(|| hash_blocking("no such user").expect("hash a constant"));

    let _permit = state.hashing.acquire().await.map_err(ApiError::internal)?;
    tokio::task::spawn_blocking(move || {
        let known = stored.is_some();
        let encoded = stored.unwrap_or_else(|| DUMMY.clone());
        let hash = PasswordHash::new(&encoded).map_err(ApiError::internal)?;
        let matches = Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok();
        Ok(matches && known)
    })
    .await
    .map_err(ApiError::internal)?
}

/// Checks a username and password, rate-limited per client address and per account. Returns the user's id.
pub async fn check_credentials(
    state: &AppState,
    ip: ClientIp,
    username: &str,
    password: String,
) -> Result<i64, ApiError> {
    const REJECTED: ApiError = ApiError::Forbidden("wrong_credentials");
    let address = format!("address:{ip}");
    // The address first: once it is blocked, it can no longer use up an account's attempts or
    // add usernames to the log.
    state
        .limiter
        .attempt(&address, PER_ADDRESS)
        .inspect_err(|_| state.failures.blocked(ip))?;
    let Ok(username) = crate::validate::username(username) else {
        state.failures.failed("(invalid)", ip);
        return Err(REJECTED);
    };
    let failed = || state.failures.failed(&username, ip);
    if crate::validate::password(&password).is_err() {
        failed();
        return Err(REJECTED);
    }
    let key = format!("login:{username}");
    state.limiter.attempt(&key, PER_ACCOUNT).inspect_err(|_| failed())?;
    let account: Option<(i64, String)> =
        sqlx::query_as("SELECT id, password_hash FROM users WHERE username = ? AND disabled = 0")
            .bind(&username)
            .fetch_optional(&state.db)
            .await?;
    let (id, hash) = account.unzip();
    if !verify_password(state, password, hash).await? {
        failed();
        return Err(REJECTED);
    }
    state.limiter.reset(&key);
    // Not a reset, or signing in to one account would allow endless guesses at others.
    state.limiter.forgive(&address);
    id.ok_or(REJECTED)
}

/// Rejects cookie-authenticated writes that a browser sends on behalf of another site.
pub async fn require_same_origin(request: Request, next: Next) -> Result<Response, ApiError> {
    let read_only = matches!(*request.method(), Method::GET | Method::HEAD);
    if !read_only && !is_same_origin(request.headers()) {
        return Err(ApiError::Forbidden("cross_origin"));
    }
    Ok(next.run(request).await)
}

fn is_same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        // Browsers always send Origin on writes; command-line clients do not.
        return true;
    };
    let origin = origin.to_str().ok().and_then(|o| o.parse::<Uri>().ok());
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    match (origin.as_ref().and_then(Uri::authority), host) {
        (Some(authority), Some(host)) => authority.as_str() == host,
        _ => false,
    }
}
