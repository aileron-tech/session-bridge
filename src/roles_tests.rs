use super::*;

fn role(name: &str) -> Role {
    Role {
        name: name.into(),
        prompt: format!("You are the {name}. Reply with blockers first."),
    }
}

/* REQ-026: Roles are added, renamed (with their assignments) and deleted
(with their assignments); names are mention-safe and unique. */
#[test]
fn keeps_roles_and_assignments() {
    let book = RoleBook::default().save(role("reviewer"), None).unwrap();
    let book = book.assign("dev1", Some("REVIEWER")).unwrap();
    assert_eq!(book.role_of("dev1"), Some("reviewer"));
    assert_eq!(book.role("Reviewer").unwrap().name, "reviewer");
    assert_eq!(
        book.save(role("reviewer"), None),
        Err(RoleError::Exists("reviewer".into()))
    );
    let renamed = book.save(role("qa"), Some("reviewer")).unwrap();
    assert_eq!(renamed.roles, [role("qa")]);
    assert_eq!(renamed.role_of("dev1"), Some("qa"));
    let deleted = renamed.delete("qa").unwrap();
    assert!(deleted.roles.is_empty());
    assert_eq!(deleted.role_of("dev1"), None);
    assert_eq!(deleted.delete("qa"), Err(RoleError::Unknown("qa".into())));
    for bad in ["", "two words", "channel", "Channel", "lead-", "lead."] {
        assert_eq!(
            RoleBook::default().save(role(bad), None),
            Err(RoleError::Name),
            "{bad:?}"
        );
    }
    let empty = Role {
        name: "lead".into(),
        prompt: " ".into(),
    };
    assert_eq!(
        RoleBook::default().save(empty, None),
        Err(RoleError::Prompt)
    );
}

/* REQ-026: Assigning needs an existing role; clearing removes the badge. */
#[test]
fn assigns_and_clears() {
    let book = RoleBook::default().save(role("lead"), None).unwrap();
    assert_eq!(
        book.assign("dev1", Some("tester")),
        Err(RoleError::Unknown("tester".into()))
    );
    let book = book.assign("dev1", Some("lead")).unwrap();
    let book = book.assign("dev2", Some("lead")).unwrap();
    assert_eq!(book.role_of("dev2"), Some("lead"));
    let cleared = book.assign("dev1", None).unwrap();
    assert_eq!(cleared.role_of("dev1"), None);
    assert_eq!(cleared.role_of("dev2"), Some("lead"));
}

/* REQ-026: The assignment message names the role and carries its prompt. */
#[test]
fn writes_the_assignment_message() {
    assert_eq!(
        assignment_message(&role("reviewer")),
        "Your role in this workspace: reviewer.\n\nYou are the reviewer. Reply with blockers first.\n\nIn channels, posts that mention @reviewer reach you."
    );
}

/* REQ-028: The root role is always there; its instructions change, its name
and existence do not, and no other role takes its name. */
#[test]
fn keeps_the_builtin_root_role() {
    let book = RoleBook::default().with_root();
    assert_eq!(book.role("root").unwrap().prompt, crate::spawn::ROOT_PROMPT);
    let added = book.save(role("qa"), None).unwrap();
    assert_eq!(added.roles.last().unwrap().name, "root", "root stays last");
    assert_eq!(book.clone().with_root(), book);
    assert_eq!(book.delete("Root"), Err(RoleError::Builtin));
    assert_eq!(
        book.save(role("admin"), Some("root")),
        Err(RoleError::Builtin)
    );
    assert_eq!(
        book.save(role("root"), None),
        Err(RoleError::Exists("root".into()))
    );
    let changed = book
        .save(
            Role {
                name: "root".into(),
                prompt: "Coordinate.".into(),
            },
            Some("root"),
        )
        .unwrap();
    assert_eq!(changed.role("root").unwrap().prompt, "Coordinate.");
    let assigned = changed.assign("mono-root-1", Some("root")).unwrap();
    assert_eq!(assigned.role_of("mono-root-1"), Some("root"));
}

/* REQ-060: Pipeline roles are offered once. REQ-026: The preset roles researcher and reviewer are offered once,
before root, with the user's texts; a role the user already has under that name
keeps its text, and a preset the user deleted is not offered again. #28 AC-1,
AC-3: no master preset; root's built-in prompt carries the coordination. */
#[test]
fn offers_the_preset_roles_once() {
    let book = RoleBook::default().with_root().with_presets();
    let names: Vec<&str> = book.roles.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "clarify",
            "developer",
            "project-manager",
            "qa",
            "researcher",
            "reviewer",
            "root"
        ]
    );
    let root = &book.role("root").unwrap().prompt;
    assert!(root.starts_with(
        "You coordinate this project's sessions. With the session-bridge tools spawn_session"
    ));
    assert!(root.contains("Multi-Agent Orchestrator"));
    assert!(root.contains("Staying responsive\n\n- Run long work"));
    assert!(root.contains("Report status and proposals to the user in the project's channel"));
    // #28 R-3: the kickoff is root's too.
    assert!(root.contains("On a kickoff, report the team's status and the queued work"));
    /* REQ-028: Issue #124: root keeps issue ownership and useful coordination,
    without mandatory resource preflights or fresh-session maintenance. */
    for rule in [
        "Every task has its own issue: name it in tasks, reports and commits (\"Issue: #N\"); no work without one.",
        "One issue at a time per session, with the project's and the release's goal in mind.",
        "Reuse available sessions for authorized work; start another only when the task needs it.",
        "Avoid overlapping heavy jobs; report their start and terminal results without waiting for procedural permission.",
    ] {
        assert!(root.contains(rule), "{rule}");
    }
    assert!(root.is_ascii());
    assert!(!root.contains("Codex App Server"));
    assert!(
        book.role("researcher")
            .unwrap()
            .prompt
            .starts_with("Critical Path Research Support")
    );
    assert!(
        book.role("reviewer")
            .unwrap()
            .prompt
            .starts_with("Independent Code Review")
    );
    assert_eq!(book.clone().with_presets(), book);

    let deleted = book.delete("researcher").unwrap();
    let reloaded: RoleBook =
        serde_json::from_value(serde_json::to_value(&deleted).unwrap()).unwrap();
    assert!(
        reloaded
            .with_root()
            .with_presets()
            .role("researcher")
            .is_none()
    );

    let mine = RoleBook::default()
        .save(role("master"), None)
        .unwrap()
        .with_root()
        .with_presets();
    assert_eq!(mine.role("master").unwrap().prompt, role("master").prompt);
    assert!(mine.role("researcher").is_some());
    for preset in [
        crate::spawn::ROOT_PROMPT,
        crate::role_presets::RESEARCHER_PROMPT,
        crate::role_presets::REVIEWER_PROMPT,
    ] {
        assert!(preset.is_ascii());
        assert!(preset.len() <= 16_000);
    }
}

/* REQ-026: #28 AC-2: an upgrade keeps a master role offered before, with the
user's text, its assignments and the presets record; deleting it does not
bring it back; a book that never offered master does not get it. */
#[test]
fn keeps_an_offered_master_role_and_never_offers_it_again() {
    let before: RoleBook = serde_json::from_str(
        r#"{"roles": [{"name": "master", "prompt": "My own lead text."}],
            "assignments": {"mono-lead-1": "master"},
            "presets": ["master", "researcher", "reviewer"]}"#,
    )
    .unwrap();
    let upgraded = before.clone().with_root().with_presets();
    assert_eq!(upgraded.role("master").unwrap().prompt, "My own lead text.");
    assert_eq!(upgraded.role_of("mono-lead-1"), Some("master"));
    assert!(upgraded.presets.contains("master"));
    let deleted = upgraded.delete("master").unwrap();
    let reloaded: RoleBook =
        serde_json::from_value(serde_json::to_value(&deleted).unwrap()).unwrap();
    assert!(reloaded.with_root().with_presets().role("master").is_none());
    let never: RoleBook =
        serde_json::from_str(r#"{"roles": [], "presets": ["researcher"]}"#).unwrap();
    let upgraded = never.with_root().with_presets();
    assert!(upgraded.role("master").is_none());
    assert!(!upgraded.presets.contains("master"));
}

/* REQ-060: Pipeline roles are offered on upgrade. REQ-026: A bridge upgraded from a version without the reviewer preset
offers it once, keeping the presets offered before (a deleted one stays
deleted); a role the user already named reviewer keeps its text and is not
offered again after the user deletes it. */
#[test]
fn offers_a_new_preset_once_on_upgrade() {
    let before: RoleBook = serde_json::from_str(
        r#"{"roles": [{"name": "master", "prompt": "Lead."}],
            "presets": ["master", "researcher"]}"#,
    )
    .unwrap();
    let upgraded = before.with_root().with_presets();
    let names: Vec<&str> = upgraded.roles.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "clarify",
            "developer",
            "master",
            "project-manager",
            "qa",
            "reviewer",
            "root"
        ]
    );
    assert_eq!(upgraded.role("master").unwrap().prompt, "Lead.");
    assert_eq!(
        upgraded.role("reviewer").unwrap().prompt,
        crate::role_presets::REVIEWER_PROMPT
    );
    let deleted = upgraded.delete("reviewer").unwrap();
    let reloaded: RoleBook =
        serde_json::from_value(serde_json::to_value(&deleted).unwrap()).unwrap();
    assert!(
        reloaded
            .with_root()
            .with_presets()
            .role("reviewer")
            .is_none()
    );

    let mine: RoleBook = serde_json::from_str(
        r#"{"roles": [{"name": "Reviewer", "prompt": "Read every diff twice."}],
            "presets": ["master", "researcher"]}"#,
    )
    .unwrap();
    let kept = mine.with_root().with_presets();
    assert_eq!(
        kept.roles
            .iter()
            .filter(|r| r.name.eq_ignore_ascii_case("reviewer"))
            .count(),
        1
    );
    assert_eq!(
        kept.role("reviewer").unwrap().prompt,
        "Read every diff twice."
    );
    let gone = kept.delete("Reviewer").unwrap();
    assert!(gone.with_presets().role("reviewer").is_none());
}

/* REQ-037: A role file is `<name>.md` with the prompt as is; hidden, editor
and non-Markdown files are no roles; only new or changed listings are read
again; roles are ordered by name with root last. */
#[test]
fn reads_role_files() {
    assert_eq!(file_name("qa"), "qa.md");
    assert_eq!(role_of_file("qa.md"), Some("qa"));
    for ignored in [".qa.md", "qa.md~", "qa.txt", ".DS_Store", "qa.md.swp"] {
        assert_eq!(role_of_file(ignored), None, "{ignored}");
    }
    let prompt = "# QA\n\nTest **every** change.\n";
    assert_eq!(
        role_from_file("qa", prompt.as_bytes()),
        Ok(Role {
            name: "qa".into(),
            prompt: prompt.into()
        })
    );
    assert_eq!(role_from_file("channel", b"x"), Err(FileProblem::Name));
    assert_eq!(role_from_file("qa", b" \n"), Err(FileProblem::Prompt));
    assert_eq!(role_from_file("qa", &[0xff]), Err(FileProblem::NotUtf8));
    assert_ne!(version(b"a"), version(b"b"));
    assert_eq!(version(b"a").len(), 32);

    let stamp = |len| Stamp {
        kind: FileKind::Regular,
        len,
        modified: None,
        inode: 0,
    };
    let last: Listing = [("a.md".into(), stamp(1)), ("b.md".into(), stamp(2))].into();
    let next: Listing = [
        ("a.md".into(), stamp(1)),
        ("b.md".into(), stamp(3)),
        ("c.md".into(), stamp(1)),
    ]
    .into();
    assert_eq!(
        changed_files(&last, &next).into_iter().collect::<Vec<_>>(),
        ["b.md", "c.md"]
    );

    let read =
        |file: &str, name: &str| (file.to_owned(), Ok((role(name), version(name.as_bytes()))));
    let (roles, view) = assemble(vec![
        read("root.md", "root"),
        read("Zed.md", "Zed"),
        read("alpha.md", "alpha"),
    ]);
    let names: Vec<&str> = roles.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["alpha", "Zed", "root"]);
    assert_eq!(view.versions.len(), 3);
    assert_eq!(
        phone_reason("could not be read: Permission denied: /Users/me/x.md"),
        "could not be read"
    );
    assert_eq!(phone_reason("not UTF-8 text"), "not UTF-8 text");
    // Two files for one name (a case-sensitive disk): the first by file name loads.
    let (roles, view) = assemble(vec![read("QA.md", "QA"), read("qa.md", "qa")]);
    assert_eq!(roles, [role("QA")]);
    assert_eq!(view.not_loaded[0].file, "qa.md");
    assert!(
        view.not_loaded[0]
            .reason
            .contains("same role name as QA.md")
    );
}

fn some_defaults() -> RoleDefaults {
    serde_json::from_str(r#"{"agent":"claude","claude":{"model":"opus","effort":"high"},"codex":{"effort":"minimal"}}"#)
        .unwrap()
}

/* REQ-045: AC-1, AC-2: a role's start defaults are kept in roles.json (they
survive a restart), follow a rename, go with a delete, and an empty set
removes the entry; an unknown role has none to set. */
#[test]
fn keeps_role_start_defaults() {
    let book = RoleBook::default().save(role("reviewer"), None).unwrap();
    assert_eq!(book.defaults_of("reviewer"), RoleDefaults::default());
    let book = book.set_defaults("Reviewer", some_defaults()).unwrap();
    assert_eq!(book.defaults_of("REVIEWER"), some_defaults());
    assert_eq!(
        book.set_defaults("nobody", some_defaults()),
        Err(RoleError::Unknown("nobody".into()))
    );

    // Saved with the assignments in roles.json; the roles come from files.
    let json = serde_json::to_string(&book).unwrap();
    assert!(
        json.contains(r#""defaults":{"reviewer":{"agent":"claude""#),
        "{json}"
    );
    let mut restarted: RoleBook = serde_json::from_str(&json).unwrap();
    restarted.roles = book.roles.clone();
    assert_eq!(restarted.defaults_of("reviewer"), some_defaults());

    // A new prompt keeps them; a rename moves them; a delete removes them.
    let edited = book
        .save(
            Role {
                name: "reviewer".into(),
                prompt: "Review it.".into(),
            },
            Some("reviewer"),
        )
        .unwrap();
    assert_eq!(edited.defaults_of("reviewer"), some_defaults());
    let renamed = book.save(role("qa"), Some("reviewer")).unwrap();
    assert_eq!(renamed.defaults_of("qa"), some_defaults());
    assert!(!renamed.defaults.contains_key("reviewer"));
    assert!(renamed.delete("qa").unwrap().defaults.is_empty());
    assert!(
        book.set_defaults("reviewer", RoleDefaults::default())
            .unwrap()
            .defaults
            .is_empty()
    );
    // No entry at all: roles.json is written as before.
    assert!(
        !serde_json::to_string(&RoleBook::default())
            .unwrap()
            .contains("defaults")
    );
}

/* REQ-045: AC-2, AC-4: loading drops the defaults of roles that are gone and
a hand-edited invalid entry, and keeps the bridge starting. */
#[test]
fn drops_stale_and_invalid_start_defaults_on_load() {
    let json = r#"{"assignments":{},"defaults":{
        "reviewer":{"claude":{"model":"opus"}},
        "gone":{"agent":"codex"},
        "broken":{"claude":{"model":"-x"}}}}"#;
    let mut book: RoleBook = serde_json::from_str(json).unwrap();
    assert_eq!(book.defaults.len(), 2, "the invalid entry is not read");
    book.roles = vec![role("reviewer"), role("broken")];
    let book = book.without_stale_defaults();
    assert_eq!(book.defaults.keys().collect::<Vec<_>>(), ["reviewer"]);
}

/* REQ-060: The root prompt follows the configured pipeline and its default phase roles. */
#[test]
fn root_coordinates_the_configured_pipeline() {
    let root = crate::spawn::ROOT_PROMPT;
    assert!(root.contains("Use the project's configured workflow and active release"));
    assert!(root.contains("defined: clarify; in-progress and fix: developer; review: reviewer; qa: qa; released: project-manager"));
    assert!(root.contains("one current assigned session and a release"));
}
