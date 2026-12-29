//! One local process. Restart invalidates every challenge and session.
use crate::{
    admin, api,
    service::{ActiveQueries, Service},
};
use argon2::{Argon2, PasswordHash, PasswordVerifier};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, Method, StatusCode as Code, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use rand_core::{OsRng, RngCore};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, Semaphore};
use tower::ServiceExt;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;
use zeroize::Zeroizing;

const SESSION: &str = "__Host-orisema_session";
const PRE: &str = "__Host-orisema_login";
const IDLE: Duration = Duration::from_secs(900);
const LIFE: Duration = Duration::from_secs(28800);
const SHORT: Duration = Duration::from_secs(300);
type Key = [u8; 32];
type Reply = Result<Response, Code>;
fn token() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    B64.encode(bytes)
}
fn key(raw: &str) -> Key {
    Sha256::digest(raw).into()
}
fn csrf(raw: &str) -> String {
    B64.encode(
        Sha256::new()
            .chain_update(b"csrf:")
            .chain_update(raw)
            .finalize(),
    )
}
fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|s| s.trim().split_once('='))
        .filter(|(n, _)| *n == name);
    let (_, value) = values.next()?;
    (value.len() == 43 && values.next().is_none()).then_some(value)
}
fn set(name: &str, value: &str, age: u64) -> String {
    format!("{name}={value}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={age}")
}
fn check(h: &HeaderMap, raw: &str) -> Result<(), Code> {
    if h.get_all("x-csrf-token").iter().count() != 1
        || h.get("x-csrf-token")
            .is_none_or(|v| v.as_bytes() != csrf(raw).as_bytes())
    {
        return Err(Code::FORBIDDEN);
    }
    Ok(())
}

#[derive(Default)]
struct Attempts {
    failures: VecDeque<Instant>,
    blocked: Option<Instant>,
}
impl Attempts {
    fn fail(&mut self, now: Instant) {
        self.failures.retain(|t| now.duration_since(*t) < IDLE);
        self.failures.push_back(now);
        if self.failures.len() >= 5 {
            self.blocked = Some(
                now + Duration::from_secs((30u64 << ((self.failures.len() - 5).min(5))).min(900)),
            );
        }
    }
    fn limited(&self, now: Instant) -> bool {
        self.blocked.is_some_and(|until| now < until)
    }
}
#[derive(Default)]
struct Store {
    challenges: HashMap<Key, Instant>,
    sessions: HashMap<Key, Session>,
    attempts: HashMap<Key, Attempts>,
    global: VecDeque<Instant>,
}
impl Store {
    fn prune(&mut self, now: Instant) {
        self.sessions.retain(|_, s| {
            if s.valid(now) {
                true
            } else {
                s.queries.stop();
                false
            }
        });
        self.challenges
            .retain(|_, t| now.duration_since(*t) < SHORT);
        self.global.retain(|t| now.duration_since(*t) < SHORT);
        self.attempts.retain(|_, a| {
            a.limited(now)
                || a.failures
                    .back()
                    .is_some_and(|t| now.duration_since(*t) < IDLE)
        });
    }
    fn reserve(&mut self, name: Key, now: Instant) -> Result<(), Code> {
        self.prune(now);
        // All loopback callers share one network budget. Ignore proxy headers.
        if self.global.len() >= 30 {
            return Err(Code::TOO_MANY_REQUESTS);
        }
        self.global.push_back(now);
        if self.attempts.get(&name).is_some_and(|a| a.limited(now)) {
            return Err(Code::TOO_MANY_REQUESTS);
        }
        Ok(())
    }
}
#[derive(Clone)]
struct Session {
    id: Uuid,
    credential: Key,
    admin: bool,
    created: Instant,
    last: Instant,
    app: Router,
    queries: ActiveQueries,
}
impl Session {
    fn valid(&self, now: Instant) -> bool {
        now.duration_since(self.created) < LIFE && now.duration_since(self.last) < IDLE
    }
}
struct Auth {
    service: Arc<Service>,
    max: usize,
    store: Mutex<Store>,
    slots: Arc<Semaphore>,
    dummy: String,
}
type Shared = State<Arc<Auth>>;
pub async fn router(service: Arc<Service>, max: usize) -> Result<Router, admin::InitError> {
    let dummy = tokio::task::spawn_blocking(|| {
        let random = token();
        admin::password_hash("dummy", &random, &random)
    })
    .await
    .map_err(|_| admin::InitError::Hash)??;
    let auth = Arc::new(Auth {
        service,
        max,
        store: Mutex::default(),
        slots: Arc::new(Semaphore::new(2)),
        dummy,
    });
    Ok(Router::new()
        .route("/health", get(|| async { Json(json!({"status":"ok"})) }))
        .route("/auth/setup", get(setup))
        .route("/auth/csrf", get(challenge))
        .route(
            "/auth/login",
            post(login).layer(DefaultBodyLimit::max(4096)),
        )
        .route("/auth/logout", post(logout))
        .route("/auth/session", get(session))
        .fallback(data)
        .with_state(auth))
}
async fn setup(State(a): Shared) -> Reply {
    let ready: bool = sqlx::query_scalar(
        "SELECT initialized_at IS NOT NULL FROM installation_state WHERE singleton",
    )
    .fetch_one(&a.service.repository.0)
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    Ok(Json(json!({"ready":ready})).into_response())
}
async fn challenge(State(a): Shared, h: HeaderMap) -> Reply {
    let raw = token();
    let mut store = a.store.lock().await;
    let now = Instant::now();
    store.prune(now);
    if let Some(old) = cookie(&h, PRE) {
        store.challenges.remove(&key(old));
    }
    if store.challenges.len() >= 256 {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    store.challenges.insert(key(&raw), now);
    Ok((
        [(header::SET_COOKIE, set(PRE, &raw, 300))],
        Json(json!({"csrf":csrf(&raw)})),
    )
        .into_response())
}
#[derive(serde::Deserialize)]
struct Login {
    username: String,
    password: String,
}
async fn login(State(a): Shared, h: HeaderMap, Json(input): Json<Login>) -> Reply {
    let password = Zeroizing::new(input.password);
    let pre = cookie(&h, PRE).ok_or(Code::FORBIDDEN)?;
    check(&h, pre)?;
    let name = key(&input.username);
    {
        let mut store = a.store.lock().await;
        let now = Instant::now();
        store.prune(now);
        store.challenges.remove(&key(pre)).ok_or(Code::FORBIDDEN)?;
        store.reserve(name, now)?;
    }
    let slot = a
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let row: Option<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT id,password_phc,is_admin FROM local_accounts
         WHERE username=$1 AND enabled
         AND EXISTS(SELECT FROM installation_state WHERE initialized_at IS NOT NULL)",
    )
    .bind(&input.username)
    .fetch_optional(&a.service.repository.0)
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let phc = Zeroizing::new(row.as_ref().map_or(&a.dummy, |r| &r.1).clone());
    let username = input.username;
    let (verified, acceptable) = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let normalized = Zeroizing::new(password.nfc().collect::<String>());
        let matched = PasswordHash::new(&phc).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(normalized.as_bytes(), &hash)
                .is_ok()
        });
        (matched, admin::validate(&username, &normalized).is_ok())
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let Some((id, encoded, admin)) = row.filter(|_| verified) else {
        a.store
            .lock()
            .await
            .attempts
            .entry(name)
            .or_default()
            .fail(Instant::now());
        return Err(Code::UNAUTHORIZED);
    };
    if !acceptable {
        return Err(Code::FORBIDDEN);
    }
    let raw = token();
    let mut service = (*a.service).clone();
    service.active_queries = ActiveQueries::default();
    let queries = service.active_queries.clone();
    let app = api::router(Arc::new(service), a.max);
    let mut store = a.store.lock().await;
    store.attempts.remove(&name);
    if let Some(raw) = cookie(&h, SESSION)
        && let Some(old) = store.sessions.remove(&key(raw))
    {
        old.queries.stop();
    }
    if store.sessions.len() >= 64 {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    let now = Instant::now();
    store.sessions.insert(
        key(&raw),
        Session {
            id,
            credential: key(&encoded),
            admin,
            created: now,
            last: now,
            app,
            queries,
        },
    );
    Ok((
        axum::response::AppendHeaders([
            (header::SET_COOKIE, set(SESSION, &raw, LIFE.as_secs())),
            (header::SET_COOKIE, set(PRE, "", 0)),
        ]),
        Json(json!({"csrf":csrf(&raw),"admin":admin})),
    )
        .into_response())
}
impl Auth {
    async fn lookup(&self, k: Key, touch: bool) -> Result<Session, Code> {
        let s = {
            let mut store = self.store.lock().await;
            store.prune(Instant::now());
            store.sessions.get(&k).cloned().ok_or(Code::UNAUTHORIZED)?
        };
        let current: Option<String> = sqlx::query_scalar(
            "SELECT password_phc FROM local_accounts a, installation_state i
             WHERE i.initialized_at IS NOT NULL AND a.id=$1 AND a.enabled AND a.is_admin=$2
             AND (a.is_admin OR EXISTS(SELECT FROM local_inventory_operator WHERE account_id=a.id))",
        )
 .bind(s.id).bind(s.admin).fetch_optional(&self.service.repository.0).await.map_err(|_|Code::SERVICE_UNAVAILABLE)?;
        let mut store = self.store.lock().await;
        if current.is_none_or(|phc| key(&phc) != s.credential) {
            store.sessions.remove(&k);
            s.queries.stop();
            return Err(Code::UNAUTHORIZED);
        }
        let now = Instant::now();
        store.prune(now);
        let active = store.sessions.get_mut(&k).ok_or(Code::UNAUTHORIZED)?;
        if touch {
            active.last = now;
        }
        Ok(s)
    }
}
async fn session(State(a): Shared, h: HeaderMap) -> Reply {
    let raw = cookie(&h, SESSION).ok_or(Code::UNAUTHORIZED)?;
    let s = a.lookup(key(raw), false).await?;
    Ok(Json(json!({"admin":s.admin,"csrf":csrf(raw)})).into_response())
}
async fn logout(State(a): Shared, h: HeaderMap) -> Reply {
    let raw = cookie(&h, SESSION).ok_or(Code::UNAUTHORIZED)?;
    check(&h, raw)?;
    let s = a
        .store
        .lock()
        .await
        .sessions
        .remove(&key(raw))
        .ok_or(Code::UNAUTHORIZED)?;
    s.queries.stop();
    Ok((
        Code::NO_CONTENT,
        [(header::SET_COOKIE, set(SESSION, "", 0))],
    )
        .into_response())
}
async fn data(State(a): Shared, req: Request) -> Reply {
    let raw = cookie(req.headers(), SESSION).ok_or(Code::UNAUTHORIZED)?;
    let k = key(raw);
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        check(req.headers(), raw)?;
    }
    let s = a.lookup(k, true).await?;
    if s.admin {
        return Err(Code::FORBIDDEN);
    }
    let response = s.app.oneshot(req).await.unwrap_or_else(|e| match e {});
    a.lookup(k, false).await?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_expire_and_do_not_depend_on_account_existence() {
        let now = Instant::now();
        let mut store = Store::default();
        let name = key("unknown");
        for _ in 0..5 {
            store.reserve(name, now).unwrap();
            store.attempts.entry(name).or_default().fail(now);
        }
        assert_eq!(store.reserve(name, now), Err(Code::TOO_MANY_REQUESTS));
        store.reserve(name, now + Duration::from_secs(30)).unwrap();
        for n in 7..30 {
            store
                .reserve(key(&n.to_string()), now + Duration::from_secs(30))
                .unwrap();
        }
        assert_eq!(
            store.reserve(key("other"), now + Duration::from_secs(30)),
            Err(Code::TOO_MANY_REQUESTS)
        );
        store.reserve(name, now + IDLE).unwrap();
        assert!(store.attempts.is_empty());
    }
    #[test]
    fn session_expiry_has_two_independent_bounds() {
        let now = Instant::now();
        let mut s = Session {
            id: Uuid::new_v4(),
            credential: key("phc"),
            admin: false,
            created: now,
            last: now,
            app: Router::new(),
            queries: ActiveQueries::default(),
        };
        assert!(s.valid(now));
        assert!(!s.valid(now + IDLE));
        s.last = now + LIFE - Duration::from_secs(1);
        assert!(s.valid(s.last));
        assert!(!s.valid(now + LIFE));
    }
}
