use super::*;
use crate::phone::model::DeviceKey;
use ring::signature::{Ed25519KeyPair, KeyPair};

const SESSION: [u8; SESSION_LEN] = [6; SESSION_LEN];
const ADDRESS: &str = "192.168.1.50";

fn phone() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[0x22; 32]).unwrap()
}
fn other() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[0x23; 32]).unwrap()
}
fn sessions(device: Uuid) -> Sessions {
    let mut sessions = Sessions::default();
    assert!(sessions.insert(
        SESSION,
        Session {
            device,
            k_p2b: [1; 32],
            k_b2p: [2; 32],
            created: 1000,
            last_used: 1000,
            last_n: 0,
            address: ADDRESS.into(),
        },
        1000,
    ));
    sessions
}
fn request(signer: &Ed25519KeyPair, n: u64) -> Sealed {
    wire::seal_signed(
        &[1; 32],
        signer,
        Direction::Request,
        &SESSION,
        n,
        b"{\"method\":\"messages\"}",
    )
    .unwrap()
}

/* REQ-047: AC-11: a replayed or lower counter, a changed body, a request
signed by another key, one from another address and one on an ended
session are refused and change nothing; a good one advances the counter. */
#[test]
fn refuses_replays_changes_other_keys_and_ended_sessions() {
    let device = Uuid::new_v4();
    let public = phone().public_key().as_ref().to_vec();
    let key_of = |id: Uuid| (id == device).then(|| public.clone());
    let mut open = sessions(device);
    let (plain, session) = open
        .accept(&request(&phone(), 1), &key_of, ADDRESS, 1001)
        .unwrap();
    assert_eq!(plain, b"{\"method\":\"messages\"}");
    assert_eq!((session.last_n, session.last_used), (1, 1001));
    let before = open.clone();
    assert_eq!(
        open.accept(&request(&phone(), 1), &key_of, ADDRESS, 1002)
            .unwrap_err(),
        SessionError::Replayed
    );
    let mut changed = request(&phone(), 2);
    changed.c[0] ^= 1;
    assert_eq!(
        open.accept(&changed, &key_of, ADDRESS, 1002).unwrap_err(),
        SessionError::Wire(WireError::BadTag)
    );
    assert_eq!(
        open.accept(&request(&other(), 2), &key_of, ADDRESS, 1002)
            .unwrap_err(),
        SessionError::Wire(WireError::BadSignature)
    );
    assert_eq!(
        open.accept(&request(&phone(), 2), &key_of, "10.0.0.9", 1002)
            .unwrap_err(),
        SessionError::Address
    );
    assert_eq!(open, before, "a refused request changes nothing");
    assert!(
        open.accept(&request(&phone(), 5), &key_of, ADDRESS, 1003)
            .is_ok()
    );
    assert_eq!(
        open.accept(&request(&phone(), 4), &key_of, ADDRESS, 1004)
            .unwrap_err(),
        SessionError::Replayed
    );
    open.end(Some(device));
    assert_eq!(
        open.accept(&request(&phone(), 6), &key_of, ADDRESS, 1005)
            .unwrap_err(),
        SessionError::Unknown
    );
}

/* REQ-047: AC-14: a session ends after 15 minutes idle and after 2 hours;
a pairing older than 30 days cannot open one; a challenge is used once
within 60 s. */
#[test]
fn ends_idle_and_old_sessions_and_old_pairings() {
    let device = Uuid::new_v4();
    let public = phone().public_key().as_ref().to_vec();
    let key_of = |_: Uuid| Some(public.clone());
    let mut idle = sessions(device);
    assert_eq!(
        idle.accept(&request(&phone(), 1), &key_of, ADDRESS, 1000 + IDLE)
            .unwrap_err(),
        SessionError::Unknown
    );
    let mut busy = sessions(device);
    let mut at = 1000;
    let mut n = 1;
    while at + 600 < 1000 + MAX {
        at += 600;
        busy.accept(&request(&phone(), n), &key_of, ADDRESS, at)
            .unwrap();
        n += 1;
    }
    assert!(busy.count(device, at) == 1);
    assert_eq!(
        busy.accept(&request(&phone(), n), &key_of, ADDRESS, 1000 + MAX)
            .unwrap_err(),
        SessionError::Unknown
    );

    let paired = crate::phone::model::Device {
        id: device,
        name: "p".into(),
        key: DeviceKey::ed25519(public.clone().try_into().unwrap()),
        paired_at: 0,
        last_seen: None,
        last_address: None,
        send_as_user: false,
        addresses: Vec::new(),
    };
    assert!(pairing_valid(&paired, PAIRING_MAX - 1));
    assert!(!pairing_valid(&paired, PAIRING_MAX));

    let mut challenges = Challenges::default();
    assert!(challenges.issue([5; 32], 100));
    assert!(challenges.take(&[5; 32], 159));
    assert!(!challenges.take(&[5; 32], 159), "single use");
    assert!(challenges.issue([6; 32], 100));
    assert!(!challenges.take(&[6; 32], 160), "60 s");
}
