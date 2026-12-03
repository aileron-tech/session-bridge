//! Every 30 s, starts the user's posts that wait in the queue of a live
//! Codex thread on this laptop (REQ-015), so a kickoff is not left behind an
//! interrupted turn. When a turn keeps running, a post that has waited two
//! minutes is handed to that turn as the user's own mid-turn input and taken
//! out of Codex's queue, once. Only the user's own posts, each by its queued
//! id: an agent's message never overrides the user's interrupt, and other
//! queued input is never started. Older copies of a scheduled post still
//! queued behind a newer copy of the same post are removed from Codex's
//! queue first, so waiting kickoffs never flood a session. Off the event
//! loop; never for a paired laptop's session; Codex refuses unloaded threads
//! and review turns. The same sweep reads what each live Codex thread waits
//! for from its user (REQ-042).
use super::{Control, Event, now};
use crate::{
    codex_queue::QueuedItem,
    codex_wake::{self, Answer, Steer},
    domain::Provider,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

const SWEEP: Duration = Duration::from_secs(30);
/// Why the bridge removed an older queued copy of a scheduled post.
const SUPERSEDED: &str = "superseded by the newer post of the same schedule";

fn unconfirmed() -> crate::domain::Delivery {
    crate::domain::Delivery::Uncertain {
        reason: "Codex did not provide a receipt; inspect the session before retrying".into(),
    }
}

/// A bridge message that Codex queued and has not run yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct QueuedPost {
    pub thread: Uuid,
    pub message_id: Uuid,
    pub created_at: u64,
    /// Sent by the user (admin page, channel post, schedule), not an agent.
    pub from_user: bool,
    pub scheduled: bool,
    pub text: String,
    /// The item Codex printed when it queued this message (REQ-046), if
    /// the bridge recorded one, and the queue store it went into.
    pub codex_item: Option<String>,
    pub codex_store: Option<u32>,
    pub queued: bool,
    pub attempt: Option<crate::store::CodexAttempt>,
    pub attempt_unreadable: bool,
}

/// One thread's queued bridge messages: the user's own (id, created at),
/// which may be started, and all of them with their recorded queue item,
/// which are watched for delivery.
type Watched = (Vec<(Uuid, u64)>, Vec<Post>);
/// A watched message, its recorded queue item and that item's store.
pub(super) type Post = (Uuid, Option<String>, Option<u32>);

fn can_start(from_user: bool, attempt_unreadable: bool) -> bool {
    from_user && !attempt_unreadable
}

fn attempt_targets(
    attempt: &crate::store::CodexAttempt,
    thread: Uuid,
    socket: &std::path::Path,
) -> bool {
    attempt.thread == thread && attempt.socket.as_path() == socket
}

/// Identifies watched items absent from a successful queue read. Absence
/// does not prove delivery: the caller records it as uncertain until native
/// history confirms the exact input. A recorded store limits where an item
/// can be considered absent; an item with no recorded id must be seen first.
///
/// Each answer names the queued item that left, so an outcome applies only
/// while that item is still the message's own (REQ-046: an edited message
/// is queued again as a new item). Updates `seen`.
pub(super) fn taken(
    posts: &[Post],
    seen: &mut BTreeSet<(Uuid, String)>,
    read: &crate::codex_queue::QueueRead,
) -> Vec<(Uuid, String)> {
    let queued = &read.items;
    let same_store = |store: &Option<u32>| match store {
        Some(store) => *store == read.store,
        None => read.only_store,
    };
    let present = |id: &Uuid, item: &str| {
        queued
            .iter()
            .any(|q| q.message_id == Some(*id) && q.id == item)
    };
    let watched = |id: &Uuid| posts.iter().any(|(p, _, _)| p == id);
    let mut gone: Vec<(Uuid, String)> = seen
        .iter()
        .filter(|(id, item)| watched(id) && !present(id, item))
        .cloned()
        .collect();
    for (id, item, store) in posts {
        if let Some(item) = item
            && same_store(store)
            && !queued.iter().any(|q| q.id == *item)
            && !gone.iter().any(|(g, i)| g == id && i == item)
        {
            gone.push((*id, item.clone()));
        }
    }
    for pair in &gone {
        seen.remove(pair);
    }
    seen.extend(queued.iter().filter_map(|q| {
        let id = q.message_id?;
        watched(&id).then(|| (id, q.id.clone()))
    }));
    gone
}

/// Scheduled posts of the user superseded by a newer post of the same
/// schedule (same thread, same text) still queued: only the newest stays.
/// Posts the user typed, and agents' posts, are never collapsed.
fn superseded(posts: &[QueuedPost]) -> BTreeSet<Uuid> {
    let mut newest: BTreeMap<(Uuid, &str), (u64, Uuid)> = BTreeMap::new();
    for post in posts
        .iter()
        .filter(|p| p.queued && p.from_user && p.scheduled && !p.attempt_unreadable)
    {
        let key = (post.thread, post.text.as_str());
        let candidate = (post.created_at, post.message_id);
        if newest.get(&key).is_none_or(|kept| candidate > *kept) {
            newest.insert(key, candidate);
        }
    }
    posts
        .iter()
        .filter(|p| p.queued && p.from_user && p.scheduled && !p.attempt_unreadable)
        .filter(|p| {
            newest.get(&(p.thread, p.text.as_str())).map(|(_, id)| *id) != Some(p.message_id)
        })
        .map(|p| p.message_id)
        .collect()
}
/// All queue reads of one sweep together, and how many run at once.
const READS: Duration = Duration::from_secs(5);
const READERS: usize = 4;

/// A queue item handed to a running turn. `Tried`: the hand-over was sent
/// and its outcome is unknown, so nothing more happens to it (never sent
/// again, never removed). `Accepted`: Codex acknowledged the handover or a
/// matching receipt was found; only queue removal is retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Handed {
    Tried,
    Accepted,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct HandedOver {
    pub thread: Uuid,
    pub state: Handed,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<Uuid>,
}
/// Handed-over items by queued id, kept in `steered.json`.
type Steered = BTreeMap<String, HandedOver>;

fn load_steered(path: &std::path::Path) -> anyhow::Result<Steered> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => crate::store::read_json(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Steered::new()),
        Err(e) => Err(e.into()),
    }
}

fn record_handover(
    path: &std::path::Path,
    steered: &mut Steered,
    item: &str,
    thread: Uuid,
    text: &str,
    client: Option<Uuid>,
) -> anyhow::Result<()> {
    steered.insert(
        item.to_owned(),
        HandedOver {
            thread,
            state: Handed::Tried,
            text: Some(text.to_owned()),
            client,
        },
    );
    crate::store::write_json(path, steered)
}

fn cleanup_matches(handed: &HandedOver, queued_text: &str) -> bool {
    handed.text.as_deref() == Some(queued_text)
}

fn mark_received(
    steered: &mut Steered,
    item: &str,
    thread: Uuid,
    client: Uuid,
    text: &str,
) -> bool {
    match steered.get_mut(item) {
        Some(handed)
            if handed.thread == thread
                && handed.state == Handed::Tried
                && handed.client == Some(client)
                && handed.text.as_deref() == Some(text) =>
        {
            handed.state = Handed::Accepted;
            true
        }
        _ => false,
    }
}

impl Control {
    pub(super) async fn wake_codex_queues(self) {
        // Bridge messages seen in a Codex queue, to detect later absence.
        let mut seen = BTreeSet::new();
        let mut interval = tokio::time::interval(SWEEP);
        let (mut steered, steering_enabled): (Steered, bool) =
            match load_steered(&self.steered_file) {
                Ok(saved) => (saved, true),
                Err(e) => {
                    eprintln!(
                        "Disabling Codex handovers: cannot inspect {}: {e}",
                        self.steered_file.display()
                    );
                    (Steered::new(), false)
                }
            };
        // The last failure to read what Codex threads wait for, logged once.
        let mut unreadable = None;
        interval.tick().await;
        loop {
            interval.tick().await;
            self.sweep_codex_waiting(&mut unreadable).await;
            if let Err(e) = self
                .sweep_codex_queues(&mut steered, &mut seen, steering_enabled)
                .await
            {
                eprintln!("Codex queue check failed: {e:#}");
            }
        }
    }

    /// What the live local Codex threads wait for (REQ-042), read from the
    /// user's app server and handed to the event loop. Read only: no thread
    /// is loaded, resumed or started. When the bridge cannot tell (no app
    /// server, an error, a timeout), the labels are cleared, so a stale
    /// "waiting" never sticks.
    /// A failure is logged when its text changes, not every sweep.
    async fn sweep_codex_waiting(&self, unreadable: &mut Option<String>) {
        let threads: Vec<Uuid> = self
            .live
            .borrow()
            .iter()
            .filter(|s| s.host.is_none() && s.agent == Provider::Codex)
            .filter_map(|s| crate::domain::SessionId::parse(&s.session_id).ok())
            .map(|id| id.id)
            .collect();
        let socket = codex_wake::control_socket(&self.codex_home);
        let waiting = if threads.is_empty() || !socket.exists() {
            BTreeMap::new()
        } else {
            match codex_wake::statuses(&socket, &threads).await {
                Ok(found) => {
                    *unreadable = None;
                    found
                        .into_iter()
                        .filter_map(|(thread, label)| Some((thread, label?.to_owned())))
                        .collect()
                }
                Err(e) => {
                    let why = format!("{e:#}");
                    if unreadable.as_deref() != Some(why.as_str()) {
                        eprintln!("Cannot tell which Codex threads wait for the user: {why}");
                        *unreadable = Some(why);
                    }
                    BTreeMap::new()
                }
            }
        };
        if self
            .events
            .send(Event::CodexWaiting(waiting))
            .await
            .is_err()
        {
            eprintln!("Codex waiting check stopped before its answer");
        }
    }

    fn save_steered(&self, steered: &Steered) -> anyhow::Result<()> {
        crate::store::write_json(&self.steered_file, steered)
    }

    async fn sweep_codex_queues(
        &self,
        steered: &mut Steered,
        seen: &mut BTreeSet<(Uuid, String)>,
        steering_enabled: bool,
    ) -> anyhow::Result<()> {
        let posts = self.ask(Event::QueuedCodexPosts).await?;
        let socket = codex_wake::control_socket(&self.codex_home);
        for post in &posts {
            let Some(attempt) = &post.attempt else {
                continue;
            };
            if !attempt.tracked || !attempt_targets(attempt, post.thread, &socket) {
                continue;
            }
            let found = match &attempt.receipt {
                Some(receipt) => Some((receipt.turn.clone(), receipt.item.clone())),
                None => match codex_wake::receipt(
                    &socket,
                    &attempt.thread,
                    &attempt.client_id,
                    &attempt.text,
                )
                .await
                {
                    Ok(found) => found,
                    Err(e) => {
                        eprintln!(
                            "Cannot reconcile Codex receipt for {}: {e:#}",
                            post.message_id
                        );
                        None
                    }
                },
            };
            if let Some((turn, native_item)) = found {
                let confirmed = self
                    .ask(|reply| Event::CodexReceipt {
                        message: post.message_id,
                        client: attempt.client_id,
                        thread: attempt.thread,
                        queued_item: post.codex_item.clone(),
                        receipt: crate::store::CodexReceipt {
                            turn,
                            item: native_item,
                        },
                        reply,
                    })
                    .await?;
                if confirmed
                    && let Some(item) = &post.codex_item
                    && mark_received(steered, item, post.thread, attempt.client_id, &attempt.text)
                    && let Err(e) = self.save_steered(steered)
                {
                    eprintln!("Cannot record confirmed Codex handover: {e:#}");
                    if let Some(handed) = steered.get_mut(item) {
                        handed.state = Handed::Tried;
                    }
                }
            }
        }
        let stale = superseded(&posts);
        let live: Vec<Uuid> = self
            .live
            .borrow()
            .iter()
            .filter(|s| s.host.is_none() && s.agent == Provider::Codex)
            .filter_map(|s| crate::domain::SessionId::parse(&s.session_id).ok())
            .map(|id| id.id)
            .collect();
        // Every queued message of a live thread is watched for absence;
        // the user's own may also be started.
        let mut watched: BTreeMap<Uuid, Watched> = BTreeMap::new();
        for post in posts
            .iter()
            .filter(|p| p.queued && live.contains(&p.thread))
        {
            let entry = watched.entry(post.thread).or_default();
            entry
                .1
                .push((post.message_id, post.codex_item.clone(), post.codex_store));
            if can_start(post.from_user, post.attempt_unreadable) {
                entry.0.push((post.message_id, post.created_at));
            }
        }
        // Continue cleanup even when a native receipt already marked the message delivered.
        for handed in steered
            .values()
            .filter(|h| h.state == Handed::Accepted && live.contains(&h.thread))
        {
            watched.entry(handed.thread).or_default();
        }
        let readers = Arc::new(tokio::sync::Semaphore::new(READERS));
        let mut reads = tokio::task::JoinSet::new();
        for (thread, (messages, all)) in watched {
            let (home, readers) = (self.codex_home.clone(), readers.clone());
            reads.spawn(async move {
                let _turn = readers.acquire_owned().await;
                let queued = crate::codex_queue::queue_read(&home, &thread).await;
                (thread, (messages, all), queued)
            });
        }
        let deadline = tokio::time::Instant::now() + READS;
        let (mut found, mut removals, mut outcomes) = (Vec::new(), Vec::new(), Vec::new());
        let before = steered.clone();
        loop {
            match tokio::time::timeout_at(deadline, reads.join_next()).await {
                // Without a queue database nothing can be told about this thread.
                Ok(Some(Ok((_, _, Ok(None))))) => {}
                Ok(Some(Ok((thread, (messages, all), Ok(Some(read)))))) => {
                    outcomes.extend(
                        taken(&all, seen, &read)
                            .into_iter()
                            .map(|(id, item)| (id, Some(item), unconfirmed())),
                    );
                    let queued = read.items;
                    let mut remove = Vec::new();
                    let mut current = Vec::new();
                    for item in queued {
                        if let Some(handed) = steered.get(&item.id) {
                            if handed.state == Handed::Accepted {
                                if handed.thread == thread && cleanup_matches(handed, &item.text) {
                                    remove.push((item, "already handed to the running turn"));
                                } else {
                                    eprintln!(
                                        "Cannot safely remove queued post {} from Codex thread {thread}: its input is unknown or changed",
                                        item.id
                                    );
                                }
                            }
                        } else if item.message_id.is_some_and(|id| stale.contains(&id)) {
                            remove.push((item, SUPERSEDED));
                        } else {
                            current.push(item);
                        }
                    }
                    if !remove.is_empty() {
                        removals.push((thread, remove));
                    }
                    if steering_enabled && let Some((item, at)) = first_of_ours(&current, &messages)
                    {
                        found.push((thread, item.clone(), at));
                    }
                }
                Ok(Some(Ok((thread, _, Err(e))))) => {
                    eprintln!("Could not read Codex's queue for {thread}: {e:#}");
                }
                Ok(Some(Err(e))) => eprintln!("Codex queue read failed: {e}"),
                Ok(None) => break,
                Err(_) => {
                    eprintln!("Some Codex queue reads took longer than {READS:?}");
                    break;
                }
            }
        }

        let socket = codex_wake::control_socket(&self.codex_home);
        for (thread, items) in removals {
            let mut reserved = Vec::new();
            let mut authorized = Vec::new();
            for (item, why) in items {
                let Some(message) = item.message_id else {
                    continue;
                };
                let client = if why == SUPERSEDED {
                    posts
                        .iter()
                        .find(|post| post.message_id == message)
                        .and_then(|post| post.attempt.as_ref())
                        .map(|attempt| attempt.client_id)
                } else {
                    steered.get(&item.id).and_then(|handed| handed.client)
                };
                let allowed = match self
                    .ask(|reply| Event::CodexCleanup {
                        message,
                        thread,
                        item: item.id.clone(),
                        client,
                        reply,
                    })
                    .await
                {
                    Ok(allowed) => allowed,
                    Err(error) => {
                        for message_id in reserved {
                            if self
                                .events
                                .send(Event::Removing {
                                    message_id,
                                    on: false,
                                })
                                .await
                                .is_err()
                            {
                                eprintln!("Codex cleanup stopped before releasing its reservation");
                            }
                        }
                        return Err(error);
                    }
                };
                if allowed {
                    reserved.push(message);
                    authorized.push((item, why));
                }
            }
            let items = authorized;
            if items.is_empty() {
                continue;
            }
            let ids: Vec<String> = items.iter().map(|(item, _)| item.id.clone()).collect();
            let answers = codex_wake::delete(&socket, &thread, &ids).await;
            for message_id in reserved {
                if self
                    .events
                    .send(Event::Removing {
                        message_id,
                        on: false,
                    })
                    .await
                    .is_err()
                {
                    eprintln!("Codex cleanup stopped before releasing its reservation");
                }
            }
            match answers {
                Ok(answers) => {
                    for ((item, why), answer) in items.iter().zip(answers) {
                        match answer {
                            Ok(()) => {
                                if *why != SUPERSEDED {
                                    steered.remove(&item.id);
                                }
                                eprintln!(
                                    "Removed queued post {} from Codex thread {thread}: {why}",
                                    item.id
                                );
                                // Deletion proves a superseded copy was refused;
                                // an acknowledged handover still needs a receipt.
                                if let Some(id) = item.message_id {
                                    seen.remove(&(id, item.id.clone()));
                                    outcomes.push((
                                        id,
                                        Some(item.id.clone()),
                                        if *why == SUPERSEDED {
                                            crate::domain::Delivery::Refused {
                                                reason: SUPERSEDED.into(),
                                            }
                                        } else {
                                            unconfirmed()
                                        },
                                    ));
                                }
                            }
                            Err(e) => eprintln!(
                                "Codex thread {thread} keeps queued post {}: {e}",
                                item.id
                            ),
                        }
                    }
                }
                Err(e) => eprintln!("Cannot remove queued posts from Codex thread {thread}: {e:#}"),
            }
        }
        if !outcomes.is_empty()
            && self
                .events
                .send(Event::CodexOutcomes(outcomes))
                .await
                .is_err()
        {
            eprintln!("Codex queue check stopped before recording outcomes");
        }
        if *steered != before {
            self.save_steered(steered)?;
        }
        let at_now = now()?;
        for (thread, item, at) in found {
            match codex_wake::start(&socket, &thread, Some(&item.id)).await {
                Ok(Answer::Ok) => {
                    eprintln!("Started the user's queued post in Codex thread {thread}")
                }
                Ok(Answer::Refused(why))
                    if codex_wake::steer_due(
                        &why,
                        at_now.saturating_sub(at),
                        !steering_enabled || steered.contains_key(&item.id),
                    ) =>
                {
                    let attempt = item
                        .message_id
                        .and_then(|id| posts.iter().find(|p| p.message_id == id))
                        .and_then(|p| p.attempt.as_ref());
                    if attempt.is_some_and(|a| {
                        !attempt_targets(a, thread, &socket) || a.text != item.text
                    }) {
                        eprintln!(
                            "Codex queued input does not match the recorded attempt; not handing it over"
                        );
                        continue;
                    }
                    let client = attempt.filter(|a| a.tracked).map(|a| &a.client_id);
                    // Persist the handover and its exact attempt before sending.
                    if let Err(e) = record_handover(
                        &self.steered_file,
                        steered,
                        &item.id,
                        thread,
                        &item.text,
                        attempt.map(|attempt| attempt.client_id),
                    ) {
                        eprintln!("Cannot record Codex handover; not sending it: {e:#}");
                        continue;
                    }
                    match codex_wake::steer_with_client(
                        &socket, &thread, &item.id, &item.text, client,
                    )
                    .await
                    {
                        Ok(Steer::Steered { deleted }) => {
                            eprintln!(
                                "Handed the user's post to the running turn of Codex thread {thread}"
                            );
                            match deleted {
                                Ok(()) => {
                                    steered.remove(&item.id);
                                }
                                Err(why) => {
                                    eprintln!(
                                        "Codex thread {thread} keeps the handed-over post queued; removing it again later: {why}"
                                    );
                                    // The acknowledgement authorizes cleanup, not delivery.
                                    if let Some(handed) = steered.get_mut(&item.id) {
                                        handed.state = Handed::Accepted;
                                    }
                                }
                            }
                        }
                        Ok(Steer::NoActiveTurn) => {
                            // Nothing was handed over: the post may be tried again.
                            steered.remove(&item.id);
                            eprintln!(
                                "Codex thread {thread} has no running turn to hand the post to"
                            );
                        }
                        Ok(Steer::Refused(why)) => {
                            steered.remove(&item.id);
                            eprintln!(
                                "Codex thread {thread} refused the post in its running turn: {why}"
                            );
                        }
                        Err(e) => eprintln!(
                            "Handing the post to Codex thread {thread} ended uncertain; it is not sent again: {e:#}"
                        ),
                    }
                    if let Err(e) = self.save_steered(steered) {
                        eprintln!("Cannot record Codex handover result: {e:#}");
                    }
                }
                Ok(Answer::Refused(why)) => {
                    eprintln!("Codex thread {thread} keeps its queue: {why}")
                }
                Err(e) => eprintln!("Cannot ask Codex to start thread {thread}: {e:#}"),
            }
        }
        Ok(())
    }
}

/// The oldest of the user's posts still in a thread's queue and when the
/// bridge took it, if any; never another item.
fn first_of_ours<'a>(
    queued: &'a [QueuedItem],
    ours: &[(Uuid, u64)],
) -> Option<(&'a QueuedItem, u64)> {
    queued.iter().find_map(|item| {
        let id = item.message_id?;
        ours.iter()
            .find(|(m, _)| *m == id)
            .map(|(_, at)| (item, *at))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-015: Of the user's scheduled posts with the same text in one
    thread, only the newest stays queued; posts the user typed, agents'
    posts and other threads are never collapsed. */
    /// Posts with no recorded queue item: the seen-then-gone rule.
    fn plain(ids: &[Uuid]) -> Vec<Post> {
        ids.iter().map(|id| (*id, None, None)).collect()
    }
    /// A successful read of store 1, the only one.
    fn read(items: &[crate::codex_queue::QueuedItem]) -> crate::codex_queue::QueueRead {
        crate::codex_queue::QueueRead {
            store: 1,
            only_store: true,
            items: items.to_vec(),
        }
    }

    /* REQ-004, REQ-032: A missing queue item alone is not a native input receipt. */
    #[test]
    fn a_missing_queue_item_is_not_proof_of_delivery() {
        let id = Uuid::new_v4();
        let posts = [(id, Some("q1".to_owned()), Some(1))];
        let mut seen = BTreeSet::new();
        let gone = taken(&posts, &mut seen, &read(&[]));
        assert_eq!(gone.len(), 1);
        assert!(matches!(
            unconfirmed(),
            crate::domain::Delivery::Uncertain { .. }
        ));
    }

    /* REQ-004, REQ-032: An unreadable handover journal never means no attempts. */
    #[test]
    fn unreadable_handover_journal_stops_automatic_handover() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("steered.json");
        std::fs::write(&path, b"broken").unwrap();
        assert!(load_steered(&path).is_err());
    }

    /* REQ-004, REQ-032: No handover may be sent without durable intent. */
    #[test]
    fn failed_handover_intent_is_not_authorized() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("steered.json");
        let mut steered = Steered::new();
        assert!(record_handover(&path, &mut steered, "q1", Uuid::new_v4(), "input", None).is_err());
    }

    /* REQ-004, REQ-032: A native receipt turns an uncertain steer into cleanup. */
    #[test]
    fn receipt_enables_cleanup_only_for_the_recorded_thread() {
        let thread = Uuid::new_v4();
        let client = Uuid::new_v4();
        let mut steered = Steered::from([(
            "q1".into(),
            HandedOver {
                thread,
                state: Handed::Tried,
                text: Some("input".into()),
                client: Some(client),
            },
        )]);
        assert!(!mark_received(
            &mut steered,
            "q1",
            Uuid::new_v4(),
            client,
            "input"
        ));
        assert_eq!(steered["q1"].state, Handed::Tried);
        // A -> B -> A can reuse text and queue ID, but never the attempt ID.
        assert!(!mark_received(
            &mut steered,
            "q1",
            thread,
            Uuid::new_v4(),
            "input"
        ));
        assert!(!mark_received(&mut steered, "q1", thread, client, "edited"));
        assert_eq!(steered["q1"].state, Handed::Tried);
        assert!(mark_received(&mut steered, "q1", thread, client, "input"));
        assert_eq!(steered["q1"].state, Handed::Accepted);
    }

    /* REQ-004, REQ-032: Unknown attempt state does not authorize an automatic start. */
    #[test]
    fn unreadable_attempt_prevents_automatic_start() {
        assert!(!can_start(true, true));
        assert!(can_start(true, false));
        assert!(!can_start(false, false));
    }

    /* REQ-004, REQ-032: A native receipt is bound to the recorded endpoint and thread. */
    #[test]
    fn attempt_matches_only_its_native_target() {
        let thread = Uuid::new_v4();
        let socket = std::path::PathBuf::from("/tmp/native.sock");
        let attempt = crate::store::CodexAttempt {
            thread,
            socket: socket.clone(),
            client_id: Uuid::new_v4(),
            tracked: true,
            text: "input".into(),
            receipt: None,
        };
        assert!(attempt_targets(&attempt, thread, &socket));
        assert!(!attempt_targets(&attempt, Uuid::new_v4(), &socket));
        assert!(!attempt_targets(
            &attempt,
            thread,
            std::path::Path::new("/tmp/other.sock")
        ));
    }

    /* REQ-004, REQ-032: Cleanup may remove only the recorded input revision. */
    #[test]
    fn cleanup_requires_the_recorded_input() {
        let handed = HandedOver {
            thread: Uuid::new_v4(),
            state: Handed::Accepted,
            text: Some("old input".into()),
            client: Some(Uuid::new_v4()),
        };
        assert!(cleanup_matches(&handed, "old input"));
        assert!(!cleanup_matches(&handed, "changed input"));
        assert!(!cleanup_matches(
            &HandedOver {
                text: None,
                ..handed
            },
            "old input"
        ));
    }

    /* REQ-032: A-1 AC-1: Codex takes queued input within a second, so a sweep
    may never see a message's item: a post whose recorded item is absent
    from a successful read is taken at once; one whose item is still queued
    is not; a post without a recorded item still needs to be seen first. */
    #[test]
    fn a_recorded_item_absent_from_the_queue_was_taken() {
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let item = |id: &str, message: Uuid| crate::codex_queue::QueuedItem {
            id: id.into(),
            created_at_ms: 0,
            text: String::new(),
            message_id: Some(message),
        };
        let posts = [
            (a, Some("q1".to_owned()), Some(1)),
            (b, Some("q2".to_owned()), Some(1)),
            (c, None, None),
        ];
        let mut seen = BTreeSet::new();
        // The first read ever: q1 is already gone, q2 is queued, c unknown.
        let queued = [item("q2", b)];
        assert_eq!(
            taken(&posts, &mut seen, &read(&queued)),
            [(a, "q1".to_owned())]
        );
        // Taken once: a later read does not report it again from `seen`.
        assert_eq!(taken(&posts[1..], &mut seen, &read(&queued)), []);
        // c without a recorded item: absence alone proves nothing.
        assert_eq!(taken(&[(c, None, None)], &mut seen, &read(&[])), []);
        // q2 leaves: taken, reported once, by its own item.
        assert_eq!(
            taken(&posts[1..2], &mut seen, &read(&[])),
            [(b, "q2".to_owned())]
        );
    }

    /* REQ-032: A-1 AC-2, C-1: an item's absence counts only in the store it
    was added to: a read of another store infers nothing; an item queued
    before stores were recorded counts only when the read store is the
    only one. */
    #[test]
    fn absence_counts_only_in_the_items_store() {
        let a = Uuid::new_v4();
        let other = crate::codex_queue::QueueRead {
            store: 2,
            only_store: false,
            items: Vec::new(),
        };
        let mut seen = BTreeSet::new();
        assert_eq!(
            taken(&[(a, Some("q1".to_owned()), Some(1))], &mut seen, &other),
            []
        );
        assert_eq!(
            taken(&[(a, Some("q1".to_owned()), None)], &mut seen, &other),
            []
        );
        assert_eq!(
            taken(&[(a, Some("q1".to_owned()), None)], &mut seen, &read(&[])),
            [(a, "q1".to_owned())]
        );
        assert_eq!(
            taken(&[(a, Some("q1".to_owned()), Some(2))], &mut seen, &other),
            [(a, "q1".to_owned())]
        );
    }

    /* REQ-032, REQ-046: A-1 AC-2: an edited message re-queued as a new item is
    not taken while its new item is queued; its old item leaving is reported
    by the old id, which no longer applies to the message. */
    #[test]
    fn an_edited_message_with_its_new_item_queued_is_not_taken() {
        let a = Uuid::new_v4();
        let item = |id: &str| crate::codex_queue::QueuedItem {
            id: id.into(),
            created_at_ms: 0,
            text: String::new(),
            message_id: Some(a),
        };
        let mut seen = BTreeSet::from([(a, "q1".to_owned())]);
        let taken_now = taken(
            &[(a, Some("q9".to_owned()), Some(1))],
            &mut seen,
            &read(&[item("q9")]),
        );
        assert_eq!(taken_now, [(a, "q1".to_owned())]);
        assert!(!super::super::codex_outcome_applies(
            Some("q9"),
            Some("q1"),
            true
        ));
        assert_eq!(
            taken(
                &[(a, Some("q9".to_owned()), Some(1))],
                &mut seen,
                &read(&[])
            ),
            [(a, "q9".to_owned())]
        );
    }

    /* REQ-032: A queued bridge message Codex no longer holds was taken into
    the session; one still in the queue, or Codex's own items, are not. */
    #[test]
    fn finds_messages_codex_took() {
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let item = |id: &str, message: Option<Uuid>| crate::codex_queue::QueuedItem {
            id: id.into(),
            created_at_ms: 0,
            text: String::new(),
            message_id: message,
        };
        let mut seen = BTreeSet::new();
        // First look: a and b are queued, c never was: nothing is taken.
        let first = [item("q1", Some(a)), item("q2", Some(b)), item("q3", None)];
        assert!(taken(&plain(&[a, b, c]), &mut seen, &read(&first)).is_empty());
        // Later a is gone: taken. c, never seen, is not.
        let later = [item("q2", Some(b))];
        assert_eq!(
            taken(&plain(&[a, b, c]), &mut seen, &read(&later)),
            [(a, "q1".to_owned())]
        );
        assert!(taken(&plain(&[b, c]), &mut seen, &read(&later)).is_empty());
        assert_eq!(
            taken(&plain(&[b]), &mut seen, &read(&[])),
            [(b, "q2".to_owned())]
        );
    }

    /* REQ-046: an edited message is queued again as a new item: the old
    item leaving the queue is reported by its own id, and that outcome no
    longer applies to the message, which now holds the new item. */
    #[test]
    fn an_edited_message_is_not_marked_by_its_old_item() {
        let a = Uuid::new_v4();
        let item = |id: &str| crate::codex_queue::QueuedItem {
            id: id.into(),
            created_at_ms: 0,
            text: String::new(),
            message_id: Some(a),
        };
        let mut seen = BTreeSet::new();
        assert!(taken(&plain(&[a]), &mut seen, &read(&[item("q1")])).is_empty());
        // The edit took q1 out; the saved text is queued as q9.
        assert_eq!(
            taken(&plain(&[a]), &mut seen, &read(&[item("q9")])),
            [(a, "q1".to_owned())]
        );
        assert!(!super::super::codex_outcome_applies(
            Some("q9"),
            Some("q1"),
            true
        ));
        assert!(super::super::codex_outcome_applies(
            Some("q9"),
            Some("q9"),
            true
        ));
        assert!(
            super::super::codex_outcome_applies(None, Some("q1"), false),
            "messages from before items were kept"
        );
        assert!(
            !super::super::codex_outcome_applies(None, Some("q1"), true),
            "an edited copy re-queued without an id is not marked by an old item"
        );
        // q9 is now the seen item: when Codex takes it, it is reported.
        assert_eq!(
            taken(&plain(&[a]), &mut seen, &read(&[])),
            [(a, "q9".to_owned())]
        );
    }

    #[test]
    fn collapses_older_copies_of_a_scheduled_post() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let post = |thread, at, from_user, scheduled, text: &str| QueuedPost {
            thread,
            message_id: Uuid::new_v4(),
            created_at: at,
            from_user,
            scheduled,
            text: text.into(),
            codex_item: None,
            codex_store: None,
            queued: true,
            attempt: None,
            attempt_unreadable: false,
        };
        let posts = vec![
            post(a, 10, true, true, "Kick off"),
            post(a, 30, true, true, "Kick off"),
            post(a, 20, true, true, "Kick off"),
            post(a, 15, true, true, "Daily status"),
            post(a, 5, true, false, "Kick off"),
            post(a, 6, true, false, "Kick off"),
            post(a, 1, false, true, "Kick off"),
            post(a, 2, false, true, "Kick off"),
            post(b, 9, true, true, "Kick off"),
        ];
        let gone = superseded(&posts);
        let expected: BTreeSet<Uuid> = [posts[0].message_id, posts[2].message_id].into();
        assert_eq!(gone, expected);
        assert!(superseded(&[]).is_empty());
    }

    /* REQ-015: The sweep picks the oldest of the user's own posts in a
    thread's queue, with its queued id and when the bridge took it, also
    behind other queued input; never another item, and nothing when none of
    ours waits. */
    #[test]
    fn starts_only_the_users_own_post() {
        let (ours, other) = (Uuid::new_v4(), Uuid::new_v4());
        let item = |id: &str, message: Option<Uuid>| QueuedItem {
            id: id.into(),
            created_at_ms: 1,
            text: String::new(),
            message_id: message,
        };
        let queue = [
            item("typed", None),
            item("peer", Some(other)),
            item("kick", Some(ours)),
        ];
        let (found, at) = first_of_ours(&queue, &[(ours, 77)]).unwrap();
        assert_eq!((found.id.as_str(), at), ("kick", 77));
        assert!(first_of_ours(&queue[..2], &[(ours, 77)]).is_none());
        assert!(first_of_ours(&[], &[(ours, 77)]).is_none());
    }
}
