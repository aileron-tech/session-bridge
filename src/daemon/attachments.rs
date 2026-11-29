//! The image calls of the admin page and a paired phone (REQ-051): upload
//! in chunks, thumbnails, the full image in chunks, the space they take and
//! delete-all. Sends with images are in `Control::answer`.
use super::{Control, now};
use crate::{
    attachments::{CHUNK_MAX, Client, UPLOAD_SECONDS, store::NewUpload},
    protocol::{Reply, Request},
};
use anyhow::{Context, Result};
use data_encoding::BASE64;
use std::time::Duration;

impl Control {
    pub(super) async fn attachment_call(
        &self,
        request: Request,
        client: Option<Client>,
    ) -> Result<Reply> {
        let client = client.context("Only the admin page and a paired phone attach images")?;
        let store = self.attachments.clone();
        let now = now()?;
        Ok(match request {
            Request::AttachmentBegin {
                name,
                mime,
                size,
                sha256,
                client_id,
            } => {
                let upload = NewUpload {
                    client_id,
                    name: &name,
                    mime: &mime,
                    size,
                    sha256: &sha256,
                };
                let begun = store.begin(client, upload, now)?;
                Reply::AttachmentBegin {
                    upload_id: begun.upload_id,
                    chunk_max: CHUNK_MAX,
                    total: begun.total,
                    expires_in: UPLOAD_SECONDS,
                }
            }
            Request::AttachmentChunk {
                upload_id,
                index,
                data,
            } => {
                let (received, total) = store.chunk(client, upload_id, index, &data, now)?;
                Reply::AttachmentChunk { received, total }
            }
            Request::AttachmentFinish { upload_id } => {
                // Decoding and re-encoding take CPU: off the async workers.
                let attachment =
                    tokio::task::spawn_blocking(move || store.finish(client, upload_id, now))
                        .await
                        .context("The image check stopped")??;
                Reply::Attachment { attachment }
            }
            Request::AttachmentCancel { upload_id } => {
                store.cancel(client, upload_id)?;
                Reply::AttachmentCancel
            }
            Request::AttachmentThumb { id } => {
                let (bytes, width, height) = store.thumb(id)?;
                Reply::AttachmentThumb {
                    mime: "image/jpeg".into(),
                    data: BASE64.encode(&bytes),
                    width,
                    height,
                }
            }
            Request::AttachmentRead { id, index } => {
                let piece = store.read(id, index)?;
                Reply::AttachmentRead {
                    mime: piece.mime.mime().into(),
                    data: BASE64.encode(&piece.data),
                    index: piece.index,
                    total: piece.total,
                }
            }
            Request::AttachmentsUsage => {
                anyhow::ensure!(
                    client == Client::Admin,
                    "Only the admin page manages stored images"
                );
                let (count, bytes) = store.usage();
                Reply::AttachmentsUsage { count, bytes }
            }
            Request::AttachmentsDeleteAll => {
                anyhow::ensure!(
                    client == Client::Admin,
                    "Only the admin page manages stored images"
                );
                store.delete_all(now)?;
                let (count, bytes) = store.usage();
                Reply::AttachmentsUsage { count, bytes }
            }
            _ => anyhow::bail!("Not an image call"),
        })
    }

    /// Retention (REQ-051 R-1): at start, then every hour.
    pub(super) async fn sweep_attachments(self) {
        loop {
            let store = self.attachments.clone();
            let swept = match now() {
                Ok(now) => tokio::task::spawn_blocking(move || store.sweep(now))
                    .await
                    .map_err(anyhow::Error::from)
                    .and_then(|r| r),
                Err(e) => Err(e),
            };
            if let Err(e) = swept {
                eprintln!("Image retention sweep failed: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    }
}
