//! Assignment schema and data upgrade share the store migration transaction.
use super::*;
use crate::workflow::AssigneeField;

pub(super) const SCHEMA_V6: &str = r#"
ALTER TABLE issues ADD COLUMN assigned TEXT;
ALTER TABLE issues ADD COLUMN assignment_history TEXT NOT NULL DEFAULT '[]';
"#;

pub(super) const SCHEMA_V7: &str = r#"
ALTER TABLE issues ADD COLUMN authorship TEXT NOT NULL DEFAULT '[]';
"#;

fn error(reason: impl std::fmt::Display) -> StoreError {
    StoreError::Unreadable {
        file: FILE.into(),
        reason: reason.to_string(),
    }
}
fn stable(value: &str) -> bool {
    crate::domain::SessionId::parse(value).is_ok_and(|id| {
        matches!(
            id.provider,
            crate::domain::Provider::Codex | crate::domain::Provider::Claude
        )
    })
}

/// Resolve ONLY slots explicitly declared by the old pinned stage.
fn selected(issue: &Issue, workflow: &Workflow) -> Result<Option<String>, StoreError> {
    let values: std::collections::BTreeSet<_> = workflow
        .rules(&issue.state)
        .iter()
        .filter_map(|rule| match rule.field {
            AssigneeField::Owner => issue.owner.as_deref(),
            AssigneeField::Reviewer => issue.reviewer.as_deref(),
            AssigneeField::QaOwner => issue.qa_owner.as_deref(),
            AssigneeField::Assigned => issue.assigned.as_deref(),
        })
        .filter(|value| !value.is_empty())
        .collect();
    let identities: std::collections::BTreeSet<_> = values
        .iter()
        .copied()
        .filter(|value| stable(value))
        .collect();
    if identities.len() > 1 {
        return Err(error(format!(
            "Issue #{} has conflicting explicit assignment slots; migration changed nothing",
            issue.number
        )));
    }
    // An unresolved declared slot cannot be repaired by another slot or roster.
    if identities.len() != values.len() {
        return Ok(None);
    }
    Ok(identities.first().map(|value| (*value).to_owned()))
}

pub(super) fn migrate(db: &Connection, from: i64) -> Result<(), StoreError> {
    if from >= 6 {
        return Ok(());
    }
    let saved = IssueStore::read_workflow(db).map_err(error)?;
    // Older databases without pinned snapshots cannot acquire invented
    // assignment rules merely because the executable's default changed.
    let mut old_default = saved.workflow.clone();
    if saved.default {
        for state in &mut old_default.states {
            state.rules.clear();
        }
    }
    let numbers = {
        let mut query = db
            .prepare("SELECT number FROM issues WHERE kind='issue' ORDER BY number")
            .map_err(error)?;
        query
            .query_map([], |row| row.get::<_, u32>(0))
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?
    };
    for number in numbers {
        let mut issue = IssueStore::read_issue(db, number)
            .map_err(error)?
            .ok_or_else(|| error("missing migration issue"))?;
        let old_json: Option<String> = db
            .query_row(
                "SELECT json FROM playbooks WHERE number=?1",
                [number],
                |row| row.get(0),
            )
            .optional()
            .map_err(error)?;
        let before: Option<crate::delivery::Playbook> = old_json
            .map(|json| serde_json::from_str(&json).map_err(error))
            .transpose()?;
        let mut book = before
            .clone()
            .unwrap_or_else(|| crate::delivery::initialize(old_default.clone(), saved.version, 0));
        issue.assigned = selected(&issue, &book.configuration)?;
        db.execute(
            "UPDATE issues SET assigned=?2,assignment_history=?3 WHERE number=?1",
            params![
                number,
                issue.assigned,
                serde_json::to_string(&issue.assignment_history).map_err(error)?
            ],
        )
        .map_err(error)?;
        let configuration = workflow::migrate_assigned_rules(&book.configuration)
            .map_err(|problems| error(format!("Issue #{number}: {problems:?}")))?;
        if configuration != book.configuration {
            book.configuration = configuration;
            book.version = book
                .version
                .checked_add(1)
                .ok_or_else(|| error("playbook version overflow"))?;
            book.configuration_version = book
                .configuration_version
                .checked_add(1)
                .ok_or_else(|| error("configuration version overflow"))?;
            book.events.push(crate::delivery::Event {
                version: book.version, at: stored_time(issue.updated_at).map_err(error)?, actor: "system".into(), action: "assignment_migration".into(),
                note: "Migrate explicit assignment slots; retain execution evidence and legacy identity provenance".into(),
                configuration_version: book.configuration_version, generation: book.generation, source_revision: book.source_revision.clone(), operation: None, configuration: Some(book.configuration.clone()),
            });
        }
        IssueStore::write_playbook(db, number, &book, before.as_ref()).map_err(error)?;
    }
    db.execute("UPDATE delivery_meta SET initialized=1 WHERE id=1", [])
        .map_err(error)?;
    if !saved.default {
        let next = workflow::migrate_assigned_rules(&saved.workflow)
            .map_err(|problems| error(format!("Project workflow: {problems:?}")))?;
        if next != saved.workflow {
            let version = saved
                .version
                .checked_add(1)
                .ok_or_else(|| error("workflow version overflow"))?;
            let json = serde_json::to_string(&next).map_err(error)?;
            let version = stored_time(version).map_err(error)?;
            db.execute(
                "INSERT INTO workflow_history(version,at,who,json) VALUES(?1,0,'system',?2)",
                params![version, json],
            )
            .map_err(error)?;
            db.execute(
                "UPDATE workflow SET json=?1,version=?2 WHERE id=1",
                params![json, version],
            )
            .map_err(error)?;
        }
    }
    Ok(())
}

/// Assignment authority is checked against the transaction's final release link.
pub(super) fn check_assignment(
    next: &Issue,
    before: Option<&Issue>,
    mover: &Mover,
) -> Result<(), Refusal> {
    let changed = before.map_or(next.assigned.is_some(), |old| old.assigned != next.assigned);
    let priority_changed = before.is_some_and(|old| old.priority != next.priority);
    if (changed || priority_changed)
        && let Mover::Session { roles, .. } = mover
        && !roles.iter().any(|role| role == "project-manager")
    {
        return Err(IssueError::Release(
            "Only the project manager or user assigns or prioritizes an issue".into(),
        )
        .into());
    }
    let release_changed = before.is_some_and(|old| old.release != next.release);
    if (changed || release_changed)
        && next.kind == Kind::Issue
        && next.assigned.is_some()
        && next.release.is_none()
    {
        return Err(
            IssueError::Release("Link the issue to a release before assigning it".into()).into(),
        );
    }
    Ok(())
}

/// A consistent old-schema recovery copy, created before the upgrade transaction.
pub(super) fn backup(db: &Connection, from: i64, dir: &Path) -> Result<(), StoreError> {
    if from == 0 || from >= 7 {
        return Ok(());
    }
    let path = dir.join(format!(
        "issues-before-assigned-{}.db",
        uuid::Uuid::new_v4()
    ));
    crate::platform::private_options()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(error)?;
    let target = path
        .to_str()
        .ok_or_else(|| error("backup path is not UTF-8"))?;
    db.execute("VACUUM INTO ?1", [target]).map_err(error)?;
    eprintln!("Assignment migration recovery backup: {}", path.display());
    Ok(())
}

pub(super) fn check_priority(mover: &Mover) -> Result<(), Refusal> {
    if let Mover::Session { roles, .. } = mover
        && !roles.iter().any(|role| role == "project-manager")
    {
        return Err(IssueError::Release(
            "Only the project manager or user sets issue priority".into(),
        )
        .into());
    }
    Ok(())
}
