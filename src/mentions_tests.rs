use super::*;
use proptest::prelude::*;

fn member(id: &str, name: &str) -> Member {
    Member {
        session_id: id.into(),
        name: name.into(),
        role: None,
    }
}
fn with_role(mut member: Member, role: &str) -> Member {
    member.role = Some(role.into());
    member
}
fn team() -> Vec<Member> {
    vec![
        member("claude:1", "mono-opus-dev1"),
        member("claude:2", "mono-opus-qa1"),
        member("codex:3", "master"),
    ]
}

/* REQ-020, REQ-026: Issue #81 matches Unicode session and role mentions,
including names with spaces and case folds whose byte lengths differ. */
#[test]
fn unicode_mentions_preserve_boundaries_and_original_spelling() {
    let team = vec![
        member("codex:1", "\u{dc}ber Team"),
        with_role(member("codex:2", "another"), "\u{c9}quipe QA"),
        member("codex:3", "Stra\u{df}e Team"),
        member("codex:4", "\u{212a} Team"),
    ];
    for (text, id) in [
        ("@\u{fc}BER tEAM please", "codex:1"),
        ("@\u{e9}QUIPE qa.", "codex:2"),
        ("@STRASSE TEAM!", "codex:3"),
        ("@k team", "codex:4"),
    ] {
        assert_eq!(resolve(text, &team, "p", None).unwrap(), [id]);
    }
    assert_eq!(
        mentioned_in("@STRASSE TEAM!", &["Stra\u{df}e Team"]),
        ["STRASSE TEAM"]
    );
    assert!(matches!(
        resolve("@\u{fc}ber Teamwork", &team, "p", None),
        Err(MentionError::Unknown { .. })
    ));
}

/* REQ-020, REQ-024, REQ-026: Issue #81 preserves ambiguity refusal and
name-over-role precedence when Unicode folds agree, including defaults. */
#[test]
fn unicode_defaults_and_ambiguity_use_the_same_matching() {
    let team = vec![
        member("codex:1", "\u{dc}ber Team"),
        with_role(member("codex:2", "another"), "\u{c9}quipe QA"),
    ];
    assert_eq!(
        resolve("hello", &team, "p", Some("\u{fc}ber team")).unwrap(),
        ["codex:1"]
    );
    assert_eq!(
        resolve("hello", &team, "p", Some("\u{e9}quipe qa")).unwrap(),
        ["codex:2"]
    );
    let twins = vec![
        member("codex:1", "Stra\u{df}e"),
        member("codex:2", "STRASSE"),
    ];
    assert!(matches!(
        resolve("@strasse", &twins, "p", None),
        Err(MentionError::Ambiguous { .. })
    ));
    let named = vec![
        member("codex:1", "\u{c9}quipe QA"),
        with_role(member("codex:2", "another"), "\u{e9}quipe qa"),
    ];
    assert_eq!(
        resolve("@\u{e9}quipe qa", &named, "p", None).unwrap(),
        ["codex:1"]
    );
}

/* REQ-020: Mentions are @-words at a word start; emails and trailing punctuation are not part of them. */
#[test]
fn finds_mentions() {
    assert_eq!(
        mentioned("@channel please, and @mono-opus-dev1. Ask me@example.com (@Master)"),
        ["channel", "mono-opus-dev1", "Master"]
    );
    assert_eq!(mentioned("no mentions @ here"), Vec::<String>::new());
    assert_eq!(mentioned("@a_b.c-"), ["a_b.c"]);
}

/* REQ-020: @channel reaches every session; @name reaches that session; case does not matter. */
#[test]
fn resolves_channel_and_names() {
    assert_eq!(
        resolve("@channel stop", &team(), "mono", None).unwrap(),
        ["claude:1", "claude:2", "codex:3"]
    );
    assert_eq!(
        resolve(
            "@MASTER and @mono-opus-qa1, also @master",
            &team(),
            "mono",
            None
        )
        .unwrap(),
        ["claude:2", "codex:3"]
    );
    assert_eq!(
        resolve("@channel and @master", &team(), "mono", None).unwrap(),
        ["claude:1", "claude:2", "codex:3"]
    );
}

/* REQ-024: Without a mention a post goes to the channel's default recipient;
any mention overrides it; a default that is not live is refused. */
#[test]
fn uses_the_default_recipient() {
    assert_eq!(
        resolve("status please", &team(), "mono", Some("master")).unwrap(),
        ["codex:3"]
    );
    assert_eq!(
        resolve("@mono-opus-qa1 only you", &team(), "mono", Some("master")).unwrap(),
        ["claude:2"]
    );
    assert_eq!(
        resolve("@channel all", &team(), "mono", Some("master")).unwrap(),
        ["claude:1", "claude:2", "codex:3"]
    );
    assert_eq!(
        resolve("status please", &team(), "mono", Some("lead")),
        Err(MentionError::DefaultGone {
            name: "lead".into(),
            channel: "mono".into()
        })
    );
    assert_eq!(
        MentionError::DefaultGone {
            name: "lead".into(),
            channel: "mono".into()
        }
        .to_string(),
        "The default recipient @lead is not live in #mono; mention someone or change the default"
    );
}

/* REQ-024: #28 R-4a, AC-5: without a mention a post goes to the default
recipient the user set (refused when it is gone, never replaced), else to
the root holder, else it must mention someone; never master, lead or the
first name. */
#[test]
fn a_post_without_a_mention_goes_to_root_when_no_default_is_set() {
    assert_eq!(default_for(Some("lead"), Some("boss")), Some("lead"));
    assert_eq!(default_for(None, Some("boss")), Some("boss"));
    assert_eq!(default_for(None, None), None);
    let to_root = default_for(None, Some("mono-opus-qa1"));
    assert_eq!(
        resolve("status please", &team(), "mono", to_root).unwrap(),
        ["claude:2"]
    );
    assert_eq!(
        resolve(
            "status please",
            &team(),
            "mono",
            default_for(Some("gone"), Some("mono-opus-qa1"))
        ),
        Err(MentionError::DefaultGone {
            name: "gone".into(),
            channel: "mono".into()
        })
    );
    assert_eq!(
        resolve("status please", &team(), "mono", default_for(None, None)),
        Err(MentionError::NoMention("mono".into()))
    );
}

/* REQ-026: @role reaches every session with that role; a session name wins
over a role of the same name; a role can be the channel default. */
#[test]
fn resolves_roles() {
    let team = vec![
        with_role(member("claude:1", "dev1"), "reviewer"),
        with_role(member("claude:2", "dev2"), "Reviewer"),
        with_role(member("codex:3", "master"), "lead"),
        member("claude:4", "lead"),
    ];
    assert_eq!(
        resolve("@reviewer please look", &team, "mono", None).unwrap(),
        ["claude:1", "claude:2"]
    );
    assert_eq!(
        resolve("@lead status", &team, "mono", None).unwrap(),
        ["claude:4"],
        "the session named lead, not the role"
    );
    assert_eq!(
        resolve("status", &team, "mono", Some("reviewer")).unwrap(),
        ["claude:1", "claude:2"]
    );
    assert_eq!(
        resolve("@tester go", &team, "mono", None),
        Err(MentionError::Unknown {
            name: "tester".into(),
            channel: "mono".into()
        })
    );
}

/* REQ-020: A post without a mention, to an unknown or ambiguous name, or to an empty channel is refused. */
#[test]
fn refuses_unclear_posts() {
    assert_eq!(
        resolve("hello all", &team(), "mono", None),
        Err(MentionError::NoMention("mono".into()))
    );
    assert_eq!(
        resolve("@nobody hi", &team(), "mono", None),
        Err(MentionError::Unknown {
            name: "nobody".into(),
            channel: "mono".into()
        })
    );
    let twins = vec![member("claude:1", "dev"), member("claude:2", "Dev")];
    assert_eq!(
        resolve("@dev hi", &twins, "mono", None),
        Err(MentionError::Ambiguous {
            name: "dev".into(),
            channel: "mono".into()
        })
    );
    assert_eq!(
        resolve("@channel hi", &[], "mono", None),
        Err(MentionError::EmptyChannel("mono".into()))
    );
    assert_eq!(
        MentionError::NoMention("mono".into()).to_string(),
        "Mention @channel or a session (@name) to post in #mono"
    );
}

/* REQ-026: An unknown name is refused as neither a session nor a role a live session holds, since @role reaches the role's holders. */
#[test]
fn unknown_names_say_session_or_role_holder() {
    let unknown = MentionError::Unknown {
        name: "qa".into(),
        channel: "webshop".into(),
    };
    assert_eq!(
        unknown.to_string(),
        "No session or role holder named @qa in #webshop"
    );
}

/* REQ-020: a session whose name has spaces is reached by "@" and its whole
name, case-insensitively, the longest known name first; the name ends at
the end of the text or before a character that cannot continue a name, and
a trailing "." or "-" ends the sentence. */
#[test]
fn reaches_names_with_spaces() {
    let team = vec![
        member("claude:1", "My Session"),
        member("claude:2", "My"),
        with_role(member("codex:3", "lead"), "release manager"),
    ];
    let reach = |text: &str| resolve(text, &team, "mono", None);
    assert_eq!(reach("@My Session please look").unwrap(), ["claude:1"]);
    assert_eq!(reach("thanks @my session.").unwrap(), ["claude:1"]);
    assert_eq!(
        reach("@MY SESSION, and @my too").unwrap(),
        ["claude:1", "claude:2"]
    );
    assert_eq!(reach("(@My Session)").unwrap(), ["claude:1"]);
    assert_eq!(
        reach("@My Sessions are many").unwrap(),
        ["claude:2"],
        "\"Sessions\" continues the name, so the shorter name is meant"
    );
    assert_eq!(
        reach("@release manager: ship it").unwrap(),
        ["codex:3"],
        "a role with a space"
    );
    assert_eq!(
        mentioned_in("@My Session-x and @My Session", &["My Session", "My"]),
        ["My", "My Session"]
    );
}

/* REQ-020: a name no live session or role holder has keeps the word rule and
its error, even next to a name with spaces. */
#[test]
fn unknown_names_keep_the_word_rule() {
    let team = vec![member("claude:1", "My Session")];
    assert_eq!(
        resolve("@Your Session hi", &team, "mono", None),
        Err(MentionError::Unknown {
            name: "Your".into(),
            channel: "mono".into()
        })
    );
    assert_eq!(
        resolve("@My Sessionx hi", &team, "mono", None),
        Err(MentionError::Unknown {
            name: "My".into(),
            channel: "mono".into()
        })
    );
    assert_eq!(mentioned("@My Session"), ["My"]);
}

proptest! {
    /* REQ-020: Any text resolves to a subset of the channel's sessions, without duplicates, or to an error. */
    #[test]
    fn resolves_to_members_only(text in "(?s).{0,200}", names in prop::collection::vec("[a-z]{1,4}", 0..5)) {
        let members: Vec<Member> = names
            .iter()
            .enumerate()
            .map(|(i, n)| member(&format!("claude:{i}"), n))
            .collect();
        if let Ok(ids) = resolve(&text, &members, "p", None) {
            prop_assert!(!ids.is_empty());
            let mut unique = ids.clone();
            unique.dedup();
            prop_assert_eq!(&unique, &ids);
            prop_assert!(ids.iter().all(|id| members.iter().any(|m| &m.session_id == id)));
        }
    }

    /* REQ-020: A member whose name has spaces is reached when named with @ in
    otherwise plain text. */
    #[test]
    fn spaced_names_are_reached(first in "[a-z]{1,6}", second in "[a-z]{1,6}", filler in "[a-z ]{0,20}") {
        let name = format!("{first} {second}");
        let team = vec![member("claude:1", &name), member("claude:2", "other")];
        let text = format!("{filler} @{name} {filler}");
        prop_assert_eq!(resolve(&text, &team, "mono", None).unwrap(), vec!["claude:1".to_owned()]);
    }

    /* REQ-020: Every member named with @ in otherwise plain text is reached. */
    #[test]
    fn named_members_are_reached(pick in 0usize..3, filler in "[a-z ]{0,20}") {
        let target = &team()[pick];
        let text = format!("{filler} @{} {filler}", target.name);
        prop_assert_eq!(resolve(&text, &team(), "mono", None).unwrap(), vec![target.session_id.clone()]);
    }
}
