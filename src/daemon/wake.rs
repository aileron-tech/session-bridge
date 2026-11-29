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
}

/// One thread's queued bridge messages: the user's own (id, created at),
/// which may be started, and all of them with their recorded queue item,
/// which are watched for delivery.
type Watched = (Vec<(Uuid, u64)>, Vec<Post>);
/// A watched message, its recorded queue item and that item's store.
pub(super) type Post = (Uuid, Option<String>, Option<u32>);

/// The bridge messages (`posts`, one thread's, with the queue item and
/// store the bridge recorded for each) that Codex took into the session
/// (REQ-032), from one successful read of its queue (`read`):
/// - a post whose recorded item is not in the store it was added to: Codex
///   took it, also when no read ever saw it there (Codex takes input within
///   a second, #64; REQ-032 A-1 C-1). An item with no recorded store (queued
///   before stores were recorded) counts only when the read store is the
///   only one;
/// - a post without a recorded item: only one seen in the queue before
///   (`seen`) and gone now; absence alone proves nothing for it.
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
    for post in posts.iter().filter(|p| p.from_user && p.scheduled) {
        let key = (post.thread, post.text.as_str());
        let candidate = (post.created_at, post.message_id);
        if newest.get(&key).is_none_or(|kept| candidate > *kept) {
            newest.insert(key, candidate);
        }
    }
    posts
        .iter()
        .filter(|p| p.from_user && p.scheduled)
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
/// again, never removed). `Accepted`: the turn took it; only its removal from
/// Codex's queue is retried until it is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Handed {
    Tried,
    Accepted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct HandedOver {
    pub thread: Uuid,
    pub state: Handed,
}
/// Handed-over items by queued id, kept in `steered.json`.
type Steered = BTreeMap<String, HandedOver>;

impl Control {
    pub(super) async fn wake_codex_queues(self) {
        // Bridge messages seen in a Codex queue, to tell when Codex took them.
        let mut seen = BTreeSet::new();
        let mut interval = tokio::time::interval(SWEEP);
        let mut steered: Steered = if self.steered_file.exists() {
            match crate::store::read_json(&self.steered_file) {
                Ok(saved) => saved,
                Err(e) => {
                    eprintln!("Ignoring unreadable {}: {e:#}", self.steered_file.display());
                    Steered::new()
                }
            }
        } else {
            Steered::new()
        };
        // The last failure to read what Codex threads wait for, logged once.
        let mut unreadable = None;
        interval.tick().await;
        loop {
            interval.tick().await;
            self.sweep_codex_waiting(&mut unreadable).await;
            if let Err(e) = self.sweep_codex_queues(&mut steered, &mut seen).await {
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

    fn save_steered(&self, steered: &Steered) {
        if let Err(e) = crate::store::write_json(&self.steered_file, steered) {
            eprintln!("Cannot save {}: {e:#}", self.steered_file.display());
        }
    }

    async fn sweep_codex_queues(
        &self,
        steered: &mut Steered,
        seen: &mut BTreeSet<(Uuid, String)>,
    ) -> anyhow::Result<()> {
        let posts = self.ask(Event::QueuedCodexPosts).await?;
        let stale = superseded(&posts);
        let live: Vec<Uuid> = self
            .live
            .borrow()
            .iter()
            .filter(|s| s.host.is_none() && s.agent == Provider::Codex)
            .filter_map(|s| crate::domain::SessionId::parse(&s.session_id).ok())
            .map(|id| id.id)
            .collect();
        // Every queued bridge message of a live thread is watched (to mark it
        // delivered once Codex takes it); the user's own may also be started.
        let mut watched: BTreeMap<Uuid, Watched> = BTreeMap::new();
        for post in posts.iter().filter(|p| live.contains(&p.thread)) {
            let entry = watched.entry(post.thread).or_default();
            entry
                .1
                .push((post.message_id, post.codex_item.clone(), post.codex_store));
            if post.from_user {
                entry.0.push((post.message_id, post.created_at));
            }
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
                            .map(|(id, item)| (id, Some(item), crate::domain::Delivery::Delivered)),
                    );
                    let queued = read.items;
                    // Items Codex no longer holds need no record.
                    steered
                        .retain(|id, h| h.thread != thread || queued.iter().any(|q| q.id == *id));
                    let mut remove = Vec::new();
                    let mut current = Vec::new();
                    for item in queued {
                        if item.message_id.is_some_and(|id| stale.contains(&id)) {
                            remove.push((item, SUPERSEDED));
                        } else if let Some(handed) = steered.get(&item.id) {
                            if handed.state == Handed::Accepted {
                                remove.push((item, "already handed to the running turn"));
                            }
                        } else {
                            current.push(item);
                        }
                    }
                    if !remove.is_empty() {
                        removals.push((thread, remove));
                    }
                    if let Some((item, at)) = first_of_ours(&current, &messages) {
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
            let ids: Vec<String> = items.iter().map(|(item, _)| item.id.clone()).collect();
            match codex_wake::delete(&socket, &thread, &ids).await {
                Ok(answers) => {
                    for ((item, why), answer) in items.iter().zip(answers) {
                        match answer {
                            Ok(()) => {
                                steered.remove(&item.id);
                                eprintln!(
                                    "Removed queued post {} from Codex thread {thread}: {why}",
                                    item.id
                                );
                                // A dropped copy was never delivered; a copy the
                                // turn already took was.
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
                                            crate::domain::Delivery::Delivered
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
            self.save_steered(steered);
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
                        steered.contains_key(&item.id),
                    ) =>
                {
                    // Recorded before it is sent: an uncertain hand-over is never sent again.
                    steered.insert(
                        item.id.clone(),
                        HandedOver {
                            thread,
                            state: Handed::Tried,
                        },
                    );
                    self.save_steered(steered);
                    match codex_wake::steer(&socket, &thread, &item.id, &item.text).await {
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
                                    steered.insert(
                                        item.id.clone(),
                                        HandedOver {
                                            thread,
                                            state: Handed::Accepted,
                                        },
                                    );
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
                    self.save_steered(steered);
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
