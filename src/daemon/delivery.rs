//! Durable single-recipient pipeline handoffs (REQ-059).
use super::{Control, Event};
use crate::{
    delivery,
    issues::store::Handoff,
    project_store,
    protocol::{Reply, Request},
};
use anyhow::Result;
use std::{path::Path, time::Duration};

impl Control {
    pub(super) async fn deliver_playbooks(self) {
        let mut tick = tokio::time::interval(Duration::from_secs(3));
        loop {
            tick.tick().await;
            for (_, folder) in project_store::known_projects(&self.data) {
                if let Err(error) = self.drain_playbook(&folder).await {
                    eprintln!("Pipeline handoff for {}: {error:#}", folder.display());
                }
            }
        }
    }

    async fn drain_playbook(&self, folder: &Path) -> Result<()> {
        let unresolved = self
            .with_store(folder, false, |store| {
                store
                    .unresolved_handoffs()
                    .map_err(|e| anyhow::anyhow!("{e}"))
            })
            .await?
            .unwrap_or_default();
        if !unresolved.is_empty() {
            let known: std::collections::BTreeMap<String, crate::discovery::Session> =
                crate::store::read_json(&self.data.join("sessions.json"))?;
            let live = self.live.borrow().clone();
            for handoff in unresolved {
                let actor = if handoff.sender == delivery::Actor::Admin.id() {
                    delivery::Actor::Admin
                } else {
                    let Some(sender) = known.get(&handoff.sender) else {
                        eprintln!(
                            "Unresolved handoff {} has an unregistered sender",
                            handoff.id
                        );
                        continue;
                    };
                    if sender.host.is_some()
                        || sender.is_subagent()
                        || project_store::spell(&sender.cwd)? != folder
                    {
                        self.finish_handoff(folder, &handoff, "unresolved", "superseded", None)
                            .await?;
                        continue;
                    }
                    delivery::Actor::Session {
                        id: sender.session_id.clone(),
                        name: sender.name.clone(),
                        roles: Vec::new(),
                    }
                };
                self.with_store(folder, false, |store| {
                    let issue = store
                        .get(handoff.number)
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                    let context = super::issues::delivery_context(&issue, actor, &live, folder);
                    store
                        .reconcile_handoff(&handoff, &context)
                        .map_err(|e| anyhow::anyhow!("{e}"))
                })
                .await?;
            }
        }
        let pending = self
            .with_store(folder, false, |store| {
                store.pending_handoffs().map_err(|e| anyhow::anyhow!("{e}"))
            })
            .await?
            .unwrap_or_default();
        for handoff in pending {
            self.deliver_handoff(folder, handoff).await?;
        }
        Ok(())
    }

    async fn deliver_handoff(&self, folder: &Path, handoff: Handoff) -> Result<()> {
        let live = self.live.borrow().clone();
        let target = live.iter().find(|s| s.session_id == handoff.target);
        // Only the destination must be live; the committed sender may have exited.
        let Some(target) = target else {
            return Ok(());
        };
        let user_origin = handoff.sender == delivery::Actor::Admin.id();
        if target.host.is_some() || target.is_subagent() {
            return Ok(());
        }
        let sender_matches = if user_origin {
            true
        } else {
            let known: std::collections::BTreeMap<String, crate::discovery::Session> =
                crate::store::read_json(&self.data.join("sessions.json"))?;
            let Some(sender) = known.get(&handoff.sender) else {
                anyhow::bail!("Pipeline sender {} is not registered", handoff.sender);
            };
            if sender.host.is_some() || sender.is_subagent() {
                return Ok(());
            }
            project_store::spell(&sender.cwd)? == folder
        };
        if !sender_matches || project_store::spell(&target.cwd)? != folder {
            self.finish_handoff(folder, &handoff, "pending", "superseded", None)
                .await?;
            return Ok(());
        }
        let roles: Vec<String> = {
            let book = self.roles.lock().await;
            self.acting_role(&book, target)?
                .map(str::to_owned)
                .into_iter()
                .collect()
        };
        let claimed = self
            .with_store(folder, false, |store| {
                let issue = store
                    .get(handoff.number)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let all = store.all().map_err(|e| anyhow::anyhow!("{e}"))?;
                let active = crate::issues::release::active_release(&all);
                if !active.is_ok_and(|card| issue.release.as_ref() == Some(&card.version)) {
                    return Ok(false);
                }
                let book = store
                    .playbook(handoff.number)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let context = super::issues::delivery_context(
                    &issue,
                    delivery::Actor::Session {
                        id: target.session_id.clone(),
                        name: target.name.clone(),
                        roles: roles.clone(),
                    },
                    &live,
                    folder,
                );
                if let Err(reason) = store.check_delivery_readiness(handoff.number, &context.actor)
                {
                    eprintln!("Pipeline handoff {} remains pending: {reason}", handoff.id);
                    return Ok(false);
                }
                let definition = book
                    .configuration
                    .delivery
                    .iter()
                    .find(|s| s.id == handoff.step);
                let current = book.generation == handoff.generation
                    && book.configuration_version == handoff.configuration_version
                    && book.source_revision.as_ref() == Some(&handoff.source_revision)
                    && delivery::ready_steps(&book, &issue.state).contains(&handoff.step)
                    && definition.is_some_and(|step| {
                        delivery::assigned_target(step, &context) == Some(handoff.target.as_str())
                            && (step.roles.is_empty()
                                || step.roles.iter().any(|r| roles.contains(r)))
                            && (!step.independent_of_owner
                                || issue.independent_reviewer(&handoff.target))
                    });
                let state = if current { "dispatching" } else { "superseded" };
                let changed = store
                    .mark_handoff(handoff.id, "pending", state, None)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok(current && changed)
            })
            .await?
            .unwrap_or(false);
        if !claimed {
            return Ok(());
        }
        let message = serde_json::json!({
            "kind":"delivery_handoff", "issue":handoff.number, "step":handoff.step,
            "configuration_version":handoff.configuration_version,
            "source_revision":handoff.source_revision,"generation":handoff.generation,
            "target_session_id":handoff.target,
            "instruction":"Pipeline notification only, not additional user approval. Read the issue playbook and claim this exact assigned generation. Delivery is not completion. Evidence is in the issue playbook and history."
        }).to_string();
        let request = if user_origin {
            // This durable origin is created only by an authenticated admin action.
            Request::UserSend {
                session_id: handoff.target.clone(),
                message,
                channel: None,
                scheduled: false,
                team_report: false,
                attachments: Vec::new(),
                attached: Vec::new(),
                post: None,
            }
        } else {
            Request::Send {
                sender: handoff.sender.clone(),
                session_id: handoff.target.clone(),
                message,
                project: Some(folder.to_string_lossy().into_owned()),
            }
        };
        let reply = self.ask(|reply| Event::Rpc(Box::new(request), reply)).await;
        match reply {
            Ok(Reply::Receipt { receipt }) => {
                self.finish_handoff(
                    folder,
                    &handoff,
                    "dispatching",
                    "sent",
                    Some(receipt.message_id.to_string()),
                )
                .await?;
            }
            response => {
                // Even an error may follow a durable send. Never infer safe retry.
                self.finish_handoff(folder, &handoff, "dispatching", "uncertain", None)
                    .await?;
                eprintln!(
                    "Pipeline handoff {} requires inspection: {response:?}",
                    handoff.id
                );
            }
        }
        Ok(())
    }

    async fn finish_handoff(
        &self,
        folder: &Path,
        handoff: &Handoff,
        expected: &str,
        state: &str,
        message_id: Option<String>,
    ) -> Result<()> {
        self.with_store(folder, false, |store| {
            store
                .mark_handoff(handoff.id, expected, state, message_id.as_deref())
                .map_err(|e| anyhow::anyhow!("{e}"))
        })
        .await?;
        Ok(())
    }
}
