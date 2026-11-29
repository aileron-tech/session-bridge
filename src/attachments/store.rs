//! Stored images (REQ-051 U-3, R-1, R-2): owner-only files in
//! `<data>/attachments/`, their records in `attachments.json`, unfinished
//! uploads in `staging/`. The decisions are the pure functions of the
//! parent module; this adapter does the file work.
use super::{
    AttachError, Attached, Attachment, CHUNK_MAX, ChunkStep, Client, Record, Removed, Stored,
    Sweep, Upload, check_begin, check_declared, check_send, clean_name, codec, image_path,
    parse_digest, sweep, thumb_path,
};
use crate::{platform, store};
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use uuid::Uuid;

pub const RECORDS: &str = "attachments.json";

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(bytes));
    out
}

/// What a client declares when it begins an upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewUpload<'a> {
    /// The client's retry key: a begin repeated with it answers the same upload.
    pub client_id: Option<Uuid>,
    pub name: &'a str,
    pub mime: &'a str,
    pub size: u64,
    /// The SHA-256 of the whole upload, in hex.
    pub sha256: &'a str,
}

/// The answer to a begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Begun {
    pub upload_id: Uuid,
    pub total: u64,
}
/// One stored chunk of a file, for `attachment_read`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub mime: Stored,
    pub data: Vec<u8>,
    pub index: u64,
    pub total: u64,
}

#[derive(Debug, Default)]
struct State {
    uploads: BTreeMap<Uuid, Upload>,
    records: BTreeMap<Uuid, Record>,
}

/// The attachments of this bridge; cheap to clone.
#[derive(Debug, Clone)]
pub struct Attachments {
    dir: PathBuf,
    staging: PathBuf,
    records_file: PathBuf,
    state: Arc<Mutex<State>>,
}

impl Attachments {
    /// Opens `<data>/attachments`: unfinished uploads of an earlier run are
    /// dropped, the records read.
    pub fn open(data: &Path) -> Result<Self> {
        let dir = data.join("attachments");
        let staging = dir.join("staging");
        store::ensure_private_dir(&dir)?;
        store::ensure_private_dir(&staging)?;
        for entry in fs::read_dir(&staging)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "part") {
                fs::remove_file(&path).with_context(|| format!("Removing {}", path.display()))?;
            }
        }
        let records_file = dir.join(RECORDS);
        let records = if records_file.exists() {
            store::read_json(&records_file)
                .with_context(|| format!("Reading {}", records_file.display()))?
        } else {
            BTreeMap::new()
        };
        Ok(Self {
            dir,
            staging,
            records_file,
            state: Arc::new(Mutex::new(State {
                uploads: BTreeMap::new(),
                records,
            })),
        })
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn part(&self, upload: Uuid) -> PathBuf {
        self.staging.join(format!("{upload}.part"))
    }
    fn save(&self, records: &BTreeMap<Uuid, Record>) -> Result<()> {
        store::write_json(&self.records_file, records)
    }
    /// Drops uploads begun more than 10 minutes ago, with their files.
    fn expire(&self, state: &mut State, now: u64) -> Result<()> {
        let expired: Vec<Uuid> = state
            .uploads
            .values()
            .filter(|u| u.expired(now))
            .map(|u| u.id)
            .collect();
        for id in expired {
            state.uploads.remove(&id);
            remove_if_present(&self.part(id))?;
        }
        Ok(())
    }

    /// Begins an upload (U-1). A begin repeated with the same `client_id`
    /// answers the same upload.
    pub fn begin(&self, client: Client, upload: NewUpload, now: u64) -> Result<Begun, Refusal> {
        let NewUpload {
            client_id,
            name,
            mime,
            size,
            sha256,
        } = upload;
        let mime = check_declared(mime, size)?;
        let digest = parse_digest(sha256)?;
        let mut state = self.lock();
        self.expire(&mut state, now)?;
        if let Some(retry) = client_id.and_then(|key| {
            state
                .uploads
                .values()
                .find(|u| u.client == client && u.client_id == Some(key))
        }) {
            return Ok(Begun {
                upload_id: retry.id,
                total: retry.total(),
            });
        }
        let uploads: Vec<&Upload> = state.uploads.values().collect();
        check_begin(&uploads, client, size, now)?;
        let upload = Upload {
            id: Uuid::new_v4(),
            client,
            client_id,
            name: clean_name(name),
            mime,
            size,
            sha256: digest,
            begun_at: now,
            received: BTreeMap::new(),
        };
        let file = platform::private_options()
            .write(true)
            .create_new(true)
            .open(self.part(upload.id))
            .context("Creating the upload file")?;
        file.set_len(size).context("Sizing the upload file")?;
        let begun = Begun {
            upload_id: upload.id,
            total: upload.total(),
        };
        state.uploads.insert(upload.id, upload);
        Ok(begun)
    }

    fn upload(state: &State, client: Client, id: Uuid, now: u64) -> Result<Upload, AttachError> {
        state
            .uploads
            .get(&id)
            .filter(|u| u.client == client && !u.expired(now))
            .cloned()
            .ok_or(AttachError::UnknownUpload)
    }

    /// Writes one chunk; answers how many have arrived and how many there are.
    pub fn chunk(
        &self,
        client: Client,
        upload_id: Uuid,
        index: u64,
        data: &str,
        now: u64,
    ) -> Result<(u64, u64), Refusal> {
        let bytes = data_encoding::BASE64
            .decode(data.as_bytes())
            .map_err(|_| AttachError::Base64)?;
        let digest = sha256(&bytes);
        let mut state = self.lock();
        self.expire(&mut state, now)?;
        let upload = Self::upload(&state, client, upload_id, now)?;
        if let ChunkStep::Write { offset } = upload.chunk(index, bytes.len() as u64, digest)? {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .open(self.part(upload_id))
                .context("Opening the upload file")?;
            file.seek(SeekFrom::Start(offset))
                .context("Writing the upload file")?;
            file.write_all(&bytes).context("Writing the upload file")?;
            let next = upload.with_chunk(index, digest);
            let answer = (next.received.len() as u64, next.total());
            state.uploads.insert(upload_id, next);
            return Ok(answer);
        }
        Ok((upload.received.len() as u64, upload.total()))
    }

    /// Drops an unfinished upload of `client` at once; an unknown or
    /// finished id changes nothing.
    pub fn cancel(&self, client: Client, upload_id: Uuid) -> Result<()> {
        let mut state = self.lock();
        if state
            .uploads
            .get(&upload_id)
            .is_some_and(|u| u.client == client)
        {
            state.uploads.remove(&upload_id);
            remove_if_present(&self.part(upload_id))?;
        }
        Ok(())
    }

    /// Checks the bytes against the declared size and SHA-256, decodes them
    /// within the limits and stores only the re-encoded copy and its
    /// thumbnail (U-2, U-3). The upload is gone either way. CPU-heavy: run
    /// it off the async workers.
    pub fn finish(&self, client: Client, upload_id: Uuid, now: u64) -> Result<Attachment, Refusal> {
        let upload = {
            let mut state = self.lock();
            self.expire(&mut state, now)?;
            let upload = Self::upload(&state, client, upload_id, now)?;
            upload.complete()?;
            state.uploads.remove(&upload_id);
            upload
        };
        let part = self.part(upload_id);
        let stored = Self::store(&self.dir, &part, &upload);
        remove_if_present(&part)?;
        let (id, record) = stored?;
        let mut state = self.lock();
        let mut records = state.records.clone();
        records.insert(id, record.clone());
        self.save(&records)?;
        state.records = records;
        Ok(record.view(id))
    }
    fn store(dir: &Path, part: &Path, upload: &Upload) -> Result<(Uuid, Record), Refusal> {
        let bytes = fs::read(part).context("Reading the upload file")?;
        if bytes.len() as u64 != upload.size {
            return Err(AttachError::SizeMismatch.into());
        }
        if sha256(&bytes) != upload.sha256 {
            return Err(AttachError::DigestMismatch.into());
        }
        let encoded = codec::reencode(&bytes, upload.mime)?;
        let thumb = codec::thumbnail(&encoded.bytes, encoded.mime)?;
        let id = Uuid::new_v4();
        store::write_bytes(&image_path(dir, id, encoded.mime), &encoded.bytes)?;
        store::write_bytes(&thumb_path(dir, id), &thumb.bytes)?;
        Ok((
            id,
            Record {
                mime: encoded.mime,
                width: encoded.width,
                height: encoded.height,
                bytes: encoded.bytes.len() as u64,
                thumb_bytes: thumb.bytes.len() as u64,
                thumb_width: thumb.width,
                thumb_height: thumb.height,
                name: upload.name.clone(),
                client: upload.client,
                created_at: upload.begun_at,
                message_ids: Vec::new(),
                sent_at: None,
                deleted_ids: Vec::new(),
                removed: None,
                removed_at: None,
            },
        ))
    }

    fn kept(&self, id: Uuid) -> Result<Record, AttachError> {
        let record = self
            .lock()
            .records
            .get(&id)
            .cloned()
            .ok_or(AttachError::UnknownImage)?;
        match record.removed {
            Some(removed) => Err(AttachError::Gone(removed.text())),
            None => Ok(record),
        }
    }
    /// The thumbnail's bytes and size (V-1).
    pub fn thumb(&self, id: Uuid) -> Result<(Vec<u8>, u32, u32), Refusal> {
        let record = self.kept(id)?;
        let bytes = fs::read(thumb_path(&self.dir, id)).context("Reading the thumbnail")?;
        Ok((bytes, record.thumb_width, record.thumb_height))
    }
    /// One chunk of the stored image (V-1).
    pub fn read(&self, id: Uuid, index: u64) -> Result<Piece, Refusal> {
        let record = self.kept(id)?;
        let total = super::chunk_count(record.bytes).max(1);
        if index >= total {
            return Err(AttachError::ChunkIndex {
                index,
                last: total - 1,
            }
            .into());
        }
        let mut file =
            fs::File::open(image_path(&self.dir, id, record.mime)).context("Reading the image")?;
        let start = index * CHUNK_MAX;
        let len = (record.bytes - start).min(CHUNK_MAX);
        let mut data = vec![0u8; len as usize];
        file.seek(SeekFrom::Start(start))
            .context("Reading the image")?;
        std::io::Read::read_exact(&mut file, &mut data).context("Reading the image")?;
        Ok(Piece {
            mime: record.mime,
            data,
            index,
            total,
        })
    }

    /// Claims images for a message of `client` (S-1): each finished by it,
    /// not removed and not sent before. Their paths go into the message.
    pub fn claim(&self, client: Client, ids: &[Uuid], now: u64) -> Result<Vec<Attached>, Refusal> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut state = self.lock();
        check_send(&state.records, ids, client)?;
        let mut records = state.records.clone();
        let mut attached = Vec::new();
        for id in ids {
            let record = records.get_mut(id).expect("checked by check_send");
            record.sent_at = Some(now);
            attached.push(Attached {
                id: *id,
                path: image_path(&self.dir, *id, record.mime),
                mime: record.mime,
                width: record.width,
                height: record.height,
                bytes: record.bytes,
            });
        }
        self.save(&records)?;
        state.records = records;
        Ok(attached)
    }
    /// Gives claimed images back when their message was not sent.
    pub fn release(&self, ids: &[Uuid]) -> Result<()> {
        self.update(|records| {
            for id in ids {
                if let Some(record) = records.get_mut(id)
                    && record.message_ids.is_empty()
                {
                    record.sent_at = None;
                }
            }
        })
    }
    /// Records the messages that carry claimed images.
    pub fn bind(&self, ids: &[Uuid], messages: &[Uuid]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.update(|records| {
            for id in ids {
                if let Some(record) = records.get_mut(id) {
                    record.message_ids.extend_from_slice(messages);
                }
            }
        })
    }
    fn update(&self, change: impl FnOnce(&mut BTreeMap<Uuid, Record>)) -> Result<()> {
        let mut state = self.lock();
        let mut records = state.records.clone();
        change(&mut records);
        if records != state.records {
            self.save(&records)?;
            state.records = records;
        }
        Ok(())
    }

    /// The user deleted these messages (REQ-046): an image whose messages
    /// are all deleted is removed with them (S-4).
    pub fn deleted(&self, messages: &[Uuid], now: u64) -> Result<()> {
        self.update(|records| {
            for record in records.values_mut() {
                for m in messages {
                    if record.message_ids.contains(m) && !record.deleted_ids.contains(m) {
                        record.deleted_ids.push(*m);
                    }
                }
            }
        })?;
        self.sweep(now)
    }

    /// Retention (R-1): removes the files of images 30 days after their
    /// message and of deleted messages, forgets images never sent after an
    /// hour, and drops expired uploads.
    pub fn sweep(&self, now: u64) -> Result<()> {
        let mut state = self.lock();
        self.expire(&mut state, now)?;
        let mut records = state.records.clone();
        let decided: Vec<(Uuid, Sweep)> =
            records.iter().map(|(id, r)| (*id, sweep(r, now))).collect();
        for (id, step) in decided {
            match step {
                Sweep::Keep => {}
                Sweep::Forget => {
                    if let Some(record) = records.remove(&id) {
                        self.remove_files(id, record.mime)?;
                    }
                }
                Sweep::Remove(removed) => {
                    let record = records.get_mut(&id).expect("listed above");
                    self.remove_files(id, record.mime)?;
                    record.removed = Some(removed);
                    record.removed_at = Some(now);
                }
            }
        }
        if records != state.records {
            self.save(&records)?;
            state.records = records;
        }
        Ok(())
    }
    fn remove_files(&self, id: Uuid, mime: Stored) -> Result<()> {
        remove_if_present(&image_path(&self.dir, id, mime))?;
        remove_if_present(&thumb_path(&self.dir, id))
    }

    /// How many stored images there are and the bytes they take (R-2).
    pub fn usage(&self) -> (u64, u64) {
        let state = self.lock();
        state
            .records
            .values()
            .filter(|r| r.removed.is_none())
            .fold((0, 0), |(count, bytes), r| {
                (count + 1, bytes + r.bytes + r.thumb_bytes)
            })
    }
    /// Deletes every stored image and every unfinished upload; messages
    /// keep their text (R-2).
    pub fn delete_all(&self, now: u64) -> Result<()> {
        let mut state = self.lock();
        let uploads: Vec<Uuid> = state.uploads.keys().copied().collect();
        for id in uploads {
            state.uploads.remove(&id);
            remove_if_present(&self.part(id))?;
        }
        let mut records = state.records.clone();
        records.retain(|_, r| r.sent_at.is_some() || r.removed.is_some());
        for (id, record) in state.records.iter() {
            if record.removed.is_none() {
                self.remove_files(*id, record.mime)?;
            }
        }
        for record in records.values_mut().filter(|r| r.removed.is_none()) {
            record.removed = Some(Removed::Deleted);
            record.removed_at = Some(now);
        }
        self.save(&records)?;
        state.records = records;
        Ok(())
    }
    /// The images of a message, as the pages see them.
    pub fn views(&self, ids: &[Uuid]) -> Vec<Attachment> {
        let state = self.lock();
        ids.iter()
            .filter_map(|id| state.records.get(id).map(|r| r.view(*id)))
            .collect()
    }
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("Removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Why a call was refused: the user's mistake (shown as it is) or a fault
/// of this laptop (files, disk).
#[derive(Debug)]
pub enum Refusal {
    Refused(AttachError),
    Failed(anyhow::Error),
}
impl From<AttachError> for Refusal {
    fn from(e: AttachError) -> Self {
        Self::Refused(e)
    }
}
impl From<anyhow::Error> for Refusal {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}
impl From<Refusal> for anyhow::Error {
    fn from(r: Refusal) -> Self {
        match r {
            Refusal::Refused(e) => anyhow::Error::new(e),
            Refusal::Failed(e) => e,
        }
    }
}
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(e) => write!(f, "{e}"),
            Self::Failed(e) => write!(f, "{e:#}"),
        }
    }
}
