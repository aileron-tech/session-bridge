//! A project's channel as a page and as `read_channel` (REQ-020 A-1, #42):
//! read from the messages the bridge holds, through the channel indexes.
//! Reads only: nothing is saved, sent or marked.
use super::Bridge;
use crate::{
    channel::{
        self, ChannelLine, Copy, Key, Kind, LineKind, MAX_LIMIT, NOTE, NOTICE, Pair, Party,
        Placement, PostOf, StreamKind, ToolLine, ToolParty, ToolRecipient,
    },
    discovery::Session,
    domain::{Delivery, Provider, SessionId},
    protocol::Reply,
    store::Envelope,
};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use uuid::Uuid;

/// A delivery in REQ-004's words (D-8), as the receipts give it.
fn word(delivery: &Delivery) -> String {
    serde_json::to_value(delivery)
        .ok()
        .and_then(|v| v["state"].as_str().map(str::to_owned))
        .unwrap_or_default()
}
fn removed(m: &Envelope) -> bool {
    matches!(&m.delivery, Delivery::Refused { reason } if reason == "removed by the user")
}

impl Bridge {
    /// The project of a channel's user address, from `known` or, for one
    /// not recorded there, the message's recorded project.
    fn channel_of(&self, id: &SessionId, recorded: Option<&str>) -> Option<String> {
        if id.provider != Provider::User || *id == self.user {
            return None;
        }
        if let Some(channel) = self.known.get(&id.to_string()).and_then(Session::channel) {
            return Some(channel.to_owned());
        }
        recorded
            .filter(|p| Session::in_channel(&self.user, p).session_id == id.to_string())
            .map(str::to_owned)
    }
    /// A session's project, read when the page is (D-3).
    fn project_of(&self, id: &SessionId) -> Option<String> {
        self.known
            .get(&id.to_string())
            .filter(|s| s.agent != Provider::User)
            .map(|s| s.project.clone())
    }
    fn placement(&self, m: &Envelope, project: &str) -> Option<Placement> {
        let recorded = m.project.as_deref().map(channel_name);
        channel::placements(
            &m.sender,
            &m.recipient,
            recorded.as_deref(),
            &|id| self.project_of(id),
            &|id| self.channel_of(id, recorded.as_deref()),
        )
        .into_iter()
        .find(|p| p.project == project)
    }

    /// Files message `id` in the channel indexes; filing it again changes
    /// nothing (its time and first-seen order never change).
    pub(super) fn index_message(&mut self, id: Uuid) {
        let Some(m) = self.messages.get(&id) else {
            return;
        };
        let key: Key = (m.created_at, self.first_seen.of(&id), id);
        let recorded = m.project.as_deref().map(channel_name);
        let (sender, recipient) = (m.sender.clone(), m.recipient.clone());
        let channel = |party: &SessionId| self.channel_of(party, recorded.as_deref());
        let (a, b) = (channel(&sender), channel(&recipient));
        let of = |party: &SessionId| {
            if *party == sender {
                a.clone()
            } else if *party == recipient {
                b.clone()
            } else {
                None
            }
        };
        self.channel_index
            .insert(key, &sender, &recipient, recorded.as_deref(), &of);
    }
    /// Files every message held: at start.
    pub(super) fn index_all(&mut self) {
        let ids: Vec<Uuid> = self.messages.keys().copied().collect();
        for id in ids {
            self.index_message(id);
        }
    }

    /// The project's sessions known to this bridge (ended ones included),
    /// by id.
    fn project_sessions(&self, project: &str) -> Vec<&Session> {
        self.known
            .values()
            .filter(|s| s.agent != Provider::User && s.project == project)
            .collect()
    }
    fn is_project(&self, project: &str) -> bool {
        !self.project_sessions(project).is_empty()
            || !self
                .channel_index
                .sources(project, &[], false, Kind::Posts)
                .is_empty()
    }

    /// A page of `project`'s lines older than `before` (M-6): each line a
    /// group of copies, oldest first, and the cursor of the next older page.
    fn lines(
        &self,
        project: &str,
        kind: Kind,
        filter: &[String],
        before: Option<Key>,
        limit: usize,
    ) -> channel::Page<(Uuid, Placement)> {
        let sessions: Vec<String> = if filter.is_empty() {
            self.project_sessions(project)
                .iter()
                .map(|s| s.session_id.clone())
                .collect()
        } else {
            filter.to_vec()
        };
        let sources = self
            .channel_index
            .sources(project, &sessions, !filter.is_empty(), kind);
        let candidates = channel::newest_first(&sources, before).filter_map(|key| {
            let m = self.messages.get(&key.2)?;
            let placed = self.placement(m, project)?;
            if !kind.admits(placed.kind) {
                return None;
            }
            let selected = |id: &SessionId| filter.contains(&id.to_string());
            if !filter.is_empty() && !selected(&m.sender) && !selected(&m.recipient) {
                return None;
            }
            Some((key, (key.2, placed)))
        });
        let group = |a: &(Uuid, Placement), b: &(Uuid, Placement)| {
            a.1.kind == LineKind::Post
                && b.1.kind == LineKind::Post
                && match (self.messages.get(&a.0), self.messages.get(&b.0)) {
                    // A copy the user edited to another text is its own
                    // line, as in its chat, so each outcome shows (AC-8).
                    (Some(x), Some(y)) => {
                        channel::same_post(&post_of(x), &post_of(y)) && x.message == y.message
                    }
                    _ => false,
                }
        };
        channel::page(candidates, limit, &group)
    }

    fn party(&self, id: &SessionId) -> Party {
        Party {
            id: id.clone(),
            label: self.label(id),
            ended: self.party_ended(id),
        }
    }
    /// A session that is no longer live. The user and channels never end;
    /// nor is a paired laptop's session called ended: its laptop reports
    /// its sessions only when listed, so this bridge cannot tell (M-4, M-7).
    fn party_ended(&self, id: &SessionId) -> bool {
        let key = id.to_string();
        let remote = self.known.get(&key).is_some_and(|s| s.host.is_some());
        id.provider != Provider::User && !remote && !self.live.iter().any(|s| s.session_id == key)
    }

    fn page_line(&self, group: &[(Uuid, Placement)], app_server: bool) -> Option<ChannelLine> {
        let (first_id, placed) = group.first()?;
        let first = self.messages.get(first_id)?;
        let copies: Vec<&Envelope> = group
            .iter()
            .filter_map(|(id, _)| self.messages.get(id))
            .collect();
        // A post removed for some recipients shows the copy that is left;
        // it is removed only when every copy is (REQ-046, AC-8).
        let kept = copies.iter().copied().find(|m| !removed(m));
        let gone = kept.is_none();
        let shown = kept.unwrap_or(first);
        let view = self.message_view(shown, app_server);
        let pair = (!placed.kind.is_post()
            && !self.party_ended(&first.sender)
            && !self.party_ended(&first.recipient))
        .then(|| Pair {
            a: first.sender.clone(),
            b: first.recipient.clone(),
        });
        Some(ChannelLine {
            kind: placed.kind,
            ids: copies.iter().map(|m| m.message_id).collect(),
            created_at: first.created_at,
            seq: self.first_seen.of(first_id),
            sender: self.party(&first.sender),
            recipients: copies
                .iter()
                .map(|m| {
                    let view = self.message_view(m, app_server);
                    Copy {
                        id: m.recipient.clone(),
                        label: self.label(&m.recipient),
                        ended: self.party_ended(&m.recipient),
                        delivery: m.delivery.clone(),
                        message_id: m.message_id,
                        version: view.version,
                        change: view.change,
                    }
                })
                .collect(),
            project: placed.project.clone(),
            other_project: placed.other.clone(),
            text: if gone {
                String::new()
            } else {
                shown.message.clone()
            },
            edited: shown.edited,
            removed: gone,
            scheduled: shown.scheduled,
            attachments: if gone { Vec::new() } else { view.attachments },
            pair,
        })
    }

    fn page_limit(limit: Option<usize>, default: usize) -> Result<usize> {
        let limit = limit.unwrap_or(default);
        anyhow::ensure!(
            (1..=MAX_LIMIT).contains(&limit),
            "limit is 1 to {MAX_LIMIT}"
        );
        Ok(limit)
    }

    /// The admin page's and the phone's channel page (design section 4).
    pub(super) fn channel_page(
        &self,
        project: &str,
        kind: Kind,
        sessions: &[String],
        before: Option<Uuid>,
        limit: Option<usize>,
        states: &[Uuid],
    ) -> Result<Reply> {
        let limit = Self::page_limit(limit, 100)?;
        let before = match before {
            Some(id) => Some(
                self.channel_index
                    .key(&id)
                    .context("That message is not in the history")?,
            ),
            None => None,
        };
        let app_server = self.codex_app_server();
        let page = self.lines(project, kind, sessions, before, limit);
        Ok(Reply::ChannelPage {
            lines: page
                .lines
                .iter()
                .filter_map(|g| self.page_line(g, app_server))
                .collect(),
            older: page.older.map(|k| k.2),
            states: states
                .iter()
                .filter_map(|id| self.messages.get(id).map(|m| (*id, m.delivery.clone())))
                .collect::<BTreeMap<_, _>>(),
            notice: NOTICE.into(),
        })
    }

    /// A session's whole conversation (M-20, AC-27..AC-30): every message it
    /// sent or received, oldest first, each its own line placed in the
    /// session's project (marked with the other project when they differ),
    /// paged as the channel is, `states` as there.
    pub(super) fn session_page(
        &self,
        session_id: &str,
        kind: StreamKind,
        before: Option<Uuid>,
        limit: Option<usize>,
        states: &[Uuid],
    ) -> Result<Reply> {
        let session = SessionId::parse(session_id)?;
        anyhow::ensure!(
            session.provider != Provider::User,
            "A stream is a session's, not the user's"
        );
        let limit = Self::page_limit(limit, 100)?;
        let before = match before {
            Some(id) => Some(
                self.channel_index
                    .key(&id)
                    .context("That message is not in the history")?,
            ),
            None => None,
        };
        let own = self.project_of(&session);
        let sources = self.channel_index.session_source(session_id, kind);
        let candidates = channel::newest_first(&sources, before).filter_map(|key| {
            let m = self.messages.get(&key.2)?;
            let recorded = m.project.as_deref().map(channel_name);
            let placed = channel::placements(
                &m.sender,
                &m.recipient,
                recorded.as_deref(),
                &|id| self.project_of(id),
                &|id| self.channel_of(id, recorded.as_deref()),
            );
            let placed = placed
                .iter()
                .find(|p| Some(&p.project) == own.as_ref())
                .or(placed.first())?
                .clone();
            kind.admits(placed.kind).then_some((key, (key.2, placed)))
        });
        let page = channel::page(candidates, limit, &|_, _| false);
        let app_server = self.codex_app_server();
        Ok(Reply::SessionPage {
            session_id: session_id.to_owned(),
            lines: page
                .lines
                .iter()
                .filter_map(|g| self.page_line(g, app_server))
                .collect(),
            older: page.older.map(|k| k.2),
            states: states
                .iter()
                .filter_map(|id| self.messages.get(id).map(|m| (*id, m.delivery.clone())))
                .collect::<BTreeMap<_, _>>(),
        })
    }

    /// A party as `read_channel` names it.
    fn tool_party(&self, id: &SessionId) -> ToolParty {
        match id.provider {
            Provider::User => ToolParty {
                name: "user".into(),
                id: "user".into(),
            },
            _ => ToolParty {
                name: self
                    .known
                    .get(&id.to_string())
                    .map_or_else(|| id.to_string(), |s| s.name.clone()),
                id: id.to_string(),
            },
        }
    }
    fn tool_line(&self, group: &[(Uuid, Placement)], caller: &str) -> Option<ToolLine> {
        let (first_id, placed) = group.first()?;
        let first = self.messages.get(first_id)?;
        let copies: Vec<&Envelope> = group
            .iter()
            .filter_map(|(id, _)| self.messages.get(id))
            .collect();
        let kept = copies.iter().copied().find(|m| !removed(m));
        let sender = self.tool_party(&first.sender);
        let recipients: Vec<ToolRecipient> = copies
            .iter()
            .map(|m| {
                let party = self.tool_party(&m.recipient);
                ToolRecipient {
                    name: party.name,
                    id: party.id,
                    delivery: word(&m.delivery),
                }
            })
            .collect();
        let to_caller = copies.iter().any(|m| m.recipient.to_string() == caller);
        let from_caller = first.sender.to_string() == caller;
        let names: Vec<String> = recipients.iter().map(|r| r.name.clone()).collect();
        let history_note = channel::history_note(
            &sender.name,
            &names,
            first.sender.provider == Provider::User,
            first.recipient.provider == Provider::User,
            to_caller,
            from_caller,
        );
        Some(ToolLine {
            kind: placed.kind,
            sender,
            recipients,
            project: placed.project.clone(),
            other_project: placed.other.clone(),
            created_at: first.created_at,
            text: kept.map_or_else(String::new, |m| channel::clean_text(&m.delivered_text())),
            removed: kept.is_none(),
            addressed_to_you: to_caller,
            history_note,
        })
    }

    /// `read_channel` (M-11..M-15): the caller's project unless one is
    /// named; `before` a message id or a unix time.
    pub(super) fn read_channel(
        &self,
        sender: &str,
        project: Option<String>,
        kind: Kind,
        session: &[String],
        before: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Reply> {
        let caller = self
            .known
            .get(sender)
            .filter(|s| s.host.is_none() && s.agent != Provider::Bridge)
            .context("Sender session is not registered")?;
        let limit = Self::page_limit(limit, 50)?;
        let project = match project {
            None => caller.project.clone(),
            Some(named) => {
                crate::domain::validate_project(&named)?;
                let name = if std::path::Path::new(&named).is_absolute() {
                    self.known
                        .values()
                        .find(|s| {
                            s.agent != Provider::User && s.cwd == std::path::Path::new(&named)
                        })
                        .map(|s| s.project.clone())
                        .with_context(|| format!("No project at {named}"))?
                } else {
                    named.clone()
                };
                anyhow::ensure!(self.is_project(&name), "No project named {named}");
                name
            }
        };
        let filter = self.resolve_sessions(&project, session)?;
        let before = match before {
            None => None,
            Some(text) => Some(match Uuid::parse_str(text) {
                Ok(id) => self
                    .channel_index
                    .key(&id)
                    .context("That message is not in the history")?,
                Err(_) => (
                    text.parse::<u64>()
                        .context("before is a message id or a unix time")?,
                    0,
                    Uuid::nil(),
                ),
            }),
        };
        let page = self.lines(&project, kind, &filter, before, limit);
        Ok(Reply::Channel {
            project,
            lines: page
                .lines
                .iter()
                .filter_map(|g| self.tool_line(g, sender))
                .collect(),
            older: page.older.map(|k| k.2.to_string()),
            note: NOTE.into(),
        })
    }

    /// Session names or ids of `project` (ended ones included) as ids; an
    /// unknown or ambiguous name is refused, naming it.
    fn resolve_sessions(&self, project: &str, given: &[String]) -> Result<Vec<String>> {
        let sessions = self.project_sessions(project);
        given
            .iter()
            .map(|g| {
                if let Some(s) = sessions.iter().find(|s| s.session_id == *g) {
                    return Ok(s.session_id.clone());
                }
                let named: Vec<&&Session> = sessions
                    .iter()
                    .filter(|s| s.name.eq_ignore_ascii_case(g))
                    .collect();
                match named.as_slice() {
                    [one] => Ok(one.session_id.clone()),
                    [] => anyhow::bail!("No session named {g} in #{project}"),
                    many => anyhow::bail!(
                        "Several sessions are named {g} in #{project}: {}; give an id",
                        many.iter()
                            .map(|s| s.session_id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                }
            })
            .collect()
    }
}

/// A recorded send scope as a channel name: a directory's last component.
fn channel_name(project: &str) -> String {
    if std::path::Path::new(project).is_absolute() {
        crate::discovery::project_name(std::path::Path::new(project))
    } else {
        project.to_owned()
    }
}
fn post_of(m: &Envelope) -> PostOf<'_> {
    PostOf {
        post: m.post,
        sender: &m.sender,
        text: &m.message,
        created_at: m.created_at,
    }
}
