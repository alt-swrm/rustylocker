//! App installs: an app signs in once with username and password and keeps only the token.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};

use crate::{
    AppState,
    auth::{self, Device, Session},
    client::ClientIp,
    error::{ApiError, Body},
    validate,
};

#[derive(Deserialize)]
pub struct SignIn {
    username: String,
    password: String,
    /// Shown in the device list, e.g. "RustyBucket on Pixel 8".
    device_name: String,
}

#[derive(Serialize)]
pub struct Token {
    token: String,
    device_id: i64,
}

pub async fn sign_in(
    State(state): State<AppState>,
    ip: ClientIp,
    Body(input): Body<SignIn>,
) -> Result<(StatusCode, Json<Token>), ApiError> {
    let name = validate::device_name(&input.device_name)?;
    let user = auth::check_credentials(&state, ip, &input.username, input.password).await?;
    let token = auth::new_token()?;
    let device_id: i64 = sqlx::query_scalar(
        "INSERT INTO devices (user_id, name, token_hash) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(user)
    .bind(name)
    .bind(auth::hash_token(&token))
    .fetch_one(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(Token { token, device_id })))
}

/// Ends this device's access; its files stay.
pub async fn sign_out(State(state): State<AppState>, device: Device) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM devices WHERE id = ?")
        .bind(device.id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, sqlx::FromRow)]
pub struct DeviceInfo {
    id: i64,
    name: String,
    created_at: i64,
    last_seen_at: i64,
}

pub async fn list(
    State(state): State<AppState>,
    session: Session,
) -> Result<Json<Vec<DeviceInfo>>, ApiError> {
    Ok(Json(
        sqlx::query_as(
            "SELECT id, name, created_at, last_seen_at FROM devices
             WHERE user_id = ? ORDER BY last_seen_at DESC",
        )
        .bind(session.user.id)
        .fetch_all(&state.db)
        .await?,
    ))
}

pub async fn revoke(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let done = sqlx::query("DELETE FROM devices WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(session.user.id)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
