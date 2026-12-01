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

/* REQ-060: AC-15 (A-1): the default workflow carries explicit phase assignment rules
and marks `released` as its release state (D-14). */
#[test]
fn the_default_workflow_assigns_each_delivery_phase() {
    let workflow = default_workflow();
    for (state, role) in workflow.states.iter().zip([
        Some("clarify"),
        Some("developer"),
        Some("reviewer"),
        Some("developer"),
        Some("qa"),
        Some("project-manager"),
        None,
    ]) {
        let expected = role
            .map(|role| vec![rule(AssigneeField::Assigned, &[role])])
            .unwrap_or_default();
        assert_eq!(state.rules, expected, "{}", state.id);
    }
    assert_eq!(workflow.release_state(), Some(&st(RELEASED)));
    assert!(validate(&workflow, &any_role).is_valid());
}

/* REQ-060: AC-20 (A-1, V-7): validation refuses a field ruled twice in a
state while allowing an assigned rule on the start state; an unknown role is a
warning; a second release mark, and a release mark on the start state, are
refused. */
#[test]
fn validation_checks_rules_and_the_release_mark() {
    let twice = ruled(
        REVIEW,
        vec![
            rule(AssigneeField::Assigned, &["reviewer"]),
            rule(AssigneeField::Assigned, &["architect"]),
        ],
    );
    assert_eq!(
        texts(&validate(&twice, &any_role).errors),
        ["State review: the rule for assigned is listed twice"]
    );
    let on_start = ruled(DEFINED, vec![rule(AssigneeField::Assigned, &[])]);
    assert!(validate(&on_start, &any_role).is_valid());
    let unknown = ruled(QA, vec![rule(AssigneeField::Assigned, &["tester"])]);
    let checked = validate(&unknown, &|r| r != "tester");
    assert!(checked.is_valid(), "{checked:?}");
    assert_eq!(
        texts(&checked.warnings),
        ["State qa: the rule for assigned: no role tester exists"]
    );
    let blank = ruled(QA, vec![rule(AssigneeField::Assigned, &[" "])]);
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

/* REQ-060: AC-20 (A-1, D-14): a workflow saved before rules existed loads
with no rules and no release mark; a rule naming an unknown field is
refused, naming it. */
#[test]
fn an_older_workflow_loads_without_rules_or_a_release_mark() {
    let mut saved = serde_json::to_value(default_workflow()).unwrap();
    for state in saved["states"].as_array_mut().unwrap() {
        state.as_object_mut().unwrap().remove("release");
        state.as_object_mut().unwrap().remove("rules");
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

/* REQ-060: AC-21 (A-1): a rule reads as the board and show_issue name it. */
#[test]
fn rules_read_as_field_and_roles() {
    assert_eq!(rule(AssigneeField::QaOwner, &["qa"]).item(), "qa_owner: qa");
    assert_eq!(
        rule(AssigneeField::Reviewer, &["reviewer", "architect"]).item(),
        "reviewer: reviewer, architect"
    );
    assert_eq!(rule(AssigneeField::Owner, &[]).item(), "owner: any session");
}

/* REQ-060: historical slots decode for migration but cannot enter a newly saved workflow. */
#[test]
fn legacy_slots_decode_but_new_validation_refuses_them() {
    for name in ["owner", "reviewer", "qa_owner"] {
        let field: AssigneeField = serde_json::from_value(serde_json::json!(name)).unwrap();
        let workflow = ruled(REVIEW, vec![rule(field, &["custom-review"])]);
        let checked = validate(&workflow, &any_role);
        assert_eq!(checked.errors.len(), 1);
        assert!(checked.errors[0].text.contains("use assigned"));
    }
    let custom = ruled(
        REVIEW,
        vec![rule(AssigneeField::Assigned, &["custom-review"])],
    );
    assert!(validate(&custom, &any_role).is_valid());
}

/* REQ-060: migration preserves custom constraints, intersects legacy roles and leaves ruleless states alone. */
#[test]
fn migration_intersects_constraints_without_changing_source() {
    let original = ruled(
        REVIEW,
        vec![
            rule(AssigneeField::Owner, &[]),
            rule(AssigneeField::Reviewer, &["architect", "reviewer"]),
            rule(AssigneeField::QaOwner, &["reviewer", "qa"]),
        ],
    );
    let migrated = migrate_assigned_rules(&original).unwrap();
    assert_eq!(
        migrated.states[2].rules,
        vec![rule(AssigneeField::Assigned, &["reviewer"])]
    );
    assert_eq!(original.states[2].rules.len(), 3);
    assert!(migrated.states[6].rules.is_empty());
    assert_eq!(migrated.transitions, original.transitions);
    assert_eq!(migrate_assigned_rules(&migrated).unwrap(), migrated);
    let disjoint = ruled(
        REVIEW,
        vec![
            rule(AssigneeField::Owner, &["developer"]),
            rule(AssigneeField::Reviewer, &["reviewer"]),
        ],
    );
    assert!(migrate_assigned_rules(&disjoint).is_err());
}

/* REQ-060: active delivery slots migrate on a clone, retaining the historical configuration. */
#[test]
fn migration_converts_delivery_slots_and_preserves_ruleless_workflows() {
    let mut original = default_workflow();
    for state in &mut original.states {
        state.rules.clear();
    }
    original.delivery.push(crate::delivery::Step {
        id: "review-check".into(),
        label: "Review".into(),
        state: st(REVIEW),
        roles: vec!["custom-review".into()],
        depends_on: Vec::new(),
        required: true,
        independent_of_owner: true,
        assignee: AssigneeField::Reviewer,
    });
    let migrated = migrate_assigned_rules(&original).unwrap();
    assert!(migrated.states.iter().all(|state| state.rules.is_empty()));
    assert_eq!(migrated.delivery[0].assignee, AssigneeField::Assigned);
    assert_eq!(original.delivery[0].assignee, AssigneeField::Reviewer);
    let mut expected_step = original.delivery[0].clone();
    expected_step.assignee = AssigneeField::Assigned;
    assert_eq!(migrated.delivery[0], expected_step);
    assert!(validate(&migrated, &any_role).is_valid());
}
