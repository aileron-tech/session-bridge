//! The phone trust hint (REQ-036 A-1): TLS handshakes that phones refuse
//! because they do not trust this laptop's certificate, counted per source
//! address in memory, so the admin page can say how to fix it. Pure.
use std::{collections::BTreeMap, net::IpAddr};

/// The window the failures count in, in seconds (T-2).
pub const WINDOW: u64 = 600;
/// Failures within the window that show the hint (T-2).
pub const FAILURES: usize = 3;
/// Addresses tracked at most; a new one drops the oldest (T-3).
pub const ADDRESSES: usize = 32;

/// Whether a failed handshake is a phone refusing the certificate: its
/// `CertificateUnknown`, `BadCertificate` or `UnknownCA` alert (T-1).
#[cfg(not(windows))]
pub fn untrusted(e: &std::io::Error) -> bool {
    use rustls::{AlertDescription, Error};
    matches!(
        e.get_ref().and_then(|inner| inner.downcast_ref::<Error>()),
        Some(Error::AlertReceived(
            AlertDescription::CertificateUnknown
                | AlertDescription::BadCertificate
                | AlertDescription::UnknownCA
        ))
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    /// Failure times within the window.
    times: Vec<u64>,
    /// When the hint started: the third failure within the window; it
    /// stays until a handshake succeeds.
    since: Option<u64>,
    /// The last failure.
    last: u64,
}

/// The refused handshakes per source address (T-1, T-3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustFailures {
    entries: BTreeMap<IpAddr, Entry>,
}
impl TrustFailures {
    /// A refused handshake from `ip` at `now` (Unix seconds).
    pub fn failed(&mut self, ip: IpAddr, now: u64) {
        if !self.entries.contains_key(&ip)
            && self.entries.len() >= ADDRESSES
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last)
                .map(|(ip, _)| *ip)
        {
            self.entries.remove(&oldest);
        }
        let entry = self.entries.entry(ip).or_default();
        entry.times.retain(|t| now < t + WINDOW);
        entry.times.push(now);
        entry.last = now;
        if entry.since.is_none() && entry.times.len() >= FAILURES {
            entry.since = Some(now);
        }
    }
    /// A handshake from `ip` succeeded: it trusts the certificate now.
    pub fn succeeded(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }
    /// The addresses to show the hint for, with when it started.
    pub fn hints(&self) -> Vec<(IpAddr, u64)> {
        self.entries
            .iter()
            .filter_map(|(ip, e)| e.since.map(|since| (*ip, since)))
            .collect()
    }
}

#[cfg(test)]
#[path = "trust_tests.rs"]
mod tests;
