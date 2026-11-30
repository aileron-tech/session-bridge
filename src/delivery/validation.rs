use super::*;
use std::collections::BTreeSet;

pub fn validate(workflow: &Workflow, known_role: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut errors = Vec::new();
    if workflow.delivery.len() > 100 {
        errors.push("At most 100 delivery steps".into());
    }
    if workflow.delivery.iter().any(|s| s.required) && workflow.release_state().is_none() {
        errors.push("Required delivery steps need a release state".into());
    }
    let mut ids = BTreeSet::new();
    for step in &workflow.delivery {
        let error = |message: &str| format!("Delivery step {}: {message}", step.id);
        if step.assignee != crate::workflow::AssigneeField::Assigned {
            errors.push(error("use the current assigned field"));
        }
        if StateId::parse(&step.id).is_none() {
            errors.push(error("invalid id"));
        }
        if !ids.insert(&step.id) {
            errors.push(error("duplicate id"));
        }
        if !text_valid(&step.label, 100) || step.label.contains(['\n', '\t']) {
            errors.push(error("label must be a plain line of 1 to 100 characters"));
        }
        if !workflow.is_open(&step.state)
            || workflow.release_state() == Some(&step.state)
            || workflow.is_final(&step.state)
        {
            errors.push(error("state must be open, non-release and non-final"));
        }
        if step.depends_on.len() > 100 {
            errors.push(error("at most 100 dependencies"));
        }
        if step.roles.len() > 100
            || step.roles.iter().any(|r| {
                !text_valid(r, crate::workflow::ROLE_MAX)
                    || r.contains(['\n', '\t'])
                    || !known_role(r)
            })
        {
            errors.push(error("role must name a known role"));
        }
        for dependency in &step.depends_on {
            if !workflow
                .delivery
                .iter()
                .any(|s| &s.id == dependency && s.state == step.state)
            {
                errors.push(error("dependency must name a step in the same state"));
            }
        }
        if cycle(workflow, &step.id, &step.id, &mut BTreeSet::new()) {
            errors.push(error("dependency cycle"));
        }
        if step.required && bypasses(workflow, &step.state) {
            errors.push(error("a path to release bypasses its required state"));
        }
    }
    errors
}
fn cycle(workflow: &Workflow, start: &str, id: &str, seen: &mut BTreeSet<String>) -> bool {
    if !seen.insert(id.to_owned()) {
        return false;
    }
    workflow
        .delivery
        .iter()
        .find(|s| s.id == id)
        .is_some_and(|s| {
            s.depends_on
                .iter()
                .any(|dep| dep == start || cycle(workflow, start, dep, seen))
        })
}
fn bypasses(workflow: &Workflow, excluded: &StateId) -> bool {
    let (Some(start), Some(release)) = (workflow.start(), workflow.release_state()) else {
        return false;
    };
    let mut pending = vec![start];
    let mut seen = BTreeSet::new();
    while let Some(current) = pending.pop() {
        if current == excluded || !seen.insert(current) {
            continue;
        }
        if current == release {
            return true;
        }
        pending.extend(workflow.targets(current).into_iter().map(|(to, _)| to));
    }
    false
}
