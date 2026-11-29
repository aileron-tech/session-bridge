//! A requirement's label (REQ-044 A-1, AC-25): its id and the numbers of
//! the issues that name it, `REQ-051 #6 #12`. Derived from the issues each
//! time it is shown, never stored, so it cannot drift from the links
//! (D-13). Pure.
use super::ReqId;
use std::collections::{BTreeMap, BTreeSet};

static NONE: BTreeSet<u32> = BTreeSet::new();

/// The issue numbers naming each requirement, from the project's issues.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Links(BTreeMap<ReqId, BTreeSet<u32>>);
impl Links {
    /// Each issue's number with the requirement ids it names; a text that
    /// is no id names nothing.
    pub fn from_issues<'a>(issues: impl IntoIterator<Item = (u32, &'a [String])>) -> Links {
        let mut links = BTreeMap::<ReqId, BTreeSet<u32>>::new();
        for (number, ids) in issues {
            for id in ids.iter().filter_map(|text| ReqId::parse(text).ok()) {
                links.entry(id).or_default().insert(number);
            }
        }
        Links(links)
    }
    /// The issues naming `id`, ascending; none when no issue names it.
    pub fn of(&self, id: ReqId) -> &BTreeSet<u32> {
        self.0.get(&id).unwrap_or(&NONE)
    }
}

/// `REQ-051 #6 #12`, numbers ascending; the bare id when no issue names it.
pub fn label(id: ReqId, numbers: &BTreeSet<u32>) -> String {
    let mut out = id.to_string();
    for n in numbers {
        out.push_str(&format!(" #{n}"));
    }
    out
}

/// Whether `text` is a label (`REQ-051 #6 #12`): an id, then one or more
/// ` #<number>`.
pub(super) fn label_id(text: &str) -> Option<ReqId> {
    let (head, tail) = text.split_once(" #")?;
    let numbers = tail
        .split(" #")
        .all(|n| !n.is_empty() && n.len() <= 9 && n.bytes().all(|b| b.is_ascii_digit()));
    if !numbers {
        return None;
    }
    ReqId::parse(head).ok()
}
