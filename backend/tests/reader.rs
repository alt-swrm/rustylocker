//! The reader's jobs, against an Ollama that is slow, down or answers nonsense.

use std::{
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use http_body_util::BodyExt;
use rustylocker::{AppState, Config, ReaderConfig, app};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower::ServiceExt;

const JPEG: &[u8] = b"\xff\xd8\xff";

/// What the fake Ollama saw. A picture is a JPEG start followed by what to do with it.
struct Fake {
    /// Pictures whose reading began, in order.
    begun: Mutex<Vec<String>>,
    /// How many connections were closed before the answer.
    dropped: Arc<Mutex<usize>>,
    /// Lets that many pictures named "slow…" finish.
    gate: Semaphore,
    request: Mutex<Value>,
}

struct OnDrop(Arc<Mutex<usize>>, bool);
impl Drop for OnDrop {
    fn drop(&mut self) {
        if !self.1 {
            *self.0.lock().unwrap() += 1;
        }
    }
}

async fn chat(State(fake): State<Arc<Fake>>, Json(mut body): Json<Value>) -> Response {
    let picture = body["messages"][0]["images"][0].take();
    let picture = BASE64_STANDARD.decode(picture.as_str().unwrap()).unwrap();
    let what = String::from_utf8_lossy(&picture[JPEG.len()..]).into_owned();
    *fake.request.lock().unwrap() = body;
    fake.begun.lock().unwrap().push(what.clone());
    let mut guard = OnDrop(fake.dropped.clone(), false);
    if what.starts_with("slow") {
        fake.gate.acquire().await.unwrap().forget();
    }
    guard.1 = true;
    match what.as_str() {
        "broken" => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "out of memory" }))).into_response(),
        "refused" => (StatusCode::BAD_REQUEST, Json(json!({ "error": "bad image" }))).into_response(),
        "no model" => (StatusCode::NOT_FOUND, Json(json!({ "error": "model not found" }))).into_response(),
        "nonsense" => "<html>hello</html>".into_response(),
        "empty" => Json(json!({ "message": { "content": " \n" } })).into_response(),
        "endless" => "x".repeat(2 << 20).into_response(),
        _ => Json(json!({ "message": { "role": "assistant", "content": format!("text of {what}") } })).into_response(),
    }
}

async fn fake_ollama() -> (String, Arc<Fake>) {
    let fake = Arc::new(Fake {
        begun: Mutex::default(),
        dropped: Arc::default(),
        gate: Semaphore::new(0),
        request: Mutex::default(),
    });
    let router = Router::new()
        .route("/api/chat", post(chat))
        .route("/api/tags", get(async || Json(json!({ "models": [{ "name": "glm-ocr:latest" }] }))))
        .layer(DefaultBodyLimit::disable())
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, fake)
}

struct Server {
    app: Router,
    state: AppState,
    dir: tempfile::TempDir,
}

impl Server {
    async fn new(url: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let reader = url.map(|url| ReaderConfig { url: format!("{url}/"), model: "glm-ocr".into(), threads: 3 });
        let config = Config { data: dir.path(), cookie_secure: false, trust_proxy: false, max_file: 1 << 20, reader };
        let state = AppState::open(config).await.unwrap();
        Self { app: app(state.clone()), state, dir }
    }

    async fn send(&self, headers: &[(&str, &str)], method: &str, path: &str, body: Vec<u8>) -> (u16, Value, String) {
        let mut request = Request::builder().method(method).uri(format!("/api{path}"));
        for (k, v) in headers {
            request = request.header(*k, *v);
        }
        let request = request.extension(ConnectInfo(SocketAddr::from(([192, 0, 2, 1], 5000))));
        let response = self.app.clone().oneshot(request.body(axum::body::Body::from(body)).unwrap()).await.unwrap();
        let cookie = response.headers().get(header::SET_COOKIE).map_or("", |c| c.to_str().unwrap());
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default(), cookie)
    }

    /// Creates the administrator; returns their cookie.
    async fn set_up(&self) -> String {
        let body = json!({ "username": "admin", "password": "test-password" }).to_string();
        self.send(&[("content-type", "application/json")], "POST", "/setup", body.into()).await.2
    }

    async fn sign_in(&self, username: &str) -> String {
        let body = json!({ "username": username, "password": "test-password", "device_name": "Test" }).to_string();
        let reply = self.send(&[("content-type", "application/json")], "POST", "/v1/sign-in", body.into()).await;
        format!("Bearer {}", reply.1["token"].as_str().unwrap())
    }

    async fn call(&self, token: &str, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
        let reply = self.send(&[("authorization", token)], method, &format!("/v1/reader{path}"), body.to_vec()).await;
        (reply.0, reply.1)
    }

    async fn submit(&self, token: &str, what: &str) -> String {
        let (status, reply) = self.call(token, "POST", "/jobs", &[JPEG, what.as_bytes()].concat()).await;
        assert_eq!(status, 202, "{reply}");
        reply["id"].as_str().unwrap().to_owned()
    }

    async fn job(&self, token: &str, id: &str) -> (u16, Value) {
        self.call(token, "GET", &format!("/jobs/{id}"), b"").await
    }

    /// Waits until the job is done or failed.
    async fn result(&self, token: &str, id: &str) -> Value {
        loop {
            let (status, job) = self.call(token, "GET", &format!("/jobs/{id}?wait=20"), b"").await;
            assert_eq!(status, 200);
            if job["state"] == "done" || job["state"] == "failed" {
                return job;
            }
        }
    }
}

async fn until(what: impl Fn() -> bool) {
    for _ in 0..500 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

#[tokio::test]
async fn pictures_are_read_one_at_a_time_in_order() {
    let (url, fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    s.set_up().await;
    let t = s.sign_in("admin").await;
    let (status, info) = s.call(&t, "GET", "", b"").await;
    assert_eq!((status, info), (200, json!({ "model": "glm-ocr", "ready": true, "waiting": 0 })));

    let a = s.submit(&t, "slow a").await;
    let b = s.submit(&t, "b").await;
    let c = s.submit(&t, "c").await;
    until(|| fake.begun.lock().unwrap().len() == 1).await;
    assert_eq!(s.job(&t, &a).await.1, json!({ "state": "reading" }));
    assert_eq!(s.job(&t, &b).await.1, json!({ "state": "waiting", "position": 1 }));
    assert_eq!(s.job(&t, &c).await.1, json!({ "state": "waiting", "position": 2 }));
    assert_eq!(s.call(&t, "GET", "", b"").await.1["waiting"], 3);

    fake.gate.add_permits(1);
    assert_eq!(s.result(&t, &c).await, json!({ "state": "done", "text": "text of c" }));
    assert_eq!(s.job(&t, &a).await.1["text"], "text of slow a");
    assert_eq!(s.job(&t, &b).await.1["text"], "text of b");
    assert_eq!(*fake.begun.lock().unwrap(), ["slow a", "b", "c"]);
    let request = fake.request.lock().unwrap().clone();
    assert_eq!(request["model"], "glm-ocr");
    assert_eq!(request["options"]["num_thread"], 3);
    assert_eq!(request["stream"], false);

    assert_eq!(s.call(&t, "DELETE", &format!("/jobs/{a}"), b"").await.0, 204);
    assert_eq!(s.call(&t, "DELETE", &format!("/jobs/{a}"), b"").await.0, 204);
    assert_eq!(s.job(&t, &a).await.0, 404);
}

#[tokio::test]
async fn a_waiting_request_answers_early_and_when_the_server_stops() {
    let (url, fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    s.set_up().await;
    let t = s.sign_in("admin").await;
    let id = s.submit(&t, "slow").await;
    until(|| fake.begun.lock().unwrap().len() == 1).await;
    let path = format!("/jobs/{id}?wait=100");
    let soon = Duration::from_secs(5);
    let (reply, ()) = tokio::join!(tokio::time::timeout(soon, s.call(&t, "GET", &path, b"")), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        fake.gate.add_permits(1);
    });
    assert_eq!(reply.unwrap().1["state"], "done");

    let id = s.submit(&t, "slow again").await;
    until(|| fake.begun.lock().unwrap().len() == 2).await;
    let path = format!("/jobs/{id}?wait=100");
    let (reply, ()) = tokio::join!(tokio::time::timeout(soon, s.call(&t, "GET", &path, b"")), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        s.state.stop();
    });
    assert_eq!(reply.unwrap().1["state"], "reading");
}

#[tokio::test]
async fn deleting_a_job_stops_its_reading() {
    let (url, fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    s.set_up().await;
    let t = s.sign_in("admin").await;
    let reading = s.submit(&t, "slow").await;
    let waiting = s.submit(&t, "never").await;
    let last = s.submit(&t, "last").await;
    until(|| fake.begun.lock().unwrap().len() == 1).await;
    s.call(&t, "DELETE", &format!("/jobs/{waiting}"), b"").await;
    s.call(&t, "DELETE", &format!("/jobs/{reading}"), b"").await;
    assert_eq!(s.result(&t, &last).await["text"], "text of last");
    assert_eq!(*fake.begun.lock().unwrap(), ["slow", "last"]);
    until(|| *fake.dropped.lock().unwrap() == 1).await;
}

#[tokio::test]
async fn a_job_belongs_to_one_account() {
    let (url, fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    let admin = s.set_up().await;
    let json_as_admin = [("cookie", admin.as_str()), ("content-type", "application/json")];
    let body = json!({ "username": "other", "password": "test-password" }).to_string();
    assert_eq!(s.send(&json_as_admin, "POST", "/admin/users", body.into()).await.0, 201);
    let t = s.sign_in("admin").await;
    let other = s.sign_in("other").await;

    let mine = s.submit(&t, "mine").await;
    s.result(&t, &mine).await;
    assert_eq!(s.job(&other, &mine).await.0, 404);
    s.call(&other, "DELETE", &format!("/jobs/{mine}"), b"").await;
    assert_eq!(s.job(&t, &mine).await.0, 200, "someone else's delete does nothing");
    // Another device of the same account may see it.
    assert_eq!(s.job(&s.sign_in("admin").await, &mine).await.0, 200);
    assert_eq!(s.call("Bearer nonsense", "GET", "", b"").await.0, 401);
    assert_eq!(s.call("Bearer nonsense", "POST", "/jobs", JPEG).await.0, 401);

    // Locking an account out ends its jobs.
    s.submit(&other, "slow other").await;
    until(|| fake.begun.lock().unwrap().len() == 2).await;
    let users = s.send(&json_as_admin, "GET", "/admin/users", Vec::new()).await.1;
    let id = users.as_array().unwrap().iter().find(|u| u["username"] == "other").unwrap()["id"].clone();
    let body = json!({ "disabled": true }).to_string();
    assert_eq!(s.send(&json_as_admin, "PATCH", &format!("/admin/users/{id}"), body.into()).await.0, 204);
    until(|| *fake.dropped.lock().unwrap() == 1).await;
    assert_eq!(s.call(&t, "GET", "", b"").await.1["waiting"], 0);
}

#[tokio::test]
async fn the_web_page_shows_the_queue() {
    let (url, fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    let admin = s.set_up().await;
    let json_type = ("content-type", "application/json");
    let body = json!({ "username": "other", "password": "test-password" }).to_string();
    s.send(&[("cookie", &admin), json_type], "POST", "/admin/users", body.clone().into()).await;
    let (_, user, other) = s.send(&[json_type], "POST", "/login", body.into()).await;
    assert_eq!(user["has_reader"], true);
    let queue = async |cookie: &str| s.send(&[("cookie", cookie)], "GET", "/reader/jobs", Vec::new()).await.1;
    assert_eq!(queue(&admin).await, json!([]));

    let (a, o) = (s.sign_in("admin").await, s.sign_in("other").await);
    let done = s.submit(&o, "done").await;
    s.result(&o, &done).await;
    let first = s.submit(&a, "slow").await;
    until(|| fake.begun.lock().unwrap().len() == 2).await;
    s.submit(&o, "PRIVATE").await;
    s.submit(&a, "last").await;

    // Everyone's, in order; the names of other people's devices stay with them.
    let all = queue(&admin).await;
    assert_eq!(
        all,
        json!([
            { "number": 2, "username": "admin", "device_name": "Test", "size": 7, "state": "reading", "seconds": 0 },
            { "number": 3, "username": "other", "size": 10, "state": "waiting", "position": 1, "seconds": 0 },
            { "number": 4, "username": "admin", "device_name": "Test", "size": 7, "state": "waiting", "position": 2, "seconds": 0 },
        ])
    );
    assert!(!all.to_string().contains(&first), "an id would open the text");
    // Only their own, but with the place among all.
    assert_eq!(
        queue(&other).await,
        json!([{ "number": 3, "device_name": "Test", "size": 10, "state": "waiting", "position": 1, "seconds": 0 }])
    );

    // Apps and strangers don't get it, and there is none without a reader.
    assert_eq!(s.send(&[], "GET", "/reader/jobs", Vec::new()).await.0, 401);
    assert_eq!(s.send(&[("authorization", &a)], "GET", "/reader/jobs", Vec::new()).await.0, 401);
    let info = async |s: &Server, cookie: &str| s.send(&[("cookie", cookie)], "GET", "/reader", Vec::new()).await.1;
    assert_eq!(info(&s, &other).await, json!({ "model": "glm-ocr", "ready": true }));
    assert_eq!(s.send(&[], "GET", "/reader", Vec::new()).await.0, 401);
    let down = Server::new(Some("http://127.0.0.1:9")).await;
    let cookie = down.set_up().await;
    assert_eq!(info(&down, &cookie).await, json!({ "model": "glm-ocr", "ready": false }));
    let off = Server::new(None).await;
    let admin = off.set_up().await;
    assert_eq!(off.send(&[("cookie", &admin)], "GET", "/me", Vec::new()).await.1["has_reader"], false);
    assert_eq!(info(&off, &admin).await, json!({ "model": null, "ready": false }));
    assert_eq!(off.send(&[("cookie", &admin)], "GET", "/reader/jobs", Vec::new()).await.0, 404);
}

#[tokio::test]
async fn too_many_too_large_and_no_pictures_are_refused() {
    let (url, _fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    s.set_up().await;
    let t = s.sign_in("admin").await;
    let code = |(status, reply): (u16, Value)| (status, reply["code"].as_str().unwrap().to_owned());
    assert_eq!(code(s.call(&t, "POST", "/jobs", b"%PDF-1.7").await), (422, "not_a_picture".into()));
    assert_eq!(code(s.call(&t, "POST", "/jobs", b"").await), (422, "not_a_picture".into()));
    let mut large = JPEG.to_vec();
    large.resize((10 << 20) + 1, 0);
    assert_eq!(code(s.call(&t, "POST", "/jobs", &large).await), (413, "too_large".into()));
    for i in 0..20 {
        s.submit(&t, &format!("slow {i}")).await;
    }
    assert_eq!(code(s.call(&t, "POST", "/jobs", JPEG).await), (429, "too_many_jobs".into()));
}

#[tokio::test]
async fn a_failing_reader_fails_the_job_and_not_the_server() {
    let (url, _fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    s.set_up().await;
    let t = s.sign_in("admin").await;
    for (what, error) in [
        ("broken", "unavailable"),
        ("no model", "unavailable"),
        ("refused", "unreadable"),
        ("nonsense", "unreadable"),
        ("empty", "unreadable"),
        ("endless", "unreadable"),
    ] {
        let id = s.submit(&t, what).await;
        assert_eq!(s.result(&t, &id).await, json!({ "state": "failed", "error": error }), "{what}");
    }
    let id = s.submit(&t, "fine").await;
    assert_eq!(s.result(&t, &id).await["state"], "done");

    let down = Server::new(Some("http://127.0.0.1:9")).await;
    down.set_up().await;
    let t = down.sign_in("admin").await;
    assert_eq!(down.call(&t, "GET", "", b"").await.1["ready"], false);
    let id = down.submit(&t, "x").await;
    assert_eq!(down.result(&t, &id).await["error"], "unavailable");
}

#[tokio::test]
async fn without_a_model_there_is_no_reader() {
    let s = Server::new(None).await;
    s.set_up().await;
    let t = s.sign_in("admin").await;
    assert_eq!(s.call(&t, "GET", "", b"").await.0, 404);
    assert_eq!(s.call(&t, "POST", "/jobs", JPEG).await.0, 404);
    assert_eq!(s.call(&t, "GET", "/jobs/x", b"").await.0, 404);
    assert_eq!(s.call(&t, "DELETE", "/jobs/x", b"").await.0, 404);
}

#[tokio::test]
async fn nothing_that_was_read_reaches_the_disk() {
    fn search(dir: &Path, needle: &[u8]) -> bool {
        std::fs::read_dir(dir).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() { search(&path, needle) } else { std::fs::read(&path).unwrap().windows(needle.len()).any(|w| w == needle) }
        })
    }
    let (url, _fake) = fake_ollama().await;
    let s = Server::new(Some(&url)).await;
    s.set_up().await;
    let t = s.sign_in("admin").await;
    let id = s.submit(&t, "PRIVATE-RECEIPT").await;
    assert_eq!(s.result(&t, &id).await["text"], "text of PRIVATE-RECEIPT");
    assert!(search(s.dir.path(), b"admin"), "the search itself works");
    assert!(!search(s.dir.path(), b"PRIVATE-RECEIPT"));
}
