//! Linking a requirement to issues (REQ-044 AC-12), written on the issues:
//! every edit is checked before anything is written, and a failure part way
//! is reported step by step, never retried. Each edit itself is applied to
//! the issue as it is when written (`IssueStore::link_requirement`), so a
//! link made meanwhile is kept. Pure.
use crate::{
    issues::{
        Issue,
        fields::{check_long_text, check_requirements},
    },
    requirements::ReqId,
};

/// One issue's edit: the issue, and whether the link is added or removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LinkEdit {
    pub number: u32,
    pub adding: bool,
}

/// The edits linking `id` to `add` and unlinking it from `remove`, checked
/// with the issues' own field rules on the issues as read now (the note
/// too); an issue already as asked needs none.
pub(super) fn plan_links(
    issues: &[Issue],
    id: ReqId,
    add: &[u32],
    remove: &[u32],
    note: &str,
) -> Result<Vec<LinkEdit>, String> {
    if !add.is_empty() || !remove.is_empty() {
        // The longest form the issues record.
        check_long_text("note", &link_note(id, false, note)).map_err(|e| format!("issues: {e}"))?;
    }
    let id = id.to_string();
    let mut edits: Vec<LinkEdit> = Vec::new();
    for (number, adding) in add
        .iter()
        .map(|n| (*n, true))
        .chain(remove.iter().map(|n| (*n, false)))
    {
        if edits.iter().any(|e| e.number == number) || (adding && remove.contains(&number)) {
            return Err(format!(
                "issues: #{number} is named twice; link or unlink it once"
            ));
        }
        let issue = issues
            .iter()
            .find(|i| i.number == number)
            .ok_or_else(|| format!("issues: #{number} not found"))?;
        let mut requirements = issue.requirements.clone();
        if adding && !requirements.contains(&id) {
            requirements.push(id.clone());
        } else if !adding {
            requirements.retain(|r| *r != id);
        }
        if requirements == issue.requirements {
            continue;
        }
        check_requirements(&requirements).map_err(|e| format!("issues: #{number}: {e}"))?;
        edits.push(LinkEdit { number, adding });
    }
    Ok(edits)
}

/// The note an issue's history records for a link: always the requirement,
/// then the caller's note if any.
pub(super) fn link_note(id: ReqId, adding: bool, note: &str) -> String {
    let verb = if adding { "links" } else { "unlinks" };
    match note.trim() {
        "" => format!("{verb} {id}"),
        note => format!("{verb} {id}: {note}"),
    }
}

/// What happened to one planned edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LinkOutcome {
    Done(LinkEdit),
    Failed(LinkEdit, String),
    NotTried(LinkEdit),
}

/// What happened to the requirement itself before its links were written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Written {
    Created,
    Updated,
    Unchanged,
}

/// The reply when an edit failed after `id` (and the edits before it) were
/// written: each step, so the caller knows what to check before any retry.
pub(super) fn link_report(id: ReqId, written: Written, outcomes: &[LinkOutcome]) -> String {
    let verb = |e: &LinkEdit| if e.adding { "linked" } else { "unlinked" };
    let first = match written {
        Written::Created => "created",
        Written::Updated => "updated",
        Written::Unchanged => "unchanged",
    };
    let mut steps = vec![format!("{id} {first}")];
    for outcome in outcomes {
        steps.push(match outcome {
            LinkOutcome::Done(e) => format!("#{} {}", e.number, verb(e)),
            LinkOutcome::Failed(e, why) => format!("#{} not {}: {why}", e.number, verb(e)),
            LinkOutcome::NotTried(e) => format!("#{} not tried", e.number),
        });
    }
    format!(
        "{}. Nothing else was changed; check the issues before trying again.",
        steps.join("; ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issues::fields::REQUIREMENTS_MAX;

    fn issue(number: u32, requirements: &[&str]) -> Issue {
        Issue {
            number,
            title: format!("Issue {number}"),
            criteria: vec![],
            state: crate::workflow::StateId::parse("defined").unwrap(),
            assigned: None,
            assignment_history: Vec::new(),
            authorship: Vec::new(),
            owner: None,
            reviewer: None,
            qa_owner: None,
            next_step: String::new(),
            blocker: String::new(),
            waits_for: None,
            requirements: requirements.iter().map(|r| (*r).to_owned()).collect(),
            priority: 0,
            created_at: 0,
            updated_at: 0,
            history: vec![],
            kind: Default::default(),
            version: None,
            release: None,
        }
    }
    fn id(n: u32) -> ReqId {
        ReqId::parse(&format!("REQ-{n:03}")).unwrap()
    }

    /* REQ-044: AC-12, every issue edit of a link is checked with the issues'
    own field rules before anything is written: a missing issue, an issue
    named twice, an issue already at its 20 requirements, or a note the
    issues refuse, and an issue already as asked needs no edit. */
    #[test]
    fn links_are_checked_before_anything_is_written() {
        let full: Vec<String> = (1..=REQUIREMENTS_MAX as u32)
            .map(|n| format!("REQ-{:03}", n + 100))
            .collect();
        let full: Vec<&str> = full.iter().map(String::as_str).collect();
        let issues = [issue(1, &[]), issue(2, &["REQ-007"]), issue(3, &full)];
        assert_eq!(
            plan_links(&issues, id(7), &[1, 2], &[], "").unwrap(),
            [LinkEdit {
                number: 1,
                adding: true,
            }]
        );
        assert_eq!(
            plan_links(&issues, id(7), &[], &[2], "").unwrap(),
            [LinkEdit {
                number: 2,
                adding: false,
            }]
        );
        assert_eq!(
            plan_links(&issues, id(7), &[1, 9], &[], "").unwrap_err(),
            "issues: #9 not found"
        );
        assert!(
            plan_links(&issues, id(7), &[1], &[1], "")
                .unwrap_err()
                .contains("#1 is named twice")
        );
        assert!(
            plan_links(&issues, id(7), &[1, 1], &[], "")
                .unwrap_err()
                .contains("#1 is named twice")
        );
        assert!(
            plan_links(&issues, id(7), &[1], &[], "bad\u{7}note")
                .unwrap_err()
                .starts_with("issues: note:")
        );
        let refused = plan_links(&issues, id(7), &[1, 3], &[], "").unwrap_err();
        assert!(
            refused.starts_with("issues: #3: ") && refused.contains("at most 20"),
            "{refused}"
        );
    }

    /* REQ-044: AC-12, an issue's history names the linked requirement even
    when the caller gives its own note. */
    #[test]
    fn the_issue_history_names_the_requirement() {
        assert_eq!(link_note(id(44), true, ""), "links REQ-044");
        assert_eq!(link_note(id(44), false, " link "), "unlinks REQ-044: link");
    }

    /* REQ-044: AC-12, AC-29: a link that fails after the requirement (created
    or updated) and earlier links were written is reported step by step, so
    nothing is retried blindly. */
    #[test]
    fn a_failure_part_way_names_each_step() {
        let edit = |number, adding| LinkEdit { number, adding };
        let outcomes = [
            LinkOutcome::Done(edit(12, true)),
            LinkOutcome::Failed(
                edit(14, true),
                "issues.db is locked by another program".into(),
            ),
            LinkOutcome::NotTried(edit(15, false)),
        ];
        assert_eq!(
            link_report(id(45), Written::Updated, &outcomes),
            "REQ-045 updated; #12 linked; #14 not linked: issues.db is locked by another program; #15 not tried. Nothing else was changed; check the issues before trying again."
        );
        assert!(
            link_report(id(45), Written::Unchanged, &outcomes[1..])
                .starts_with("REQ-045 unchanged; #14 not linked")
        );
        assert!(
            link_report(id(46), Written::Created, &outcomes[..1])
                .starts_with("REQ-046 created; #12 linked.")
        );
    }
}
