//! Tells apps that another device changed something, so they can sync right away.
//!
//! Every change gets the next number from one server-wide counter, recorded per user,
//! top-level folder and device. An app asks "what changed since N?" and the request waits
//! (long-poll) until another device writes below one of the user's folders, or time runs out.
//! The server never looks inside the folders: it only reports their names.

use std::time::Duration;

use axum::{
    Json,
    extract::{Query, State},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::{Mutex, watch};

use crate::{AppState, auth::Device, error::ApiError};

/// Device id of changes made in the web UI.
pub const WEB: i64 = 0;
const MAX_WAIT: u64 = 120;

pub struct Changes {
    /// The newest number whose change is in the database.
    latest: watch::Sender<i64>,
    /// Makes numbering and saving one step, so a change is never saved after a higher one.
    writing: Mutex<()>,
    stopping: watch::Sender<bool>,
}

impl Changes {
    pub async fn load(db: &SqlitePool) -> Result<Self, sqlx::Error> {
        let latest: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) FROM folder_writes")
            .fetch_one(db)
            .await?;
        Ok(Self {
            latest: watch::channel(latest).0,
            writing: Mutex::new(()),
            stopping: watch::channel(false).0,
        })
    }

    pub async fn record(
        &self,
        db: &SqlitePool,
        user: i64,
        folder: &str,
        device: i64,
    ) -> Result<(), ApiError> {
        let _writing = self.writing.lock().await;
        let seq = *self.latest.borrow() + 1;
        sqlx::query(
            "INSERT INTO folder_writes (user_id, folder, device_id, seq) VALUES (?, ?, ?, ?)
             ON CONFLICT (user_id, folder, device_id) DO UPDATE SET seq = excluded.seq",
        )
        .bind(user)
        .bind(folder)
        .bind(device)
        .bind(seq)
        .execute(db)
        .await?;
        self.latest.send_replace(seq);
        Ok(())
    }

    /// Ends waiting requests, so that a graceful shutdown does not wait for them.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }
}

#[derive(Deserialize)]
pub struct ChangesQuery {
    since: Option<i64>,
    /// Seconds to wait for a change; 0 answers at once.
    #[serde(default)]
    wait: u64,
}

#[derive(Serialize, Debug)]
pub struct ChangesReply {
    /// Pass as `since` next time.
    cursor: i64,
    /// Top-level folders that other devices changed since `since`.
    folders: Vec<String>,
}

pub async fn changes(
    State(state): State<AppState>,
    device: Device,
    Query(query): Query<ChangesQuery>,
) -> Result<Json<ChangesReply>, ApiError> {
    let mut latest = state.changes.latest.subscribe();
    let mut stopping = state.changes.stopping.subscribe();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(query.wait.min(MAX_WAIT));
    loop {
        let cursor = *latest.borrow_and_update();
        let Some(since) = query.since else {
            return Ok(Json(ChangesReply { cursor, folders: Vec::new() }));
        };
        let folders: Vec<String> = if since > cursor {
            // The counter went back (a restored or new database): report every folder.
            sqlx::query_scalar(
                "SELECT DISTINCT folder FROM folder_writes WHERE user_id = ? ORDER BY folder",
            )
            .bind(device.user.id)
            .fetch_all(&state.db)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT DISTINCT folder FROM folder_writes
                 WHERE user_id = ? AND seq > ? AND device_id <> ? ORDER BY folder",
            )
            .bind(device.user.id)
            .bind(since)
            .bind(device.id)
            .fetch_all(&state.db)
            .await?
        };
        if !folders.is_empty() {
            return Ok(Json(ChangesReply { cursor, folders }));
        }
        tokio::select! {
            changed = latest.changed() => changed.map_err(ApiError::internal)?,
            _ = tokio::time::sleep_until(deadline) => {
                return Ok(Json(ChangesReply { cursor, folders }));
            }
            _ = stopping.wait_for(|stop| *stop) => {
                return Ok(Json(ChangesReply { cursor, folders }));
            }
        }
    }
}
