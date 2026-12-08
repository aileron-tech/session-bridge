use super::*;
use crate::discovery::parse_codex_record;
use uuid::Uuid;

/// A Codex session `n` whose process is `pid`.
fn codex(n: u128, pid: u32) -> Session {
    let raw = format!(
        r#"{{"type":"session_meta","payload":{{"id":"{}","cwd":"/w/mono","source":"cli"}}}}"#,
        Uuid::from_u128(n)
    );
    parse_codex_record(&raw, pid).unwrap()
}
/// A Claude session `n` whose process is `pid`.
fn claude(n: u128, pid: u32) -> Session {
    Session {
        session_id: format!("claude:{}", Uuid::from_u128(n)),
        agent: Provider::Claude,
        ..codex(n, pid)
    }
}
fn ids(sessions: &[Session]) -> Vec<&str> {
    sessions.iter().map(|s| s.session_id.as_str()).collect()
}
/// Processes 1..=100 live; the rest ended.
fn alive(pid: u32) -> bool {
    pid <= 100
}

/* REQ-015: A-1 AC-1: when Codex's read fails, its last sessions are kept
while their process lives (an ended one is dropped), Claude's new session
is listed in the same round, and an agent never read before is unknown, not
empty. */
#[test]
fn a_failed_read_keeps_the_last_live_sessions() {
    let last = [codex(1, 10), codex(2, 500)];
    let kept = settle(
        Err("Codex scan failed: timed out".into()),
        Some(&last),
        &alive,
    );
    let Part::Kept { sessions, why } = &kept else {
        panic!("{kept:?}")
    };
    assert_eq!(ids(sessions), ids(&last[..1]), "the ended one is dropped");
    assert_eq!(why, "Codex scan failed: timed out");
    let round = Round {
        codex: kept.clone(),
        claude: settle(Ok(vec![claude(3, 20)]), None, &alive),
        antigravity: Part::Read(vec![]),
    };
    assert_eq!(
        ids(&round.sessions()),
        [claude(3, 20).session_id, codex(1, 10).session_id],
        "sorted by project, then id"
    );
    assert!(round.read(&Provider::Codex) && round.read(&Provider::Claude));
    assert!(round.any_read());
    assert_eq!(round.why(), Some("Codex scan failed: timed out"));

    let unknown = settle(Err("Codex state probe failed: x".into()), None, &alive);
    assert!(matches!(&unknown, Part::Unknown { why } if why == "Codex state probe failed: x"));
    let first = Round {
        codex: unknown,
        claude: Part::Read(vec![claude(3, 20)]),
        antigravity: Part::Read(vec![]),
    };
    assert!(!first.read(&Provider::Codex) && first.read(&Provider::Claude));
    assert!(!first.read(&Provider::User));
    assert_eq!(ids(&first.sessions()), [claude(3, 20).session_id]);

    let mut kept_last = Last::default();
    kept_last.update(&first);
    assert!(kept_last.codex.is_none(), "an unknown part keeps nothing");
    assert_eq!(
        kept_last.claude.as_deref().map(ids),
        Some(vec![claude(3, 20).session_id.as_str()])
    );
    let read = settle(Ok(vec![]), Some(&last), &alive);
    assert!(
        matches!(read, Part::Read(ref s) if s.is_empty()),
        "a read wins"
    );
}

/* REQ-015: A-1 AC-4: a failure is logged once per reason, a new reason
again, the first read after a failure once as recovered, and nothing while
reads succeed; the count of kept sessions is not part of the key. */
#[test]
fn logs_a_failure_once_and_its_recovery() {
    let mut reports = Reports::default();
    let codex_agent = Provider::Codex;
    let read = Part::Read(vec![codex(1, 10)]);
    assert_eq!(reports.note(&codex_agent, &read), None);
    let kept = |n: usize, why: &str| Part::Kept {
        sessions: (0..n as u128).map(|i| codex(i, 10)).collect(),
        why: why.into(),
    };
    assert_eq!(
        reports.note(&codex_agent, &kept(2, "Codex scan failed: timed out")),
        Some("Codex scan failed: timed out; keeping 2 Codex sessions from the last scan".into())
    );
    assert_eq!(
        reports.note(&codex_agent, &kept(1, "Codex scan failed: timed out")),
        None,
        "same reason, other count"
    );
    assert_eq!(
        reports.note(
            &codex_agent,
            &kept(1, "Codex state probe failed: ps timed out")
        ),
        Some(
            "Codex state probe failed: ps timed out; keeping 1 Codex sessions from the last scan"
                .into()
        )
    );
    assert_eq!(
        reports.note(&codex_agent, &read),
        Some("Codex discovery recovered".into())
    );
    assert_eq!(reports.note(&codex_agent, &read), None);

    let unknown = Part::Unknown {
        why: "Claude session read failed: Not a directory".into(),
    };
    assert_eq!(
        reports.note(&Provider::Claude, &unknown),
        Some("Claude session read failed: Not a directory; no Claude sessions known yet".into())
    );
    assert_eq!(reports.note(&Provider::Claude, &unknown), None);
    assert_eq!(
        reports.note(&Provider::Claude, &Part::Read(vec![])),
        Some("Claude discovery recovered".into())
    );
    assert_eq!(reports.note(&Provider::User, &unknown), None);
}

/* REQ-015: A-1 F-2, REQ-050: an agent counts as discovered once its part
was read or kept, never from the other agent's read; other providers once
either was; nothing is forgotten by a later failed round. */
#[test]
fn each_agent_is_discovered_by_its_own_read() {
    let mut discovered = Discovered::default();
    assert!(!discovered.has(&Provider::Codex) && !discovered.has(&Provider::User));
    let claude_only = Round {
        codex: Part::Unknown {
            why: "Codex state probe failed: x".into(),
        },
        claude: Part::Read(vec![]),
        antigravity: Part::Unknown {
            why: "Antigravity scan failed: x".into(),
        },
    };
    discovered.take(&claude_only);
    assert!(discovered.has(&Provider::Claude));
    assert!(!discovered.has(&Provider::Codex), "Codex was not read");
    assert!(discovered.has(&Provider::User));
    let codex_kept = Round {
        codex: Part::Kept {
            sessions: vec![],
            why: "Codex scan failed: y".into(),
        },
        claude: Part::Unknown {
            why: "Claude session read failed: z".into(),
        },
        antigravity: Part::Unknown {
            why: "Antigravity scan failed: z".into(),
        },
    };
    discovered.take(&codex_kept);
    assert_eq!(
        discovered,
        Discovered {
            codex: true,
            claude: true,
            antigravity: false,
        }
    );
}

/* REQ-015: A-1 D-1..D-3 (#78): a failed part keeps the latest sessions the
bridge took in whose process lives, also when the reader never read that
agent (unknown) or kept an older list; a read stands, an empty one too; an
agent the bridge never took in keeps the reader's part. */
#[test]
fn a_failed_part_keeps_the_latest_sessions_taken_in() {
    let latest = Last {
        codex: Some(vec![codex(1, 10)]),
        claude: Some(vec![claude(2, 20), claude(3, 500), claude(4, 30)]),
        antigravity: None,
    };
    let denied = "Claude session read failed: Permission denied";
    let first = Round {
        codex: Part::Read(vec![]),
        claude: Part::Unknown { why: denied.into() },
        antigravity: Part::Read(vec![]),
    }
    .retain(&latest, &alive);
    assert!(
        matches!(&first.codex, Part::Read(s) if s.is_empty()),
        "an empty read stands: {first:?}"
    );
    let Part::Kept { sessions, why } = &first.claude else {
        panic!("{first:?}")
    };
    assert_eq!(
        ids(sessions),
        ids(&[claude(2, 20), claude(4, 30)]),
        "the ended one is dropped"
    );
    assert_eq!(why, denied);
    assert!(first.read(&Provider::Claude));

    let older = Round {
        codex: Part::Kept {
            sessions: vec![],
            why: "Codex scan failed: timed out".into(),
        },
        claude: Part::Kept {
            sessions: vec![claude(2, 20)],
            why: denied.into(),
        },
        antigravity: Part::Read(vec![]),
    }
    .retain(&latest, &alive);
    assert_eq!(
        ids(&older.sessions()),
        ids(&[claude(2, 20), claude(4, 30), codex(1, 10)]),
        "the latest list, not the reader's older one (sorted by id)"
    );
    assert_eq!(older.why(), Some("Codex scan failed: timed out"));

    let read = Round {
        codex: Part::Read(vec![codex(5, 40)]),
        claude: Part::Read(vec![]),
        antigravity: Part::Read(vec![]),
    }
    .retain(&latest, &alive);
    assert_eq!(ids(&read.sessions()), ids(&[codex(5, 40)]), "reads stand");

    let untaken = Round {
        codex: Part::Unknown {
            why: "Codex state probe failed: x".into(),
        },
        claude: Part::Kept {
            sessions: vec![claude(2, 20)],
            why: denied.into(),
        },
        antigravity: Part::Read(vec![]),
    }
    .retain(&Last::default(), &alive);
    assert!(matches!(untaken.codex, Part::Unknown { .. }), "{untaken:?}");
    assert_eq!(ids(&untaken.sessions()), ids(&[claude(2, 20)]));
}

/* REQ-015: #82 B-5 (S7 r2): an agent's part counts as scanned only when it
was read this round; a part kept from the last round after a failed read,
or unknown, does not. */
#[test]
fn only_a_read_part_is_scanned() {
    let read = Round {
        codex: Part::Read(vec![codex(1, 10)]),
        claude: Part::Kept {
            sessions: vec![claude(2, 20)],
            why: "denied".into(),
        },
        antigravity: Part::Read(Vec::new()),
    };
    assert!(read.scanned(&Provider::Codex));
    assert!(!read.scanned(&Provider::Claude));
    assert!(read.read(&Provider::Claude), "kept is still known");
    let unknown = Round {
        codex: Part::Unknown {
            why: "denied".into(),
        },
        claude: Part::Read(Vec::new()),
        antigravity: Part::Read(Vec::new()),
    };
    assert!(!unknown.scanned(&Provider::Codex));
    assert!(unknown.scanned(&Provider::Claude));
    assert!(!unknown.scanned(&Provider::User));
}
