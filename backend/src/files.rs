//! The app-facing file API under `/api/v1`, one endpoint per `RemoteStore` operation.
//! Paths are the app's own; the first segment is its namespace and nothing here knows which
//! apps exist.

use axum::{
    Json,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use tokio_util::io::ReaderStream;

use crate::{
    AppState,
    auth::Device,
    error::ApiError,
    store::{Entry, RelPath},
};

pub async fn list_root(state: State<AppState>, device: Device) -> Result<Json<Vec<Entry>>, ApiError> {
    list(state, device, Path(String::new())).await
}

pub async fn list(
    State(state): State<AppState>,
    device: Device,
    Path(path): Path<String>,
) -> Result<Json<Vec<Entry>>, ApiError> {
    let path = RelPath::parse(&path)?;
    Ok(Json(state.store.list(device.user.id, &path).await?))
}

pub async fn get(
    State(state): State<AppState>,
    device: Device,
    Path(path): Path<String>,
) -> Result<Response, ApiError> {
    let path = RelPath::parse(&path)?;
    let (file, len) = state.store.open_file(device.user.id, &path).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, len.to_string()),
        ],
        Body::from_stream(ReaderStream::new(file)),
    )
        .into_response())
}

/// Replaces the file, or with `If-None-Match: *` creates it only if it is missing
/// (412 if it exists).
pub async fn put(
    State(state): State<AppState>,
    device: Device,
    Path(path): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, ApiError> {
    let path = RelPath::parse(&path)?;
    let create_only = headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == b"*");
    let quota = device.user.quota_bytes.map(|q| q.max(0) as u64);
    state
        .store
        .write(device.user.id, quota, &path, body.into_data_stream(), create_only)
        .await?;
    changed(&state, &device, &path).await?;
    Ok(if create_only { StatusCode::CREATED } else { StatusCode::NO_CONTENT })
}

/// Deletes a file or a directory with everything in it; deleting what is missing succeeds.
pub async fn delete(
    State(state): State<AppState>,
    device: Device,
    Path(path): Path<String>,
) -> Result<StatusCode, ApiError> {
    let path = RelPath::parse(&path)?;
    if state.store.delete(device.user.id, &path).await? {
        changed(&state, &device, &path).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Creates a directory and its parents.
pub async fn make_dir(
    State(state): State<AppState>,
    device: Device,
    Path(path): Path<String>,
) -> Result<StatusCode, ApiError> {
    let path = RelPath::parse(&path)?;
    state.store.make_dir(device.user.id, &path).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn changed(state: &AppState, device: &Device, path: &RelPath) -> Result<(), ApiError> {
    match path.folder() {
        Some(folder) => state.changes.record(&state.db, device.user.id, folder, device.id).await,
        None => Ok(()),
    }
}

#[derive(Serialize)]
pub struct Account {
    username: String,
    device_id: i64,
    used_bytes: u64,
    quota_bytes: Option<i64>,
}

/// Who the token belongs to; apps use it to check a connection.
pub async fn account(State(state): State<AppState>, device: Device) -> Result<Json<Account>, ApiError> {
    Ok(Json(Account {
        used_bytes: state.store.usage(device.user.id).await?,
        username: device.user.username,
        device_id: device.id,
        quota_bytes: device.user.quota_bytes,
    }))
}
