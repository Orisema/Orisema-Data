//! One local process. Restart invalidates every challenge and session.
use crate::{
    admin, api,
    error::AppError,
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
use tokio::sync::{Mutex, RwLock, Semaphore, watch};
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
    level: usize,
}
impl Attempts {
    fn fail(&mut self, now: Instant) {
        const DELAYS: [u64; 6] = [30, 60, 120, 240, 480, 900];
        if self.level == 0 {
            self.failures.retain(|t| now.duration_since(*t) < IDLE);
            self.failures.push_back(now);
            if self.failures.len() < 5 {
                return;
            }
            self.failures.clear();
        }
        self.blocked = Some(now + Duration::from_secs(DELAYS[self.level]));
        self.level = (self.level + 1).min(DELAYS.len() - 1);
    }
    // Keep escalation for a full quiet window after the last penalty ends.
    fn recent(&self, now: Instant) -> bool {
        self.blocked
            .or_else(|| self.failures.back().copied())
            .is_some_and(|t| now.saturating_duration_since(t) < IDLE)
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
                s.revoke();
                false
            }
        });
        self.challenges
            .retain(|_, t| now.duration_since(*t) < SHORT);
        self.global.retain(|t| now.duration_since(*t) < SHORT);
        self.attempts.retain(|_, a| a.recent(now));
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
    deadline: watch::Sender<Option<Instant>>,
    commits: Arc<RwLock<()>>,
}
impl Session {
    fn revoke(&self) {
        self.deadline.send_replace(None);
        self.queries.stop();
    }
    // Never wait for PostgreSQL while holding the global session store.
    async fn drain_commits(&self) {
        drop(self.commits.write().await);
    }

    async fn revoke_and_wait(&self) {
        self.revoke();
        self.drain_commits().await;
    }
    async fn cancelled(&self) {
        let mut changes = self.deadline.subscribe();
        loop {
            let Some(until) = *changes.borrow_and_update() else {
                return;
            };
            if Instant::now() >= until {
                return;
            }
            tokio::select! {
                _=tokio::time::sleep_until(until.into())=>{},
                _=changes.changed()=>{},
            }
        }
    }

    fn valid(&self, now: Instant) -> bool {
        now.duration_since(self.created) < LIFE && now.duration_since(self.last) < IDLE
    }
}
#[derive(Clone)]
pub struct WritePermit {
    id: Uuid,
    credential: Key,
    valid_until: watch::Receiver<Option<Instant>>,
    commits: Arc<RwLock<()>>,
}
impl WritePermit {
    #[cfg(test)]
    pub fn fixture(id: Uuid, phc: &str, valid_until: watch::Receiver<Option<Instant>>) -> Self {
        Self {
            id,
            credential: key(phc),
            valid_until,
            commits: Default::default(),
        }
    }

    pub async fn commit(
        &self,
        mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
    ) -> Result<(), AppError> {
        // Serialize credential and grant changes with the inventory commit.
        let phc: Option<String> = sqlx::query_scalar(
            "SELECT a.password_phc FROM local_accounts a
             JOIN local_inventory_operator o ON o.account_id=a.id
             CROSS JOIN installation_state i
             WHERE a.id=$1 AND a.enabled AND NOT a.is_admin AND i.initialized_at IS NOT NULL
             FOR SHARE OF a,o,i",
        )
        .bind(self.id)
        .fetch_optional(&mut *tx)
        .await?;
        if phc.is_none_or(|p| key(&p) != self.credential) {
            return Err(AppError::Unauthorized);
        }
        self.finish(tx.commit()).await
    }

    async fn finish(
        &self,
        commit: impl Future<Output = Result<(), sqlx::Error>> + Send + 'static,
    ) -> Result<(), AppError> {
        // Revocation clears the deadline before draining readers. A writer
        // admitted here owns its guard until PostgreSQL returns, even when
        // cancellation or a disconnected client drops the request future.
        let guard = self.commits.clone().read_owned().await;
        if self
            .valid_until
            .borrow()
            .is_none_or(|until| Instant::now() >= until)
        {
            return Err(AppError::Unauthorized);
        }
        tokio::spawn(async move {
            let _guard = guard;
            commit.await
        })
        .await
        .map_err(|_| AppError::Internal)??;
        Ok(())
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
    let (deadline, valid_until) = watch::channel(None);
    let credential = key(&encoded);
    let commits = Arc::new(RwLock::new(()));
    service.repository.1 = Some(WritePermit {
        commits: commits.clone(),
        id,
        credential,
        valid_until,
    });
    let app = api::router(Arc::new(service), a.max);
    let mut store = a.store.lock().await;
    store.attempts.remove(&name);
    let replaced = cookie(&h, SESSION).and_then(|raw| store.sessions.remove(&key(raw)));
    if let Some(old) = &replaced {
        old.revoke();
    }
    if store.sessions.len() >= 64 {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    let now = Instant::now();
    deadline.send_replace(Some(now + IDLE));
    store.sessions.insert(
        key(&raw),
        Session {
            id,
            credential,
            deadline,
            commits,
            admin,
            created: now,
            last: now,
            app,
            queries,
        },
    );
    drop(store);
    if let Some(old) = replaced {
        old.drain_commits().await;
    }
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
            s.revoke();
            drop(store);
            s.drain_commits().await;
            return Err(Code::UNAUTHORIZED);
        }
        let now = Instant::now();
        store.prune(now);
        let active = store.sessions.get_mut(&k).ok_or(Code::UNAUTHORIZED)?;
        if touch {
            active.last = now;
            active
                .deadline
                .send_replace(Some((now + IDLE).min(active.created + LIFE)));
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
    s.revoke_and_wait().await;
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
    let operation = async {
        // An upload may outlive the credentials checked when its headers arrived.
        let (parts, body) = req.into_parts();
        let bytes = axum::body::to_bytes(body, crate::api::MAX_BODY)
            .await
            .map_err(|_| Code::PAYLOAD_TOO_LARGE)?;
        a.lookup(k, false).await?;
        let req = Request::from_parts(parts, axum::body::Body::from(bytes));
        Ok::<_, Code>(
            s.app
                .clone()
                .oneshot(req)
                .await
                .unwrap_or_else(|e| match e {}),
        )
    };
    let response = tokio::select! {
        biased;
        _=s.cancelled()=>{s.queries.stop();return Err(Code::UNAUTHORIZED)},
        result=operation=>result?,
    };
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
        store
            .reserve(name, now + IDLE + Duration::from_secs(30))
            .unwrap();
        assert!(store.attempts.is_empty());
    }
    #[test]
    fn progressive_delays_survive_the_initial_window_and_reset_after_quiet() {
        let mut store = Store::default();
        let name = key("operator");
        let mut now = Instant::now();
        for _ in 0..4 {
            store.attempts.entry(name).or_default().fail(now);
        }
        for seconds in [30, 60, 120, 240, 480, 900, 900] {
            store.reserve(name, now).unwrap();
            store.attempts.entry(name).or_default().fail(now);
            now += Duration::from_secs(seconds);
            assert_eq!(
                store.reserve(name, now - Duration::from_nanos(1)),
                Err(Code::TOO_MANY_REQUESTS)
            );
            assert!(!store.attempts[&name].limited(now));
        }
        store.reserve(name, now + IDLE).unwrap();
        assert!(!store.attempts.contains_key(&name));
    }

    fn session_with_permit() -> (Session, WritePermit) {
        let now = Instant::now();
        let (deadline, valid_until) = watch::channel(Some(now + IDLE));
        let session = Session {
            id: Uuid::new_v4(),
            credential: key("test"),
            admin: false,
            created: now,
            last: now,
            app: Router::new(),
            queries: ActiveQueries::default(),
            deadline,
            commits: Default::default(),
        };
        let permit = WritePermit {
            id: session.id,
            credential: session.credential,
            valid_until,
            commits: session.commits.clone(),
        };
        (session, permit)
    }

    #[tokio::test]
    async fn logout_waits_for_authorized_commit_even_after_disconnect() {
        let (session, permit) = session_with_permit();
        let (resume, paused) = tokio::sync::oneshot::channel();
        let (done, completed) = tokio::sync::oneshot::channel();
        // Poll to the exact point after authorization. The spawned commit
        // cannot finish until the test explicitly releases it.
        let mut request = Box::pin(permit.finish(async move {
            paused.await.unwrap();
            done.send(()).unwrap();
            Ok(())
        }));
        assert!(futures_util::poll!(&mut request).is_pending());
        drop(request);
        let mut logout = Box::pin(session.revoke_and_wait());
        assert!(futures_util::poll!(&mut logout).is_pending());
        assert!(session.deadline.borrow().is_none());
        resume.send(()).unwrap();
        logout.await;
        completed.await.unwrap();
    }

    #[tokio::test]
    async fn revocation_before_final_check_prevents_commit() {
        let (session, permit) = session_with_permit();
        let held = session.commits.write().await;
        let mut request =
            Box::pin(permit.finish(async { panic!("a revoked transaction must never commit") }));
        assert!(futures_util::poll!(&mut request).is_pending());
        let mut logout = Box::pin(session.revoke_and_wait());
        assert!(futures_util::poll!(&mut logout).is_pending());
        drop(held);
        let (result, ()) = tokio::join!(request, logout);
        assert!(matches!(result, Err(AppError::Unauthorized)));
    }

    #[tokio::test]
    async fn pending_operation_observes_expiration_and_revocation() {
        for expired in [true, false] {
            let now = Instant::now();
            let (session, _) = session_with_permit();
            let cancelled = session.cancelled();
            tokio::pin!(cancelled);
            assert!(futures_util::poll!(&mut cancelled).is_pending());
            if expired {
                session.deadline.send_replace(Some(now));
            } else {
                session.revoke();
            }
            tokio::time::timeout(Duration::from_secs(1), cancelled)
                .await
                .unwrap();
        }
    }
    #[test]
    fn session_expiry_has_two_independent_bounds() {
        let (mut s, _) = session_with_permit();
        let now = s.created;
        assert!(s.valid(now));
        assert!(!s.valid(now + IDLE));
        s.last = now + LIFE - Duration::from_secs(1);
        assert!(s.valid(s.last));
        assert!(!s.valid(now + LIFE));
    }
}
