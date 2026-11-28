//! The issue fields and their limits (REQ-043, Data table): a value out of
//! range is refused naming the field and the limit; text is never silently
//! changed. Pure.
use super::{Change, ChangeKind, Issue, IssueError, State, Who};

pub const TITLE_MAX: usize = 200;
pub const CRITERIA_MAX: usize = 20;
pub const CRITERION_MAX: usize = 500;
pub const LINE_MAX: usize = 500;
pub const LONG_MAX: usize = 4000;
pub const REQUIREMENTS_MAX: usize = 20;
pub const NAME_MAX: usize = 200;
pub const COMMIT_MAX: usize = 200;

/// A new issue as a caller asks for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewIssue {
    pub title: String,
    pub criteria: Vec<String>,
    pub owner: Option<String>,
    pub reviewer: Option<String>,
    pub qa_owner: Option<String>,
    pub next_step: String,
    pub blocker: String,
    pub waits_for: Option<u32>,
    pub requirements: Vec<String>,
    pub priority: Option<i64>,
    pub note: String,
}

/// An edit: each field given is replaced; `Some(None)` clears a session
/// field or `waits_for`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edit {
    pub title: Option<String>,
    pub criteria: Option<Vec<String>>,
    pub owner: Option<Option<String>>,
    pub reviewer: Option<Option<String>>,
    pub qa_owner: Option<Option<String>>,
    pub next_step: Option<String>,
    pub blocker: Option<String>,
    pub waits_for: Option<Option<u32>>,
    pub requirements: Option<Vec<String>>,
    pub priority: Option<i64>,
    pub note: String,
}
impl Edit {
    pub fn is_empty(&self) -> bool {
        Edit {
            note: String::new(),
            ..self.clone()
        } == Edit::default()
    }
}

/// What the store knows when a change is checked: whether an issue number
/// exists in this project, and whether a name is a live session of it.
pub struct Context<'a> {
    pub exists: &'a dyn Fn(u32) -> bool,
    pub live: &'a dyn Fn(&str) -> bool,
}

/// Unicode format characters (general category Cf).
fn is_format(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}
fn field(field: &'static str, limit: impl Into<String>) -> IssueError {
    IssueError::Field {
        field,
        limit: limit.into(),
    }
}
/// Refuses control and format characters; `multiline` allows tabs and line
/// breaks.
fn check_chars(name: &'static str, text: &str, multiline: bool) -> Result<(), IssueError> {
    let bad = |c: char| {
        let allowed = multiline && matches!(c, '\t' | '\n' | '\r');
        !allowed && (c.is_control() || is_format(c))
    };
    if text.chars().any(bad) {
        return Err(field(
            name,
            if multiline {
                "no control or format characters except tabs and line breaks"
            } else {
                "no control or format characters"
            },
        ));
    }
    Ok(())
}
/// One line of 0..`max` characters.
pub fn check_line(name: &'static str, text: &str, max: usize) -> Result<(), IssueError> {
    check_chars(name, text, false)?;
    if text.chars().count() > max {
        return Err(field(name, format!("at most {max} characters")));
    }
    Ok(())
}
/// A note or evidence: 0..4000 characters, tabs and line breaks allowed.
pub fn check_long_text(name: &'static str, text: &str) -> Result<(), IssueError> {
    check_chars(name, text, true)?;
    if text.chars().count() > LONG_MAX {
        return Err(field(name, format!("at most {LONG_MAX} characters")));
    }
    Ok(())
}
/// A title: 1..200 characters after trim; stored trimmed.
pub fn check_title(title: &str) -> Result<String, IssueError> {
    check_chars("title", title, false)?;
    let trimmed = title.trim();
    let n = trimmed.chars().count();
    if n == 0 || n > TITLE_MAX {
        return Err(field("title", format!("1 to {TITLE_MAX} characters")));
    }
    Ok(trimmed.to_owned())
}
pub fn check_criteria(criteria: &[String]) -> Result<(), IssueError> {
    if criteria.len() > CRITERIA_MAX {
        return Err(field(
            "acceptance criteria",
            format!("at most {CRITERIA_MAX} items"),
        ));
    }
    for item in criteria {
        check_chars("acceptance criteria", item, true)?;
        let n = item.chars().count();
        if item.trim().is_empty() || n > CRITERION_MAX {
            return Err(field(
                "acceptance criteria",
                format!("each item 1 to {CRITERION_MAX} characters"),
            ));
        }
    }
    Ok(())
}
/// A requirement id: `REQ-` and three or more digits.
pub fn is_requirement(id: &str) -> bool {
    id.strip_prefix("REQ-")
        .is_some_and(|d| d.len() >= 3 && d.bytes().all(|b| b.is_ascii_digit()))
}
pub fn check_requirements(ids: &[String]) -> Result<(), IssueError> {
    if ids.len() > REQUIREMENTS_MAX {
        return Err(field(
            "requirements",
            format!("at most {REQUIREMENTS_MAX} ids"),
        ));
    }
    for (i, id) in ids.iter().enumerate() {
        if !is_requirement(id) {
            return Err(field(
                "requirements",
                "ids of the form REQ-<3 or more digits>",
            ));
        }
        if ids[..i].contains(id) {
            return Err(field("requirements", "no duplicates"));
        }
    }
    Ok(())
}
/// A session field: a live session of the project, by name, or empty.
fn check_session(
    name: &'static str,
    value: &Option<String>,
    context: &Context,
) -> Result<(), IssueError> {
    let Some(value) = value else {
        return Ok(());
    };
    check_line(name, value, NAME_MAX)?;
    if value.is_empty() {
        return Err(field(name, "a session name, or none"));
    }
    if !(context.live)(value) {
        return Err(field(name, "a live session of this project"));
    }
    Ok(())
}
fn check_waits_for(
    number: u32,
    waits_for: Option<u32>,
    context: &Context,
) -> Result<(), IssueError> {
    match waits_for {
        Some(n) if n == number => Err(IssueError::WaitsForItself(n)),
        Some(n) if !(context.exists)(n) => Err(IssueError::NotFound(n)),
        _ => Ok(()),
    }
}

/// Issue `number` created from `new` (AC-1, AC-5), with its create entry.
pub fn create(
    number: u32,
    new: NewIssue,
    who: Who,
    at: u64,
    context: &Context,
) -> Result<Issue, IssueError> {
    let title = check_title(&new.title)?;
    check_criteria(&new.criteria)?;
    for (name, value) in [
        ("owner", &new.owner),
        ("reviewer", &new.reviewer),
        ("qa owner", &new.qa_owner),
    ] {
        check_session(name, value, context)?;
    }
    check_line("next step", &new.next_step, LINE_MAX)?;
    check_line("blocker", &new.blocker, LINE_MAX)?;
    check_waits_for(number, new.waits_for, context)?;
    check_requirements(&new.requirements)?;
    check_long_text("note", &new.note)?;
    Ok(Issue {
        number,
        title,
        criteria: new.criteria,
        state: State::Defined,
        owner: new.owner,
        reviewer: new.reviewer,
        qa_owner: new.qa_owner,
        next_step: new.next_step,
        blocker: new.blocker,
        waits_for: new.waits_for,
        requirements: new.requirements,
        priority: new.priority.unwrap_or(i64::from(number)),
        created_at: at,
        updated_at: at,
        history: vec![Change {
            at,
            who,
            kind: ChangeKind::Create,
            from: None,
            to: Some(State::Defined),
            result: None,
            note: new.note,
            evidence: String::new(),
            commit: String::new(),
        }],
    })
}

/// The issue after `edit`, with its edit entry (AC-4, AC-5, AC-13).
pub fn edit(
    issue: &Issue,
    edit: Edit,
    who: Who,
    at: u64,
    context: &Context,
) -> Result<Issue, IssueError> {
    if edit.is_empty() {
        return Err(field("edit", "at least one field to change"));
    }
    let mut next = issue.clone();
    if let Some(title) = &edit.title {
        next.title = check_title(title)?;
    }
    if let Some(criteria) = edit.criteria {
        check_criteria(&criteria)?;
        next.criteria = criteria;
    }
    for (name, value, slot) in [
        ("owner", edit.owner, &mut next.owner),
        ("reviewer", edit.reviewer, &mut next.reviewer),
        ("qa owner", edit.qa_owner, &mut next.qa_owner),
    ] {
        if let Some(value) = value {
            check_session(name, &value, context)?;
            *slot = value;
        }
    }
    if let Some(next_step) = edit.next_step {
        check_line("next step", &next_step, LINE_MAX)?;
        next.next_step = next_step;
    }
    if let Some(blocker) = edit.blocker {
        check_line("blocker", &blocker, LINE_MAX)?;
        next.blocker = blocker;
    }
    if let Some(waits_for) = edit.waits_for {
        check_waits_for(issue.number, waits_for, context)?;
        next.waits_for = waits_for;
    }
    if let Some(requirements) = edit.requirements {
        check_requirements(&requirements)?;
        next.requirements = requirements;
    }
    if let Some(priority) = edit.priority {
        next.priority = priority;
    }
    check_long_text("note", &edit.note)?;
    next.updated_at = at;
    next.history.push(Change {
        at,
        who,
        kind: ChangeKind::Edit,
        from: None,
        to: None,
        result: None,
        note: edit.note,
        evidence: String::new(),
        commit: String::new(),
    });
    Ok(next)
}
