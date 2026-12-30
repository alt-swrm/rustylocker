//! Reads the text in pictures with a model on this server (Ollama), as jobs.
//!
//! A reading takes minutes, so an app hands a picture in, asks for the result later and may
//! close meanwhile. One picture is read at a time. The server knows nothing about receipts:
//! picture in, text out.
//!
//! This is the one place where user data is here unencrypted. It is only ever in memory: never
//! on disk, never in the log. A picture is dropped once it is read, a text when the app deletes
//! the job or after a day, and a restart forgets everything.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State, rejection::BytesRejection},
    http::StatusCode,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};

use crate::{
    AppState,
    auth::{Device, Session},
    error::ApiError,
};

/// Largest picture.
pub const MAX_PICTURE: usize = 10 << 20;
/// Unfinished jobs of one account.
const MAX_OPEN: usize = 20;
/// Finished jobs of one account; the oldest make room.
const MAX_FINISHED: usize = 100;
/// All pictures in memory together.
const MAX_MEMORY: usize = 256 << 20;
const KEEP_TEXT: Duration = Duration::from_secs(24 * 3600);
const MAX_WAIT: u64 = 120;
const MAX_READING: Duration = Duration::from_secs(20 * 60);
/// Largest answer of the model.
const MAX_ANSWER: usize = 1 << 20;

/// Where the model runs.
#[derive(Clone)]
pub struct ReaderConfig {
    /// Ollama's address, `http://` only: it belongs on the same machine or container network.
    pub url: String,
    pub model: String,
    pub threads: u32,
}

#[derive(Clone, PartialEq)]
enum Status {
    Waiting,
    Reading,
    Done(String),
    /// A stable code for the app.
    Failed(&'static str),
}

struct Job {
    /// Counts up: first come, first served.
    number: u64,
    user: i64,
    device: i64,
    /// Bytes of the picture.
    size: usize,
    /// When it was handed in, then when its reading began.
    since: Instant,
    /// Taken out when the reading starts.
    picture: Option<Bytes>,
    status: Status,
    finished: Option<Instant>,
    /// Ends the reading when the job is deleted.
    cancel: Arc<Notify>,
}

impl Job {
    fn open(&self) -> bool {
        self.finished.is_none()
    }
}

#[derive(Default)]
struct Jobs {
    last_number: u64,
    /// Bytes of the picture being read, which is no longer in its job.
    reading: usize,
    by_id: HashMap<String, Job>,
}

impl Jobs {
    fn view(&self, user: i64, id: &str) -> Option<JobView> {
        let job = self.by_id.get(id).filter(|j| j.user == user)?;
        let mut view = JobView { state: "waiting", position: None, text: None, error: None };
        match &job.status {
            Status::Waiting => {
                let before = self.by_id.values().filter(|j| j.open() && j.number < job.number);
                view.position = Some(before.count());
            }
            Status::Reading => view.state = "reading",
            Status::Done(text) => {
                view.state = "done";
                view.text = Some(text.clone());
            }
            Status::Failed(code) => {
                view.state = "failed";
                view.error = Some(code);
            }
        }
        Some(view)
    }

    fn submit(&mut self, user: i64, device: i64, id: String, picture: Bytes) -> Result<(), ApiError> {
        let open = self.by_id.values().filter(|j| j.user == user && j.open()).count();
        let memory: usize = self.by_id.values().filter_map(|j| j.picture.as_ref()).map(Bytes::len).sum();
        if open >= MAX_OPEN || memory + self.reading + picture.len() > MAX_MEMORY {
            return Err(ApiError::TooManyJobs);
        }
        self.last_number += 1;
        self.by_id.insert(
            id,
            Job {
                number: self.last_number,
                user,
                device,
                size: picture.len(),
                since: Instant::now(),
                picture: Some(picture),
                status: Status::Waiting,
                finished: None,
                cancel: Arc::default(),
            },
        );
        Ok(())
    }

    /// The next picture to read.
    fn next(&mut self) -> Option<(String, Bytes, Arc<Notify>)> {
        let (id, job) = self
            .by_id
            .iter_mut()
            .filter(|(_, j)| j.status == Status::Waiting)
            .min_by_key(|(_, j)| j.number)?;
        let picture = job.picture.take()?;
        job.status = Status::Reading;
        job.since = Instant::now();
        self.reading = picture.len();
        Some((id.clone(), picture, job.cancel.clone()))
    }

    /// Unfinished jobs in the order they are read, of one user or of everyone.
    fn queue(&self, user: Option<i64>) -> Vec<Queued> {
        let mut open: Vec<_> = self.by_id.values().filter(|j| j.open()).collect();
        open.sort_unstable_by_key(|j| j.number);
        open.into_iter()
            .enumerate()
            .filter(|(_, j)| user.is_none_or(|u| u == j.user))
            .map(|(before, j)| {
                let waiting = j.status == Status::Waiting;
                Queued {
                    number: j.number,
                    user: j.user,
                    device: j.device,
                    username: None,
                    device_name: None,
                    size: j.size,
                    state: if waiting { "waiting" } else { "reading" },
                    position: waiting.then_some(before),
                    seconds: j.since.elapsed().as_secs(),
                }
            })
            .collect()
    }

    fn finish(&mut self, id: &str, status: Status, now: Instant) {
        self.reading = 0;
        let Some(job) = self.by_id.get_mut(id) else { return }; // deleted meanwhile
        job.status = status;
        job.finished = Some(now);
        let user = job.user;
        let mut finished: Vec<_> = self
            .by_id
            .iter()
            .filter(|(_, j)| j.user == user && !j.open())
            .map(|(id, j)| (j.number, id.clone()))
            .collect();
        finished.sort_unstable();
        for (_, id) in finished.iter().rev().skip(MAX_FINISHED) {
            self.by_id.remove(id);
        }
    }

    fn expire(&mut self, now: Instant) {
        self.by_id.retain(|_, j| j.finished.is_none_or(|at| now.duration_since(at) < KEEP_TEXT));
    }

    fn remove(&mut self, which: impl Fn(&str, &Job) -> bool) {
        self.by_id.retain(|id, job| {
            let gone = which(id, job);
            if gone {
                // Remembered even if the reading only just starts.
                job.cancel.notify_one();
            }
            !gone
        });
    }
}

pub struct Reader {
    config: Option<ReaderConfig>,
    http: reqwest::Client,
    jobs: Mutex<Jobs>,
    /// Bumped with every change to a job, for the requests that wait for one.
    changed: watch::Sender<u64>,
    wake: Notify,
    stopping: watch::Sender<bool>,
}

impl Reader {
    /// Starts reading in the background, unless there is no model.
    pub fn start(config: Option<ReaderConfig>) -> Result<Arc<Self>, reqwest::Error> {
        let reader = Arc::new(Self {
            config: config.map(|c| ReaderConfig { url: c.url.trim_end_matches('/').to_owned(), ..c }),
            // Straight to the model, never through a proxy from the environment.
            http: reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_secs(5)).build()?,
            jobs: Mutex::default(),
            changed: watch::channel(0).0,
            wake: Notify::new(),
            stopping: watch::channel(false).0,
        });
        if let Some(config) = reader.config.clone() {
            tokio::spawn(reader.clone().work(config));
        }
        Ok(reader)
    }

    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap()
    }

    pub fn is_on(&self) -> bool {
        self.config.is_some()
    }

    fn config(&self) -> Result<&ReaderConfig, ApiError> {
        self.config.as_ref().ok_or(ApiError::NotFound)
    }

    fn notify(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Ends waiting requests, so that a graceful shutdown does not wait for them.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }

    /// Forgets the jobs of an account that is deleted or locked out.
    pub fn remove_user(&self, user: i64) {
        self.jobs().remove(|_, j| j.user == user);
        self.notify();
    }

    async fn work(self: Arc<Self>, config: ReaderConfig) {
        loop {
            self.jobs().expire(Instant::now());
            let next = self.jobs().next();
            let Some((id, picture, cancel)) = next else {
                tokio::select! {
                    () = self.wake.notified() => {}
                    () = tokio::time::sleep(Duration::from_secs(60)) => {} // to expire
                }
                continue;
            };
            self.notify();
            let started = Instant::now();
            // Dropping the request closes the connection, which makes Ollama stop.
            let status = tokio::select! {
                read = tokio::time::timeout(MAX_READING, self.read(&config, picture)) => match read {
                    Ok(Ok(text)) => Status::Done(text),
                    Ok(Err(code)) => Status::Failed(code),
                    Err(_) => {
                        tracing::warn!("reading a picture took too long");
                        Status::Failed("timeout")
                    }
                },
                () = cancel.notified() => Status::Failed("cancelled"),
            };
            if matches!(status, Status::Done(_)) {
                tracing::info!("read a picture in {} s", started.elapsed().as_secs());
            }
            self.jobs().finish(&id, status, Instant::now());
            self.notify();
        }
    }

    /// Never logs what was read, only what went wrong.
    async fn read(&self, config: &ReaderConfig, picture: Bytes) -> Result<String, &'static str> {
        #[derive(Deserialize)]
        struct Answer {
            message: Message,
        }
        #[derive(Deserialize)]
        struct Message {
            content: String,
        }
        #[derive(Deserialize)]
        struct Problem {
            error: String,
        }
        let request = serde_json::json!({
            "model": config.model,
            "stream": false,
            "keep_alive": "5m",
            // Ollama by itself uses only the fast cores of a mixed processor.
            "options": { "num_thread": config.threads, "temperature": 0, "num_ctx": 12288, "num_predict": 4000 },
            // The words GLM-OCR was trained with.
            "messages": [{
                "role": "user", "content": "Text Recognition:", "images": [BASE64_STANDARD.encode(&picture)],
            }],
        });
        drop(picture);
        let sent = self.http.post(format!("{}/api/chat", config.url)).json(&request).send().await;
        drop(request);
        let mut response = sent.map_err(|error| {
            tracing::warn!(error = %error.without_url(), "the reader does not answer");
            "unavailable"
        })?;
        let status = response.status();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "unavailable")? {
            if body.len() + chunk.len() > MAX_ANSWER {
                tracing::warn!("the reader's answer is too long");
                return Err("unreadable");
            }
            body.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let problem = serde_json::from_slice(&body).map_or(String::new(), |p: Problem| p.error);
            let problem: String = problem.chars().filter(|c| !c.is_control()).take(200).collect();
            tracing::warn!(%status, problem, "the reader refused a picture");
            // Without the model, or out of memory, it isn't the picture's fault.
            return Err(if status.is_server_error() || status == StatusCode::NOT_FOUND { "unavailable" } else { "unreadable" });
        }
        let text = serde_json::from_slice::<Answer>(&body).map_err(|_| "unreadable")?.message.content;
        if text.trim().is_empty() { Err("unreadable") } else { Ok(text) }
    }

    /// Whether Ollama answers and has the model.
    async fn ready(&self, config: &ReaderConfig) -> bool {
        #[derive(Deserialize)]
        struct Tags {
            models: Vec<Model>,
        }
        #[derive(Deserialize)]
        struct Model {
            name: String,
        }
        let request = self.http.get(format!("{}/api/tags", config.url)).timeout(Duration::from_secs(3));
        let Ok(response) = request.send().await else { return false };
        let Ok(tags) = response.json::<Tags>().await else { return false };
        tags.models.iter().any(|m| m.name == config.model || m.name.strip_suffix(":latest") == Some(&config.model))
    }
}

#[derive(Serialize)]
pub struct Info {
    model: String,
    /// The model can be used now.
    ready: bool,
    /// Unfinished jobs of everyone.
    waiting: usize,
}

pub async fn info(State(state): State<AppState>, _: Device) -> Result<Json<Info>, ApiError> {
    let config = state.reader.config()?;
    let ready = state.reader.ready(config).await;
    let waiting = state.reader.jobs().by_id.values().filter(|j| j.open()).count();
    Ok(Json(Info { model: config.model.clone(), ready, waiting }))
}

#[derive(Serialize)]
pub struct Submitted {
    id: String,
}

fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

pub async fn submit(
    State(state): State<AppState>,
    device: Device,
    picture: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<Submitted>), ApiError> {
    state.reader.config()?;
    let picture = picture.map_err(|rejection| match rejection.status() {
        StatusCode::PAYLOAD_TOO_LARGE => ApiError::TooLarge,
        _ => ApiError::Invalid("bad_request"),
    })?;
    if !is_picture(&picture) {
        return Err(ApiError::Invalid("not_a_picture"));
    }
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(ApiError::internal)?;
    let id = hex::encode(id);
    state.reader.jobs().submit(device.user.id, device.id, id.clone(), picture)?;
    state.reader.wake.notify_one();
    Ok((StatusCode::ACCEPTED, Json(Submitted { id })))
}

#[derive(Serialize, PartialEq)]
pub struct JobView {
    /// `waiting`, `reading`, `done` or `failed`.
    state: &'static str,
    /// How many are read before this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// `unavailable`, `timeout` or `unreadable`.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
}

#[derive(Deserialize)]
pub struct JobQuery {
    /// Seconds to wait for a change; 0 answers at once.
    #[serde(default)]
    wait: u64,
}

pub async fn job(
    State(state): State<AppState>,
    device: Device,
    Path(id): Path<String>,
    Query(query): Query<JobQuery>,
) -> Result<Json<JobView>, ApiError> {
    let mut changed = state.reader.changed.subscribe();
    let mut stopping = state.reader.stopping.subscribe();
    let look = || state.reader.jobs().view(device.user.id, &id).ok_or(ApiError::NotFound);
    let first = look()?;
    if query.wait == 0 || first.state == "done" || first.state == "failed" {
        return Ok(Json(first));
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(query.wait.min(MAX_WAIT));
    loop {
        tokio::select! {
            result = changed.changed() => result.map_err(ApiError::internal)?,
            () = tokio::time::sleep_until(deadline) => return Ok(Json(look()?)),
            _ = stopping.wait_for(|stop| *stop) => return Ok(Json(look()?)),
        }
        let now = look()?;
        if now != first {
            return Ok(Json(now));
        }
    }
}

/// Forgets a job, and stops it if it is being read. A missing one is fine.
pub async fn delete(
    State(state): State<AppState>,
    device: Device,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.reader.config()?;
    state.reader.jobs().remove(|i, j| i == id && j.user == device.user.id);
    state.reader.notify();
    Ok(StatusCode::NO_CONTENT)
}

/// An unfinished job as the web page shows it. Without the job's id, which is what an app
/// fetches the text with, and without anything from the picture.
#[derive(Serialize)]
pub struct Queued {
    number: u64,
    #[serde(skip)]
    user: i64,
    #[serde(skip)]
    device: i64,
    /// Only for administrators.
    #[serde(skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    /// Only for one's own jobs, while the device is signed in.
    #[serde(skip_serializing_if = "Option::is_none")]
    device_name: Option<String>,
    size: usize,
    /// `waiting` or `reading`.
    state: &'static str,
    /// How many are read before this one, anyone's.
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<usize>,
    /// How long it has been in this state.
    seconds: u64,
}

/// For the web page: whether pictures are read here, and whether that works now.
#[derive(Serialize)]
pub struct WebInfo {
    /// `None` when reading is off.
    model: Option<String>,
    ready: bool,
}

pub async fn web_info(State(state): State<AppState>, _: Session) -> Json<WebInfo> {
    Json(match state.reader.config() {
        Ok(config) => WebInfo { model: Some(config.model.clone()), ready: state.reader.ready(config).await },
        Err(_) => WebInfo { model: None, ready: false },
    })
}

/// For the web page: the user's own unfinished jobs, or everyone's for an administrator.
pub async fn queue(State(state): State<AppState>, session: Session) -> Result<Json<Vec<Queued>>, ApiError> {
    state.reader.config()?;
    let me = session.user;
    let mut queue = state.reader.jobs().queue((!me.is_admin).then_some(me.id));
    if queue.is_empty() {
        return Ok(Json(queue));
    }
    let devices: HashMap<i64, String> = sqlx::query_as("SELECT id, name FROM devices WHERE user_id = ?")
        .bind(me.id)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .collect();
    let users: HashMap<i64, String> = if me.is_admin {
        sqlx::query_as("SELECT id, username FROM users").fetch_all(&state.db).await?.into_iter().collect()
    } else {
        HashMap::new()
    };
    for job in &mut queue {
        job.username = users.get(&job.user).cloned();
        job.device_name = devices.get(&job.device).cloned();
    }
    Ok(Json(queue))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(len: usize) -> Bytes {
        Bytes::from(vec![0; len])
    }

    #[test]
    fn texts_are_kept_for_a_day_and_not_without_end() {
        let mut jobs = Jobs::default();
        let start = Instant::now();
        for i in 0..=MAX_FINISHED {
            jobs.submit(1, 1, format!("{i}"), picture(1)).unwrap();
            let (id, ..) = jobs.next().unwrap();
            jobs.finish(&id, Status::Done("x".into()), start);
        }
        assert!(jobs.view(1, "0").is_none(), "the oldest makes room");
        assert_eq!(jobs.by_id.len(), MAX_FINISHED);
        jobs.submit(1, 1, "open".into(), picture(1)).unwrap();
        jobs.expire(start + KEEP_TEXT - Duration::from_secs(1));
        assert_eq!(jobs.by_id.len(), MAX_FINISHED + 1);
        jobs.expire(start + KEEP_TEXT);
        assert_eq!(jobs.by_id.keys().collect::<Vec<_>>(), ["open"]);
    }

    #[test]
    fn pictures_in_memory_are_limited_for_everyone_together() {
        let mut jobs = Jobs::default();
        let full = MAX_MEMORY / MAX_PICTURE;
        for i in 0..full {
            jobs.submit(i as i64, 1, format!("{i}"), picture(MAX_PICTURE)).unwrap();
        }
        assert!(matches!(jobs.submit(99, 1, "x".into(), picture(MAX_PICTURE)), Err(ApiError::TooManyJobs)));
        // The one being read still counts, until it is done.
        let (id, ..) = jobs.next().unwrap();
        assert!(jobs.submit(99, 1, "x".into(), picture(MAX_PICTURE)).is_err());
        jobs.finish(&id, Status::Failed("timeout"), Instant::now());
        jobs.submit(99, 1, "x".into(), picture(MAX_PICTURE)).unwrap();
    }
}
