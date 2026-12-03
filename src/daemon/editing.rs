//! Editing and deleting the user's unread messages (REQ-046), admin page
//! only. A request names every copy of one post with the version the page
//! showed: any stale copy changes nothing (conflict). Copies the bridge
//! holds change on the event loop, one save each; a copy in a live Codex
//! session's queue is first taken out of it through the user's Codex app
//! server, off the loop, and only then paused or refused. A copy that
//! cannot change comes back with its reason.
use super::{Bridge, Control, Event, now};
use crate::{
    domain::{Delivery, Provider},
    edit::{self, Op, Reason},
    protocol::{EditItem, EditedCopy, Reply},
    store::Previous,
};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// A Codex copy that must leave Codex's queue before it changes.
#[derive(Debug, Clone)]
pub(super) struct FromCodex {
    pub message_id: Uuid,
    pub thread: Uuid,
    pub item: Option<String>,
}

/// What the loop answers to an edit.
pub(super) enum Answer {
    Done(Box<Reply>),
    /// Nothing changed yet: these copies must be taken out of Codex first.
    Codex(Vec<FromCodex>),
}

/// The loop's part of an edit: what the Control found out about Codex
/// copies (taken out, or why not).
#[derive(Debug, Default)]
pub(super) struct CodexDone {
    pub taken: BTreeSet<Uuid>,
    pub refused: BTreeMap<Uuid, Reason>,
}

impl Bridge {
    /// One edit on the loop. With `codex` empty, Codex copies to open or
    /// delete are returned first and nothing changes; with it, they change
    /// as the Control found.
    pub(super) async fn edit(
        &mut self,
        op: Op,
        items: Vec<EditItem>,
        text: Option<String>,
        codex: Option<CodexDone>,
    ) -> Result<Answer> {
        let first_pass = codex.is_none();
        let done = codex.unwrap_or_default();
        if !first_pass {
            // First, on every path of the second pass: the sweep guard ends,
            // and every copy already taken out of Codex's queue settles. It
            // is in no queue any more, so leaving it `queued` would lose it.
            for item in &items {
                self.taking_from_codex.remove(&item.message_id);
            }
            // Every taken copy is tried, also after one fails to save, so
            // none is left queued in no queue; the failures come together.
            let failed: Vec<String> = done
                .taken
                .iter()
                .filter_map(|id| {
                    self.settle_taken(*id, op)
                        .err()
                        .map(|e| format!("{id}: {e:#}"))
                })
                .collect();
            anyhow::ensure!(
                failed.is_empty(),
                "Some messages taken out of Codex's queue were not saved: {}",
                failed.join("; ")
            );
        }
        anyhow::ensure!(!items.is_empty(), "Name the messages to change");
        // A copy's new text is checked with its images' lines (REQ-051).
        if op == Op::Save {
            let text = text.as_deref().unwrap_or_default();
            for item in &items {
                let images = self
                    .messages
                    .get(&item.message_id)
                    .map(|m| m.attachments.as_slice())
                    .unwrap_or_default();
                crate::domain::validate_message(&crate::attachments::delivered_text(text, images))?;
            }
        }
        // Every other copy: the user's, and as the page showed it (AC-11, AC-12).
        for item in items.iter().filter(|i| !done.taken.contains(&i.message_id)) {
            let message = self
                .messages
                .get(&item.message_id)
                .with_context(|| format!("No message {}", item.message_id))?;
            anyhow::ensure!(
                message.sender.provider == Provider::User,
                "Only the user's own messages can be changed"
            );
            if edit::version(message) != item.version {
                return Ok(Answer::Done(Box::new(Reply::Conflict {
                    message: "This message changed since the page showed it: reload".into(),
                })));
            }
        }
        if first_pass
            && items
                .iter()
                .any(|item| self.taking_from_codex.contains(&item.message_id))
        {
            return Ok(Answer::Done(Box::new(Reply::Conflict {
                message: "This message is being handed over; retry after it settles".into(),
            })));
        }
        let app_server = self.codex_app_server();
        let mut from_codex = Vec::new();
        for item in &items {
            let message = &self.messages[&item.message_id];
            let codex_copy = message.recipient.provider == Provider::Codex;
            if first_pass
                && codex_copy
                && message.delivery == Delivery::Queued
                && matches!(op, Op::Open | Op::Delete)
                && edit::editable(
                    &message.delivery,
                    &edit::location(&message.delivery, true, app_server),
                )
                .allowed()
            {
                from_codex.push(FromCodex {
                    message_id: message.message_id,
                    thread: message.recipient.id,
                    item: message.codex_item.clone(),
                });
            }
        }
        if !from_codex.is_empty() {
            // While the Control takes them out, the sweep must not read
            // their leaving the queue as delivered.
            self.taking_from_codex
                .extend(from_codex.iter().map(|c| c.message_id));
            return Ok(Answer::Codex(from_codex));
        }
        let mut copies = Vec::new();
        for item in items {
            let id = item.message_id;
            if done.taken.contains(&id) {
                // Settled above.
                copies.push(EditedCopy {
                    message_id: id,
                    view: Some(self.message_view(&self.messages[&id], app_server)),
                    reason: None,
                });
                continue;
            }
            let message = self.messages[&id].clone();
            let codex_copy = message.recipient.provider == Provider::Codex;
            let location = edit::location(&message.delivery, codex_copy, app_server);
            let refused = |reason: Reason| EditedCopy {
                message_id: id,
                view: None,
                reason: Some(reason.to_string()),
            };
            if let Some(reason) = done.refused.get(&id) {
                copies.push(refused(reason.clone()));
                continue;
            }
            if let edit::Change::Refused(reason) = edit::editable(&message.delivery, &location) {
                copies.push(refused(reason));
                continue;
            }
            // A Codex copy changes only once it left Codex's queue.
            if message.delivery == Delivery::Queued && !done.taken.contains(&id) {
                copies.push(refused(Reason::AlreadyRead));
                continue;
            }
            let next = match edit::step(&message.delivery, op) {
                Ok(next) => next,
                Err(reason) => {
                    copies.push(refused(reason));
                    continue;
                }
            };
            let mut updated = message.clone();
            if op == Op::Save {
                updated.previous.push(Previous {
                    text: message.message.clone(),
                    at: now()?,
                });
                updated.message = text.clone().unwrap_or_default();
                updated.edited = true;
            }
            if done.taken.contains(&id) || matches!(op, Op::Save | Op::Cancel) {
                // Its old queue item is gone; a new one is recorded on dispatch.
                updated.codex_item = None;
                updated.codex_store = None;
            }
            updated.delivery = next;
            self.store.save(&updated)?;
            self.messages.insert(id, updated);
            if matches!(op, Op::Save | Op::Cancel) {
                // Delivered as a new hand-over under the same id (D-6).
                self.dispatch(id).await?;
            }
            let view = self.message_view(&self.messages[&id], app_server);
            copies.push(EditedCopy {
                message_id: id,
                view: Some(view),
                reason: None,
            });
        }
        Ok(Answer::Done(Box::new(Reply::Edited { copies })))
    }
}

impl Bridge {
    /// A copy the Control took out of Codex's queue: paused for an open,
    /// removed for a delete, whatever else the request meets.
    fn settle_taken(&mut self, id: Uuid, op: Op) -> Result<()> {
        let Some(message) = self.messages.get(&id).cloned() else {
            return Ok(());
        };
        if message.delivery != Delivery::Queued {
            return Ok(());
        }
        let next = match op {
            Op::Delete => Delivery::Refused {
                reason: "removed by the user".into(),
            },
            Op::Open | Op::Save | Op::Cancel => Delivery::Paused,
        };
        let mut updated = message;
        updated.delivery = next;
        updated.codex_item = None;
        updated.codex_store = None;
        self.store.save(&updated)?;
        self.messages.insert(id, updated);
        Ok(())
    }
}

impl Control {
    /// An edit from the admin page (REQ-046).
    pub(super) async fn edit_messages(
        &self,
        op: Op,
        items: Vec<EditItem>,
        text: Option<String>,
    ) -> Result<Reply> {
        let first = self
            .ask(|reply| Event::Edit {
                op,
                items: items.clone(),
                text: text.clone(),
                codex: None,
                reply,
            })
            .await??;
        let from_codex = match first {
            Answer::Done(reply) => return Ok(*reply),
            Answer::Codex(from_codex) => from_codex,
        };
        let done = self.take_from_codex(from_codex).await;
        // Test hook: a window between the passes, for a change to land in.
        #[cfg(debug_assertions)]
        if let Some(ms) = std::env::var("SESSION_BRIDGE_TEST_EDIT_PAUSE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
        match self
            .ask(|reply| Event::Edit {
                op,
                items,
                text,
                codex: Some(done),
                reply,
            })
            .await??
        {
            Answer::Done(reply) => Ok(*reply),
            Answer::Codex(_) => anyhow::bail!("The edit did not settle; reload and try again"),
        }
    }

    /// Takes each copy out of its Codex queue (AC-7, AC-8): found by its
    /// recorded item, or by its message id in the queue. An item handed to
    /// a running turn is never taken out (it may be in that turn); an item
    /// Codex no longer holds, or that Codex refuses to remove, was read.
    async fn take_from_codex(&self, copies: Vec<FromCodex>) -> CodexDone {
        let mut done = CodexDone::default();
        let socket = crate::codex_wake::control_socket(&self.codex_home);
        // Fail closed: an unreadable record of hand-overs could hide one,
        // and taking a handed-over item out could deliver it twice.
        let steered: Option<BTreeMap<String, serde_json::Value>> = if self.steered_file.exists() {
            crate::store::read_json(&self.steered_file)
                .map_err(|e| eprintln!("Unreadable {}: {e:#}", self.steered_file.display()))
                .ok()
        } else {
            Some(BTreeMap::new())
        };
        for copy in copies {
            let Some(steered) = &steered else {
                done.refused.insert(copy.message_id, Reason::CannotTell);
                continue;
            };
            let queued = match crate::codex_queue::waiting(&self.codex_home, &copy.thread).await {
                Ok(queued) => queued,
                Err(e) => {
                    eprintln!("Cannot read Codex's queue of {}: {e:#}", copy.thread);
                    done.refused
                        .insert(copy.message_id, Reason::QueueUnreadable);
                    continue;
                }
            };
            let item = queued
                .iter()
                .find(|q| {
                    q.message_id == Some(copy.message_id)
                        && copy.item.as_ref().is_none_or(|item| &q.id == item)
                })
                .map(|q| q.id.clone());
            let Some(item) = item else {
                done.refused.insert(copy.message_id, Reason::AlreadyRead);
                continue;
            };
            if steered.contains_key(&item) {
                done.refused.insert(copy.message_id, Reason::HandedToTurn);
                continue;
            }
            match crate::codex_wake::delete(&socket, &copy.thread, std::slice::from_ref(&item))
                .await
            {
                Ok(answers) if answers.first().is_some_and(Result::is_ok) => {
                    done.taken.insert(copy.message_id);
                }
                Ok(answers) => {
                    eprintln!(
                        "Codex kept queued message {} of thread {}: {:?}",
                        copy.message_id, copy.thread, answers
                    );
                    done.refused.insert(copy.message_id, Reason::AlreadyRead);
                }
                Err(e) => {
                    eprintln!(
                        "Cannot take message {} out of Codex: {e:#}",
                        copy.message_id
                    );
                    done.refused
                        .insert(copy.message_id, Reason::CodexWithoutAppServer);
                }
            }
        }
        done
    }
}
