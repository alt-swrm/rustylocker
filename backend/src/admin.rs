//! User management, for administrators.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};

use crate::{
    AppState,
    auth::{self, Admin},
    error::{ApiError, Body},
    validate,
};

#[derive(Serialize, sqlx::FromRow)]
pub struct UserRow {
    id: i64,
    username: String,
    is_admin: bool,
    disabled: bool,
    quota_bytes: Option<i64>,
    created_at: i64,
    devices: i64,
    #[sqlx(skip)]
    used_bytes: u64,
}

pub async fn list_users(
    State(state): State<AppState>,
    Admin(_): Admin,
) -> Result<Json<Vec<UserRow>>, ApiError> {
    let mut users: Vec<UserRow> = sqlx::query_as(
        "SELECT u.id, u.username, u.is_admin, u.disabled, u.quota_bytes, u.created_at,
                (SELECT COUNT(*) FROM devices d WHERE d.user_id = u.id) AS devices
         FROM users u ORDER BY u.username",
    )
    .fetch_all(&state.db)
    .await?;
    for user in &mut users {
        user.used_bytes = state.store.usage(user.id).await?;
    }
    Ok(Json(users))
}

#[derive(Deserialize)]
pub struct NewUser {
    username: String,
    password: String,
    #[serde(default)]
    is_admin: bool,
    quota_bytes: Option<i64>,
}

pub async fn create_user(
    State(state): State<AppState>,
    Admin(_): Admin,
    Body(input): Body<NewUser>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let username = validate::username(&input.username)?;
    validate::password(&input.password)?;
    let quota = validate_quota(input.quota_bytes)?;
    let hash = auth::hash_password(&state, input.password).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, password_hash, is_admin, quota_bytes)
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(username)
    .bind(hash)
    .bind(input.is_admin)
    .bind(quota)
    .fetch_one(&state.db)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => ApiError::Conflict("username_taken"),
        _ => error.into(),
    })?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "id": id }))))
}

fn validate_quota(quota: Option<i64>) -> Result<Option<i64>, ApiError> {
    match quota {
        Some(q) if q < 0 => Err(ApiError::Invalid("invalid_quota")),
        other => Ok(other),
    }
}

/// Each field that is present is changed. `quota_bytes: null` removes the limit.
#[derive(Deserialize)]
pub struct UserUpdate {
    is_admin: Option<bool>,
    disabled: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    quota_bytes: Option<Option<i64>>,
    password: Option<String>,
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(d).map(Some)
}

pub async fn update_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<i64>,
    Body(input): Body<UserUpdate>,
) -> Result<StatusCode, ApiError> {
    let demoting_self = id == admin.id && (input.is_admin == Some(false) || input.disabled == Some(true));
    if demoting_self {
        return Err(ApiError::Conflict("cannot_demote_self"));
    }
    let hash = match input.password {
        Some(password) => {
            validate::password(&password)?;
            Some(auth::hash_password(&state, password).await?)
        }
        None => None,
    };
    let mut tx = state.db.begin().await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = ?)")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    if let Some(is_admin) = input.is_admin {
        sqlx::query("UPDATE users SET is_admin = ? WHERE id = ?")
            .bind(is_admin)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(disabled) = input.disabled {
        sqlx::query("UPDATE users SET disabled = ? WHERE id = ?")
            .bind(disabled)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if disabled {
            sqlx::query("DELETE FROM sessions WHERE user_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    if let Some(quota) = input.quota_bytes {
        sqlx::query("UPDATE users SET quota_bytes = ? WHERE id = ?")
            .bind(validate_quota(quota)?)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(hash) = hash {
        // Ends web sign-ins; app tokens stay valid until their devices are revoked.
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(hash)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM sessions WHERE user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if input.disabled == Some(true) {
        state.reader.remove_user(id);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes the user, their devices and every file they stored.
pub async fn delete_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if id == admin.id {
        return Err(ApiError::Conflict("cannot_delete_self"));
    }
    let done = sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    state.reader.remove_user(id);
    state.store.remove_user(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
