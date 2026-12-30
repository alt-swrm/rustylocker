use std::{net::SocketAddr, time::Duration};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use rustylocker::{AppState, Config, ReaderConfig, app};
use serde_json::{Value, json};
use tower::ServiceExt;

struct Server {
    app: Router,
    _dir: tempfile::TempDir,
}

struct Reply {
    status: StatusCode,
    bytes: Vec<u8>,
    cookie: Option<String>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }

    #[track_caller]
    fn expect(self, status: u16) -> Self {
        assert_eq!(
            self.status.as_u16(),
            status,
            "{}",
            String::from_utf8_lossy(&self.bytes)
        );
        self
    }

    #[track_caller]
    fn code(self, status: u16, code: &str) -> Self {
        let reply = self.expect(status);
        assert_eq!(reply.json()["code"], code);
        reply
    }
}

/// What a request carries to prove who sent it.
#[derive(Clone, Copy)]
enum Auth<'a> {
    None,
    Cookie(&'a str),
    Token(&'a str),
}

impl Server {
    async fn new() -> Self {
        Self::with_limit(64 << 20).await
    }

    async fn with_limit(max_file: u64) -> Self {
        Self::with(max_file, false, None).await
    }

    async fn behind_proxy() -> Self {
        Self::with(64 << 20, true, None).await
    }

    async fn with(max_file: u64, trust_proxy: bool, reader: Option<ReaderConfig>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(Config {
            data: dir.path(),
            cookie_secure: false,
            trust_proxy,
            max_file,
            reader,
        })
        .await
        .unwrap();
        Self { app: app(state), _dir: dir }
    }

    async fn raw(&self, auth: Auth<'_>, method: &str, path: &str, body: Vec<u8>, extra: &[(&str, &str)]) -> Reply {
        let mut request = Request::builder().method(method).uri(format!("/api{path}"));
        request = match auth {
            Auth::None => request,
            Auth::Cookie(c) => request.header(header::COOKIE, c),
            Auth::Token(t) => request.header(header::AUTHORIZATION, format!("Bearer {t}")),
        };
        request = request.extension(ConnectInfo(SocketAddr::from(([192, 0, 2, 1], 5000))));
        for (k, v) in extra {
            request = request.header(*k, *v);
        }
        let response = self
            .app
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_owned());
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes().to_vec();
        Reply { status, bytes, cookie }
    }

    async fn json(&self, auth: Auth<'_>, method: &str, path: &str, body: Value) -> Reply {
        let extra = [("content-type", "application/json")];
        self.raw(auth, method, path, body.to_string().into_bytes(), &extra).await
    }

    /// Creates the administrator and returns their cookie.
    async fn set_up(&self) -> String {
        let body = json!({ "username": "admin", "password": "admin-password" });
        let reply = self.json(Auth::None, "POST", "/setup", body).await;
        reply.expect(201).cookie.unwrap()
    }

    async fn user(&self, admin: &str, username: &str) {
        let body = json!({ "username": username, "password": "user-password" });
        self.json(Auth::Cookie(admin), "POST", "/admin/users", body).await.expect(201);
    }

    /// Signs a device in and returns its token.
    async fn device(&self, username: &str, password: &str) -> String {
        let body = json!({ "username": username, "password": password, "device_name": "Test app on laptop" });
        let reply = self.json(Auth::None, "POST", "/v1/sign-in", body).await.expect(201);
        reply.json()["token"].as_str().unwrap().to_owned()
    }

    async fn put(&self, token: &str, path: &str, data: &[u8]) -> Reply {
        self.raw(Auth::Token(token), "PUT", &format!("/v1/files/{path}"), data.to_vec(), &[]).await
    }

    async fn put_new(&self, token: &str, path: &str, data: &[u8]) -> Reply {
        let extra = [("if-none-match", "*")];
        self.raw(Auth::Token(token), "PUT", &format!("/v1/files/{path}"), data.to_vec(), &extra).await
    }

    async fn get(&self, token: &str, path: &str) -> Reply {
        self.raw(Auth::Token(token), "GET", &format!("/v1/files/{path}"), Vec::new(), &[]).await
    }

    async fn mkdir(&self, token: &str, path: &str) -> Reply {
        self.raw(Auth::Token(token), "PUT", &format!("/v1/dirs/{path}"), Vec::new(), &[]).await
    }

    async fn list(&self, token: &str, path: &str) -> Reply {
        self.raw(Auth::Token(token), "GET", &format!("/v1/list/{path}"), Vec::new(), &[]).await
    }

    async fn delete(&self, token: &str, path: &str) -> Reply {
        self.raw(Auth::Token(token), "DELETE", &format!("/v1/files/{path}"), Vec::new(), &[]).await
    }

    async fn changes(&self, token: &str, query: &str) -> Value {
        let reply = self.raw(Auth::Token(token), "GET", &format!("/v1/changes?{query}"), Vec::new(), &[]).await;
        reply.expect(200).json()
    }
}

fn names(reply: Reply) -> Vec<(String, u64, bool)> {
    reply
        .expect(200)
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["name"].as_str().unwrap().to_owned(),
                e["size"].as_u64().unwrap(),
                e["is_dir"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn setup_happens_once_and_sign_in_checks_passwords() {
    let s = Server::new().await;
    let status = s.json(Auth::None, "GET", "/status", Value::Null).await.expect(200);
    assert_eq!(status.json()["setup_required"], true);
    let admin = s.set_up().await;
    let again = json!({ "username": "other", "password": "other-password" });
    s.json(Auth::None, "POST", "/setup", again).await.code(409, "already_set_up");

    let me = s.json(Auth::Cookie(&admin), "GET", "/me", Value::Null).await.expect(200);
    assert_eq!(me.json()["username"], "admin");
    assert_eq!(me.json()["is_admin"], true);

    let wrong = json!({ "username": "admin", "password": "not-the-password", "device_name": "x" });
    s.json(Auth::None, "POST", "/v1/sign-in", wrong).await.code(403, "wrong_credentials");
    let token = s.device("admin", "admin-password").await;
    s.raw(Auth::Token("nonsense"), "GET", "/v1/account", Vec::new(), &[]).await.code(401, "unauthenticated");
    let account = s.raw(Auth::Token(&token), "GET", "/v1/account", Vec::new(), &[]).await.expect(200);
    assert_eq!(account.json()["username"], "admin");

    // A cookie is not a token, and a token is not a cookie.
    s.raw(Auth::Cookie(&admin), "GET", "/v1/account", Vec::new(), &[]).await.expect(401);
    s.raw(Auth::Cookie(&format!("rl_session={token}")), "GET", "/me", Vec::new(), &[]).await.expect(401);
}

/// The same behavior rustykit's conformance suite expects from every store.
#[tokio::test]
async fn files_behave_like_a_file_tree() {
    let s = Server::new().await;
    s.set_up().await;
    let t = s.device("admin", "admin-password").await;

    assert!(names(s.raw(Auth::Token(&t), "GET", "/v1/list", Vec::new(), &[]).await).is_empty());
    s.list(&t, "App/a").await.code(404, "not_found");
    s.put(&t, "App/a/b/f", b"x").await.code(409, "parent_missing");
    s.get(&t, "App/nothing").await.code(404, "not_found");
    s.mkdir(&t, "App/a/b").await.expect(204);
    s.mkdir(&t, "App/a/b").await.expect(204);
    s.put(&t, "App/a/b/f", b"xy").await.expect(204);
    s.put(&t, "App/a/g", b"z").await.expect(204);
    s.put(&t, "App/a/g", b"zz").await.expect(204);
    assert_eq!(
        names(s.list(&t, "App/a").await),
        [("b".into(), 0, true), ("g".into(), 2, false)]
    );
    assert_eq!(names(s.list(&t, "App/a/b").await), [("f".into(), 2, false)]);
    assert_eq!(s.get(&t, "App/a/g").await.expect(200).bytes, b"zz");

    let big: Vec<u8> = (0..3_000_000u32).map(|i| i as u8).collect();
    s.put(&t, "App/a/big", &big).await.expect(204);
    assert_eq!(s.get(&t, "App/a/big").await.expect(200).bytes, big);

    s.put_new(&t, "App/a/new", b"first").await.expect(201);
    s.put_new(&t, "App/a/new", b"second").await.code(412, "exists");
    assert_eq!(s.get(&t, "App/a/new").await.bytes, b"first");

    s.delete(&t, "App/a/b/f").await.expect(204);
    s.delete(&t, "App/a/b/f").await.expect(204);
    s.get(&t, "App/a/b/f").await.expect(404);
    assert!(names(s.list(&t, "App/a/b").await).is_empty());

    // Names with spaces and other characters arrive percent-encoded.
    s.put(&t, "App/a/with%20space%26amp", b"1").await.expect(204);
    assert!(names(s.list(&t, "App/a").await).iter().any(|n| n.0 == "with space&amp"));

    // A directory can't be overwritten by a file, nor a file used as a directory.
    s.put(&t, "App/a/b", b"1").await.code(409, "is_directory");
    s.mkdir(&t, "App/a/g/sub").await.code(409, "is_file");
    s.put(&t, "App/a/g/sub", b"1").await.code(409, "parent_missing");

    // Deleting a directory takes its contents.
    s.delete(&t, "App").await.expect(204);
    assert!(names(s.raw(Auth::Token(&t), "GET", "/v1/list", Vec::new(), &[]).await).is_empty());
    let account = s.raw(Auth::Token(&t), "GET", "/v1/account", Vec::new(), &[]).await;
    assert_eq!(account.json()["used_bytes"], 0);
}

#[tokio::test]
async fn paths_cannot_leave_the_users_tree() {
    let s = Server::new().await;
    let admin = s.set_up().await;
    s.user(&admin, "bob").await;
    let a = s.device("admin", "admin-password").await;
    let b = s.device("bob", "user-password").await;

    s.mkdir(&a, "Secret").await.expect(204);
    s.put(&a, "Secret/key", b"admin's").await.expect(204);
    for path in ["Secret/..%2F..%2F1%2FSecret%2Fkey", "..%2F1/Secret/key", "a%5Cb"] {
        s.get(&b, path).await.code(422, "invalid_path");
    }
    s.get(&b, "Secret/key").await.expect(404);
    assert!(names(s.raw(Auth::Token(&b), "GET", "/v1/list", Vec::new(), &[]).await).is_empty());

    // Both use a folder of the same name without seeing each other.
    s.mkdir(&b, "Secret").await.expect(204);
    s.put(&b, "Secret/key", b"bob's").await.expect(204);
    assert_eq!(s.get(&a, "Secret/key").await.bytes, b"admin's");
    assert_eq!(s.get(&b, "Secret/key").await.bytes, b"bob's");
}

#[tokio::test]
async fn only_one_of_two_racing_creates_wins() {
    let s = Server::new().await;
    s.set_up().await;
    let a = s.device("admin", "admin-password").await;
    let b = s.device("admin", "admin-password").await;
    s.mkdir(&a, "App/keys").await.expect(204);

    for round in 0..20 {
        let path = format!("App/keys/epoch-{round}");
        let (ra, rb) = tokio::join!(s.put_new(&a, &path, b"from a"), s.put_new(&b, &path, b"from b"));
        let mut statuses = [ra.status.as_u16(), rb.status.as_u16()];
        statuses.sort();
        assert_eq!(statuses, [201, 412], "round {round}");
        let winner: &[u8] = if ra.status == StatusCode::CREATED { b"from a" } else { b"from b" };
        assert_eq!(s.get(&a, &path).await.bytes, winner);
    }
}

#[tokio::test]
async fn quotas_and_file_size_limits_hold() {
    let s = Server::with_limit(1000).await;
    let admin = s.set_up().await;
    let body = json!({ "username": "carol", "password": "user-password", "quota_bytes": 1500 });
    s.json(Auth::Cookie(&admin), "POST", "/admin/users", body).await.expect(201);
    let t = s.device("carol", "user-password").await;
    s.mkdir(&t, "App").await.expect(204);

    s.put(&t, "App/huge", &[0; 1001]).await.code(413, "too_large");
    s.put(&t, "App/one", &[0; 1000]).await.expect(204);
    s.put(&t, "App/two", &[0; 600]).await.code(507, "quota_exceeded");
    s.put(&t, "App/two", &[0; 500]).await.expect(204);
    // Replacing a file counts only the difference; shrinking always works.
    s.put(&t, "App/one", &[0; 900]).await.expect(204);
    s.put(&t, "App/two", &[0; 600]).await.expect(204);
    s.delete(&t, "App/one").await.expect(204);
    s.put(&t, "App/three", &[0; 900]).await.expect(204);

    let users = s.json(Auth::Cookie(&admin), "GET", "/admin/users", Value::Null).await.expect(200);
    let carol = users.json().as_array().unwrap().iter().find(|u| u["username"] == "carol").unwrap().clone();
    assert_eq!(carol["used_bytes"], 1500);
    assert_eq!(carol["devices"], 1);

    // Lifting the limit applies to the next upload.
    let id = carol["id"].as_i64().unwrap();
    let lift = json!({ "quota_bytes": null });
    s.json(Auth::Cookie(&admin), "PATCH", &format!("/admin/users/{id}"), lift).await.expect(204);
    s.put(&t, "App/four", &[0; 1000]).await.expect(204);
}

#[tokio::test]
async fn devices_hear_about_each_others_changes() {
    let s = Server::new().await;
    let admin = s.set_up().await;
    s.user(&admin, "bob").await;
    let phone = s.device("admin", "admin-password").await;
    let laptop = s.device("admin", "admin-password").await;
    let bob = s.device("bob", "user-password").await;

    let start = s.changes(&laptop, "").await;
    let cursor = start["cursor"].as_i64().unwrap();
    assert_eq!(start["folders"], json!([]));

    // Nothing yet: a wait of 0 answers at once.
    let quiet = s.changes(&laptop, &format!("since={cursor}")).await;
    assert_eq!(quiet["folders"], json!([]));

    s.mkdir(&phone, "RustyBucket/group").await.expect(204);
    s.put(&phone, "RustyBucket/group/batch-1", b"1").await.expect(204);
    s.mkdir(&bob, "RustyBucket").await.expect(204);
    s.put(&bob, "RustyBucket/batch", b"1").await.expect(204);

    let seen = s.changes(&laptop, &format!("since={cursor}")).await;
    assert_eq!(seen["folders"], json!(["RustyBucket"]));
    let cursor = seen["cursor"].as_i64().unwrap();
    // A device doesn't hear about its own writes, nor about other users'.
    let own = s.changes(&phone, &format!("since={}", start["cursor"])).await;
    assert_eq!(own["folders"], json!([]));
    assert_eq!(s.changes(&laptop, &format!("since={cursor}")).await["folders"], json!([]));

    // A waiting request answers as soon as another device writes.
    let waiting = {
        let s = &s;
        let laptop = laptop.clone();
        async move { s.changes(&laptop, &format!("since={cursor}&wait=30")).await }
    };
    let writing = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        s.mkdir(&phone, "RustyCoin").await.expect(204);
        s.put(&phone, "RustyCoin/x", b"1").await.expect(204);
    };
    let started = std::time::Instant::now();
    let (woke, ()) = tokio::join!(waiting, writing);
    assert_eq!(woke["folders"], json!(["RustyCoin"]));
    assert!(started.elapsed() < Duration::from_secs(10));

    // Deleting a folder in the web UI counts as a change for every device.
    let cursor = woke["cursor"].as_i64().unwrap();
    s.json(Auth::Cookie(&admin), "DELETE", "/folders/RustyCoin", Value::Null).await.expect(204);
    let gone = s.changes(&phone, &format!("since={cursor}")).await;
    assert_eq!(gone["folders"], json!(["RustyCoin"]));

    // A cursor from the future (a restored database) reports every folder.
    let reset = s.changes(&laptop, "since=999999").await;
    assert_eq!(reset["folders"], json!(["RustyBucket", "RustyCoin"]));
}

#[tokio::test]
async fn revoked_devices_and_disabled_users_lose_access() {
    let s = Server::new().await;
    let admin = s.set_up().await;
    s.user(&admin, "bob").await;
    let bob_login = s
        .json(Auth::None, "POST", "/login", json!({ "username": "bob", "password": "user-password" }))
        .await
        .expect(200)
        .cookie
        .unwrap();
    let first = s.device("bob", "user-password").await;
    let second = s.device("bob", "user-password").await;

    let devices = s.json(Auth::Cookie(&bob_login), "GET", "/devices", Value::Null).await.expect(200);
    let devices = devices.json();
    assert_eq!(devices.as_array().unwrap().len(), 2);
    assert_eq!(devices[0]["name"], "Test app on laptop");

    let account = s.raw(Auth::Token(&first), "GET", "/v1/account", Vec::new(), &[]).await.json();
    let first_id = account["device_id"].as_i64().unwrap();
    // Somebody else's device can't be revoked.
    s.json(Auth::Cookie(&admin), "DELETE", &format!("/devices/{first_id}"), Value::Null).await.expect(404);
    s.json(Auth::Cookie(&bob_login), "DELETE", &format!("/devices/{first_id}"), Value::Null).await.expect(204);
    s.raw(Auth::Token(&first), "GET", "/v1/account", Vec::new(), &[]).await.expect(401);
    s.raw(Auth::Token(&second), "GET", "/v1/account", Vec::new(), &[]).await.expect(200);

    // Signing out ends only that device.
    s.raw(Auth::Token(&second), "POST", "/v1/sign-out", Vec::new(), &[]).await.expect(204);
    s.raw(Auth::Token(&second), "GET", "/v1/account", Vec::new(), &[]).await.expect(401);

    let third = s.device("bob", "user-password").await;
    let users = s.json(Auth::Cookie(&admin), "GET", "/admin/users", Value::Null).await.json();
    let bob_id = users.as_array().unwrap().iter().find(|u| u["username"] == "bob").unwrap()["id"].as_i64().unwrap();
    let disable = json!({ "disabled": true });
    s.json(Auth::Cookie(&admin), "PATCH", &format!("/admin/users/{bob_id}"), disable).await.expect(204);
    s.raw(Auth::Token(&third), "GET", "/v1/account", Vec::new(), &[]).await.expect(401);
    s.json(Auth::Cookie(&bob_login), "GET", "/me", Value::Null).await.expect(401);
}

#[tokio::test]
async fn admins_manage_users_and_others_cannot() {
    let s = Server::new().await;
    let admin = s.set_up().await;
    s.user(&admin, "bob").await;
    let dup = json!({ "username": "BOB", "password": "user-password" });
    s.json(Auth::Cookie(&admin), "POST", "/admin/users", dup).await.code(409, "username_taken");
    let bob = s
        .json(Auth::None, "POST", "/login", json!({ "username": "bob", "password": "user-password" }))
        .await
        .cookie
        .unwrap();
    s.json(Auth::Cookie(&bob), "GET", "/admin/users", Value::Null).await.code(403, "admin_only");

    let users = s.json(Auth::Cookie(&admin), "GET", "/admin/users", Value::Null).await.json();
    let find = |name: &str| users.as_array().unwrap().iter().find(|u| u["username"] == name).unwrap()["id"].as_i64().unwrap();
    let (admin_id, bob_id) = (find("admin"), find("bob"));
    let demote = json!({ "is_admin": false });
    s.json(Auth::Cookie(&admin), "PATCH", &format!("/admin/users/{admin_id}"), demote).await.code(409, "cannot_demote_self");

    // A reset password works at once and ends the user's web sign-ins.
    let token = s.device("bob", "user-password").await;
    let reset = json!({ "password": "new-password" });
    s.json(Auth::Cookie(&admin), "PATCH", &format!("/admin/users/{bob_id}"), reset).await.expect(204);
    s.json(Auth::Cookie(&bob), "GET", "/me", Value::Null).await.expect(401);
    s.device("bob", "new-password").await;

    // Deleting a user removes their files too.
    s.mkdir(&token, "App").await.expect(204);
    s.put(&token, "App/f", b"data").await.expect(204);
    s.json(Auth::Cookie(&admin), "DELETE", &format!("/admin/users/{bob_id}"), Value::Null).await.expect(204);
    s.raw(Auth::Token(&token), "GET", "/v1/account", Vec::new(), &[]).await.expect(401);
    s.json(Auth::Cookie(&admin), "DELETE", &format!("/admin/users/{admin_id}"), Value::Null).await.code(409, "cannot_delete_self");
}

#[tokio::test]
async fn web_writes_must_come_from_the_same_site() {
    let s = Server::new().await;
    let admin = s.set_up().await;
    let body = json!({ "username": "eve", "password": "user-password" }).to_string().into_bytes();
    let extra = [
        ("content-type", "application/json"),
        ("origin", "https://evil.example"),
        ("host", "locker.example"),
    ];
    s.raw(Auth::Cookie(&admin), "POST", "/admin/users", body, &extra).await.code(403, "cross_origin");
}

#[tokio::test]
async fn users_see_their_folders_and_change_their_password() {
    let s = Server::new().await;
    let admin = s.set_up().await;
    let t = s.device("admin", "admin-password").await;
    s.mkdir(&t, "RustyBucket/g").await.expect(204);
    s.put(&t, "RustyBucket/g/a", &[1; 10]).await.expect(204);
    s.put(&t, "RustyBucket/b", &[1; 5]).await.expect(204);
    let folders = s.json(Auth::Cookie(&admin), "GET", "/folders", Value::Null).await.expect(200).json();
    assert_eq!(folders, json!([{ "name": "RustyBucket", "bytes": 15, "files": 2 }]));
    s.json(Auth::Cookie(&admin), "DELETE", "/folders/Nothing", Value::Null).await.expect(404);

    let change = json!({ "current": "wrong-password", "new": "changed-password" });
    s.json(Auth::Cookie(&admin), "POST", "/me/password", change).await.code(403, "wrong_credentials");
    let change = json!({ "current": "admin-password", "new": "changed-password" });
    s.json(Auth::Cookie(&admin), "POST", "/me/password", change).await.expect(204);
    s.device("admin", "changed-password").await;
    // App tokens survive a password change.
    s.raw(Auth::Token(&t), "GET", "/v1/account", Vec::new(), &[]).await.expect(200);
}

#[tokio::test]
async fn a_new_device_hears_about_a_signed_out_ones_changes() {
    let s = Server::new().await;
    s.set_up().await;
    let observer = s.device("admin", "admin-password").await;
    let cursor = s.changes(&observer, "").await["cursor"].as_i64().unwrap();
    let old = s.device("admin", "admin-password").await;
    s.mkdir(&old, "App").await.expect(204);
    s.put(&old, "App/f", b"1").await.expect(204);
    s.raw(Auth::Token(&old), "POST", "/v1/sign-out", Vec::new(), &[]).await.expect(204);
    // Without fresh ids the new device would take over the old one's and be its author.
    let new = s.device("admin", "admin-password").await;
    assert_eq!(s.changes(&new, &format!("since={cursor}")).await["folders"], json!(["App"]));
}

/// Tries to sign in, with the given `X-Forwarded-For`.
async fn sign_in_from(s: &Server, path: &str, forwarded: &str, username: &str, password: &str) -> Reply {
    let body = json!({ "username": username, "password": password, "device_name": "Test" });
    let extra = [("content-type", "application/json"), ("x-forwarded-for", forwarded)];
    s.raw(Auth::None, "POST", path, body.to_string().into_bytes(), &extra).await
}

#[tokio::test]
async fn sign_ins_are_limited_per_address() {
    let s = Server::behind_proxy().await;
    s.set_up().await;
    // Successful sign-ins do not use up the limit, and do not clear earlier failures.
    sign_in_from(&s, "/login", "198.51.100.1", "admin", "admin-password").await.expect(200);
    for i in 0..30 {
        let path = if i % 2 == 0 { "/login" } else { "/v1/sign-in" };
        // The first entry is made up by the client and must not matter.
        let forwarded = format!("10.0.0.{i}, 198.51.100.1");
        sign_in_from(&s, path, &forwarded, &format!("nobody{i}"), "wrong-password").await.code(403, "wrong_credentials");
        if i == 20 {
            sign_in_from(&s, "/login", "198.51.100.1", "admin", "admin-password").await.expect(200);
        }
    }
    for path in ["/login", "/v1/sign-in"] {
        sign_in_from(&s, path, "198.51.100.1", "admin", "admin-password").await.code(429, "rate_limited");
    }
    // A blocked address cannot lock the account for everyone else.
    for _ in 0..15 {
        sign_in_from(&s, "/login", "198.51.100.1", "admin", "wrong-password").await.code(429, "rate_limited");
    }
    sign_in_from(&s, "/login", "198.51.100.2", "admin", "admin-password").await.expect(200);
}

#[tokio::test]
async fn forwarded_addresses_are_ignored_without_a_proxy() {
    let s = Server::new().await;
    s.set_up().await;
    for i in 0..30 {
        let forwarded = format!("198.51.100.{i}");
        sign_in_from(&s, "/login", &forwarded, &format!("nobody{i}"), "wrong-password").await.expect(403);
    }
    sign_in_from(&s, "/login", "203.0.113.9", "admin", "admin-password").await.code(429, "rate_limited");
}
