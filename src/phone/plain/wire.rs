//! Phone access without a certificate, protocol v1 (REQ-047): the bytes the
//! phone and the bridge exchange. Pairing confirms both public keys with a
//! MAC keyed from the one-time code; a session opens with an ephemeral
//! X25519 exchange signed by both pinned Ed25519 keys; every request and
//! reply is sealed with ChaCha20-Poly1305 under per-direction keys and
//! signed. Pure: fixed inputs give fixed bytes (`tests/vectors/
//! phone-plain-v1.json`, the contract the phone's script is built against).
//! Randomness and keys come from the caller.
use data_encoding::BASE64URL_NOPAD;
use ring::{aead, digest, hkdf, hmac, signature};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Why a message is refused. A caller that gets one does nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WireError {
    #[error("invalid base64url")]
    Base64,
    #[error("invalid pairing code")]
    Code,
    #[error("invalid envelope: {0}")]
    Envelope(&'static str),
    #[error("invalid counter")]
    Counter,
    #[error("counter out of range")]
    CounterRange,
    #[error("bad tag")]
    BadTag,
    #[error("bad signature")]
    BadSignature,
    #[error("bad confirmation")]
    BadMac,
    #[error("key schedule failed")]
    KeySchedule,
    #[error("invalid phone name")]
    Name,
    #[error("key exchange gave an all-zero value")]
    ZeroShared,
}

/// The largest counter: JavaScript's largest safe integer.
pub const COUNTER_MAX: u64 = (1 << 53) - 1;
pub const SESSION_LEN: usize = 16;
pub const SIGNATURE_LEN: usize = 64;
pub const TAG_LEN: usize = 16;
pub const CODE_LEN: usize = 16;

/// `lp(x)`: the length of `x` as u32 big-endian, then `x`.
pub fn lp(x: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + x.len());
    // Every field is far below 4 GiB (bodies are limited before parsing).
    debug_assert!(u32::try_from(x.len()).is_ok());
    out.extend_from_slice(&u32::try_from(x.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(x);
    out
}
fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.iter().flat_map(|p| lp(p)).collect()
}
fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(digest::digest(&digest::SHA256, bytes).as_ref());
    out
}

/// base64url without padding.
pub fn b64u(bytes: &[u8]) -> String {
    BASE64URL_NOPAD.encode(bytes)
}
/// Strict base64url: no padding, the alphabet only, canonical trailing bits.
pub fn parse_b64u(text: &str) -> Result<Vec<u8>, WireError> {
    BASE64URL_NOPAD
        .decode(text.as_bytes())
        .map_err(|_| WireError::Base64)
}
fn parse_fixed<const N: usize>(text: &str, what: &'static str) -> Result<[u8; N], WireError> {
    parse_b64u(text)?
        .try_into()
        .map_err(|_| WireError::Envelope(what))
}

/// Crockford base32.
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Characters of a code's text: 128 bits in 26 characters, the last 2 bits
/// zero.
const CODE_CHARS: usize = 26;
/// The text of a pairing code, grouped by 4 with `-`.
pub fn code_text(code: &[u8; CODE_LEN]) -> String {
    let mut bits = 0u32;
    let mut held = 0;
    let mut chars = Vec::with_capacity(CODE_CHARS);
    for byte in code {
        bits = (bits << 8) | u32::from(*byte);
        held += 8;
        while held >= 5 {
            held -= 5;
            chars.push(CROCKFORD[((bits >> held) & 31) as usize]);
        }
    }
    if held > 0 {
        chars.push(CROCKFORD[((bits << (5 - held)) & 31) as usize]);
    }
    chars
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}
/// A code from its text: `-` and spaces dropped, upper-cased, I and L read
/// as 1 and O as 0; anything else, a wrong length or non-zero pad bits is
/// refused.
pub fn parse_code(text: &str) -> Result<[u8; CODE_LEN], WireError> {
    let mut values = Vec::with_capacity(CODE_CHARS);
    for c in text.chars().filter(|c| *c != '-' && *c != ' ') {
        let c = match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        let value = CROCKFORD
            .iter()
            .position(|a| char::from(*a) == c)
            .ok_or(WireError::Code)?;
        values.push(value as u32);
    }
    if values.len() != CODE_CHARS {
        return Err(WireError::Code);
    }
    let (mut bits, mut held, mut out) = (0u32, 0, Vec::with_capacity(CODE_LEN));
    for value in values {
        bits = (bits << 5) | value;
        held += 5;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    if bits & ((1 << held) - 1) != 0 {
        return Err(WireError::Code);
    }
    out.try_into().map_err(|_| WireError::Code)
}

/// A key's fingerprint (the bridge's `fp`, a phone's `phone_id`).
pub fn fingerprint(public: &[u8]) -> String {
    b64u(&sha256(public))
}

/// The phone's name in `/pair/start`: REQ-036's rule (1 to 40 characters,
/// no control characters), sent exactly so (no surrounding whitespace), as
/// it is bound into `T`. Checked before `T`; a bad one burns no code.
pub fn check_name(name: &str) -> Result<(), WireError> {
    match crate::phone::model::validate_name(name) {
        Ok(valid) if valid == name => Ok(()),
        _ => Err(WireError::Name),
    }
}

/// The pairing transcript `T`, which binds both keys, both nonces, the
/// origin and the phone's name (UTF-8).
pub fn pair_transcript(
    bridge_pub: &[u8],
    phone_pub: &[u8],
    nonce_p: &[u8],
    nonce_b: &[u8],
    origin: &str,
    name: &str,
) -> [u8; 32] {
    sha256(&concat(&[
        b"sb-pair v1",
        bridge_pub,
        phone_pub,
        nonce_p,
        nonce_b,
        origin.to_ascii_lowercase().as_bytes(),
        name.as_bytes(),
    ]))
}

struct Len32;
impl hkdf::KeyType for Len32 {
    fn len(&self) -> usize {
        32
    }
}
/// 32 bytes of HKDF-Expand; a failure is an error, never a fallback key.
fn expand(prk: &hkdf::Prk, info: &[u8]) -> Result<[u8; 32], WireError> {
    let mut out = [0; 32];
    prk.expand(&[info], Len32)
        .and_then(|okm| okm.fill(&mut out))
        .map_err(|_| WireError::KeySchedule)?;
    Ok(out)
}

/// `Kc`, the confirmation key: HKDF over the code's 16 raw bytes.
pub fn confirm_key(code: &[u8; CODE_LEN]) -> Result<[u8; 32], WireError> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"session-bridge pair v1").extract(code);
    expand(&prk, b"sb confirm v1")
}

/// Who a pairing MAC is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacLabel {
    Phone,
    Bridge,
    Status,
}
impl MacLabel {
    fn label(self) -> &'static [u8] {
        match self {
            MacLabel::Phone => b"phone",
            MacLabel::Bridge => b"bridge",
            MacLabel::Status => b"status",
        }
    }
}
fn mac_input(label: MacLabel, transcript: &[u8; 32]) -> Vec<u8> {
    let mut input = lp(label.label());
    input.extend_from_slice(transcript);
    input
}
/// A pairing MAC: `HMAC-SHA256(Kc, lp(label) || T)`.
pub fn pair_mac(kc: &[u8; 32], label: MacLabel, transcript: &[u8; 32]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, kc);
    let mut out = [0; 32];
    out.copy_from_slice(hmac::sign(&key, &mac_input(label, transcript)).as_ref());
    out
}
/// Checks a pairing MAC in constant time.
pub fn verify_pair_mac(
    kc: &[u8; 32],
    label: MacLabel,
    transcript: &[u8; 32],
    mac: &[u8],
) -> Result<(), WireError> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, kc);
    hmac::verify(&key, &mac_input(label, transcript), mac).map_err(|_| WireError::BadMac)
}
/// What the bridge signs when the user accepted the phone.
pub fn pair_ok_message(transcript: &[u8; 32]) -> Vec<u8> {
    let mut message = lp(b"sb-pair-ok v1");
    message.extend_from_slice(transcript);
    message
}

/// `M_open`, signed by the phone.
pub fn open_message(bridge_pub: &[u8], eph_p: &[u8], challenge: &[u8], origin: &str) -> Vec<u8> {
    concat(&[
        b"sb-open v1",
        &sha256(bridge_pub),
        eph_p,
        challenge,
        origin.to_ascii_lowercase().as_bytes(),
    ])
}
/// `M_ok`, signed by the bridge.
pub fn open_ok_message(m_open: &[u8], eph_b: &[u8], session: &[u8; SESSION_LEN]) -> Vec<u8> {
    concat(&[b"sb-open-ok v1", &sha256(m_open), eph_b, session])
}
/// The session keys from the X25519 value and `M_ok`: (phone to bridge,
/// bridge to phone). An all-zero value is refused.
pub fn derive_keys(shared: &[u8; 32], m_ok: &[u8]) -> Result<([u8; 32], [u8; 32]), WireError> {
    if shared.iter().all(|b| *b == 0) {
        return Err(WireError::ZeroShared);
    }
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, &sha256(m_ok)).extract(shared);
    Ok((expand(&prk, b"sb p2b v1")?, expand(&prk, b"sb b2p v1")?))
}

/// Which way a sealed message goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Request,
    Reply,
}
impl Direction {
    fn label(self) -> &'static [u8] {
        match self {
            Direction::Request => b"sb-req v1",
            Direction::Reply => b"sb-rep v1",
        }
    }
}
/// `nonce(n)`: 4 zero bytes, then `n` as u64 big-endian.
pub fn nonce(n: u64) -> [u8; 12] {
    let mut out = [0; 12];
    out[4..].copy_from_slice(&n.to_be_bytes());
    out
}
/// The AEAD's associated data.
pub fn aad(direction: Direction, session: &[u8; SESSION_LEN], n: u64) -> Vec<u8> {
    let mut out = concat(&[direction.label(), session]);
    out.extend_from_slice(&n.to_be_bytes());
    out
}
/// What a request's or reply's signature covers.
pub fn signed_part(direction: Direction, session: &[u8; SESSION_LEN], n: u64, c: &[u8]) -> Vec<u8> {
    let mut out = aad(direction, session, n);
    out.extend_from_slice(&lp(c));
    out
}
fn check_counter(n: u64) -> Result<(), WireError> {
    match n {
        0 => Err(WireError::Counter),
        n if n > COUNTER_MAX => Err(WireError::CounterRange),
        _ => Ok(()),
    }
}
fn aead_key(key: &[u8; 32]) -> Result<aead::LessSafeKey, WireError> {
    aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key)
        .map(aead::LessSafeKey::new)
        .map_err(|_| WireError::BadTag)
}
/// Seals `plaintext`: the ciphertext with its 16-byte tag.
pub fn seal(
    key: &[u8; 32],
    direction: Direction,
    session: &[u8; SESSION_LEN],
    n: u64,
    plaintext: &[u8],
) -> Result<Vec<u8>, WireError> {
    check_counter(n)?;
    let mut sealed = plaintext.to_vec();
    aead_key(key)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce(n)),
            aead::Aad::from(aad(direction, session, n)),
            &mut sealed,
        )
        .map_err(|_| WireError::BadTag)?;
    Ok(sealed)
}
/// Opens a sealed message; a wrong key, counter, session or any changed
/// byte is a bad tag.
pub fn unseal(
    key: &[u8; 32],
    direction: Direction,
    session: &[u8; SESSION_LEN],
    n: u64,
    c: &[u8],
) -> Result<Vec<u8>, WireError> {
    check_counter(n)?;
    let mut opened = c.to_vec();
    let plain = aead_key(key)?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce(n)),
            aead::Aad::from(aad(direction, session, n)),
            &mut opened,
        )
        .map_err(|_| WireError::BadTag)?;
    Ok(plain.to_vec())
}
/// Signs with an Ed25519 key pair (deterministic).
pub fn sign(key: &signature::Ed25519KeyPair, message: &[u8]) -> [u8; SIGNATURE_LEN] {
    let mut out = [0; SIGNATURE_LEN];
    out.copy_from_slice(key.sign(message).as_ref());
    out
}
/// Checks an Ed25519 signature by `public`.
pub fn verify(public: &[u8], message: &[u8], sig: &[u8]) -> Result<(), WireError> {
    signature::UnparsedPublicKey::new(&signature::ED25519, public)
        .verify(message, sig)
        .map_err(|_| WireError::BadSignature)
}

/// A sealed, signed request (with `s`) or reply (without it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub session: Option<[u8; SESSION_LEN]>,
    pub n: u64,
    pub c: Vec<u8>,
    pub sig: [u8; SIGNATURE_LEN],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CallJson {
    v: u8,
    s: String,
    n: serde_json::Number,
    c: String,
    sig: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplyJson {
    v: u8,
    n: serde_json::Number,
    c: String,
    sig: String,
}

/// Seals and signs a request (`sender` the phone) or reply (the bridge).
pub fn seal_signed(
    key: &[u8; 32],
    signer: &signature::Ed25519KeyPair,
    direction: Direction,
    session: &[u8; SESSION_LEN],
    n: u64,
    plaintext: &[u8],
) -> Result<Sealed, WireError> {
    let c = seal(key, direction, session, n, plaintext)?;
    let sig = sign(signer, &signed_part(direction, session, n, &c));
    Ok(Sealed {
        session: (direction == Direction::Request).then_some(*session),
        n,
        c,
        sig,
    })
}
/// Opens a parsed request or reply: the AEAD first, then the signature by
/// `public`. Returns the plaintext.
pub fn open_signed(
    key: &[u8; 32],
    public: &[u8],
    direction: Direction,
    session: &[u8; SESSION_LEN],
    sealed: &Sealed,
) -> Result<Vec<u8>, WireError> {
    let plain = unseal(key, direction, session, sealed.n, &sealed.c)?;
    verify(
        public,
        &signed_part(direction, session, sealed.n, &sealed.c),
        &sealed.sig,
    )?;
    Ok(plain)
}

/// The JSON envelope of a sealed message.
pub fn encode(sealed: &Sealed) -> String {
    let text = match sealed.session {
        Some(s) => serde_json::to_string(&CallJson {
            v: 1,
            s: b64u(&s),
            n: sealed.n.into(),
            c: b64u(&sealed.c),
            sig: b64u(&sealed.sig),
        }),
        None => serde_json::to_string(&ReplyJson {
            v: 1,
            n: sealed.n.into(),
            c: b64u(&sealed.c),
            sig: b64u(&sealed.sig),
        }),
    };
    // Strings and integers only: serializing cannot fail.
    text.expect("envelope JSON always serializes")
}
/// A counter: a JSON integer in 1..=2^53-1; a negative, fractional or
/// float-written number is invalid.
fn parse_counter(n: &serde_json::Number) -> Result<u64, WireError> {
    let n = n.as_u64().ok_or(WireError::Counter)?;
    check_counter(n)?;
    Ok(n)
}
fn parse_parts(
    v: u8,
    n: &serde_json::Number,
    c: &str,
    sig: &str,
    max_c: usize,
) -> Result<(u64, Vec<u8>, [u8; SIGNATURE_LEN]), WireError> {
    if v != 1 {
        return Err(WireError::Envelope("version"));
    }
    let n = parse_counter(n)?;
    let c = parse_b64u(c)?;
    if c.len() < TAG_LEN || c.len() > max_c {
        return Err(WireError::Envelope("ciphertext length"));
    }
    Ok((n, c, parse_fixed(sig, "signature length")?))
}
/// A request envelope: exact fields, `v` 1, `n` in 1..=2^53-1, `s` 16
/// bytes, `sig` 64, `c` at least a tag and at most `max_c` bytes.
pub fn parse_request(body: &[u8], max_c: usize) -> Result<Sealed, WireError> {
    let json: CallJson = serde_json::from_slice(body).map_err(|_| WireError::Envelope("fields"))?;
    let (n, c, sig) = parse_parts(json.v, &json.n, &json.c, &json.sig, max_c)?;
    Ok(Sealed {
        session: Some(parse_fixed(&json.s, "session length")?),
        n,
        c,
        sig,
    })
}
/// A reply envelope, as [`parse_request`] without `s`.
pub fn parse_reply(body: &[u8], max_c: usize) -> Result<Sealed, WireError> {
    let json: ReplyJson =
        serde_json::from_slice(body).map_err(|_| WireError::Envelope("fields"))?;
    let (n, c, sig) = parse_parts(json.v, &json.n, &json.c, &json.sig, max_c)?;
    Ok(Sealed {
        session: None,
        n,
        c,
        sig,
    })
}
#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
