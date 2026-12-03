//! Starts a queued message in a live Codex thread (REQ-015): Codex runs a
//! queued message when its thread goes idle, but not after the user
//! interrupted the last turn. The bridge then asks the user's Codex app
//! server (its control socket, as the TUI uses it) for `thread/queue/start`.
//! Codex itself refuses an unloaded thread (no headless run) and a thread
//! with an active turn; approvals stay in Codex. When a turn has kept running
//! for [`STEER_AFTER`], the user's post is handed to that turn as the user's
//! own mid-turn input (`turn/steer`, as the TUI sends typed text) and removed
//! from Codex's queue. Building and reading the messages is pure; the socket
//! is infra.
use anyhow::Result;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

mod thread;
pub use thread::{
    Interrupt, StartedThread, ThreadFailure, create_thread, interrupt, set_permissions,
    started_thread, thread_name_set, thread_permissions, thread_start, turn_interrupt,
};

/// The queued submission id `codex queue` prints:
/// "Queued message <id> for thread <thread>."
pub fn queued_submission(stdout: &str) -> Option<String> {
    stdout.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("Queued message ")?;
        let (id, _) = rest.split_once(" for thread ")?;
        (!id.is_empty() && !id.contains(char::is_whitespace)).then(|| id.to_owned())
    })
}

/// The control socket of the user's Codex app server.
pub fn control_socket(codex_home: &Path) -> PathBuf {
    codex_home
        .join("app-server-control")
        .join("app-server-control.sock")
}

pub fn initialize(version: &str) -> Value {
    json!({"id": 1, "method": "initialize", "params": {
        "clientInfo": {"name": "session-bridge", "title": null, "version": version},
        "capabilities": {"experimentalApi": true}
    }})
}
pub fn initialized() -> Value {
    json!({"method": "initialized"})
}

#[cfg(any(unix, test))]
pub(crate) fn queue_add(thread: &Uuid, attempt: &Uuid, text: &str) -> Value {
    json!({"id": 2, "method": "thread/queue/add", "params": {
        "threadId": thread.to_string(), "clientUserMessageId": attempt.to_string(),
        "input": [{"type": "text", "text": text, "text_elements": []}]
    }})
}

#[cfg(any(unix, test))]
fn exact_input(content: Option<&Value>, text: &str) -> bool {
    content.and_then(Value::as_array).is_some_and(|c| {
        c.len() == 1
            && c[0].get("type").and_then(Value::as_str) == Some("text")
            && match c[0].get("text_elements") {
                None => true,
                Some(elements) => elements.as_array().is_some_and(Vec::is_empty),
            }
            && c[0].get("text").and_then(Value::as_str) == Some(text)
    })
}

#[cfg(any(unix, test))]
fn accepted_item(result: &Value, client: &Uuid, text: &str) -> Option<String> {
    let queued = result.get("queuedSubmission")?;
    if queued.get("clientUserMessageId")?.as_str()? != client.to_string()
        || !exact_input(queued.get("input"), text)
    {
        return None;
    }
    let id = queued.get("id")?.as_str()?;
    (!id.is_empty()).then(|| id.to_owned())
}

/// A receipt requires an actual user item with the exact attempt and input.
#[cfg(any(unix, test))]
pub(crate) fn native_receipt(
    history: &Value,
    client: &str,
    text: &str,
) -> Option<(String, String)> {
    for turn in history.get("data")?.as_array()? {
        let turn_id = turn.get("id")?.as_str().filter(|id| !id.is_empty())?;
        for item in turn.get("items")?.as_array()? {
            if item.get("type").and_then(Value::as_str) == Some("userMessage")
                && item.get("clientId").and_then(Value::as_str) == Some(client)
                && exact_input(item.get("content"), text)
                && let Some(item_id) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
            {
                return Some((turn_id.to_owned(), item_id.to_owned()));
            }
        }
    }
    None
}
/// Starts `item`, or the head of the queue when `None`.
pub fn queue_start(thread: &Uuid, item: Option<&str>) -> Value {
    json!({"id": 2, "method": "thread/queue/start", "params": {
        "threadId": thread.to_string(), "queuedSubmissionId": item
    }})
}

/// The newest turn of `thread`, to find the running one.
pub fn turns_list(id: u64, thread: &Uuid) -> Value {
    json!({"id": id, "method": "thread/turns/list", "params": {"threadId": thread.to_string(), "limit": 1}})
}
/// Hands `text` to the running turn `turn` as the user's mid-turn input.
pub fn turn_steer(id: u64, thread: &Uuid, turn: &str, text: &str) -> Value {
    json!({"id": id, "method": "turn/steer", "params": {
        "threadId": thread.to_string(), "expectedTurnId": turn,
        "input": [{"type": "text", "text": text, "text_elements": []}]
    }})
}
#[cfg(unix)]
pub(crate) fn tracked_turn_steer(
    id: u64,
    thread: &Uuid,
    turn: &str,
    text: &str,
    client: &Uuid,
) -> Value {
    let mut request = turn_steer(id, thread, turn, text);
    request["params"]["clientUserMessageId"] = json!(client.to_string());
    request
}
/// Removes `item` from the thread's queue.
pub fn queue_delete(id: u64, thread: &Uuid, item: &str) -> Value {
    json!({"id": id, "method": "thread/queue/delete", "params": {
        "threadId": thread.to_string(), "queuedSubmissionId": item
    }})
}
/// The running turn's id in a `thread/turns/list` result.
pub fn active_turn(result: &Value) -> Option<String> {
    let newest = result.get("data")?.as_array()?.first()?;
    (newest.get("status")?.as_str()? == "inProgress")
        .then(|| newest.get("id")?.as_str().map(str::to_owned))
        .flatten()
}

/// One page of the threads the app server has loaded (REQ-042).
pub fn loaded_list(id: u64, cursor: Option<&str>) -> Value {
    json!({"id": id, "method": "thread/loaded/list", "params": {"cursor": cursor}})
}
/// Reads a loaded thread's status, without its turns (REQ-042).
pub fn thread_read(id: u64, thread: &Uuid) -> Value {
    json!({"id": id, "method": "thread/read", "params": {
        "threadId": thread.to_string(), "includeTurns": false
    }})
}
/// The thread ids of a `thread/loaded/list` result and the cursor of the
/// next page, if any. Pure.
pub fn loaded_threads(result: &Value) -> (Vec<String>, Option<String>) {
    let ids = result
        .get("data")
        .and_then(Value::as_array)
        .map(|data| {
            data.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let next = result
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::to_owned);
    (ids, next)
}
/// What a thread waits for from its user, from a `thread/read` result: an
/// active thread waiting on an approval ("approval", which wins), else on
/// the user's input ("your input"); otherwise, or for a shape the bridge
/// does not know, nothing (REQ-042). Pure.
pub fn waiting_on(result: &Value) -> Option<&'static str> {
    let status = result.get("thread")?.get("status")?;
    if status.get("type")?.as_str()? != "active" {
        return None;
    }
    let flags = status.get("activeFlags")?.as_array()?;
    let has = |flag: &str| flags.iter().any(|f| f.as_str() == Some(flag));
    if has("waitingOnApproval") {
        Some("approval")
    } else if has("waitingOnUserInput") {
        Some("your input")
    } else {
        None
    }
}

/// What Codex answered to a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Ok,
    Refused(String),
}
/// The result of request `id` in `message`, if it is that answer: its
/// `result`, or the error's message.
pub fn result_of(id: u64, message: &Value) -> Option<std::result::Result<Value, String>> {
    if message.get("id").and_then(Value::as_u64) != Some(id) {
        return None;
    }
    Some(match message.get("error") {
        Some(error) => Err(error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("refused")
            .to_owned()),
        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
    })
}
/// The answer to request `id` in `message`, if it is that answer.
pub fn answer_to(id: u64, message: &Value) -> Option<Answer> {
    result_of(id, message).map(|r| match r {
        Ok(_) => Answer::Ok,
        Err(why) => Answer::Refused(why),
    })
}

/// How long the user's post waits behind a running turn before it is handed
/// to that turn (REQ-015).
pub const STEER_AFTER: u64 = 120;
/// Whether to hand the user's post to the running turn: Codex refused to
/// start it because a turn runs, it has waited [`STEER_AFTER`] seconds, and
/// it was not handed over before.
pub fn steer_due(refusal: &str, waited: u64, steered_before: bool) -> bool {
    refusal.contains("active or pending turn") && waited >= STEER_AFTER && !steered_before
}

/// What handing a post to the running turn did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Steer {
    /// The turn took it; `deleted` says whether it left Codex's queue.
    Steered {
        deleted: std::result::Result<(), String>,
    },
    /// No turn runs any more (it ended, or the thread is not loaded).
    NoActiveTurn,
    Refused(String),
}

#[cfg(unix)]
mod session {
    use super::*;
    use anyhow::Context;
    use futures_util::{SinkExt, StreamExt};
    use tokio::net::UnixStream;
    use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

    /// One connection to the app server, after `initialize`.
    pub(super) struct Session(WebSocketStream<UnixStream>);
    impl Session {
        pub(super) async fn open(socket: &Path) -> Result<Self> {
            let stream = UnixStream::connect(socket)
                .await
                .with_context(|| format!("No Codex app server at {}", socket.display()))?;
            let (ws, _) = tokio_tungstenite::client_async("ws://localhost/", stream)
                .await
                .context("Codex app server refused the connection")?;
            let mut session = Self(ws);
            if let Err(why) = session
                .call(1, initialize(env!("CARGO_PKG_VERSION")))
                .await?
            {
                anyhow::bail!("Codex app server refused the bridge: {why}");
            }
            session
                .0
                .send(Message::text(initialized().to_string()))
                .await?;
            Ok(session)
        }
        /// Sends request `id` and waits for its answer.
        pub(super) async fn call(
            &mut self,
            id: u64,
            request: Value,
        ) -> Result<std::result::Result<Value, String>> {
            self.0.send(Message::text(request.to_string())).await?;
            while let Some(frame) = self.0.next().await {
                if let Message::Text(text) = frame?
                    && let Ok(value) = serde_json::from_str::<Value>(&text)
                    && let Some(result) = result_of(id, &value)
                {
                    return Ok(result);
                }
            }
            anyhow::bail!("Codex app server closed the connection")
        }
    }
}

#[cfg(unix)]
const LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// A fallback is safe only while queue/add has not been sent.
#[cfg(unix)]
pub(crate) enum Submit {
    BeforeSend,
    Outcome(crate::domain::Delivery, Option<String>),
}

/// Submit a pre-recorded attempt. A lost answer never triggers a retry.
#[cfg(unix)]
pub(crate) async fn submit(socket: &Path, thread: &Uuid, attempt: &Uuid, text: &str) -> Submit {
    use crate::domain::Delivery;
    let mut session = match tokio::time::timeout(LIMIT, session::Session::open(socket)).await {
        Ok(Ok(session)) => session,
        Ok(Err(e)) => {
            eprintln!("Cannot connect to Codex before queue submission: {e:#}");
            return Submit::BeforeSend;
        }
        Err(e) => {
            eprintln!("Codex connection timed out before queue submission: {e}");
            return Submit::BeforeSend;
        }
    };
    let (delivery, item) = match tokio::time::timeout(
        LIMIT,
        session.call(2, queue_add(thread, attempt, text)),
    )
    .await
    {
        Ok(Ok(Ok(result))) => match accepted_item(&result, attempt, text) {
            Some(id) => (Delivery::Queued, Some(id)),
            _ => (
                Delivery::Uncertain {
                    reason: "Codex returned no queue item; inspect before retrying".into(),
                },
                None,
            ),
        },
        Ok(Ok(Err(e))) => (
            Delivery::Uncertain {
                reason: format!("Codex queue refused: {e}"),
            },
            None,
        ),
        Ok(Err(e)) => (
            Delivery::Uncertain {
                reason: format!("Codex queue outcome unknown: {e:#}"),
            },
            None,
        ),
        Err(e) => (
            Delivery::Uncertain {
                reason: format!("Codex queue outcome unknown: {e}"),
            },
            None,
        ),
    };
    Submit::Outcome(delivery, item)
}

/// Reconcile a submission against native persisted user-message history.
#[cfg(unix)]
pub(crate) async fn receipt(
    socket: &Path,
    thread: &Uuid,
    client: &Uuid,
    text: &str,
) -> Result<Option<(String, String)>> {
    use anyhow::Context;
    let run = async {
        let mut session = session::Session::open(socket).await?;
        let mut cursor: Option<String> = None;
        for id in 2..102 {
            let request = json!({"id": id, "method": "thread/turns/list", "params": {
                "threadId": thread.to_string(), "limit": 100, "itemsView": "full", "cursor": cursor
            }});
            let history = session
                .call(id, request)
                .await?
                .map_err(|e| anyhow::anyhow!("Codex history refused: {e}"))?;
            if let Some(found) = native_receipt(&history, &client.to_string(), text) {
                return Ok(Some(found));
            }
            cursor = history
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if cursor.is_none() {
                return Ok(None);
            }
        }
        anyhow::bail!("Codex history exceeded the page limit")
    };
    tokio::time::timeout(LIMIT, run)
        .await
        .context("Codex history did not answer in time")?
}

#[cfg(not(unix))]
pub(crate) async fn receipt(
    _socket: &Path,
    _thread: &Uuid,
    _client: &Uuid,
    _text: &str,
) -> Result<Option<(String, String)>> {
    Ok(None)
}

/// Asks the app server on `socket` to start a queued message of `thread`.
#[cfg(unix)]
pub async fn start(socket: &Path, thread: &Uuid, item: Option<&str>) -> Result<Answer> {
    use anyhow::Context;
    let run = async {
        let mut session = session::Session::open(socket).await?;
        Ok(match session.call(2, queue_start(thread, item)).await? {
            Ok(_) => Answer::Ok,
            Err(why) => Answer::Refused(why),
        })
    };
    tokio::time::timeout(LIMIT, run)
        .await
        .context("Codex app server did not answer in time")?
}

/// Hands the queued `item` (whose text is `text`) to the running turn of
/// `thread`, then removes it from Codex's queue.
#[cfg(unix)]
pub async fn steer(socket: &Path, thread: &Uuid, item: &str, text: &str) -> Result<Steer> {
    steer_with_client(socket, thread, item, text, None).await
}

#[cfg(unix)]
pub(crate) async fn steer_with_client(
    socket: &Path,
    thread: &Uuid,
    item: &str,
    text: &str,
    client: Option<&Uuid>,
) -> Result<Steer> {
    use anyhow::Context;
    let run = async {
        let mut session = session::Session::open(socket).await?;
        let turns = match session.call(2, turns_list(2, thread)).await? {
            Ok(turns) => turns,
            Err(why) => return Ok(Steer::Refused(why)),
        };
        let Some(turn) = active_turn(&turns) else {
            return Ok(Steer::NoActiveTurn);
        };
        let request = match client {
            Some(client) => tracked_turn_steer(3, thread, &turn, text, client),
            None => turn_steer(3, thread, &turn, text),
        };
        if let Err(why) = session.call(3, request).await? {
            return Ok(Steer::Refused(why));
        }
        let deleted = session
            .call(4, queue_delete(4, thread, item))
            .await?
            .map(|_| ());
        Ok(Steer::Steered { deleted })
    };
    tokio::time::timeout(LIMIT, run)
        .await
        .context("Codex app server did not answer in time")?
}

/// Removes `items` from the queue of `thread`; one answer per item.
#[cfg(unix)]
pub async fn delete(
    socket: &Path,
    thread: &Uuid,
    items: &[String],
) -> Result<Vec<std::result::Result<(), String>>> {
    use anyhow::Context;
    let run = async {
        let mut session = session::Session::open(socket).await?;
        let mut answers = Vec::new();
        for (n, item) in items.iter().enumerate() {
            let id = 2 + n as u64;
            answers.push(
                session
                    .call(id, queue_delete(id, thread, item))
                    .await?
                    .map(|_| ()),
            );
        }
        Ok(answers)
    };
    tokio::time::timeout(LIMIT, run)
        .await
        .context("Codex app server did not answer in time")?
}

/// Most pages of loaded threads read in one sweep.
#[cfg(unix)]
const PAGES: u64 = 20;

/// What each of `threads` waits for (REQ-042), over one connection: the
/// loaded threads first, then `thread/read` only for those of `threads`
/// that are loaded; a thread that is not loaded is left out. Read only:
/// never loads, resumes or starts a thread. An error means the bridge
/// cannot tell.
#[cfg(unix)]
pub async fn statuses(
    socket: &Path,
    threads: &[Uuid],
) -> Result<std::collections::BTreeMap<Uuid, Option<&'static str>>> {
    use anyhow::Context;
    let run = async {
        let mut session = session::Session::open(socket).await?;
        let (mut id, mut cursor, mut loaded) = (2, None, Vec::new());
        loop {
            let page = session
                .call(id, loaded_list(id, cursor.as_deref()))
                .await?
                .map_err(|why| anyhow::anyhow!("Codex refused to list loaded threads: {why}"))?;
            id += 1;
            let (ids, next) = loaded_threads(&page);
            loaded.extend(ids.iter().filter_map(|i| Uuid::parse_str(i).ok()));
            match next {
                Some(next) if id < 2 + PAGES => cursor = Some(next),
                Some(_) => anyhow::bail!("Codex listed more than {PAGES} pages of loaded threads"),
                None => break,
            }
        }
        let mut found = std::collections::BTreeMap::new();
        for thread in threads {
            if !loaded.contains(thread) {
                continue;
            }
            let read = session.call(id, thread_read(id, thread)).await?;
            id += 1;
            if let Ok(result) = read {
                found.insert(*thread, waiting_on(&result));
            }
        }
        Ok(found)
    };
    tokio::time::timeout(LIMIT, run)
        .await
        .context("Codex app server did not answer in time")?
}

#[cfg(not(unix))]
pub async fn statuses(
    _socket: &Path,
    _threads: &[Uuid],
) -> Result<std::collections::BTreeMap<Uuid, Option<&'static str>>> {
    anyhow::bail!("Reading Codex threads is not available on this system")
}
#[cfg(not(unix))]
pub async fn delete(
    _socket: &Path,
    _thread: &Uuid,
    _items: &[String],
) -> Result<Vec<std::result::Result<(), String>>> {
    anyhow::bail!("Waking Codex threads is not available on this system")
}
#[cfg(not(unix))]
pub async fn start(_socket: &Path, _thread: &Uuid, _item: Option<&str>) -> Result<Answer> {
    anyhow::bail!("Waking Codex threads is not available on this system")
}
#[cfg(not(unix))]
pub async fn steer(_socket: &Path, _thread: &Uuid, _item: &str, _text: &str) -> Result<Steer> {
    anyhow::bail!("Waking Codex threads is not available on this system")
}
#[cfg(not(unix))]
pub(crate) async fn steer_with_client(
    _socket: &Path,
    _thread: &Uuid,
    _item: &str,
    _text: &str,
    _client: Option<&Uuid>,
) -> Result<Steer> {
    anyhow::bail!("Waking Codex threads is not available on this system")
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-004, REQ-032: Only a matching native user input proves receipt. */
    #[test]
    fn receipt_matches_native_client_and_exact_content() {
        let history = json!({"data": [{"id": "turn-1", "items": [
            {"type": "userMessage", "id": "item-1", "clientId": "attempt-1",
             "content": [{"type": "text", "text": "expected", "text_elements": []}]}
        ]}]});
        assert_eq!(
            native_receipt(&history, "attempt-1", "expected"),
            Some(("turn-1".into(), "item-1".into()))
        );
        assert_eq!(native_receipt(&history, "attempt-2", "expected"), None);
        assert_eq!(native_receipt(&history, "attempt-1", "old revision"), None);
    }

    /* REQ-004, REQ-032: Native queue submission carries the durable attempt id. */
    #[test]
    fn queue_submission_carries_attempt_identity() {
        let thread = Uuid::new_v4();
        let attempt = Uuid::new_v4();
        let request = queue_add(&thread, &attempt, "exact input");
        assert_eq!(request["method"], "thread/queue/add");
        assert_eq!(request["params"]["threadId"], thread.to_string());
        assert_eq!(
            request["params"]["clientUserMessageId"],
            attempt.to_string()
        );
        assert_eq!(request["params"]["input"][0]["text"], "exact input");
        #[cfg(unix)]
        assert_eq!(
            tracked_turn_steer(3, &thread, "turn", "exact input", &attempt)["params"]["clientUserMessageId"],
            attempt.to_string()
        );
        let response = json!({"queuedSubmission": {"id": "q-1", "clientUserMessageId": attempt.to_string(), "input": request["params"]["input"]}});
        assert_eq!(
            accepted_item(&response, &attempt, "exact input").as_deref(),
            Some("q-1")
        );
        assert_eq!(
            accepted_item(&response, &Uuid::new_v4(), "exact input"),
            None
        );
        assert_eq!(accepted_item(&response, &attempt, "wrong"), None);
    }

    /* REQ-004, REQ-032: A native receipt requires nonempty turn and item identifiers. */
    #[test]
    fn receipt_requires_nonempty_native_identifiers() {
        let history = |turn, item| {
            json!({"data": [{"id": turn, "items": [{
                "type": "userMessage", "id": item, "clientId": "attempt", "content": [{"type": "text", "text": "input", "text_elements": []}]
            }]}]})
        };
        assert_eq!(
            native_receipt(&history("", "item"), "attempt", "input"),
            None
        );
        assert_eq!(
            native_receipt(&history("turn", ""), "attempt", "input"),
            None
        );
        assert_eq!(
            native_receipt(&history("turn", "item"), "attempt", "input"),
            Some(("turn".into(), "item".into()))
        );
    }

    /* REQ-042: An active Codex thread waits for "approval" (which wins) or
    "your input" by its active flags; idle, not loaded, system error, no
    flag or an unknown shape waits for nothing. Loaded threads are read with
    their next page; thread/read never asks for turns. */
    #[test]
    fn reads_what_a_thread_waits_for() {
        let read = |status: Value| json!({"thread": {"id": "t", "status": status}});
        let active = |flags: Value| read(json!({"type": "active", "activeFlags": flags}));
        assert_eq!(
            waiting_on(&active(json!(["waitingOnApproval"]))),
            Some("approval")
        );
        assert_eq!(
            waiting_on(&active(json!(["waitingOnUserInput"]))),
            Some("your input")
        );
        assert_eq!(
            waiting_on(&active(json!(["waitingOnUserInput", "waitingOnApproval"]))),
            Some("approval")
        );
        assert_eq!(waiting_on(&active(json!([]))), None);
        assert_eq!(waiting_on(&active(json!(["somethingNew"]))), None);
        for other in ["idle", "notLoaded", "systemError"] {
            assert_eq!(waiting_on(&read(json!({"type": other}))), None, "{other}");
        }
        assert_eq!(waiting_on(&read(json!({"type": "active"}))), None);
        assert_eq!(waiting_on(&json!({"thread": {}})), None);
        assert_eq!(waiting_on(&json!("garbage")), None);
        assert_eq!(waiting_on(&Value::Null), None);

        let page = json!({"data": ["a", "b", 7], "nextCursor": "c2"});
        assert_eq!(
            loaded_threads(&page),
            (vec!["a".to_owned(), "b".to_owned()], Some("c2".to_owned()))
        );
        assert_eq!(
            loaded_threads(&json!({"data": [], "nextCursor": null})),
            (Vec::new(), None)
        );
        assert_eq!(loaded_threads(&json!({})), (Vec::new(), None));

        let thread = Uuid::nil();
        let request = thread_read(5, &thread);
        assert_eq!(request["method"], "thread/read");
        assert_eq!(request["id"], 5);
        assert_eq!(request["params"]["threadId"], thread.to_string());
        assert_eq!(request["params"]["includeTurns"], false);
        let list = loaded_list(2, None);
        assert_eq!(list["method"], "thread/loaded/list");
        assert!(list["params"]["cursor"].is_null());
        assert_eq!(loaded_list(3, Some("c2"))["params"]["cursor"], "c2");
    }

    /* REQ-015: The running turn is found from `thread/turns/list`; steering
    names it and carries the post's text; deleting names the queued id; the
    post is handed over only after a busy refusal, once it has waited two
    minutes, and only once. */
    #[test]
    fn builds_steering_and_decides_when() {
        let thread = Uuid::nil();
        let running = json!({"data": [{"id": "t9", "status": "inProgress"}], "nextCursor": null});
        assert_eq!(active_turn(&running).as_deref(), Some("t9"));
        assert_eq!(
            active_turn(&json!({"data": [{"id": "t8", "status": "completed"}]})),
            None
        );
        assert_eq!(active_turn(&json!({"data": []})), None);
        let list = turns_list(2, &thread);
        assert_eq!(list["method"], "thread/turns/list");
        assert_eq!(list["params"]["limit"], 1);
        let steer = turn_steer(3, &thread, "t9", "kick off");
        assert_eq!(steer["method"], "turn/steer");
        assert_eq!(steer["params"]["expectedTurnId"], "t9");
        assert_eq!(steer["params"]["input"][0]["text"], "kick off");
        let delete = queue_delete(4, &thread, "q1");
        assert_eq!(delete["method"], "thread/queue/delete");
        assert_eq!(delete["params"]["queuedSubmissionId"], "q1");
        assert_eq!(
            result_of(3, &json!({"id": 3, "result": {"turnId": "t9"}})),
            Some(Ok(json!({"turnId": "t9"})))
        );
        let busy = "thread already has an active or pending turn";
        assert!(steer_due(busy, STEER_AFTER, false));
        assert!(!steer_due(busy, STEER_AFTER - 1, false));
        assert!(!steer_due(busy, STEER_AFTER, true));
        assert!(!steer_due(
            "resume the thread before starting a queued message",
            600,
            false
        ));
    }

    /* REQ-015: The bridge reads the queued id `codex queue` prints and asks
    for exactly that item, or the head; Codex's answers read as started or
    refused with its reason. */
    #[test]
    fn builds_and_reads_app_server_messages() {
        assert_eq!(
            queued_submission("Queued message 0199-abc for thread 01a2.\n").as_deref(),
            Some("0199-abc")
        );
        assert_eq!(
            queued_submission("Warning: x\nQueued message q1 for thread t."),
            Some("q1".into())
        );
        assert_eq!(queued_submission("nothing"), None);
        let thread = Uuid::nil();
        let start = queue_start(&thread, Some("q1"));
        assert_eq!(start["method"], "thread/queue/start");
        assert_eq!(start["params"]["threadId"], thread.to_string());
        assert_eq!(start["params"]["queuedSubmissionId"], "q1");
        assert_eq!(
            queue_start(&thread, None)["params"]["queuedSubmissionId"],
            Value::Null
        );
        assert_eq!(
            initialize("1")["params"]["capabilities"]["experimentalApi"],
            true
        );
        assert_eq!(
            answer_to(2, &json!({"id": 2, "result": {"turn": {}}})),
            Some(Answer::Ok)
        );
        assert_eq!(
            answer_to(
                2,
                &json!({"id": 2, "error": {"code": -32600, "message": "resume the thread before starting a queued message"}})
            ),
            Some(Answer::Refused(
                "resume the thread before starting a queued message".into()
            ))
        );
        assert_eq!(
            answer_to(2, &json!({"method": "thread/queue/changed"})),
            None
        );
        assert_eq!(answer_to(2, &json!({"id": 1, "result": {}})), None);
        assert_eq!(
            control_socket(Path::new("/h/.codex")),
            PathBuf::from("/h/.codex/app-server-control/app-server-control.sock")
        );
    }
}
