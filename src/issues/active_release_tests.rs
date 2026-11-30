use super::*;
use crate::issues::{Who, fields};

fn card(number: u32, state: ReleaseState, priority: i64) -> Issue {
    let context = fields::Context {
        exists: &|_| false,
        live: &|_| true,
    };
    let new = fields::NewIssue {
        title: format!("Release {number}"),
        ..fields::NewIssue::default()
    };
    let mut issue = fields::create(number, new, &state.id(), Who::User, 1, &context).unwrap();
    issue.kind = Kind::Release;
    issue.version = Some(Version::parse(&format!("0.{number}.0")).unwrap());
    issue.priority = priority;
    issue
}

/* REQ-060: the sole frozen release wins over planning priority and planning ties. */
#[test]
fn frozen_release_takes_precedence_over_planning() {
    let frozen = card(3, ReleaseState::Frozen, i64::MAX);
    let cards = vec![
        card(1, ReleaseState::Planning, i64::MIN),
        card(2, ReleaseState::Planning, i64::MIN),
        frozen.clone(),
    ];
    assert_eq!(active_release(&cards).unwrap(), Card::of(&frozen).unwrap());
}

/* REQ-060: lower numeric priority selects the planning release regardless of input order. */
#[test]
fn unique_lowest_priority_planning_release_is_active() {
    let first = card(1, ReleaseState::Planning, 20);
    let selected = card(2, ReleaseState::Planning, -3);
    let last = card(3, ReleaseState::Planning, 40);
    let expected = Card::of(&selected).unwrap();
    for cards in [
        vec![first.clone(), selected.clone(), last.clone()],
        vec![last.clone(), first.clone(), selected.clone()],
        vec![selected, last, first],
    ] {
        assert_eq!(active_release(&cards).unwrap(), expected);
    }
}

/* REQ-060: a tie only matters at the highest planning priority; it is never broken by id. */
#[test]
fn tied_highest_priority_requires_explicit_ordering() {
    let cards = vec![
        card(1, ReleaseState::Planning, 7),
        card(2, ReleaseState::Planning, 7),
        card(3, ReleaseState::Planning, 9),
    ];
    let error = active_release(&cards).unwrap_err();
    assert!(matches!(error, IssueError::Release(_)));
    let message = error.to_string();
    assert!(message.contains("priority 7"), "{message}");
    assert!(
        message.contains("#1") && message.contains("#2"),
        "{message}"
    );
    let mut cards = cards;
    cards[2].priority = 6;
    assert_eq!(active_release(&cards).unwrap().number, 3);
}

/* REQ-060: multiple frozen releases are an explicit conflict even with distinct priorities. */
#[test]
fn multiple_frozen_releases_refuse_selection() {
    let cards = vec![
        card(1, ReleaseState::Frozen, 1),
        card(2, ReleaseState::Frozen, 2),
    ];
    let error = active_release(&cards).unwrap_err();
    assert!(matches!(error, IssueError::Release(_)));
    let message = error.to_string();
    assert!(message.contains("frozen"), "{message}");
    assert!(
        message.contains("#1") && message.contains("#2"),
        "{message}"
    );
}

/* REQ-060: final releases and ordinary issues never occupy active-release selection. */
#[test]
fn final_releases_and_ordinary_issues_are_excluded() {
    let mut ordinary = card(1, ReleaseState::Frozen, i64::MIN);
    ordinary.kind = Kind::Issue;
    ordinary.version = None;
    let cards = vec![
        ordinary,
        card(2, ReleaseState::Released, i64::MIN),
        card(3, ReleaseState::Closed, i64::MIN),
        card(4, ReleaseState::Planning, i64::MAX),
    ];
    assert_eq!(active_release(&cards).unwrap().number, 4);
    assert!(matches!(
        active_release(&cards[..3]),
        Err(IssueError::Release(_))
    ));
}

/* REQ-060: no eligible release is explicit; selection never manufactures a default. */
#[test]
fn no_release_refuses_execution_selection() {
    let error = active_release(&[]).unwrap_err();
    assert!(matches!(error, IssueError::Release(_)));
    assert!(error.to_string().contains("No active release"));
}
