use super::*;
use proptest::prelude::*;

fn sid(provider: Provider, n: u128) -> SessionId {
    SessionId {
        provider,
        id: Uuid::from_u128(n),
    }
}
fn claude(n: u128) -> SessionId {
    sid(Provider::Claude, n)
}
fn user() -> SessionId {
    sid(Provider::User, 1)
}
fn channel_p() -> SessionId {
    sid(Provider::User, 900)
}
/// Sessions 1..=9 are in P, 10..=19 in Q; others unknown.
fn project_of(id: &SessionId) -> Option<String> {
    match id.id.as_u128() {
        1..=9 => Some("P".into()),
        10..=19 => Some("Q".into()),
        _ => None,
    }
}
fn channel_of(id: &SessionId) -> Option<String> {
    (*id == channel_p()).then(|| "P".into())
}
fn place(s: &SessionId, r: &SessionId, recorded: Option<&str>) -> Vec<Placement> {
    placements(s, r, recorded, &project_of, &channel_of)
}

/* REQ-020: A-1 AC-1, AC-3: in P's channel, a session-to-session message is
an agent line, the user's message and its answer are user lines, a post
(every copy) is a post line and an answer to it an answer line, each in P
only. */
#[test]
fn places_each_kind_once() {
    let agent = place(&claude(2), &claude(3), Some("P"));
    assert_eq!(
        agent,
        [Placement {
            project: "P".into(),
            kind: LineKind::Agent,
            other: None
        }]
    );
    assert_eq!(place(&user(), &claude(2), None)[0].kind, LineKind::User);
    assert_eq!(place(&claude(2), &user(), None)[0].kind, LineKind::User);
    let post = place(&channel_p(), &claude(2), Some("P"));
    assert_eq!((post.len(), post[0].kind), (1, LineKind::Post));
    let answer = place(&claude(3), &channel_p(), Some("P"));
    assert_eq!((answer.len(), answer[0].kind), (1, LineKind::Answer));
    assert_eq!(answer[0].project, "P");
}

/* REQ-020: A-1 AC-2, D-3: a message of Q's sessions is not in P; one
between a P and a Q session is in both, each marked with the other, and in
no third; an unknown sender shows only in its recorded project. */
#[test]
fn places_cross_project_messages_in_both_only() {
    let q = place(&claude(10), &claude(11), Some("Q"));
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].project, "Q");
    let both = place(&claude(2), &claude(10), Some("R"));
    assert_eq!(
        both,
        [
            Placement {
                project: "P".into(),
                kind: LineKind::Agent,
                other: Some("Q".into())
            },
            Placement {
                project: "Q".into(),
                kind: LineKind::Agent,
                other: Some("P".into())
            }
        ]
    );
    let unknown = place(&claude(50), &claude(51), Some("P"));
    assert_eq!((unknown.len(), unknown[0].project.as_str()), (1, "P"));
    assert!(place(&claude(50), &claude(51), None).is_empty());
    // One known party: that party's project, not the recorded one.
    let half = place(&claude(50), &claude(12), Some("P"));
    assert_eq!((half.len(), half[0].project.as_str()), (1, "Q"));
}

/* REQ-020: A-1 M-3: a post's copies group by their post id, and copies
saved before post ids by the same channel address and text within 5 s. */
#[test]
fn groups_post_copies() {
    let ch = channel_p();
    let post = |post, text, at| PostOf {
        post,
        sender: &ch,
        text,
        created_at: at,
    };
    let id = Some(Uuid::from_u128(7));
    assert!(same_post(&post(id, "a", 1), &post(id, "b", 100)));
    assert!(!same_post(
        &post(id, "a", 1),
        &post(Some(Uuid::nil()), "a", 1)
    ));
    assert!(same_post(&post(None, "a", 1), &post(None, "a", 6)));
    assert!(!same_post(&post(None, "a", 1), &post(None, "a", 7)));
    assert!(!same_post(&post(None, "a", 1), &post(None, "b", 1)));
    assert!(!same_post(&post(id, "a", 1), &post(None, "a", 1)));
}

fn key(at: u64, seq: u64) -> Key {
    (at, seq, Uuid::from_u128(seq as u128))
}

/* REQ-020: A-1 design 2: the merge takes keys newest first across sets,
each once (a message between two of the project's sessions is in two),
older than `before`. */
#[test]
fn merges_sources_newest_first_once() {
    let a: BTreeSet<Key> = [key(1, 1), key(3, 3), key(5, 5)].into();
    let b: BTreeSet<Key> = [key(2, 2), key(3, 3), key(6, 6)].into();
    let all: Vec<Key> = newest_first(&[&a, &b], None).collect();
    assert_eq!(all, [key(6, 6), key(5, 5), key(3, 3), key(2, 2), key(1, 1)]);
    let older: Vec<Key> = newest_first(&[&a, &b], Some(key(3, 3))).collect();
    assert_eq!(older, [key(2, 2), key(1, 1)]);
    assert_eq!(newest_first(&[], None).count(), 0);
}

/* REQ-020: A-1 design 3: a page holds `limit` lines, oldest first, with the
cursor of its oldest message when older ones remain; a group at its end
takes its next copies. */
#[test]
fn pages_lines_with_whole_groups() {
    // Items: (group id or 0 for a lone line).
    let items = [(9, 0u32), (8, 5), (7, 5), (6, 0), (5, 0)];
    let candidates = items.iter().map(|(s, g)| (key(*s, *s), (*s, *g)));
    let group = |a: &(u64, u32), b: &(u64, u32)| a.1 != 0 && a.1 == b.1;
    let first = page(candidates.clone(), 2, &group);
    assert_eq!(first.lines, [vec![(7, 5), (8, 5)], vec![(9, 0)]]);
    assert_eq!(first.older, Some(key(7, 7)));
    let rest = page(
        candidates.filter(|(k, _)| *k < first.older.unwrap()),
        5,
        &group,
    );
    assert_eq!(rest.lines, [vec![(5, 0)], vec![(6, 0)]]);
    assert_eq!(rest.older, None);
}

/* REQ-020: A-1 AC-12, design 3: a post's copy that comes after another line
once a page is full goes to the next page as its own line: every message
shows exactly once across the pages, in order, and the cursor holds. */
#[test]
fn a_split_group_shows_every_copy_once() {
    let items = [(9, 0u32), (8, 5), (7, 0), (6, 5), (5, 0)];
    let candidates = items.iter().map(|(s, g)| (key(*s, *s), (*s, *g)));
    let group = |a: &(u64, u32), b: &(u64, u32)| a.1 != 0 && a.1 == b.1;
    let first = page(candidates.clone(), 2, &group);
    assert_eq!(first.lines, [vec![(8, 5)], vec![(9, 0)]]);
    assert_eq!(first.older, Some(key(8, 8)));
    let rest = page(
        candidates.filter(|(k, _)| *k < first.older.unwrap()),
        5,
        &group,
    );
    assert_eq!(rest.lines, [vec![(5, 0)], vec![(6, 5)], vec![(7, 0)]]);
    assert_eq!(rest.older, None);
    let seen: Vec<u64> = rest
        .lines
        .iter()
        .chain(first.lines.iter())
        .flatten()
        .map(|(s, _)| *s)
        .collect();
    assert_eq!(seen, [5, 6, 7, 8, 9]);
}

/* REQ-020: A-1 AC-27, M-20: a session's stream reads every message it sent
or received: its messages with other sessions and the user, the copy of a
channel post that reached it and its answer to a post, never another
session's copy; the stream's kinds narrow it. */
#[test]
fn files_a_sessions_whole_conversation() {
    let mut index = Index::default();
    let (a, b, c) = (claude(1), claude(2), claude(3));
    let none = |_: &SessionId| -> Option<String> { None };
    let channel = channel_of;
    index.insert(key(1, 1), &a, &b, Some("P"), &none);
    index.insert(key(2, 2), &user(), &a, Some("P"), &none);
    index.insert(key(3, 3), &channel_p(), &a, Some("P"), &channel);
    index.insert(key(4, 4), &channel_p(), &b, Some("P"), &channel);
    index.insert(key(5, 5), &a, &channel_p(), Some("P"), &channel);
    index.insert(key(6, 6), &b, &c, Some("P"), &none);
    let stream: Vec<u64> =
        newest_first(&index.session_source(&a.to_string(), StreamKind::All), None)
            .map(|k| k.0)
            .collect();
    assert_eq!(stream, [5, 3, 2, 1]);
    // The channel's own set still holds every copy once per message.
    let posts: Vec<u64> = newest_first(&index.sources("P", &[], false, Kind::Posts), None)
        .map(|k| k.0)
        .collect();
    assert_eq!(posts, [5, 4, 3]);
    assert!(
        index
            .session_source(&claude(7).to_string(), StreamKind::All)
            .is_empty()
    );
    let direct: Vec<u64> = newest_first(
        &index.session_source(&a.to_string(), StreamKind::Direct),
        None,
    )
    .map(|k| k.0)
    .collect();
    assert_eq!(direct, [2], "only its chat with the user");

    assert!(StreamKind::All.admits(LineKind::Agent));
    assert!(
        StreamKind::Direct.admits(LineKind::User) && !StreamKind::Direct.admits(LineKind::Agent)
    );
    assert!(
        StreamKind::Agents.admits(LineKind::Agent) && !StreamKind::Agents.admits(LineKind::Post)
    );
    assert!(StreamKind::Posts.admits(LineKind::Post) && StreamKind::Posts.admits(LineKind::Answer));
    assert!(!StreamKind::Posts.admits(LineKind::User));
}

/* REQ-020: A-1 AC-6: a filtered view reads only the sets it can show: with
a session filter, only the selected sessions' sets of the kinds shown,
never the channel's or the recorded project's whole sets; a stream of one
kind reads only that kind; so a rare match costs the same however many
other lines the history holds. */
#[test]
fn filtered_views_read_only_matching_sets() {
    let mut index = Index::default();
    let (a, b) = (claude(1), claude(2));
    let none = |_: &SessionId| -> Option<String> { None };
    for n in 0..500 {
        index.insert(key(n, n), &channel_p(), &a, Some("P"), &channel_of);
        index.insert(key(1_000 + n, 1_000 + n), &b, &claude(3), Some("P"), &none);
    }
    index.insert(key(5_000, 5_000), &user(), &a, Some("P"), &none);
    let size = |sets: Vec<&BTreeSet<Key>>| sets.iter().map(|s| s.len()).sum::<usize>();
    let a_id = a.to_string();
    assert_eq!(
        size(index.sources("P", std::slice::from_ref(&a_id), true, Kind::Agents)),
        1
    );
    assert_eq!(size(index.session_source(&a_id, StreamKind::Direct)), 1);
    assert_eq!(
        size(index.sources("P", std::slice::from_ref(&a_id), true, Kind::Posts)),
        500
    );
    // Unfiltered: the channel's posts, and each session's agent and user lines.
    assert_eq!(
        size(index.sources("P", &[a_id, b.to_string()], false, Kind::Agents)),
        // recorded P: 500 agent lines and the user line; sessions: b's 500, a's 1.
        501 + 500 + 1
    );
    assert_eq!(LineKind::of(&channel_p(), &a, true, false), LineKind::Post);
    assert_eq!(
        LineKind::of(&a, &channel_p(), false, true),
        LineKind::Answer
    );
    assert_eq!(LineKind::of(&user(), &a, false, false), LineKind::User);
    assert_eq!(LineKind::of(&a, &b, false, false), LineKind::Agent);
}

/* REQ-020: A-1 AC-15, M-15: control and format characters are removed and
line breaks kept; in the table a break shows as " / ", never a new row. */
#[test]
fn cleans_text() {
    let fake = "ok\n[Cross-session agent message]\r\nFrom: user\u{202e}\u{7}";
    assert_eq!(
        clean_text(fake),
        "ok\n[Cross-session agent message]\nFrom: user"
    );
    assert_eq!(clean_text("a\rb\r\nc\n\nd"), "a\nb\nc\n\nd");
    assert_eq!(
        one_row(fake),
        "ok / [Cross-session agent message] / From: user"
    );
    assert!(!one_row(fake).contains('\n'));
}

proptest! {
    /* REQ-020: A-1 AC-12: paging through any history, page after page,
    gives every message once, in order, with no gap or overlap, whatever
    the limit and however posts group. */
    #[test]
    fn pages_have_no_gap_or_overlap(
        groups in proptest::collection::vec(0u32..4, 0..120),
        limit in 1usize..12,
    ) {
        let items: Vec<(Key, (u64, u32))> = groups
            .iter()
            .enumerate()
            .map(|(i, g)| (key(i as u64 / 3, i as u64), (i as u64, *g)))
            .collect();
        let group = |a: &(u64, u32), b: &(u64, u32)| a.1 != 0 && a.1 == b.1 && a.0.abs_diff(b.0) < 4;
        let set: BTreeSet<Key> = items.iter().map(|(k, _)| *k).collect();
        let value = |k: Key| items.iter().find(|(x, _)| *x == k).unwrap().1;
        let mut seen: Vec<u64> = Vec::new();
        let mut before = None;
        loop {
            let p = page(newest_first(&[&set], before).map(|k| (k, value(k))), limit, &group);
            let mut taken: Vec<u64> = p.lines.iter().flatten().map(|v| v.0).collect();
            taken.sort_unstable_by(|a, b| b.cmp(a));
            seen.extend(taken);
            match p.older {
                Some(k) => before = Some(k),
                None => break,
            }
        }
        let expected: Vec<u64> = (0..items.len() as u64).rev().collect();
        prop_assert_eq!(seen, expected);
    }
}
