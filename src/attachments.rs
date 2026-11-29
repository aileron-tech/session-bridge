//! Images from the user (REQ-051): types, limits, uploads in chunks and the
//! reference lines a message carries. Pure: storage is in `store`, image
//! decoding and re-encoding in `codec`.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub mod codec;
pub mod store;

/// Images per message.
pub const MAX_IMAGES: usize = 4;
/// Bytes of one upload.
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Pixels per side.
pub const MAX_SIDE: u32 = 8192;
/// Pixels of one image.
pub const MAX_PIXELS: u64 = 40_000_000;
/// Raw bytes per chunk, up and down: 44 KiB as base64, inside the phone's
/// 64 KiB body with the JSON and the seal.
pub const CHUNK_MAX: u64 = 32_768;
/// An unfinished upload is dropped this long after it began.
pub const UPLOAD_SECONDS: u64 = 600;
/// Unfinished uploads per client.
pub const MAX_UNFINISHED: usize = 4;
/// Bytes staged by unfinished uploads, all clients together.
pub const MAX_STAGED: u64 = 64 * 1024 * 1024;
/// Thumbnails fit this many pixels per side and this many bytes.
pub const THUMB_SIDE: u32 = 320;
pub const THUMB_BYTES: usize = 48 * 1024;
/// Images are kept this long after their message was created (R-1).
pub const KEEP_SECONDS: u64 = 30 * 24 * 3600;
/// A finished image no message took is dropped after this long.
pub const UNSENT_SECONDS: u64 = 3600;

/// An accepted image type (U-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Mime {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/gif")]
    Gif,
    #[serde(rename = "image/webp")]
    Webp,
}
impl Mime {
    pub fn parse(text: &str) -> Result<Self, AttachError> {
        match text {
            "image/png" => Ok(Self::Png),
            "image/jpeg" => Ok(Self::Jpeg),
            "image/gif" => Ok(Self::Gif),
            "image/webp" => Ok(Self::Webp),
            _ => Err(AttachError::Type),
        }
    }
    /// The stored copy's type: JPEG stays JPEG, everything else is PNG (U-3).
    pub fn stored(self) -> Stored {
        match self {
            Self::Jpeg => Stored::Jpeg,
            Self::Png | Self::Gif | Self::Webp => Stored::Png,
        }
    }
}

/// The type of a stored, re-encoded image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stored {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
}
impl Stored {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
    /// The type as the reference line names it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }
}

/// Who uploads: the admin page, or one paired phone. "The same client" is
/// this identity, never a `client_id` the client sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Client {
    Admin,
    Phone(Uuid),
}

/// Why an image was removed while its message stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Removed {
    /// 30 days after its message (R-1).
    Expired,
    /// Deleted with its message (S-4) or by the admin page's delete-all (R-2).
    Deleted,
}
impl Removed {
    pub fn text(self) -> &'static str {
        match self {
            Self::Expired => "Image removed after 30 days",
            Self::Deleted => "Image removed",
        }
    }
}

/// An image as the pages see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: Uuid,
    pub mime: Stored,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<Removed>,
}

/// An image as a message carries it to delivery: what its reference line
/// says, fixed when the message is sent, so a retry delivers the same text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attached {
    pub id: Uuid,
    pub path: PathBuf,
    pub mime: Stored,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// What the user sees when an image is refused; short, user-facing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AttachError {
    #[error("Only PNG, JPEG, GIF and WebP images can be attached")]
    Type,
    #[error("The image is larger than 10 MiB")]
    TooLarge,
    #[error("The image is empty")]
    Empty,
    #[error("The image is wider or taller than 8192 pixels")]
    Side,
    #[error("The image has more than 40 megapixels")]
    Pixels,
    #[error("The image is not a {0} file")]
    WrongType(&'static str),
    #[error("The image could not be read: {0}")]
    Decode(String),
    #[error("The SHA-256 must be 64 hexadecimal characters")]
    Digest,
    #[error("The uploaded bytes do not match the declared size")]
    SizeMismatch,
    #[error("The uploaded bytes do not match the declared SHA-256")]
    DigestMismatch,
    #[error("This upload is unknown or has expired; attach the image again")]
    UnknownUpload,
    #[error("Chunk {index} is outside this upload (0 to {last})")]
    ChunkIndex { index: u64, last: u64 },
    #[error("Chunk {index} must be {expected} bytes, not {got}")]
    ChunkSize { index: u64, expected: u64, got: u64 },
    #[error("Chunk {0} was already sent with other bytes")]
    ChunkChanged(u64),
    #[error("Chunk data must be standard base64")]
    Base64,
    #[error("Chunks missing: {0}")]
    Missing(String),
    #[error("At most 4 images can be uploading at once")]
    TooManyUploads,
    #[error("Too many images are uploading; try again in a moment")]
    Staging,
    #[error("At most 4 images per message")]
    TooManyImages,
    #[error("The same image is attached twice")]
    Repeated,
    #[error("This image is unknown or was removed; attach it again")]
    UnknownImage,
    #[error("This image was already sent with another message; attach it again")]
    Used,
    #[error("{0}")]
    Gone(&'static str),
    #[error("Images to sessions on {0} are not supported yet; nothing was sent.")]
    Remote(String),
}

/// The upload's name for display only, never a path: `[A-Za-z0-9._-]`, at
/// most 80 characters, `image` when nothing is left.
pub fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter_map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '.' | '_' | '-' => Some(c),
            ' ' => Some('_'),
            _ => None,
        })
        .take(80)
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        "image".into()
    } else {
        trimmed.into()
    }
}

/// A SHA-256 given as 64 hexadecimal characters.
pub fn parse_digest(hex: &str) -> Result<[u8; 32], AttachError> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return Err(AttachError::Digest);
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    for (i, pair) in bytes.chunks(2).enumerate() {
        let (Some(high), Some(low)) = (nibble(pair[0]), nibble(pair[1])) else {
            return Err(AttachError::Digest);
        };
        out[i] = high << 4 | low;
    }
    Ok(out)
}

/// Chunks of a payload of `size` bytes.
pub fn chunk_count(size: u64) -> u64 {
    size.div_ceil(CHUNK_MAX)
}

/// The declared type and size before any byte arrives (AC-1).
pub fn check_declared(mime: &str, size: u64) -> Result<Mime, AttachError> {
    let mime = Mime::parse(mime)?;
    if size == 0 {
        return Err(AttachError::Empty);
    }
    if size > MAX_BYTES {
        return Err(AttachError::TooLarge);
    }
    Ok(mime)
}

/// Image dimensions within the side and pixel limits (AC-1, AC-4).
pub fn check_dimensions(width: u32, height: u32) -> Result<(), AttachError> {
    if width == 0 || height == 0 {
        return Err(AttachError::Empty);
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(AttachError::Side);
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(AttachError::Pixels);
    }
    Ok(())
}

/// An upload in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    pub id: Uuid,
    pub client: Client,
    /// The retry key the client sent with its begin, if any.
    pub client_id: Option<Uuid>,
    pub name: String,
    pub mime: Mime,
    pub size: u64,
    pub sha256: [u8; 32],
    pub begun_at: u64,
    /// SHA-256 of each chunk received, by index.
    pub received: BTreeMap<u64, [u8; 32]>,
}

/// What a chunk does to its upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkStep {
    /// New bytes, to be written at `offset`.
    Write { offset: u64 },
    /// The same bytes again: nothing to write.
    Repeat,
}

impl Upload {
    pub fn total(&self) -> u64 {
        chunk_count(self.size)
    }
    pub fn expired(&self, now: u64) -> bool {
        now >= self.begun_at.saturating_add(UPLOAD_SECONDS)
    }
    /// Checks one chunk: its index, its length (every chunk but the last is
    /// exactly `CHUNK_MAX`), and a repeat's bytes.
    pub fn chunk(&self, index: u64, len: u64, digest: [u8; 32]) -> Result<ChunkStep, AttachError> {
        let total = self.total();
        if index >= total {
            return Err(AttachError::ChunkIndex {
                index,
                last: total - 1,
            });
        }
        let expected = if index + 1 == total {
            self.size - index * CHUNK_MAX
        } else {
            CHUNK_MAX
        };
        if len != expected {
            return Err(AttachError::ChunkSize {
                index,
                expected,
                got: len,
            });
        }
        match self.received.get(&index) {
            Some(seen) if *seen == digest => Ok(ChunkStep::Repeat),
            Some(_) => Err(AttachError::ChunkChanged(index)),
            None => Ok(ChunkStep::Write {
                offset: index * CHUNK_MAX,
            }),
        }
    }
    /// The upload with a chunk recorded.
    pub fn with_chunk(&self, index: u64, digest: [u8; 32]) -> Upload {
        let mut next = self.clone();
        next.received.insert(index, digest);
        next
    }
    /// Every chunk arrived, or the missing ones named.
    pub fn complete(&self) -> Result<(), AttachError> {
        let missing: Vec<String> = (0..self.total())
            .filter(|i| !self.received.contains_key(i))
            .map(|i| i.to_string())
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(AttachError::Missing(missing.join(", ")))
        }
    }
}

/// Whether `client` may begin another upload next to `uploads` (U-3).
pub fn check_begin(
    uploads: &[&Upload],
    client: Client,
    size: u64,
    now: u64,
) -> Result<(), AttachError> {
    let live: Vec<&&Upload> = uploads.iter().filter(|u| !u.expired(now)).collect();
    if live.iter().filter(|u| u.client == client).count() >= MAX_UNFINISHED {
        return Err(AttachError::TooManyUploads);
    }
    let staged: u64 = live.iter().map(|u| u.size).sum();
    if staged + size > MAX_STAGED {
        return Err(AttachError::Staging);
    }
    Ok(())
}

/// A stored image's record in `attachments.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub mime: Stored,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// The thumbnail's size, for the space attachments take (R-2).
    #[serde(default)]
    pub thumb_bytes: u64,
    #[serde(default)]
    pub thumb_width: u32,
    #[serde(default)]
    pub thumb_height: u32,
    pub name: String,
    pub client: Client,
    pub created_at: u64,
    /// The messages that carry it: one for a direct message, every copy
    /// of a channel post. Empty until it is sent.
    #[serde(default)]
    pub message_ids: Vec<Uuid>,
    /// When its message was created; set when a send claims it, so a
    /// second send of the same image is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
    /// The copies the user deleted (REQ-046).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<Removed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<u64>,
}
impl Record {
    pub fn view(&self, id: Uuid) -> Attachment {
        Attachment {
            id,
            mime: self.mime,
            width: self.width,
            height: self.height,
            bytes: self.bytes,
            name: self.name.clone(),
            removed: self.removed,
        }
    }
}

/// What retention does to one record at `now` (R-1, S-4): nothing, drop
/// the record (never sent), or remove its files and keep the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sweep {
    Keep,
    Forget,
    Remove(Removed),
}
pub fn sweep(record: &Record, now: u64) -> Sweep {
    if record.removed.is_some() {
        return Sweep::Keep;
    }
    match record.sent_at {
        None if now >= record.created_at.saturating_add(UNSENT_SECONDS) => Sweep::Forget,
        None => Sweep::Keep,
        Some(_)
            if !record.message_ids.is_empty()
                && record
                    .message_ids
                    .iter()
                    .all(|m| record.deleted_ids.contains(m)) =>
        {
            Sweep::Remove(Removed::Deleted)
        }
        Some(at) if now >= at.saturating_add(KEEP_SECONDS) => Sweep::Remove(Removed::Expired),
        Some(_) => Sweep::Keep,
    }
}

/// The images a message may take: at most 4, each once, each finished by
/// `client`, not yet sent and not removed (S-1, AC-7).
pub fn check_send(
    records: &BTreeMap<Uuid, Record>,
    ids: &[Uuid],
    client: Client,
) -> Result<(), AttachError> {
    if ids.len() > MAX_IMAGES {
        return Err(AttachError::TooManyImages);
    }
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) {
            return Err(AttachError::Repeated);
        }
        let record = records
            .get(id)
            .filter(|r| r.client == client && r.removed.is_none())
            .ok_or(AttachError::UnknownImage)?;
        if record.sent_at.is_some() || !record.message_ids.is_empty() {
            return Err(AttachError::Used);
        }
    }
    Ok(())
}

/// A size as the reference line gives it: bytes, KiB or MiB (binary, as
/// the limits are given).
pub fn size_label(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KiB", (bytes + 512) / 1024)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// One image's line in the delivered text (S-1, AC-3).
pub fn reference_line(image: &Attached) -> String {
    format!(
        "Attached image: {} ({}, {}x{}, {})",
        image.path.display(),
        image.mime.label(),
        image.width,
        image.height,
        size_label(image.bytes)
    )
}

/// The text an agent receives: the user's text, then one line per image.
pub fn delivered_text(message: &str, images: &[Attached]) -> String {
    let lines: Vec<String> = images.iter().map(reference_line).collect();
    match (message.is_empty(), lines.is_empty()) {
        (_, true) => message.to_owned(),
        (true, false) => lines.join("\n"),
        (false, false) => format!("{message}\n\n{}", lines.join("\n")),
    }
}

/// The stored file of an image in `dir`.
pub fn image_path(dir: &Path, id: Uuid, mime: Stored) -> PathBuf {
    dir.join(format!("{id}.{}", mime.extension()))
}
/// The stored thumbnail of an image in `dir`.
pub fn thumb_path(dir: &Path, id: Uuid) -> PathBuf {
    dir.join(format!("{id}.thumb.jpg"))
}

#[cfg(test)]
#[path = "attachments_tests.rs"]
mod tests;
