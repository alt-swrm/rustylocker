//! The web UI's own account endpoints: first-run setup, sign-in, and what a user sees of
//! their own storage.

use axum::{
    Json,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use crate::{
    AppState,
    auth::{self, Session, User},
    changes::WEB,
    client::ClientIp,
    error::{ApiError, Body},
    store::{FolderUsage, RelPath},
    validate,
};

#[derive(Serialize)]
pub struct Status {
    setup_required: bool,
}

pub async fn status(State(state): State<AppState>) -> Result<Json<Status>, ApiError> {
    let setup_required = sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM users)")
        .fetch_one(&state.db)
        .await?;
    Ok(Json(Status { setup_required }))
}

#[derive(Deserialize)]
pub struct Credentials {
    username: String,
    password: String,
}

/// Creates the administrator. Works only while there are no users at all.
pub async fn setup(
    State(state): State<AppState>,
    Body(input): Body<Credentials>,
) -> Result<Response, ApiError> {
    let username = validate::username(&input.username)?;
    validate::password(&input.password)?;
    if !status(State(state.clone())).await?.setup_required {
        return Err(ApiError::Conflict("already_set_up"));
    }
    let hash = auth::hash_password(&state, input.password).await?;
    // One statement, so two simultaneous requests cannot both create an administrator.
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, password_hash, is_admin)
         SELECT ?, ?, 1 WHERE NOT EXISTS (SELECT 1 FROM users) RETURNING id",
    )
    .bind(username)
    .bind(hash)
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::Conflict("already_set_up"))?;
    signed_in(&state, id, StatusCode::CREATED).await
}

pub async fn login(
    State(state): State<AppState>,
    ip: ClientIp,
    Body(input): Body<Credentials>,
) -> Result<Response, ApiError> {
    let id = auth::check_credentials(&state, ip, &input.username, input.password).await?;
    signed_in(&state, id, StatusCode::OK).await
}

async fn signed_in(state: &AppState, id: i64, status: StatusCode) -> Result<Response, ApiError> {
    let cookie = auth::start_session(state, id).await?;
    let user: User =
        sqlx::query_as("SELECT id, username, is_admin, quota_bytes FROM users WHERE id = ?")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
    let user = WebUser { user, has_reader: state.reader.is_on() };
    Ok((status, [(header::SET_COOKIE, cookie)], Json(user)).into_response())
}

pub async fn logout(State(state): State<AppState>, session: Session) -> Result<Response, ApiError> {
    auth::end_session(&state.db, &session.token).await?;
    let expired = auth::cookie(&state, "", 0)?;
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, expired)]).into_response())
}

#[derive(Serialize)]
struct WebUser {
    #[serde(flatten)]
    user: User,
    /// Whether this server reads pictures, so whether there is a queue to show.
    has_reader: bool,
}

#[derive(Serialize)]
pub struct Me {
    #[serde(flatten)]
    user: WebUser,
    used_bytes: u64,
}

pub async fn me(State(state): State<AppState>, session: Session) -> Result<Json<Me>, ApiError> {
    Ok(Json(Me {
        used_bytes: state.store.usage(session.user.id).await?,
        user: WebUser { user: session.user, has_reader: state.reader.is_on() },
    }))
}

#[derive(Deserialize)]
pub struct PasswordChange {
    current: String,
    new: String,
}

/// Signs out the user's other web sessions; app tokens stay valid.
pub async fn change_password(
    State(state): State<AppState>,
    session: Session,
    ip: ClientIp,
    Body(input): Body<PasswordChange>,
) -> Result<StatusCode, ApiError> {
    validate::password(&input.new)?;
    auth::check_credentials(&state, ip, &session.user.username, input.current).await?;
    let hash = auth::hash_password(&state, input.new).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash)
        .bind(session.user.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token_hash <> ?")
        .bind(session.user.id)
        .bind(auth::hash_token(&session.token))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn folders(
    State(state): State<AppState>,
    session: Session,
) -> Result<Json<Vec<FolderUsage>>, ApiError> {
    Ok(Json(state.store.folders(session.user.id).await?))
}

/// Deletes a top-level folder (an app's data); the apps notice through the change feed.
pub async fn delete_folder(
    State(state): State<AppState>,
    session: Session,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    let path = RelPath::parse(&name)?;
    let Some(folder) = path.folder().filter(|_| !name.contains('/')) else {
        return Err(ApiError::Invalid("invalid_path"));
    };
    if !state.store.delete(session.user.id, &path).await? {
        return Err(ApiError::NotFound);
    }
    state.changes.record(&state.db, session.user.id, folder, WEB).await?;
    Ok(StatusCode::NO_CONTENT)
}
