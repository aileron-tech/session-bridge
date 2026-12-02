//! Who a channel post reaches (REQ-020): `@channel` names every session of
//! the project, `@name` one session by its name, spaces included. Pure.
use std::collections::HashSet;
use thiserror::Error;
use unicase::UniCase;

/// A session of the channel, as mentions name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub session_id: String,
    pub name: String,
    /// The role assigned to this session (REQ-026), if any.
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MentionError {
    #[error("#{0} has no live sessions")]
    EmptyChannel(String),
    #[error("Mention @channel or a session (@name) to post in #{0}")]
    NoMention(String),
    #[error("No session or role holder named @{name} in #{channel}")]
    Unknown { name: String, channel: String },
    #[error("Several sessions in #{channel} are named @{name}; message them directly")]
    Ambiguous { name: String, channel: String },
    #[error(
        "The default recipient @{name} is not live in #{channel}; mention someone or change the default"
    )]
    DefaultGone { name: String, channel: String },
}

/// The names mentioned in `text`: `@` at the start or after a character that
/// cannot end a word (so `me@example.com` is not a mention), followed by
/// letters, digits, `.`, `_` or `-`; a trailing `.` or `-` ends the sentence.
pub fn mentioned(text: &str) -> Vec<String> {
    mentioned_in(text, &[])
}

/// A character of a name under the word rule.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// Whether a name may end before `after`: at the end of the text, or before
/// a character that cannot continue a name. A `.` or `-` continues a name
/// only when a name character follows it ("@dev." ends a sentence).
fn ends_name(after: &str) -> bool {
    let mut chars = after.chars();
    match chars.next() {
        None => true,
        Some('.' | '-') => !chars.next().is_some_and(is_word),
        Some(c) => !is_word(c),
    }
}

/// The names mentioned in `text`, with `known` names (the channel's session
/// names and roles, REQ-020, REQ-026) read first: at each mention start, the
/// longest known name the text continues with, compared case-insensitively,
/// spaces included, where the name may end; otherwise the word rule of
/// [`mentioned`]. Each name as the text spells it.
pub fn mentioned_in(text: &str, known: &[&str]) -> Vec<String> {
    let known: HashSet<String> = known
        .iter()
        .filter(|k| !k.is_empty())
        .map(|k| UniCase::new(k).to_folded_case())
        .collect();
    let max_chars = known.iter().map(|k| k.chars().count()).max().unwrap_or(0);
    let mut out = Vec::new();
    let mut previous: Option<char> = None;
    for (at, c) in text.char_indices() {
        let starts = c == '@' && !previous.is_some_and(|p| p.is_alphanumeric() || p == '_');
        previous = Some(c);
        if !starts {
            continue;
        }
        let rest = &text[at + 1..];
        // Case folding can expand a character or change its byte length.
        // Walk original character boundaries; folding never removes a character.
        let found = rest
            .char_indices()
            .take(max_chars)
            .filter_map(|(at, c)| {
                let end = at + c.len_utf8();
                let spelled = &rest[..end];
                (ends_name(&rest[end..]) && known.contains(&UniCase::new(spelled).to_folded_case()))
                    .then_some(spelled)
            })
            .last();
        let name = found.unwrap_or_else(|| {
            let end = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
            rest[..end].trim_end_matches(['.', '-'])
        });
        if !name.is_empty() {
            out.push(name.to_owned());
        }
    }
    out
}

/// The name a post without a mention goes to (REQ-024, #28 R-4a): the
/// channel's default recipient when the user set one (a gone one is then
/// refused, never replaced), else the session that holds root, else none
/// (the post must mention someone). Never `master`, `lead` or the first name.
pub fn default_for<'a>(chosen: Option<&'a str>, root: Option<&'a str>) -> Option<&'a str> {
    chosen.or(root)
}

/// Session IDs the post reaches, in member order, without duplicates. A post
/// without a mention goes to the channel's default recipient (REQ-024), if set.
pub fn resolve(
    text: &str,
    members: &[Member],
    channel: &str,
    default: Option<&str>,
) -> Result<Vec<String>, MentionError> {
    if members.is_empty() {
        return Err(MentionError::EmptyChannel(channel.into()));
    }
    let known: Vec<&str> = std::iter::once("channel")
        .chain(members.iter().map(|m| m.name.as_str()))
        .chain(members.iter().filter_map(|m| m.role.as_deref()))
        .collect();
    let mut names = mentioned_in(text, &known);
    if names.is_empty() {
        let Some(default) = default else {
            return Err(MentionError::NoMention(channel.into()));
        };
        let known = |m: &Member| {
            unicase::eq(m.name.as_str(), default)
                || m.role.as_deref().is_some_and(|r| unicase::eq(r, default))
        };
        if !members.iter().any(known) {
            return Err(MentionError::DefaultGone {
                name: default.into(),
                channel: channel.into(),
            });
        }
        names.push(default.into());
    }
    let mut reached = vec![false; members.len()];
    for name in &names {
        if name.eq_ignore_ascii_case("channel") {
            reached.fill(true);
            continue;
        }
        let matches: Vec<usize> = members
            .iter()
            .enumerate()
            .filter(|(_, m)| unicase::eq(m.name.as_str(), name.as_str()))
            .map(|(i, _)| i)
            .collect();
        match matches.as_slice() {
            [] => {
                // No session has this name: it may be a role (REQ-026).
                let holders: Vec<usize> = members
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| {
                        m.role
                            .as_deref()
                            .is_some_and(|r| unicase::eq(r, name.as_str()))
                    })
                    .map(|(i, _)| i)
                    .collect();
                if holders.is_empty() {
                    return Err(MentionError::Unknown {
                        name: name.clone(),
                        channel: channel.into(),
                    });
                }
                for i in holders {
                    reached[i] = true;
                }
            }
            [one] => reached[*one] = true,
            _ => {
                return Err(MentionError::Ambiguous {
                    name: name.clone(),
                    channel: channel.into(),
                });
            }
        }
    }
    Ok(members
        .iter()
        .zip(reached)
        .filter(|(_, r)| *r)
        .map(|(m, _)| m.session_id.clone())
        .collect())
}

#[cfg(test)]
#[path = "mentions_tests.rs"]
mod tests;
