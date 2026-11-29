use super::states::*;
use super::*;

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn any_role(_: &str) -> bool {
    true
}
fn rule(field: AssigneeField, roles: &[&str]) -> AssignRule {
    AssignRule {
        field,
        roles: roles.iter().map(|r| (*r).to_owned()).collect(),
    }
}
/// The default workflow with `rules` on `state`.
fn ruled(state: &str, rules: Vec<AssignRule>) -> Workflow {
    let mut workflow = default_workflow();
    let at = workflow
        .states
        .iter()
        .position(|s| s.id.as_str() == state)
        .unwrap();
    workflow.states[at].rules = rules;
    workflow
}
fn texts(problems: &[Problem]) -> Vec<&str> {
    problems.iter().map(|p| p.text.as_str()).collect()
}

/* REQ-048: AC-15 (A-1): the default workflow carries no assignment rules
and marks `released` as its release state (D-14). */
#[test]
fn the_default_workflow_has_no_rules_and_releases_into_released() {
    let workflow = default_workflow();
    assert!(workflow.states.iter().all(|s| s.rules.is_empty()));
    assert_eq!(workflow.release_state(), Some(&st(RELEASED)));
    assert!(validate(&workflow, &any_role).is_valid());
}

/* REQ-048: AC-20 (A-1, V-7): validation refuses a field ruled twice in a
state and rules on the start state, each named; an unknown role is a
warning; a second release mark, and a release mark on the start state, are
refused. */
#[test]
fn validation_checks_rules_and_the_release_mark() {
    let twice = ruled(
        REVIEW,
        vec![
            rule(AssigneeField::Reviewer, &["reviewer"]),
            rule(AssigneeField::Reviewer, &["architect"]),
        ],
    );
    assert_eq!(
        texts(&validate(&twice, &any_role).errors),
        ["State review: the rule for reviewer is listed twice"]
    );
    let on_start = ruled(DEFINED, vec![rule(AssigneeField::Owner, &[])]);
    assert_eq!(
        texts(&validate(&on_start, &any_role).errors),
        ["State defined: the start state cannot carry assignment rules"]
    );
    let unknown = ruled(QA, vec![rule(AssigneeField::QaOwner, &["tester"])]);
    let checked = validate(&unknown, &|r| r == "qa");
    assert!(checked.is_valid(), "{checked:?}");
    assert_eq!(
        texts(&checked.warnings),
        ["State qa: the rule for qa_owner: no role tester exists"]
    );
    let blank = ruled(QA, vec![rule(AssigneeField::QaOwner, &[" "])]);
    assert_eq!(validate(&blank, &any_role).errors.len(), 1);

    let mut two = default_workflow();
    two.states[4].release = true;
    assert_eq!(two.states[4].id.as_str(), QA);
    assert_eq!(
        texts(&validate(&two, &any_role).errors),
        ["State released: only one state can be the release state"]
    );
    let mut on_start = default_workflow();
    on_start.states[5].release = false;
    on_start.states[0].release = true;
    assert_eq!(
        texts(&validate(&on_start, &any_role).errors),
        ["State defined: the start state cannot be the release state"]
    );
}

/* REQ-048: AC-20 (A-1, D-14): a workflow saved before rules existed loads
with no rules and no release mark; a rule naming an unknown field is
refused, naming it. */
#[test]
fn an_older_workflow_loads_without_rules_or_a_release_mark() {
    let mut saved = serde_json::to_value(default_workflow()).unwrap();
    for state in saved["states"].as_array_mut().unwrap() {
        state.as_object_mut().unwrap().remove("release");
    }
    assert!(!saved.to_string().contains("rules"));
    let loaded: Workflow = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded.release_state(), None);
    assert!(loaded.states.iter().all(|s| s.rules.is_empty()));

    let mut bad = serde_json::to_value(default_workflow()).unwrap();
    bad["states"][4]["rules"] = serde_json::json!([{"field": "tester", "roles": []}]);
    let refused = serde_json::from_value::<Workflow>(bad)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("tester"), "{refused}");
}

/* REQ-048: AC-21 (A-1): a rule reads as the board and show_issue name it. */
#[test]
fn rules_read_as_field_and_roles() {
    assert_eq!(rule(AssigneeField::QaOwner, &["qa"]).item(), "qa_owner: qa");
    assert_eq!(
        rule(AssigneeField::Reviewer, &["reviewer", "architect"]).item(),
        "reviewer: reviewer, architect"
    );
    assert_eq!(rule(AssigneeField::Owner, &[]).item(), "owner: any session");
}
