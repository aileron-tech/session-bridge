use super::*;
use proptest::prelude::*;
use serde_json::{Value, json};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}
fn key(seed: u8) -> signature::Ed25519KeyPair {
    signature::Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
}
fn public(pair: &signature::Ed25519KeyPair) -> Vec<u8> {
    use signature::KeyPair;
    pair.public_key().as_ref().to_vec()
}

const ORIGIN: &str = "192.168.1.123:47822";
const NAME: &str = "Test iPhone";
/// RFC 7748 section 6.1.
const ALICE_PRIVATE: &str = "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a";
const ALICE_PUBLIC: &str = "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";
const BOB_PRIVATE: &str = "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb";
const BOB_PUBLIC: &str = "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f";
const SHARED: &str = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";
const REQUEST: &str = r#"{"method":"list","sender":null,"project":null}"#;
const REPLY: &str = r#"{"status":200,"body":{"result":"sessions","sessions":[]}}"#;
const MAX_C: usize = 1 << 20;

/// Every value of protocol v1 from the fixed inputs.
fn vectors() -> Value {
    let (bridge, phone) = (key(0x11), key(0x22));
    let (bridge_pub, phone_pub) = (public(&bridge), public(&phone));
    let code: [u8; CODE_LEN] = std::array::from_fn(|i| i as u8);
    let (nonce_p, nonce_b, challenge) = ([0x33; 32], [0x44; 32], [0x55; 32]);
    let session = [0x66; SESSION_LEN];
    let (eph_p, eph_b) = (unhex(ALICE_PUBLIC), unhex(BOB_PUBLIC));
    let shared: [u8; 32] = unhex(SHARED).try_into().unwrap();

    let t = pair_transcript(&bridge_pub, &phone_pub, &nonce_p, &nonce_b, ORIGIN, NAME);
    let kc = confirm_key(&code).unwrap();
    let pair_ok_sig = sign(&bridge, &pair_ok_message(&t));
    let m_open = open_message(&bridge_pub, &eph_p, &challenge, ORIGIN);
    let sig_p = sign(&phone, &m_open);
    let m_ok = open_ok_message(&m_open, &eph_b, &session);
    let sig_b = sign(&bridge, &m_ok);
    let (k_p2b, k_b2p) = derive_keys(&shared, &m_ok).unwrap();
    let request = seal_signed(
        &k_p2b,
        &phone,
        Direction::Request,
        &session,
        1,
        REQUEST.as_bytes(),
    )
    .unwrap();
    let reply = seal_signed(
        &k_b2p,
        &bridge,
        Direction::Reply,
        &session,
        1,
        REPLY.as_bytes(),
    )
    .unwrap();

    // Negative cases.
    let mut flipped = request.clone();
    flipped.c[0] ^= 1;
    let wrong_label = Sealed {
        sig: sign(
            &phone,
            &signed_part(Direction::Reply, &session, 1, &request.c),
        ),
        ..request.clone()
    };
    let with_counter = |n: u64| {
        let mut envelope: Value = serde_json::from_str(&encode(&request)).unwrap();
        envelope["n"] = json!(n);
        envelope.to_string()
    };
    let mut bad_code = code_text(&code).replace('-', "");
    bad_code.pop();
    bad_code.push('1');

    json!({
        "version": 1,
        "inputs": {
            "bridge_seed": hex(&[0x11; 32]),
            "phone_seed": hex(&[0x22; 32]),
            "code": hex(&code),
            "nonce_p": hex(&nonce_p),
            "nonce_b": hex(&nonce_b),
            "origin": ORIGIN,
            "name": NAME,
            "challenge": hex(&challenge),
            "eph_p_private": ALICE_PRIVATE,
            "eph_p": ALICE_PUBLIC,
            "eph_b_private": BOB_PRIVATE,
            "eph_b": BOB_PUBLIC,
            "shared": SHARED,
            "session_id": hex(&session),
            "n": 1,
            "request_plaintext": REQUEST,
            "reply_plaintext": REPLY,
        },
        "outputs": {
            "bridge_pub": hex(&bridge_pub),
            "phone_pub": hex(&phone_pub),
            "fp": fingerprint(&bridge_pub),
            "phone_id": fingerprint(&phone_pub),
            "code_text": code_text(&code),
            "T": hex(&t),
            "Kc": hex(&kc),
            "mac_p": hex(&pair_mac(&kc, MacLabel::Phone, &t)),
            "mac_b": hex(&pair_mac(&kc, MacLabel::Bridge, &t)),
            "status_mac": hex(&pair_mac(&kc, MacLabel::Status, &t)),
            "pair_ok_sig": hex(&pair_ok_sig),
            "M_open": hex(&m_open),
            "sig_p": hex(&sig_p),
            "H_open": hex(&sha256(&m_open)),
            "M_ok": hex(&m_ok),
            "sig_b": hex(&sig_b),
            "salt": hex(&sha256(&m_ok)),
            "k_p2b": hex(&k_p2b),
            "k_b2p": hex(&k_b2p),
            "nonce_1": hex(&nonce(1)),
            "aad_req": hex(&aad(Direction::Request, &session, 1)),
            "c_req": hex(&request.c),
            "sig_req": hex(&request.sig),
            "aad_rep": hex(&aad(Direction::Reply, &session, 1)),
            "c_rep": hex(&reply.c),
            "sig_rep": hex(&reply.sig),
            "open_request": json!({"v": 1, "phone": fingerprint(&phone_pub), "eph": b64u(&eph_p),
                "challenge": b64u(&challenge), "sig": b64u(&sig_p)}).to_string(),
            "open_reply": json!({"v": 1, "s": b64u(&session), "eph": b64u(&eph_b),
                "sig": b64u(&sig_b)}).to_string(),
            "call": encode(&request),
            "call_reply": encode(&reply),
        },
        "negative": [
            {"case": "c_req with its first bit flipped", "call": encode(&flipped), "error": "bad tag"},
            {"case": "sig_req over the reply label", "call": encode(&wrong_label), "error": "bad signature"},
            {"case": "n = 0", "call": with_counter(0), "error": "invalid counter"},
            {"case": "n = 2^53", "call": with_counter(1 << 53), "error": "counter out of range"},
            {"case": "padded base64url", "b64u": format!("{}=", b64u(&[1, 2])), "error": "invalid base64url"},
            {"case": "code text with non-zero pad bits", "code_text": bad_code, "error": "invalid pairing code"},
            {"case": "phone name with a leading space", "name": " Test iPhone", "error": "invalid phone name"},
        ],
    })
}

/// The file the phone's script is checked against: written with
/// REGENERATE_VECTORS=1, otherwise it must equal what the code gives.
/* REQ-047: The protocol v1 vectors file equals the bytes the bridge's wire
code produces from the fixed inputs. */
#[test]
fn vectors_file_matches_the_code() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/phone-plain-v1.json");
    let text = format!("{}\n", serde_json::to_string_pretty(&vectors()).unwrap());
    if std::env::var_os("REGENERATE_VECTORS").is_some_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
    }
    let on_disk = std::fs::read_to_string(&path).expect("run once with REGENERATE_VECTORS=1");
    assert_eq!(
        on_disk, text,
        "tests/vectors/phone-plain-v1.json is out of date"
    );
}

/* REQ-047: The fixed key exchange values are RFC 7748 section 6.1's: the
private keys give the public keys, and either side gets K. */
#[test]
fn ephemeral_vectors_follow_rfc_7748() {
    use snow::params::DHChoice;
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    for (private, public, peer) in [
        (ALICE_PRIVATE, ALICE_PUBLIC, BOB_PUBLIC),
        (BOB_PRIVATE, BOB_PUBLIC, ALICE_PUBLIC),
    ] {
        let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519).unwrap();
        dh.set(&unhex(private));
        assert_eq!(hex(dh.pubkey()), public);
        let mut out = [0; 32];
        dh.dh(&unhex(peer), &mut out).unwrap();
        assert_eq!(hex(&out), SHARED);
    }
}

/* REQ-047: Every negative vector is refused with its error, and the good
envelopes open to their plaintexts after the AEAD and signature checks. */
#[test]
fn refuses_each_negative_case_and_opens_the_good_ones() {
    let v = vectors();
    let out = &v["outputs"];
    let session: [u8; SESSION_LEN] = unhex(v["inputs"]["session_id"].as_str().unwrap())
        .try_into()
        .unwrap();
    let k_p2b: [u8; 32] = unhex(out["k_p2b"].as_str().unwrap()).try_into().unwrap();
    let k_b2p: [u8; 32] = unhex(out["k_b2p"].as_str().unwrap()).try_into().unwrap();
    let (phone_pub, bridge_pub) = (
        unhex(out["phone_pub"].as_str().unwrap()),
        unhex(out["bridge_pub"].as_str().unwrap()),
    );

    let call = parse_request(out["call"].as_str().unwrap().as_bytes(), MAX_C).unwrap();
    assert_eq!(call.session, Some(session));
    assert_eq!(
        open_signed(&k_p2b, &phone_pub, Direction::Request, &session, &call).unwrap(),
        REQUEST.as_bytes()
    );
    let reply = parse_reply(out["call_reply"].as_str().unwrap().as_bytes(), MAX_C).unwrap();
    assert_eq!(
        open_signed(&k_b2p, &bridge_pub, Direction::Reply, &session, &reply).unwrap(),
        REPLY.as_bytes()
    );
    // The wrong key or direction never opens.
    assert_eq!(
        open_signed(&k_b2p, &phone_pub, Direction::Request, &session, &call),
        Err(WireError::BadTag)
    );
    assert_eq!(
        open_signed(&k_p2b, &phone_pub, Direction::Reply, &session, &call),
        Err(WireError::BadTag)
    );
    assert_eq!(
        open_signed(&k_p2b, &bridge_pub, Direction::Request, &session, &call),
        Err(WireError::BadSignature)
    );

    for case in v["negative"].as_array().unwrap() {
        let error = case["error"].as_str().unwrap();
        let got = if let Some(text) = case["call"].as_str() {
            parse_request(text.as_bytes(), MAX_C)
                .and_then(|c| open_signed(&k_p2b, &phone_pub, Direction::Request, &session, &c))
                .map(|_| ())
        } else if let Some(name) = case["name"].as_str() {
            check_name(name)
        } else if let Some(text) = case["b64u"].as_str() {
            parse_b64u(text).map(|_| ())
        } else {
            parse_code(case["code_text"].as_str().unwrap()).map(|_| ())
        };
        assert_eq!(got.unwrap_err().to_string(), error, "{}", case["case"]);
    }
}

/* REQ-047: Pairing MACs verify only with their own label, transcript and
code; the transcript changes with every input, the origin read
case-insensitively. */
#[test]
fn pairing_macs_bind_both_keys_and_the_origin() {
    let code: [u8; CODE_LEN] = std::array::from_fn(|i| i as u8);
    let kc = confirm_key(&code).unwrap();
    let t = pair_transcript(b"b", b"p", b"n1", b"n2", ORIGIN, NAME);
    let mac = pair_mac(&kc, MacLabel::Phone, &t);
    assert!(verify_pair_mac(&kc, MacLabel::Phone, &t, &mac).is_ok());
    assert_eq!(
        verify_pair_mac(&kc, MacLabel::Bridge, &t, &mac),
        Err(WireError::BadMac)
    );
    assert_eq!(WireError::BadMac.to_string(), "bad confirmation");
    let mut other = code;
    other[0] ^= 1;
    assert!(
        verify_pair_mac(&confirm_key(&other).unwrap(), MacLabel::Phone, &t, &mac)
            == Err(WireError::BadMac)
    );
    assert_eq!(
        t,
        pair_transcript(
            b"b",
            b"p",
            b"n1",
            b"n2",
            "192.168.1.123:47822".to_uppercase().as_str(),
            NAME
        )
    );
    for changed in [
        pair_transcript(b"x", b"p", b"n1", b"n2", ORIGIN, NAME),
        pair_transcript(b"b", b"x", b"n1", b"n2", ORIGIN, NAME),
        pair_transcript(b"b", b"p", b"x", b"n2", ORIGIN, NAME),
        pair_transcript(b"b", b"p", b"n1", b"x", ORIGIN, NAME),
        pair_transcript(b"b", b"p", b"n1", b"n2", "10.0.0.1:47822", NAME),
        // lp keeps field borders: moving a byte across them changes T.
        pair_transcript(b"bp", b"", b"n1", b"n2", ORIGIN, NAME),
        pair_transcript(b"b", b"p", b"n1", b"n2", ORIGIN, "Other iPhone"),
    ] {
        assert_ne!(changed, t);
        assert!(verify_pair_mac(&kc, MacLabel::Phone, &changed, &mac).is_err());
    }
    assert_eq!(derive_keys(&[0; 32], b"m"), Err(WireError::ZeroShared));
    // The name follows REQ-036's rule and is sent exactly as bound.
    assert_eq!(check_name(NAME), Ok(()));
    assert_eq!(check_name(&"n".repeat(40)), Ok(()));
    for bad in ["", " Test", "Test ", "a\nb", &"n".repeat(41)] {
        assert_eq!(check_name(bad), Err(WireError::Name), "{bad:?}");
    }
}

/* REQ-047: Codes and base64url parse strictly: the code text round-trips
grouped or not, in any case, with I, L and O read as 1, 1 and 0; other
characters, a wrong length, non-zero pad bits, padding and non-canonical
trailing bits are refused. */
#[test]
fn parses_codes_and_base64url_strictly() {
    let code: [u8; CODE_LEN] = std::array::from_fn(|i| (i as u8).wrapping_mul(37));
    let text = code_text(&code);
    assert_eq!(text.replace('-', "").len(), 26);
    assert_eq!(parse_code(&text), Ok(code));
    assert_eq!(parse_code(&text.to_lowercase().replace('-', " ")), Ok(code));
    let zeros = code_text(&[0; CODE_LEN]);
    assert_eq!(parse_code(&zeros.replace('0', "O")), Ok([0; CODE_LEN]));
    let ones = code_text(&[0x08; CODE_LEN]);
    assert!(ones.contains('1'), "{ones}");
    assert_eq!(parse_code(&ones.replace('1', "l")), Ok([0x08; CODE_LEN]));
    assert_eq!(parse_code(&ones.replace('1', "I")), Ok([0x08; CODE_LEN]));
    for bad in [
        "",
        "U",
        &text[..text.len() - 1],
        &format!("{text}0"),
        &text.replacen('0', "U", 1),
    ] {
        if bad != text {
            assert_eq!(parse_code(bad), Err(WireError::Code), "{bad}");
        }
    }
    assert_eq!(parse_b64u(&b64u(b"any bytes")), Ok(b"any bytes".to_vec()));
    for bad in ["AQI=", "AQ+I", "AQ/I", "AR", "A", "AQ I"] {
        assert_eq!(parse_b64u(bad), Err(WireError::Base64), "{bad}");
    }
    assert_eq!(parse_b64u("AQ"), Ok(vec![1]));
}

/* REQ-047: Envelopes refuse unknown fields, another version, a counter that
is not an integer in 1..=2^53-1, and wrong lengths of s, sig and c. */
#[test]
fn parses_envelopes_strictly() {
    let session = [7; SESSION_LEN];
    let sealed = seal_signed(&[1; 32], &key(0x22), Direction::Request, &session, 5, b"{}").unwrap();
    let good: Value = serde_json::from_str(&encode(&sealed)).unwrap();
    assert_eq!(
        parse_request(good.to_string().as_bytes(), MAX_C),
        Ok(sealed.clone())
    );
    let with = |field: &str, value: Value| {
        let mut changed = good.clone();
        changed[field] = value;
        parse_request(changed.to_string().as_bytes(), MAX_C)
    };
    assert_eq!(with("extra", json!(1)), Err(WireError::Envelope("fields")));
    assert_eq!(with("v", json!(2)), Err(WireError::Envelope("version")));
    assert_eq!(with("n", json!(1.5)), Err(WireError::Counter));
    assert_eq!(with("n", json!(-1)), Err(WireError::Counter));
    assert_eq!(with("n", json!("1")), Err(WireError::Envelope("fields")));
    assert_eq!(with("n", json!(COUNTER_MAX)).map(|s| s.n), Ok(COUNTER_MAX));
    assert_eq!(
        with("s", json!(b64u(&[7; 15]))),
        Err(WireError::Envelope("session length"))
    );
    assert_eq!(
        with("sig", json!(b64u(&[7; 63]))),
        Err(WireError::Envelope("signature length"))
    );
    assert_eq!(
        with("c", json!(b64u(&[7; 15]))),
        Err(WireError::Envelope("ciphertext length"))
    );
    assert_eq!(
        parse_request(good.to_string().as_bytes(), sealed.c.len() - 1),
        Err(WireError::Envelope("ciphertext length"))
    );
    let mut missing = good.clone();
    missing.as_object_mut().unwrap().remove("sig");
    assert_eq!(
        parse_request(missing.to_string().as_bytes(), MAX_C),
        Err(WireError::Envelope("fields"))
    );
    // A reply has no session field.
    assert_eq!(
        parse_reply(good.to_string().as_bytes(), MAX_C),
        Err(WireError::Envelope("fields"))
    );
    assert_eq!(
        seal(&[1; 32], Direction::Request, &session, 0, b""),
        Err(WireError::Counter)
    );
}

proptest! {
    /* REQ-047: Encoding then parsing a sealed request gives it back and it
    opens; changing any single byte of c or sig is refused. */
    #[test]
    fn envelopes_round_trip_and_refuse_any_changed_byte(
        plaintext in proptest::collection::vec(any::<u8>(), 0..200),
        n in 1..=COUNTER_MAX,
        at in any::<proptest::sample::Index>(),
        flip in 1..=255u8,
        in_sig in any::<bool>(),
    ) {
        let (phone, key_bytes, session) = (key(0x22), [9; 32], [3; SESSION_LEN]);
        let phone_pub = public(&phone);
        let sealed = seal_signed(&key_bytes, &phone, Direction::Request, &session, n, &plaintext).unwrap();
        let parsed = parse_request(encode(&sealed).as_bytes(), MAX_C).unwrap();
        prop_assert_eq!(&parsed, &sealed);
        prop_assert_eq!(open_signed(&key_bytes, &phone_pub, Direction::Request, &session, &parsed).unwrap(), plaintext);
        let mut changed = sealed.clone();
        if in_sig {
            changed.sig[at.index(SIGNATURE_LEN)] ^= flip;
        } else {
            let i = at.index(changed.c.len());
            changed.c[i] ^= flip;
        }
        let reparsed = parse_request(encode(&changed).as_bytes(), MAX_C).unwrap();
        prop_assert!(open_signed(&key_bytes, &phone_pub, Direction::Request, &session, &reparsed).is_err());
    }
}
