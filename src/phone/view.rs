//! What the admin page shows about phone access (REQ-036). Pure, apart from
//! drawing QR codes.
use super::model::{
    MAX_DEVICES, Offer, OfferState, PhoneBook, PhoneMode, hex_fingerprint, short_hex_fingerprint,
};
#[cfg(not(windows))]
use super::{
    model::OFFER_SECONDS,
    plain::{pairing, wire},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhonesView {
    /// How phones reach the bridge (REQ-047).
    #[serde(default)]
    pub mode: PhoneMode,
    pub enabled: bool,
    pub listening: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// `sb-<label>.local`: an extra name; phones use the addresses.
    pub host: String,
    pub port: u16,
    /// The LAN address of the default route, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Every LAN address of this laptop, the default route's first.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// SHA-256 of the root certificate, as iOS shows it; empty before the first start.
    pub fingerprint: String,
    pub fingerprint_short: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_qr: Option<Vec<String>>,
    /// The install page per address (the first is `profile_url`).
    #[serde(default)]
    pub profile_links: Vec<LinkView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<OfferView>,
    pub devices: Vec<DeviceView>,
    pub max_devices: usize,
    /// Phones that keep refusing this laptop's certificate (REQ-036 A-1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trust_hints: Vec<TrustHintView>,
}

/// A phone address that refused the certificate 3 times within 10 minutes,
/// and since when (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustHintView {
    pub address: String,
    pub since: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferView {
    pub id: Uuid,
    pub code: String,
    pub url: String,
    pub qr: Vec<String>,
    /// The pairing link per address (the first is `url`).
    #[serde(default)]
    pub links: Vec<LinkView>,
    pub expires_in: u64,
    pub state: OfferStateView,
    /// No-certificate mode: the bridge key's fingerprint, shown as text
    /// beside the QR (REQ-047 P-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// A link for one of this laptop's addresses, with its QR code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkView {
    pub address: String,
    pub url: String,
    pub qr: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OfferStateView {
    Waiting,
    Scanned {
        device_name: String,
        key: String,
    },
    /// No-certificate mode: both MACs verified; `key` is the phone's id.
    Confirmed {
        device_name: String,
        key: String,
    },
    Paired {
        device_id: Uuid,
    },
    Declined,
    Expired,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceView {
    pub id: Uuid,
    pub name: String,
    pub key: String,
    pub paired_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_address: Option<String>,
    pub sessions: usize,
    /// No-certificate mode: whether this phone may send as the user.
    #[serde(default)]
    pub send_as_user: bool,
    /// No-certificate mode: SHA-256 of the phone's key, base64url, as the
    /// phone shows it while pending.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phone_id: String,
}

/// The listener's state as the service sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Runtime {
    pub listening: bool,
    pub problem: Option<String>,
    /// The laptop's LAN addresses, the default route's first.
    pub addresses: Vec<String>,
    /// The root certificate.
    pub cert_der: Option<Vec<u8>>,
}

/// QR modules, one string per row, `1` dark; no quiet zone.
pub fn qr_rows(text: &str) -> Vec<String> {
    match qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M) {
        Ok(code) => {
            let width = code.width();
            code.to_colors()
                .chunks(width)
                .map(|row| {
                    row.iter()
                        .map(|c| if *c == qrcode::Color::Dark { '1' } else { '0' })
                        .collect()
                })
                .collect()
        }
        Err(e) => {
            eprintln!("QR code not drawn: {e}");
            Vec::new()
        }
    }
}

/// The pairing URL for one address: the code in the fragment, so it is never
/// sent in a request line or logged.
pub fn pair_url(address: &str, port: u16, code: &str, cert_der: &[u8]) -> String {
    let fp: String = hex_fingerprint(cert_der).replace(' ', "");
    format!("https://{address}:{port}/#pair={code}&fp={fp}")
}

/// The install page on the download port (REQ-036): it links the profile
/// for Safari and shows its address to copy from any other browser.
pub fn profile_url(address: &str, port: u16) -> String {
    format!("http://{address}:{}/install", port + 1)
}

fn link(address: &str, url: String) -> LinkView {
    LinkView {
        address: address.to_owned(),
        qr: qr_rows(&url),
        url,
    }
}

pub struct ViewInput<'a> {
    pub book: &'a PhoneBook,
    pub offer: Option<&'a Offer>,
    pub runtime: &'a Runtime,
    pub host: &'a str,
    /// Open phone sessions per device.
    pub sessions: &'a dyn Fn(Uuid) -> usize,
    pub now: u64,
}

pub fn phones_view(input: ViewInput<'_>) -> PhonesView {
    let port = input.book.port();
    let cert = input.runtime.cert_der.as_deref();
    let addresses = &input.runtime.addresses;
    // Phones reach the laptop by address; the .local name only when there is
    // no address to offer.
    let names: Vec<&str> = if addresses.is_empty() {
        vec![input.host]
    } else {
        addresses.iter().map(String::as_str).collect()
    };
    let profile_links: Vec<LinkView> = if input.runtime.listening {
        addresses
            .iter()
            .map(|a| link(a, profile_url(a, port)))
            .collect()
    } else {
        Vec::new()
    };
    let offer = input.offer.map(|offer| {
        let offer = offer.at(input.now);
        let open = matches!(offer.state, OfferState::Waiting | OfferState::Scanned(_));
        let links: Vec<LinkView> = match cert {
            Some(cert) if open => names
                .iter()
                .map(|name| link(name, pair_url(name, port, offer.code.as_str(), cert)))
                .collect(),
            _ => Vec::new(),
        };
        OfferView {
            id: offer.id,
            url: links.first().map(|l| l.url.clone()).unwrap_or_default(),
            qr: links.first().map(|l| l.qr.clone()).unwrap_or_default(),
            links,
            code: offer.code.display(),
            expires_in: offer.expires_in(input.now),
            fingerprint: None,
            state: match &offer.state {
                OfferState::Waiting => OfferStateView::Waiting,
                OfferState::Scanned(candidate) => OfferStateView::Scanned {
                    device_name: candidate.name.clone(),
                    key: candidate.key.short(),
                },
                OfferState::Paired { device_id, .. } => OfferStateView::Paired {
                    device_id: *device_id,
                },
                OfferState::Declined { .. } => OfferStateView::Declined,
                OfferState::Expired => OfferStateView::Expired,
                OfferState::Failed => OfferStateView::Failed,
            },
        }
    });
    PhonesView {
        mode: input.book.mode(),
        enabled: input.book.enabled,
        listening: input.runtime.listening,
        problem: input.runtime.problem.clone(),
        host: input.host.to_owned(),
        port,
        address: addresses.first().cloned(),
        addresses: addresses.clone(),
        fingerprint: cert.map(hex_fingerprint).unwrap_or_default(),
        fingerprint_short: cert.map(short_hex_fingerprint).unwrap_or_default(),
        profile_url: profile_links.first().map(|l| l.url.clone()),
        profile_qr: profile_links.first().map(|l| l.qr.clone()),
        profile_links,
        offer,
        devices: input
            .book
            .devices
            .iter()
            .map(|d| DeviceView {
                id: d.id,
                name: d.name.clone(),
                key: d.key.short(),
                paired_at: d.paired_at,
                last_seen: d.last_seen,
                last_address: d.last_address.clone(),
                sessions: (input.sessions)(d.id),
                send_as_user: d.send_as_user,
                phone_id: if d.key.is_ed25519() {
                    phone_id(d.key.raw())
                } else {
                    String::new()
                },
            })
            .collect(),
        max_devices: MAX_DEVICES,
        trust_hints: Vec::new(),
    }
}

/// A no-certificate phone's id: SHA-256 of its key, base64url (REQ-047).
pub fn phone_id(key: &[u8]) -> String {
    use sha2::Digest;
    data_encoding::BASE64URL_NOPAD.encode(&sha2::Sha256::digest(key))
}

/// The no-certificate pairing URL for one address (REQ-047 P-1): plain HTTP
/// on the phone port, the code and the bridge fingerprint in the fragment.
pub fn plain_pair_url(address: &str, port: u16, code: &str, fp: &str) -> String {
    format!("http://{address}:{port}/pair#c={code}&k={fp}")
}

/// The open no-certificate offer as the admin page shows it.
#[cfg(not(windows))]
pub fn plain_offer_view(
    offer: &pairing::Offer,
    names: &[String],
    port: u16,
    fp: &str,
    now: u64,
) -> OfferView {
    let deadline = match &offer.state {
        pairing::State::Waiting | pairing::State::Started(_) => {
            Some(offer.created_at + OFFER_SECONDS)
        }
        pairing::State::Confirmed { at, .. } => Some(at + OFFER_SECONDS),
        _ => None,
    };
    let expired = deadline.is_some_and(|d| now >= d);
    let code = wire::code_text(&offer.code);
    let links: Vec<LinkView> = if deadline.is_some() && !expired {
        names
            .iter()
            .map(|name| link(name, plain_pair_url(name, port, &code.replace('-', ""), fp)))
            .collect()
    } else {
        Vec::new()
    };
    OfferView {
        id: offer.id,
        url: links.first().map(|l| l.url.clone()).unwrap_or_default(),
        qr: links.first().map(|l| l.qr.clone()).unwrap_or_default(),
        links,
        code,
        expires_in: deadline.map_or(0, |d| d.saturating_sub(now)),
        fingerprint: Some(fp.to_owned()),
        state: match &offer.state {
            _ if expired => OfferStateView::Expired,
            pairing::State::Waiting | pairing::State::Started(_) => OfferStateView::Waiting,
            pairing::State::Confirmed { started, .. } => OfferStateView::Confirmed {
                device_name: started.name.clone(),
                key: wire::fingerprint(&started.phone_pub),
            },
            pairing::State::Paired { device_id, .. } => OfferStateView::Paired {
                device_id: *device_id,
            },
            pairing::State::Declined { .. } => OfferStateView::Declined,
            pairing::State::Failed => OfferStateView::Failed,
        },
    }
}
