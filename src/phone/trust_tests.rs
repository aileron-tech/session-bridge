use super::*;
use std::net::Ipv4Addr;

fn ip(n: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(192, 168, 1, n))
}

/* REQ-036: A-1 AC-6: the third refused handshake within 10 minutes from
one address shows the hint, and it stays until a handshake from there
succeeds; failures spread over more than 10 minutes do not; another
address is counted on its own. */
#[test]
fn the_third_refusal_within_ten_minutes_shows_the_hint() {
    let mut trust = TrustFailures::default();
    trust.failed(ip(7), 1_000);
    trust.failed(ip(7), 1_100);
    trust.failed(ip(8), 1_150);
    assert!(trust.hints().is_empty());
    trust.failed(ip(7), 1_000 + WINDOW - 1);
    assert_eq!(trust.hints(), [(ip(7), 1_000 + WINDOW - 1)]);
    trust.failed(ip(7), 5_000);
    assert_eq!(
        trust.hints(),
        [(ip(7), 1_000 + WINDOW - 1)],
        "the hint stays, with when it started"
    );
    trust.succeeded(ip(7));
    assert!(trust.hints().is_empty(), "a trusted handshake clears it");

    let mut spread = TrustFailures::default();
    for at in [0, WINDOW, 2 * WINDOW, 3 * WINDOW] {
        spread.failed(ip(9), at);
    }
    assert!(spread.hints().is_empty(), "never three within the window");
}

/* REQ-036: A-1 AC-6, T-3: at most 32 addresses are tracked; a new one
drops the one whose last refusal is oldest. */
#[test]
fn tracks_at_most_32_addresses() {
    let mut trust = TrustFailures::default();
    for n in 0..ADDRESSES as u8 {
        trust.failed(ip(n), 100 + u64::from(n));
    }
    for at in [200, 201] {
        trust.failed(ip(0), at);
    }
    assert_eq!(trust.hints(), [(ip(0), 201)]);
    trust.failed(ip(200), 300);
    assert_eq!(trust.entries.len(), ADDRESSES);
    assert!(!trust.entries.contains_key(&ip(1)), "the oldest is dropped");
    assert!(trust.entries.contains_key(&ip(0)) && trust.entries.contains_key(&ip(200)));
}

/* REQ-036: A-1 AC-6, T-1: only the phone's CertificateUnknown,
BadCertificate and UnknownCA alerts count; other alerts and other errors
do not. */
#[cfg(not(windows))]
#[test]
fn counts_only_refused_certificates() {
    use rustls::{AlertDescription, Error};
    let wrapped = |e: Error| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
    for alert in [
        AlertDescription::CertificateUnknown,
        AlertDescription::BadCertificate,
        AlertDescription::UnknownCA,
    ] {
        assert!(
            untrusted(&wrapped(Error::AlertReceived(alert))),
            "{alert:?}"
        );
    }
    assert!(!untrusted(&wrapped(Error::AlertReceived(
        AlertDescription::HandshakeFailure
    ))));
    assert!(!untrusted(&wrapped(Error::DecryptError)));
    assert!(!untrusted(&std::io::Error::from(
        std::io::ErrorKind::ConnectionReset
    )));
}
