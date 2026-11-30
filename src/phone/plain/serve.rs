//! The no-certificate listener (REQ-047 S-1, S-2): plain HTTP on the phone
//! port + 1 (47822), private IPv4 sources on a local subnet only, a `Host`
//! naming this laptop; the HTTPS port of REQ-036 is not listening. Serves
//! the app, its scripts and the vendored library from the executable, and
//! the v1 protocol: pairing (`/pair/*`), sessions (`/s/challenge`,
//! `/s/open`) and sealed calls (`/s/call`). Every refusal does nothing.
use super::{
    allow::plain_allowed,
    pairing::{PairError, Status},
    session::{self, Session},
    wire::{self, Direction},
};
use crate::{
    daemon::Control,
    phone::{
        allow::phone_reply,
        limits::{self, Bucket, Kind},
        net::{Cached, Interface, host_allowed, is_lan_source, site_names},
        replay::{Begin, client_id, digest, phone_key},
        server::{Running, announce},
        service::{Shared, local_interfaces, lock, now, now_ms, random_bytes},
    },
    protocol::Request,
};
use anyhow::{Context, Result};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, Path as UrlPath, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

include!(concat!(env!("OUT_DIR"), "/vendor_files.rs"));

const PAGE: &str = include_str!("../web/index.html");
const PAIR_PAGE: &str = include_str!("../web/plain/pair.html");
const IMPORT_MAP: &str = include_str!("../web/plain/importmap.json");
const MARKER: &str = "<!--importmap-->";
const SCRIPT: &str = include_str!("../web/phone.js");
const STYLE: &str = include_str!("../web/phone.css");
const MANIFEST: &str = include_str!("../web/manifest.webmanifest");
const ICON: &str = include_str!("../../admin/icon.svg");
const PLAIN_SCRIPTS: &[(&str, &str)] = &[
    ("wire.js", include_str!("../web/plain/wire.js")),
    ("plain.js", include_str!("../web/plain/plain.js")),
    ("pair.js", include_str!("../web/plain/pair.js")),
];
/// A request body: the message limit (16000 bytes) sealed, with room.
const BODY_LIMIT: usize = 64 * 1024;

/// A page with its import map inline, the only inline script (S-2).
pub fn with_import_map(page: &str) -> String {
    page.replacen(
        MARKER,
        &format!("<script type=\"importmap\">{IMPORT_MAP}</script>"),
        1,
    )
}
/// The CSP: scripts from this listener plus the import map by its hash;
/// nothing from another host (S-2, AC-5).
pub fn policy() -> String {
    use sha2::Digest;
    let hash = data_encoding::BASE64.encode(&sha2::Sha256::digest(IMPORT_MAP.as_bytes()));
    format!(
        "default-src 'none'; script-src 'self' 'sha256-{hash}'; style-src 'self'; img-src 'self' blob:; manifest-src 'self'; connect-src 'self'; base-uri 'none'; object-src 'none'; frame-ancestors 'none'; form-action 'self'"
    )
}

#[derive(Clone)]
struct Plain {
    shared: Arc<Shared>,
    control: Control,
    closed: Arc<AtomicBool>,
    policy: Arc<String>,
    interfaces: Arc<Mutex<Cached<Vec<Interface>>>>,
    notify: bool,
}
impl Plain {
    fn port(&self) -> u16 {
        lock(&self.shared.book).port().wrapping_add(1)
    }
    /// A LAN source, a `Host` naming this listener, and a browser Origin of
    /// this app; the validated Host, lower-cased, is the protocol's origin.
    fn admitted(&self, ip: IpAddr, headers: &HeaderMap) -> Option<String> {
        if self.closed.load(Ordering::SeqCst) {
            return None;
        }
        let interfaces =
            lock(&self.interfaces).get(Instant::now(), Duration::from_secs(10), local_interfaces);
        if !is_lan_source(ip, &interfaces) {
            return None;
        }
        let names = site_names(&self.shared.addresses(), &self.shared.host());
        let port = self.port();
        let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
        if !host_allowed(host, &names, port) {
            return None;
        }
        let origin_ok = headers
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            .is_none_or(|origin| {
                names
                    .iter()
                    .any(|n| origin.eq_ignore_ascii_case(&format!("http://{n}:{port}")))
            });
        origin_ok.then(|| host.unwrap_or_default().to_ascii_lowercase())
    }
    fn secure(&self, mut response: Response) -> Response {
        let set = response.headers_mut();
        if let Ok(value) = HeaderValue::from_str(&self.policy) {
            set.insert(header::CONTENT_SECURITY_POLICY, value);
        }
        set.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
        set.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
        set.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        set.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        response
    }
    fn asset(
        &self,
        ip: IpAddr,
        headers: &HeaderMap,
        kind: &'static str,
        body: Vec<u8>,
    ) -> Response {
        if self.admitted(ip, headers).is_none() {
            return StatusCode::FORBIDDEN.into_response();
        }
        let mut response = body.into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
        self.secure(response)
    }
    fn json(&self, value: Value) -> Response {
        self.secure(Json(value).into_response())
    }
    fn refuse(&self, status: StatusCode, message: impl ToString) -> Response {
        self.secure(
            (
                status,
                Json(json!({"result": "error", "message": message.to_string()})),
            )
                .into_response(),
        )
    }
    /// Before a session: the source not blocked and, for pairing and
    /// challenges, a token from its bucket.
    fn limited(&self, ip: IpAddr, request: limits::Unauthenticated) -> Option<Response> {
        let now = now_ms();
        let mut limits = lock(&self.shared.limits);
        if limits.failures.get(&ip).is_some_and(|f| f.blocked(now)) {
            return Some(self.retry(limits::FAILURE_WAIT_MS / 1000));
        }
        if !limits::charged(request) {
            return None;
        }
        let bucket = *limits
            .unauthenticated
            .entry(ip)
            .or_insert_with(|| Bucket::full(limits::UNAUTHENTICATED, now));
        let (next, ok) = bucket.take(limits::UNAUTHENTICATED, now);
        limits.unauthenticated.insert(ip, next);
        (!ok).then(|| self.retry(next.retry_after(limits::UNAUTHENTICATED)))
    }
    fn retry(&self, seconds: u64) -> Response {
        let mut response = self.refuse(
            StatusCode::TOO_MANY_REQUESTS,
            format!("Too many requests: wait {seconds} s"),
        );
        if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
    fn failed(&self, ip: IpAddr) {
        let mut limits = lock(&self.shared.limits);
        let next = limits
            .failures
            .get(&ip)
            .copied()
            .unwrap_or_default()
            .fail(now_ms());
        limits.failures.insert(ip, next);
    }
}

fn bind(port: u16) -> Result<tokio::net::TcpListener> {
    let listener = std::net::TcpListener::bind(("0.0.0.0", port))
        .with_context(|| format!("Port {port} is in use or not allowed"))?;
    listener.set_nonblocking(true)?;
    Ok(tokio::net::TcpListener::from_std(listener)?)
}

/// Starts the plain listener on the phone port + 1.
pub fn start(
    shared: Arc<Shared>,
    control: Control,
    notify: bool,
) -> std::pin::Pin<Box<dyn Future<Output = Result<Running>> + Send>> {
    Box::pin(async move {
        let port = lock(&shared.book).port();
        anyhow::ensure!(port < u16::MAX, "Choose a port below 65535");
        // The key the QR pins exists before the first pairing.
        shared.plain.identity()?;
        let listener = bind(port + 1)?;
        let closed = Arc::new(AtomicBool::new(false));
        let state = Plain {
            shared: shared.clone(),
            control,
            closed: closed.clone(),
            policy: Arc::new(policy()),
            interfaces: Arc::default(),
            notify,
        };
        let app = Router::new()
            .route("/", get(page))
            .route("/pair", get(pair_page))
            .route("/phone.js", get(script))
            .route("/phone.css", get(style))
            .route("/icon.svg", get(icon))
            .route("/manifest.webmanifest", get(manifest))
            .route("/plain/{file}", get(plain_script))
            .route("/vendor/{*path}", get(vendor))
            .route("/pair/start", post(pair_start))
            .route("/pair/confirm", post(pair_confirm))
            .route("/pair/status", post(pair_status))
            .route("/s/challenge", get(challenge))
            .route("/s/open", post(open))
            .route("/s/call", post(call))
            .layer(DefaultBodyLimit::max(BODY_LIMIT))
            .with_state(state);
        let serving = tokio::spawn(async move {
            if let Err(e) = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            {
                eprintln!("Phone app stopped: {e}");
            }
        });
        let mdns = match announce(&shared.host(), port + 1) {
            Ok(daemon) => Some(daemon),
            Err(e) => {
                eprintln!("Phone host name not announced: {e:#}");
                None
            }
        };
        Ok(Running::new(vec![serving], closed, mdns))
    })
}

type Client = ConnectInfo<SocketAddr>;

async fn page(State(p): State<Plain>, ConnectInfo(c): Client, headers: HeaderMap) -> Response {
    p.asset(
        c.ip(),
        &headers,
        "text/html; charset=utf-8",
        with_import_map(PAGE).into_bytes(),
    )
}
async fn pair_page(State(p): State<Plain>, ConnectInfo(c): Client, headers: HeaderMap) -> Response {
    p.asset(
        c.ip(),
        &headers,
        "text/html; charset=utf-8",
        with_import_map(PAIR_PAGE).into_bytes(),
    )
}
async fn script(State(p): State<Plain>, ConnectInfo(c): Client, headers: HeaderMap) -> Response {
    p.asset(
        c.ip(),
        &headers,
        "text/javascript; charset=utf-8",
        SCRIPT.into(),
    )
}
async fn style(State(p): State<Plain>, ConnectInfo(c): Client, headers: HeaderMap) -> Response {
    p.asset(c.ip(), &headers, "text/css; charset=utf-8", STYLE.into())
}
async fn icon(State(p): State<Plain>, ConnectInfo(c): Client, headers: HeaderMap) -> Response {
    p.asset(c.ip(), &headers, "image/svg+xml", ICON.into())
}
async fn manifest(State(p): State<Plain>, ConnectInfo(c): Client, headers: HeaderMap) -> Response {
    p.asset(
        c.ip(),
        &headers,
        "application/manifest+json",
        MANIFEST.into(),
    )
}
async fn plain_script(
    State(p): State<Plain>,
    ConnectInfo(c): Client,
    UrlPath(file): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    match PLAIN_SCRIPTS.iter().find(|(name, _)| *name == file) {
        Some((_, body)) => p.asset(
            c.ip(),
            &headers,
            "text/javascript; charset=utf-8",
            body.as_bytes().to_vec(),
        ),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn vendor(
    State(p): State<Plain>,
    ConnectInfo(c): Client,
    UrlPath(path): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    match VENDOR.iter().find(|(name, _)| *name == path) {
        Some((_, body)) => p.asset(
            c.ip(),
            &headers,
            "text/javascript; charset=utf-8",
            body.to_vec(),
        ),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn bytes<const N: usize>(text: &str, what: &'static str) -> Result<[u8; N], String> {
    wire::parse_b64u(text)
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| format!("invalid {what}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartBody {
    v: u8,
    phone_pub: String,
    nonce: String,
    name: String,
}
/// P1: the phone's key, nonce and name; the bridge answers its key and nonce.
async fn pair_start(
    State(p): State<Plain>,
    ConnectInfo(c): Client,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ip = c.ip();
    let Some(origin) = p.admitted(ip, &headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if let Some(refused) = p.limited(ip, limits::Unauthenticated::Pair) {
        return refused;
    }
    let parsed = serde_json::from_slice::<StartBody>(&body)
        .map_err(|e| e.to_string())
        .and_then(|b| {
            (b.v == 1).then_some(()).ok_or("invalid version")?;
            Ok((
                bytes::<32>(&b.phone_pub, "phone key")?,
                bytes::<32>(&b.nonce, "nonce")?,
                b.name,
            ))
        });
    let (phone_pub, nonce_p, name) = match parsed {
        Ok(parsed) => parsed,
        Err(e) => return p.refuse(StatusCode::BAD_REQUEST, e),
    };
    let (identity, nonce_b) = match (p.shared.plain.identity(), random_bytes::<32>()) {
        (Ok(identity), Ok(nonce)) => (identity, nonce),
        (Err(e), _) | (_, Err(e)) => {
            return p.refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"));
        }
    };
    let book = lock(&p.shared.book).clone();
    let mut offer = lock(&p.shared.plain.offer);
    let Some(current) = offer.as_ref() else {
        return p.refuse(StatusCode::FORBIDDEN, PairError::NoOffer);
    };
    match current.start(
        &identity.public,
        phone_pub,
        &nonce_p,
        &nonce_b,
        &name,
        &origin,
        &ip.to_string(),
        &book,
        now(),
    ) {
        Ok(next) => {
            *offer = Some(next);
            p.json(json!({"v": 1, "bridge_pub": wire::b64u(&identity.public), "nonce": wire::b64u(&nonce_b)}))
        }
        Err(e) => p.refuse(StatusCode::FORBIDDEN, e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MacBody {
    v: u8,
    mac: String,
}
fn mac_of(body: &Bytes) -> Result<[u8; 32], String> {
    let parsed: MacBody = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    (parsed.v == 1).then_some(()).ok_or("invalid version")?;
    bytes::<32>(&parsed.mac, "mac")
}
/// P2: the phone's MAC; a wrong one burns the code.
async fn pair_confirm(
    State(p): State<Plain>,
    ConnectInfo(c): Client,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ip = c.ip();
    if p.admitted(ip, &headers).is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(refused) = p.limited(ip, limits::Unauthenticated::Session) {
        return refused;
    }
    let mac = match mac_of(&body) {
        Ok(mac) => mac,
        Err(e) => return p.refuse(StatusCode::BAD_REQUEST, e),
    };
    let mut offer = lock(&p.shared.plain.offer);
    let Some(current) = offer.as_ref() else {
        return p.refuse(StatusCode::FORBIDDEN, PairError::NoOffer);
    };
    let (next, result) = current.confirm(&mac, now());
    *offer = Some(next);
    match result {
        Ok(mac_b) => p.json(json!({"v": 1, "mac": wire::b64u(&mac_b)})),
        Err(e) => {
            if e == PairError::BadMac {
                p.failed(ip);
            }
            p.refuse(StatusCode::FORBIDDEN, e)
        }
    }
}
/// P3: pending, accepted (with the bridge's signature) or refused.
async fn pair_status(
    State(p): State<Plain>,
    ConnectInfo(c): Client,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if p.admitted(c.ip(), &headers).is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mac = match mac_of(&body) {
        Ok(mac) => mac,
        Err(e) => return p.refuse(StatusCode::BAD_REQUEST, e),
    };
    let offer = lock(&p.shared.plain.offer).clone();
    let Some(offer) = offer else {
        return p.json(json!({"v": 1, "state": "refused"}));
    };
    match offer.status(&mac, now()) {
        Status::Pending => p.json(json!({"v": 1, "state": "pending"})),
        Status::Refused => p.json(json!({"v": 1, "state": "refused"})),
        Status::Accepted => {
            let (Some(started), Ok(identity)) = (offer.started(), p.shared.plain.identity()) else {
                return p.json(json!({"v": 1, "state": "refused"}));
            };
            let sig = wire::sign(&identity.pair, &wire::pair_ok_message(&started.transcript));
            p.json(json!({"v": 1, "state": "accepted", "sig": wire::b64u(&sig)}))
        }
    }
}

/// A single-use challenge for opening a session.
async fn challenge(State(p): State<Plain>, ConnectInfo(c): Client, headers: HeaderMap) -> Response {
    let ip = c.ip();
    if p.admitted(ip, &headers).is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(refused) = p.limited(ip, limits::Unauthenticated::Challenge) {
        return refused;
    }
    let challenge = match random_bytes::<32>() {
        Ok(bytes) => bytes,
        Err(e) => return p.refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    };
    if !lock(&p.shared.plain.challenges).issue(challenge, now()) {
        return p.retry(session::CHALLENGE_SECONDS);
    }
    p.json(json!({"v": 1, "challenge": wire::b64u(&challenge)}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenBody {
    v: u8,
    phone: String,
    eph: String,
    challenge: String,
    sig: String,
}
/// Opens a session (R-1): the phone's ephemeral key signed with its pinned
/// key over a fresh challenge; the bridge answers its own, signed.
async fn open(
    State(p): State<Plain>,
    ConnectInfo(c): Client,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ip = c.ip();
    let Some(origin) = p.admitted(ip, &headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if let Some(refused) = p.limited(ip, limits::Unauthenticated::Session) {
        return refused;
    }
    let unauthorized = |p: &Plain| {
        p.failed(ip);
        StatusCode::UNAUTHORIZED.into_response()
    };
    let Ok(parsed) = serde_json::from_slice::<OpenBody>(&body) else {
        return p.refuse(StatusCode::BAD_REQUEST, "invalid envelope");
    };
    let (Ok(eph_p), Ok(challenge), Ok(sig)) = (
        bytes::<32>(&parsed.eph, "key"),
        bytes::<32>(&parsed.challenge, "challenge"),
        bytes::<64>(&parsed.sig, "signature"),
    ) else {
        return p.refuse(StatusCode::BAD_REQUEST, "invalid envelope");
    };
    if parsed.v != 1 {
        return p.refuse(StatusCode::BAD_REQUEST, "invalid version");
    }
    let now = now();
    let device = lock(&p.shared.book)
        .devices
        .iter()
        .find(|d| d.key.is_ed25519() && wire::fingerprint(d.key.raw()) == parsed.phone)
        .cloned();
    let Some(device) = device else {
        return unauthorized(&p);
    };
    if !session::pairing_valid(&device, now) {
        return p.refuse(StatusCode::FORBIDDEN, session::SessionError::PairingExpired);
    }
    let Ok(identity) = p.shared.plain.identity() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let fresh = lock(&p.shared.plain.challenges).take(&challenge, now);
    let m_open = wire::open_message(&identity.public, &eph_p, &challenge, &origin);
    if !fresh || wire::verify(device.key.raw(), &m_open, &sig).is_err() {
        return unauthorized(&p);
    }
    let Ok((eph_b, shared)) = exchange(&eph_p) else {
        return unauthorized(&p);
    };
    let Ok(session_id) = random_bytes::<{ wire::SESSION_LEN }>() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let m_ok = wire::open_ok_message(&m_open, &eph_b, &session_id);
    let Ok((k_p2b, k_b2p)) = wire::derive_keys(&shared, &m_ok) else {
        return unauthorized(&p);
    };
    let sig_b = wire::sign(&identity.pair, &m_ok);
    let address = ip.to_string();
    let opened = lock(&p.shared.plain.sessions).insert(
        session_id,
        Session {
            device: device.id,
            k_p2b,
            k_b2p,
            created: now,
            last_used: now,
            last_n: 0,
            address: address.clone(),
        },
        now,
    );
    if !opened {
        return p.retry(60);
    }
    // R-6: a sign-in from an address this phone has not used before.
    let (seen, new_address) = lock(&p.shared.book).signed_in(device.id, now, &address);
    if let Err(e) = p.shared.save_book(seen) {
        eprintln!("Phone last use not saved: {e:#}");
    }
    if new_address {
        let body = format!("phone {} signed in from {address}", device.name);
        let enabled = p.notify;
        tokio::spawn(
            async move { crate::lan::notify::show(enabled, "Phone signed in", &body).await },
        );
    }
    p.json(json!({"v": 1, "s": wire::b64u(&session_id), "eph": wire::b64u(&eph_b), "sig": wire::b64u(&sig_b)}))
}

/// The bridge's ephemeral X25519 key and the shared value with `eph_p`.
fn exchange(eph_p: &[u8; 32]) -> Result<([u8; 32], [u8; 32])> {
    use ring::agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral};
    let rng = ring::rand::SystemRandom::new();
    let private = EphemeralPrivateKey::generate(&X25519, &rng)
        .map_err(|_| anyhow::anyhow!("No system randomness"))?;
    let public: [u8; 32] = private
        .compute_public_key()
        .map_err(|_| anyhow::anyhow!("No X25519 key"))?
        .as_ref()
        .try_into()?;
    let shared = agree_ephemeral(private, &UnparsedPublicKey::new(&X25519, eph_p), |k| {
        <[u8; 32]>::try_from(k)
    })
    .map_err(|_| anyhow::anyhow!("Key exchange refused"))??;
    Ok((public, shared))
}

/// A sealed call (R-2..R-4): opened and verified, then through the
/// no-certificate allowlist; the reply is sealed and signed with the same
/// counter. Refused before a session exists: a bare 401 or 403.
async fn call(
    State(p): State<Plain>,
    ConnectInfo(c): Client,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ip = c.ip();
    if p.admitted(ip, &headers).is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(sealed) = wire::parse_request(&body, BODY_LIMIT) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let now = now();
    let book = lock(&p.shared.book).clone();
    let key_of = |id: uuid::Uuid| book.device(id).map(|d| d.key.raw().to_vec());
    let accepted = lock(&p.shared.plain.sessions).accept(&sealed, &key_of, &ip.to_string(), now);
    let (plain, session) = match accepted {
        Ok(accepted) => accepted,
        Err(_) => return StatusCode::UNAUTHORIZED.into_response(),
    };
    let Some(device) = book.device(session.device).cloned() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let (status, answer) = answer(&p, &device, &plain).await;
    let reply = json!({"status": status.as_u16(), "body": answer}).to_string();
    let Some(id) = sealed.session else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Ok(identity) = p.shared.plain.identity() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    match wire::seal_signed(
        &session.k_b2p,
        &identity.pair,
        Direction::Reply,
        &id,
        sealed.n,
        reply.as_bytes(),
    ) {
        Ok(reply) => p.secure(
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json")],
                wire::encode(&reply),
            )
                .into_response(),
        ),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// What a call answers inside the sealed reply: its status and body.
async fn answer(
    p: &Plain,
    device: &crate::phone::model::Device,
    plain: &[u8],
) -> (StatusCode, Value) {
    let error = |status: StatusCode, message: &str| {
        (status, json!({"result": "error", "message": message}))
    };
    let Ok(value) = serde_json::from_slice::<Value>(plain) else {
        return error(StatusCode::BAD_REQUEST, "invalid request");
    };
    // Answered here (REQ-051): this phone's send-as-user switch (REQ-047).
    if crate::phone::allow::is_phone_info(&value) {
        if let Some(wait) = admit_device(p, device.id, Kind::Read) {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("Too many requests: wait {wait} s"),
            );
        }
        return (
            StatusCode::OK,
            crate::phone::allow::phone_info(device.send_as_user),
        );
    }
    let request: Request = match crate::phone::replay::decode_request(&value) {
        Ok(request) => request,
        Err(e) => return error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    if !plain_allowed(&request, device.send_as_user) {
        return error(
            StatusCode::FORBIDDEN,
            "Not available from the phone in no-certificate mode",
        );
    }
    let kind = limits::kind(&request);
    if let Some(wait) = admit_device(p, device.id, kind) {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            &format!("Too many requests: wait {wait} s"),
        );
    }
    let replay = client_id(&value)
        .filter(|_| kind == Kind::Send)
        .map(|id| phone_key(device.id, id));
    if let Some(key) = replay {
        match lock(&p.shared.replays).begin(key, digest(&value), now()) {
            Begin::New => {}
            Begin::InFlight => {
                return error(
                    StatusCode::CONFLICT,
                    "This message is still being sent: check the conversation",
                );
            }
            Begin::Done(answer) => return (StatusCode::OK, answer),
            Begin::Mismatch => {
                return error(
                    StatusCode::CONFLICT,
                    "This client_id was already used for another message",
                );
            }
        }
    }
    let reply = phone_reply(p.control.call_phone(device.id, request).await);
    if let crate::protocol::Reply::Conflict { message } = &reply {
        return error(StatusCode::CONFLICT, message);
    }
    let answer = crate::admin::page_reply(reply);
    if let Some(key) = replay {
        lock(&p.shared.replays).finish(key, answer.clone());
    }
    (StatusCode::OK, answer)
}

/// A phone's rate per kind of call; the seconds to wait when it is spent.
fn admit_device(p: &Plain, device: uuid::Uuid, kind: Kind) -> Option<u64> {
    let now = now_ms();
    let mut limits = lock(&p.shared.limits);
    let mut take = |kind: Kind| {
        let rate = limits::rate(kind);
        let bucket = *limits
            .devices
            .entry((device, kind))
            .or_insert_with(|| Bucket::full(rate, now));
        let (next, ok) = bucket.take(rate, now);
        limits.devices.insert((device, kind), next);
        (!ok).then(|| next.retry_after(rate))
    };
    limits::buckets(kind).iter().find_map(|k| take(*k))
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod tests;
