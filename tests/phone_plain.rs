//! Phone access without a certificate (REQ-047) against a real bridge: the
//! admin page offers a pairing code, and a test phone speaking protocol v1
//! (Ed25519 keys, X25519 sessions, sealed and signed calls, all through the
//! bridge's own wire module) pairs over plain HTTP from this machine's LAN
//! address, opens a session and calls the no-certificate allowlist.
//! Not on Windows: phone access is macOS and Linux only.
#![cfg(unix)]
use ring::{
    agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral},
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use session_bridge::{
    phone::plain::wire::{self, Direction, MacLabel},
    protocol::{Reply, Request},
};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UnixListener},
};

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node};

const NAME: &str = "Test iPhone";

/// A PNG of noise, so it spans many chunks (REQ-051).
fn noisy_png(side: u32) -> Vec<u8> {
    let mut state = 0x9e37_79b9u32;
    let image = image::RgbaImage::from_fn(side, side, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        image::Rgba(state.to_le_bytes())
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
/// The requests that upload `bytes` as one image: begin needs the upload id
/// of its answer, so the chunks and the finish are built from it.
fn image_chunks(upload_id: &str, bytes: &[u8]) -> Vec<Value> {
    use session_bridge::attachments::CHUNK_MAX;
    bytes
        .chunks(CHUNK_MAX as usize)
        .enumerate()
        .map(|(index, chunk)| {
            json!({"method": "attachment_chunk", "upload_id": upload_id, "index": index,
                "data": data_encoding::BASE64.encode(chunk)})
        })
        .collect()
}
fn image_begin(bytes: &[u8]) -> Value {
    json!({"method": "attachment_begin", "name": "photo.png", "mime": "image/png",
        "size": bytes.len(), "sha256": sha256_hex(bytes)})
}

fn lan_address() -> Option<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .ok()?
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) if v4.ip.is_private() => Some(v4.ip),
            _ => None,
        })
        .next()
}
fn free_port_pair() -> u16 {
    loop {
        let first = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = first.local_addr().unwrap().port();
        if port < u16::MAX && std::net::TcpListener::bind(("0.0.0.0", port + 1)).is_ok() {
            return port;
        }
    }
}

/// Turns phone access on at a free port pair; tries another pair only when
/// a port was taken between its check and the bridge's bind (address in
/// use). Returns the first port and the reply.
async fn phone_access_on(page: &AdminPage) -> (u16, Value) {
    for _ in 0..5 {
        let port = free_port_pair();
        let body = json!({"method": "phone_access", "enabled": true, "port": port});
        let (status, reply) = page.call(body.clone()).await;
        let message = reply["message"].as_str().unwrap_or_default();
        if reply["result"] == "error" && message.contains("Address already in use") {
            eprintln!("{body} -> {reply}; trying another port pair");
            continue;
        }
        assert_eq!(status, 200, "{body} -> {reply}");
        assert_ne!(reply["result"], "error", "{body} -> {reply}");
        return (port, reply);
    }
    panic!("No free phone port pair in 5 tries")
}

fn inbox() -> (tempfile::TempDir, UnixListener, PathBuf) {
    let sockets = tempfile::Builder::new()
        .prefix("sb-pp-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let path = dir.join("a.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    (sockets, listener, path)
}

/// One HTTP request; the status, the head (lower case) and the body.
async fn http(
    address: SocketAddr,
    method: &str,
    path: &str,
    host: &str,
    body: &str,
) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let at = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(response.len(), |p| p + 4);
    let head = String::from_utf8_lossy(&response[..at]).to_ascii_lowercase();
    let status = head.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, head, response[at..].to_vec())
}

/// A test phone: its key, the origin it reached, and an open session.
struct TestPhone {
    key: Ed25519KeyPair,
    address: SocketAddr,
    origin: String,
    bridge_pub: Vec<u8>,
    session: Option<([u8; 16], [u8; 32], [u8; 32])>,
    n: u64,
}
impl TestPhone {
    fn public(&self) -> Vec<u8> {
        self.key.public_key().as_ref().to_vec()
    }
    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let (status, _, body) =
            http(self.address, "POST", path, &self.origin, &body.to_string()).await;
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }
    /// P1 and P2 with `code`; returns the transcript.
    async fn pair(&mut self, code: &[u8; 16], fingerprint: &str) -> [u8; 32] {
        let nonce_p = [0x33; 32];
        let (status, started) = self
            .post("/pair/start", json!({"v": 1, "phone_pub": wire::b64u(&self.public()), "nonce": wire::b64u(&nonce_p), "name": NAME}))
            .await;
        assert_eq!(status, 200, "{started}");
        self.bridge_pub = wire::parse_b64u(started["bridge_pub"].as_str().unwrap()).unwrap();
        // AC-8: the bridge key must match the QR's fingerprint.
        assert_eq!(wire::fingerprint(&self.bridge_pub), fingerprint);
        let nonce_b = wire::parse_b64u(started["nonce"].as_str().unwrap()).unwrap();
        let t = wire::pair_transcript(
            &self.bridge_pub,
            &self.public(),
            &nonce_p,
            &nonce_b,
            &self.origin,
            NAME,
        );
        let kc = wire::confirm_key(code).unwrap();
        let (status, confirmed) = self
            .post(
                "/pair/confirm",
                json!({"v": 1, "mac": wire::b64u(&wire::pair_mac(&kc, MacLabel::Phone, &t))}),
            )
            .await;
        assert_eq!(status, 200, "{confirmed}");
        let mac_b = wire::parse_b64u(confirmed["mac"].as_str().unwrap()).unwrap();
        wire::verify_pair_mac(&kc, MacLabel::Bridge, &t, &mac_b).unwrap();
        t
    }
    async fn status(&self, code: &[u8; 16], t: &[u8; 32]) -> Value {
        let kc = wire::confirm_key(code).unwrap();
        self.post(
            "/pair/status",
            json!({"v": 1, "mac": wire::b64u(&wire::pair_mac(&kc, MacLabel::Status, t))}),
        )
        .await
        .1
    }
    /// Opens a session; the status of `/s/open`.
    async fn open(&mut self) -> u16 {
        let (_, _, challenge) = http(self.address, "GET", "/s/challenge", &self.origin, "").await;
        let challenge: Value = serde_json::from_slice(&challenge).unwrap();
        let challenge = wire::parse_b64u(challenge["challenge"].as_str().unwrap()).unwrap();
        let rng = SystemRandom::new();
        let private = EphemeralPrivateKey::generate(&X25519, &rng).unwrap();
        let eph_p = private.compute_public_key().unwrap().as_ref().to_vec();
        let m_open = wire::open_message(&self.bridge_pub, &eph_p, &challenge, &self.origin);
        let (status, opened) = self
            .post("/s/open", json!({"v": 1, "phone": wire::fingerprint(&self.public()), "eph": wire::b64u(&eph_p),
                "challenge": wire::b64u(&challenge), "sig": wire::b64u(&wire::sign(&self.key, &m_open))}))
            .await;
        if status != 200 {
            return status;
        }
        let session: [u8; 16] = wire::parse_b64u(opened["s"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let eph_b = wire::parse_b64u(opened["eph"].as_str().unwrap()).unwrap();
        let m_ok = wire::open_ok_message(&m_open, &eph_b, &session);
        wire::verify(
            &self.bridge_pub,
            &m_ok,
            &wire::parse_b64u(opened["sig"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        let shared: [u8; 32] =
            agree_ephemeral(private, &UnparsedPublicKey::new(&X25519, &eph_b), |k| {
                k.try_into().unwrap()
            })
            .unwrap();
        let (p2b, b2p) = wire::derive_keys(&shared, &m_ok).unwrap();
        self.session = Some((session, p2b, b2p));
        self.n = 0;
        200
    }
    /// A sealed call with counter `n`: the HTTP status, the raw body and,
    /// when sealed, the reply's status and body (checked and opened).
    async fn call_n(&mut self, n: u64, request: Value) -> (u16, Vec<u8>, Option<(u16, Value)>) {
        let (session, p2b, b2p) = self.session.unwrap();
        let sealed = wire::seal_signed(
            &p2b,
            &self.key,
            Direction::Request,
            &session,
            n,
            request.to_string().as_bytes(),
        )
        .unwrap();
        let (status, _, body) = http(
            self.address,
            "POST",
            "/s/call",
            &self.origin,
            &wire::encode(&sealed),
        )
        .await;
        if status != 200 {
            return (status, body, None);
        }
        let reply = wire::parse_reply(&body, 1 << 20).unwrap();
        assert_eq!(reply.n, n);
        let plain =
            wire::open_signed(&b2p, &self.bridge_pub, Direction::Reply, &session, &reply).unwrap();
        let answer: Value = serde_json::from_slice(&plain).unwrap();
        (
            status,
            body,
            Some((
                answer["status"].as_u64().unwrap() as u16,
                answer["body"].clone(),
            )),
        )
    }
    async fn call(&mut self, request: Value) -> (u16, Value) {
        self.n += 1;
        let n = self.n;
        let (_, _, answer) = self.call_n(n, request).await;
        answer.expect("a sealed reply")
    }
}

/* REQ-047: AC-1..AC-4, AC-6, AC-8, AC-9, AC-11, AC-13, AC-16, M-3: a fresh
bridge is in no-certificate mode, changed only from the admin page; the
plain listener serves the app to a Host naming the laptop and the HTTPS
port is closed; a phone pairs with the code (its MAC, the bridge's MAC, the
user's accept), opens a session and calls the allowlist with sealed
requests (no plaintext on the wire); a replay, a changed body and an ended
session are refused; sends wait for the user's permission; a mode change
unpairs the phone. */
#[tokio::test]
async fn a_phone_pairs_and_calls_without_a_certificate() {
    let Some(lan) = lan_address() else {
        eprintln!(
            "No private IPv4 address on this machine: phone access cannot be reached; skipped"
        );
        return;
    };
    let (_sockets, _listener, inbox_path) = inbox();
    let mut a = Node::new("a", Some(&inbox_path));
    a.start().await;
    let page = AdminPage::open(&a).await;
    let phones = page.ok(json!({"method": "phones"})).await;
    assert_eq!(phones["phones"]["mode"], "no_certificate", "AC-1: {phones}");
    let refused = a
        .rpc(Request::PhoneMode {
            mode: session_bridge::phone::model::PhoneMode::Certificate,
            from: session_bridge::phone::model::PhoneMode::NoCertificate,
        })
        .await;
    assert!(matches!(refused, Reply::Error { .. }), "AC-2: {refused:?}");

    let (port, reply) = phone_access_on(&page).await;
    let on = reply["phones"].clone();
    assert_eq!(on["listening"], true, "{on}");
    assert_eq!(on["fingerprint"], "", "no certificate in this mode");
    let plain = SocketAddr::new(IpAddr::V4(lan), port + 1);
    let origin = format!("{lan}:{}", port + 1);
    assert!(
        TcpStream::connect(SocketAddr::new(IpAddr::V4(lan), port))
            .await
            .is_err(),
        "AC-4: no HTTPS port"
    );

    // The app, to a Host naming the laptop only (AC-4, S-2).
    let (status, head, body) = http(plain, "GET", "/", &origin, "").await;
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&body).contains("<script type=\"importmap\">"));
    assert!(
        head.contains("content-security-policy: default-src 'none'; script-src 'self' 'sha256-"),
        "{head}"
    );
    let (status, _, _) = http(plain, "GET", "/", "evil.example:80", "").await;
    assert_eq!(status, 403);
    let (status, head, _) =
        http(plain, "GET", "/vendor/noble-curves/ed25519.js", &origin, "").await;
    assert_eq!(status, 200);
    assert!(head.contains("content-type: text/javascript"), "{head}");

    // Pairing (AC-6, AC-8, AC-9).
    let offer = page.ok(json!({"method": "phone_offer"})).await["phones"]["offer"].clone();
    let code = wire::parse_code(offer["code"].as_str().unwrap()).unwrap();
    let fingerprint = offer["fingerprint"].as_str().unwrap().to_owned();
    assert!(
        offer["url"]
            .as_str()
            .unwrap()
            .starts_with(&format!("http://{lan}:{}/pair#c=", port + 1)),
        "{offer}"
    );
    let mut phone = TestPhone {
        key: Ed25519KeyPair::from_seed_unchecked(&[0x22; 32]).unwrap(),
        address: plain,
        origin: origin.clone(),
        bridge_pub: Vec::new(),
        session: None,
        n: 0,
    };
    let t = phone.pair(&code, &fingerprint).await;
    assert_eq!(phone.status(&code, &t).await["state"], "pending");
    let waiting = page.ok(json!({"method": "phones"})).await["phones"]["offer"].clone();
    assert_eq!(waiting["state"]["state"], "confirmed", "{waiting}");
    assert_eq!(waiting["state"]["key"], wire::fingerprint(&phone.public()));
    assert_eq!(waiting["state"]["device_name"], NAME);
    assert_eq!(
        page.ok(json!({"method": "phones"})).await["phones"]["devices"]
            .as_array()
            .unwrap()
            .len(),
        0,
        "nothing pinned before the accept"
    );
    let id = waiting["id"].clone();
    let accepted = page
        .ok(json!({"method": "phone_confirm", "id": id, "accept": true}))
        .await;
    let device = accepted["phones"]["devices"][0].clone();
    assert_eq!(device["send_as_user"], false);
    let status = phone.status(&code, &t).await;
    assert_eq!(status["state"], "accepted", "{status}");
    let sig = wire::parse_b64u(status["sig"].as_str().unwrap()).unwrap();
    wire::verify(&phone.bridge_pub, &wire::pair_ok_message(&t), &sig).unwrap();
    // The code is spent (AC-6).
    let (status, _) = phone.post("/pair/start", json!({"v": 1, "phone_pub": wire::b64u(&[5; 32]), "nonce": wire::b64u(&[1; 32]), "name": "x"})).await;
    assert_eq!(status, 403);

    // A session and sealed calls (AC-11, AC-13, AC-16).
    assert_eq!(phone.open().await, 200);
    let (status, raw, answer) = phone
        .call_n(
            1,
            json!({"method": "list", "sender": null, "project": null}),
        )
        .await;
    phone.n = 1;
    assert_eq!(status, 200);
    let (inner, body) = answer.unwrap();
    assert_eq!(inner, 200, "{body}");
    assert_eq!(body["result"], "sessions", "{body}");
    let raw = String::from_utf8_lossy(&raw);
    assert!(
        !raw.contains("sessions") && !raw.contains("a-session"),
        "AC-13: no plaintext on the wire"
    );
    let (status, _, _) = phone
        .call_n(
            1,
            json!({"method": "list", "sender": null, "project": null}),
        )
        .await;
    assert_eq!(status, 401, "AC-11: a replayed counter");
    let (session, p2b, _) = phone.session.unwrap();
    let mut changed = wire::seal_signed(
        &p2b,
        &phone.key,
        Direction::Request,
        &session,
        9,
        b"{\"method\":\"messages\"}",
    )
    .unwrap();
    changed.c[0] ^= 1;
    let (status, _, _) = http(plain, "POST", "/s/call", &origin, &wire::encode(&changed)).await;
    assert_eq!(status, 401, "AC-11: a changed body");
    let (inner, body) = phone
        .call(json!({"method": "save_role", "name": "qa", "prompt": "x"}))
        .await;
    assert_eq!(inner, 403, "A-3: {body}");
    let send = json!({"method": "user_send", "session_id": a.session, "message": "from the phone"});
    let (inner, _) = phone.call(send.clone()).await;
    assert_eq!(inner, 403, "A-2: sending is off by default");
    // REQ-051: AC-7: without send-as-user the phone cannot upload, and
    // phone_info says so.
    let (inner, body) = phone.call(json!({"method": "phone_info"})).await;
    assert_eq!(
        (inner, body["send_as_user"].clone()),
        (200, json!(false)),
        "{body}"
    );
    let image = noisy_png(512);
    assert!(image.len() > 1024 * 1024, "{}", image.len());
    let (inner, _) = phone.call(image_begin(&image)).await;
    assert_eq!(inner, 403, "REQ-051 U-4");
    page.ok(json!({"method": "phone_send_as_user", "device_id": device["id"], "enabled": true}))
        .await;
    let (inner, body) = phone.call(send).await;
    assert_eq!(inner, 200, "{body}");
    let (_, body) = phone.call(json!({"method": "phone_info"})).await;
    assert_eq!(body["send_as_user"], true, "{body}");

    // REQ-051: AC-10: an upload of over 1 MiB in sealed chunks gives the
    // same stored file as through the admin page.
    let (inner, begun) = phone.call(image_begin(&image)).await;
    assert_eq!(inner, 200, "{begun}");
    let upload_id = begun["upload_id"].as_str().unwrap().to_owned();
    for chunk in image_chunks(&upload_id, &image) {
        let (inner, body) = phone.call(chunk).await;
        assert_eq!(inner, 200, "{body}");
    }
    let (inner, finished) = phone
        .call(json!({"method": "attachment_finish", "upload_id": upload_id}))
        .await;
    assert_eq!(inner, 200, "{finished}");
    let from_phone = finished["attachment"]["id"].as_str().unwrap().to_owned();
    let begun = page.ok(image_begin(&image)).await;
    let upload_id = begun["upload_id"].as_str().unwrap().to_owned();
    for chunk in image_chunks(&upload_id, &image) {
        page.ok(chunk).await;
    }
    let finished = page
        .ok(json!({"method": "attachment_finish", "upload_id": upload_id}))
        .await;
    let from_page = finished["attachment"]["id"].as_str().unwrap().to_owned();
    let stored = |id: &str| std::fs::read(a.data().join(format!("attachments/{id}.png"))).unwrap();
    assert_eq!(stored(&from_phone), stored(&from_page));
    // The phone's image goes with its message; the page's is not the phone's.
    let (inner, body) = phone
        .call(
            json!({"method": "user_send", "session_id": a.session, "message": "",
            "attachments": [from_page]}),
        )
        .await;
    assert_eq!(
        (inner, body["result"].clone()),
        (200, json!("error")),
        "{body}"
    );
    let (inner, body) = phone
        .call(
            json!({"method": "user_send", "session_id": a.session, "message": "photo",
            "attachments": [from_phone]}),
        )
        .await;
    assert_eq!(
        (inner, body["result"].clone()),
        (200, json!("receipt")),
        "{body}"
    );

    // M-3: a mode change unpairs every phone; its session ends.
    let changed = page
        .ok(json!({"method": "phone_mode", "mode": "certificate", "from": "no_certificate"}))
        .await;
    assert_eq!(
        changed["phones"]["devices"].as_array().unwrap().len(),
        0,
        "{changed}"
    );
    assert_eq!(changed["phones"]["mode"], "certificate");
    let (_, stale) = page
        .call(json!({"method": "phone_mode", "mode": "no_certificate", "from": "no_certificate"}))
        .await;
    assert!(
        stale["message"].as_str().unwrap().contains("reload"),
        "{stale}"
    );
    let (status, _, _) = phone
        .call_n(phone.n + 1, json!({"method": "messages"}))
        .await;
    // The plain API is gone: the port is certificate mode's download port.
    assert_eq!(status, 404);
    a.stop().await;
}
