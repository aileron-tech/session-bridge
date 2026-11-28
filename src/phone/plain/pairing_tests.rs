use super::*;
use crate::phone::model::PhoneBook;
use ring::signature::{Ed25519KeyPair, KeyPair};

const ORIGIN: &str = "192.168.1.123:47822";
const CODE: [u8; 16] = [7; 16];

fn bridge() -> Vec<u8> {
    Ed25519KeyPair::from_seed_unchecked(&[0x11; 32])
        .unwrap()
        .public_key()
        .as_ref()
        .to_vec()
}
fn phone(seed: u8) -> [u8; 32] {
    Ed25519KeyPair::from_seed_unchecked(&[seed; 32])
        .unwrap()
        .public_key()
        .as_ref()
        .try_into()
        .unwrap()
}
fn started(offer: &Offer, seed: u8, book: &PhoneBook, now: u64) -> Result<Offer, PairError> {
    offer.start(
        &bridge(),
        phone(seed),
        &[1; 32],
        &[2; 32],
        "Test iPhone",
        ORIGIN,
        "192.168.1.50",
        book,
        now,
    )
}
/// What the phone computes from the code it read in the QR.
fn phone_mac(label: MacLabel, seed: u8) -> [u8; 32] {
    let t = wire::pair_transcript(
        &bridge(),
        &phone(seed),
        &[1; 32],
        &[2; 32],
        ORIGIN,
        "Test iPhone",
    );
    wire::pair_mac(&wire::confirm_key(&CODE).unwrap(), label, &t)
}

/* REQ-047: AC-6, AC-9: a phone that knows the code starts, confirms and
waits; the bridge's MAC verifies on the phone; the user's accept pins the
phone's key, and only then is the status accepted. */
#[test]
fn pairs_after_both_macs_and_the_users_accept() {
    let book = PhoneBook::fresh();
    let offer = Offer::new(Uuid::nil(), CODE, 100);
    let offer = started(&offer, 0x22, &book, 110).unwrap();
    assert_eq!(
        offer.status(&phone_mac(MacLabel::Status, 0x22), 110),
        Status::Refused,
        "not confirmed yet"
    );
    let (offer, mac_b) = offer.confirm(&phone_mac(MacLabel::Phone, 0x22), 115);
    assert_eq!(mac_b.unwrap(), phone_mac(MacLabel::Bridge, 0x22));
    assert_eq!(
        offer.status(&phone_mac(MacLabel::Status, 0x22), 116),
        Status::Pending
    );
    assert_eq!(
        offer.status(&[0; 32], 116),
        Status::Refused,
        "a wrong status MAC learns nothing"
    );
    assert!(
        book.devices.is_empty(),
        "nothing is pinned before the accept"
    );
    let device = Uuid::new_v4();
    let (offer, book) = offer.decide(true, device, &book, 120).unwrap();
    let pinned = book.device(device).unwrap();
    assert_eq!(
        (pinned.key.raw(), pinned.name.as_str()),
        (&phone(0x22)[..], "Test iPhone")
    );
    assert!(
        !pinned.send_as_user,
        "sending as the user is off by default (A-2)"
    );
    assert_eq!(
        offer.status(&phone_mac(MacLabel::Status, 0x22), 121),
        Status::Accepted
    );
    // The code is spent: no second phone pairs with it.
    assert_eq!(
        started(&offer, 0x33, &book, 122),
        Err(PairError::AlreadyUsed)
    );
}

/* REQ-047: AC-6, AC-9: one wrong confirmation burns the code and pins
nothing; a declined phone is refused. */
#[test]
fn a_wrong_mac_burns_the_code() {
    let book = PhoneBook::fresh();
    let offer = started(&Offer::new(Uuid::nil(), CODE, 100), 0x22, &book, 101).unwrap();
    let (burnt, result) = offer.confirm(&[9; 32], 102);
    assert_eq!(result, Err(PairError::BadMac));
    assert_eq!(burnt.state, State::Failed);
    let (_, again) = burnt.confirm(&phone_mac(MacLabel::Phone, 0x22), 103);
    assert_eq!(again, Err(PairError::AlreadyUsed));
    assert_eq!(
        started(&burnt, 0x22, &book, 103),
        Err(PairError::AlreadyUsed)
    );
    assert_eq!(
        burnt.decide(true, Uuid::nil(), &book, 104),
        Err(PairError::NotConfirmed)
    );

    let (confirmed, _) = offer.confirm(&phone_mac(MacLabel::Phone, 0x22), 102);
    let (declined, book) = confirmed.decide(false, Uuid::nil(), &book, 103).unwrap();
    assert!(book.devices.is_empty());
    assert_eq!(
        declined.status(&phone_mac(MacLabel::Status, 0x22), 104),
        Status::Refused
    );
}

/* REQ-047: AC-6, (b): the code is valid 120 s from the QR for P1 and P2;
after P2 the accept is due within 120 s of that confirmation (119 s
succeeds, 121 s is refused and nothing is pinned). */
#[test]
fn keeps_the_120_second_windows() {
    let book = PhoneBook::fresh();
    let offer = Offer::new(Uuid::nil(), CODE, 1000);
    assert_eq!(started(&offer, 0x22, &book, 1120), Err(PairError::Expired));
    let early = started(&offer, 0x22, &book, 1119).unwrap();
    let (_, late) = early.confirm(&phone_mac(MacLabel::Phone, 0x22), 1120);
    assert_eq!(late, Err(PairError::Expired));
    let (confirmed, ok) = early.confirm(&phone_mac(MacLabel::Phone, 0x22), 1110);
    assert!(ok.is_ok());
    assert!(
        confirmed.decide(true, Uuid::nil(), &book, 1229).is_ok(),
        "119 s after P2"
    );
    assert_eq!(
        confirmed.decide(true, Uuid::nil(), &book, 1231),
        Err(PairError::Expired)
    );
    assert_eq!(
        confirmed.status(&phone_mac(MacLabel::Status, 0x22), 1231),
        Status::Refused
    );
    assert!(confirmed.waiting_for_user(1231).is_none());
}

/* REQ-047: (a), AC-10: an invalid name refuses P1 without burning the code;
a sixth phone and a phone already paired are refused. */
#[test]
fn refuses_bad_names_full_books_and_known_phones() {
    let mut book = PhoneBook::fresh();
    let offer = Offer::new(Uuid::nil(), CODE, 100);
    let refused = offer.start(
        &bridge(),
        phone(0x22),
        &[1; 32],
        &[2; 32],
        " Test",
        ORIGIN,
        "a",
        &book,
        101,
    );
    assert_eq!(refused, Err(PairError::Wire(WireError::Name)));
    assert!(
        started(&offer, 0x22, &book, 101).is_ok(),
        "the code still works"
    );
    for seed in 0..5u8 {
        let (confirmed, _) = started(&Offer::new(Uuid::nil(), CODE, 100), 0x40 + seed, &book, 101)
            .unwrap()
            .confirm(&phone_mac(MacLabel::Phone, 0x40 + seed), 102);
        book = confirmed
            .decide(true, Uuid::new_v4(), &book, 103)
            .unwrap()
            .1;
    }
    assert_eq!(
        started(&offer, 0x22, &book, 104),
        Err(PairError::TooManyDevices)
    );
    let one_less = book.remove(book.devices[0].id).unwrap();
    assert_eq!(
        started(&offer, 0x41, &one_less, 104),
        Err(PairError::AlreadyPaired)
    );
}

/* REQ-047: P1 may repeat before P2, and the last P1's transcript counts: a
second phone's P1 makes the first phone's confirmation fail and burns the
code (a denial of service, never a takeover: nothing is pinned); a phone
that starts again with new nonces confirms over its second transcript. */
#[test]
fn a_repeated_start_replaces_the_transcript() {
    let book = PhoneBook::fresh();
    let offer = Offer::new(Uuid::nil(), CODE, 100);
    let raced = started(
        &started(&offer, 0x22, &book, 101).unwrap(),
        0x33,
        &book,
        102,
    )
    .unwrap();
    let (burnt, result) = raced.confirm(&phone_mac(MacLabel::Phone, 0x22), 103);
    assert_eq!(result, Err(PairError::BadMac));
    assert_eq!(burnt.state, State::Failed);
    assert_eq!(
        burnt.status(&phone_mac(MacLabel::Status, 0x22), 104),
        Status::Refused
    );
    assert_eq!(
        burnt.decide(true, Uuid::nil(), &book, 104),
        Err(PairError::NotConfirmed)
    );

    let first = started(&offer, 0x22, &book, 101).unwrap();
    let again = first
        .start(
            &bridge(),
            phone(0x22),
            &[8; 32],
            &[9; 32],
            "Test iPhone",
            ORIGIN,
            "192.168.1.50",
            &book,
            102,
        )
        .unwrap();
    let t = wire::pair_transcript(
        &bridge(),
        &phone(0x22),
        &[8; 32],
        &[9; 32],
        ORIGIN,
        "Test iPhone",
    );
    let mac = wire::pair_mac(&wire::confirm_key(&CODE).unwrap(), MacLabel::Phone, &t);
    let (_, stale) = again.confirm(&phone_mac(MacLabel::Phone, 0x22), 103);
    assert_eq!(
        stale,
        Err(PairError::BadMac),
        "the first start's transcript no longer counts"
    );
    let (confirmed, ok) = again.confirm(&mac, 103);
    assert!(ok.is_ok());
    assert!(confirmed.waiting_for_user(104).is_some());
}
