use super::*;
use proptest::prelude::*;

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| (*w).to_owned()).collect()
}

/* REQ-049: AC-1: a Claude resume is the run arguments, `--resume <id>`
and `-n <name>`, with the prompt only when it is re-sent; a Codex resume is
`resume`, the run arguments in `codex resume`'s spelling (no --yolo), the
thread, and the prompt only when re-sent; every value is its own argument. */
#[test]
fn builds_resume_arguments_for_both_agents() {
    let id = Uuid::nil();
    let claude = Resume::Claude {
        session: id,
        name: "mono-qa-1".into(),
    };
    let run = words(&["--disallowedTools", "AskUserQuestion", "--model", "opus"]);
    assert_eq!(
        resume_argv(&claude, &run, None),
        words(&[
            "--disallowedTools",
            "AskUserQuestion",
            "--model",
            "opus",
            "--resume",
            &id.to_string(),
            "-n",
            "mono-qa-1"
        ])
    );
    let prompt = "Check it again; 'quoted' \"too\"";
    assert_eq!(
        resume_argv(&claude, &run, Some(prompt)).last().unwrap(),
        prompt
    );
    let codex = Resume::Codex { thread: id };
    let run = words(&["--remote", "unix://", "--yolo", "-m", "gpt-5"]);
    assert_eq!(
        resume_argv(&codex, &run, None),
        words(&[
            "resume",
            "--remote",
            "unix://",
            "--dangerously-bypass-approvals-and-sandbox",
            "-m",
            "gpt-5",
            &id.to_string()
        ])
    );
    let with = resume_argv(&codex, &run, Some("again"));
    assert_eq!(with.last().unwrap(), "again");
    assert_eq!(with[with.len() - 2], id.to_string());
}

/* REQ-049: L-1: records are dropped 30 days after their session was last
seen; a live session's last_seen is refreshed at most hourly. */
#[test]
fn keeps_records_for_30_days_and_refreshes_hourly() {
    let record = |seen| LaunchRecord {
        agent: Agent::Claude,
        role: "qa".into(),
        model: None,
        effort: None,
        by_user: true,
        flags: String::new(),
        cwd: "/w/mono".into(),
        name: "mono-qa-1".into(),
        prompt: "go".into(),
        last_seen: seen,
        client_pid: None,
        closed_at: None,
    };
    let launches = Launches {
        sessions: [
            ("claude:a".to_owned(), record(1000)),
            ("claude:b".to_owned(), record(0)),
        ]
        .into(),
    };
    let later = KEEP_SECONDS + 10;
    assert_eq!(launches.pruned(later).sessions.len(), 1);
    let refreshed = launches.seen(&["claude:a".into()], later).unwrap();
    assert_eq!(refreshed.sessions["claude:a"].last_seen, later);
    assert!(!refreshed.sessions.contains_key("claude:b"));
    assert_eq!(
        refreshed.seen(&["claude:a".into()], later + 10),
        None,
        "not again within the hour"
    );
    assert!(
        refreshed
            .seen(&["claude:a".into()], later + SEEN_EVERY)
            .is_some()
    );
}

/* REQ-049: L-1 (#82): a launches.json written before the client pid and
the close time existed reads with neither; a record without them writes
the same bytes as before; with them it round-trips. */
#[test]
fn reads_and_writes_records_with_and_without_a_client() {
    let old = r#"{"sessions":{"codex:t":{"agent":"codex","role":"qa","by_user":false,"flags":"","cwd":"/w/mono","name":"mono-qa-1","prompt":"go","last_seen":5}}}"#;
    let launches: Launches = serde_json::from_str(old).unwrap();
    let record = &launches.sessions["codex:t"];
    assert_eq!((record.client_pid, record.closed_at), (None, None));
    assert_eq!(serde_json::to_string(&launches).unwrap(), old);
    let client = LaunchRecord {
        client_pid: Some(4242),
        closed_at: Some(77),
        ..record.clone()
    };
    let text = serde_json::to_string(&client).unwrap();
    assert!(text.contains(r#""client_pid":4242"#), "{text}");
    assert!(text.contains(r#""closed_at":77"#), "{text}");
    assert_eq!(serde_json::from_str::<LaunchRecord>(&text).unwrap(), client);
}

/* REQ-049: L-1 (#82): a restart's new client takes over the record's
client pid and clears a close time copied with the record; a record without
a client pid never gains one, and the same pid changes nothing. A live session's client pid is its record's while that process
lives; a resumed conversation keeps its session id. */
#[test]
fn the_client_pid_follows_the_restart_claim() {
    let record = LaunchRecord {
        agent: Agent::Codex,
        role: "qa".into(),
        model: None,
        effort: None,
        by_user: true,
        flags: String::new(),
        cwd: "/w/mono".into(),
        name: "mono-qa-1".into(),
        prompt: "go".into(),
        last_seen: 5,
        client_pid: Some(10),
        closed_at: None,
    };
    assert_eq!(
        reclaimed(&record, 20),
        Some(LaunchRecord {
            client_pid: Some(20),
            ..record.clone()
        })
    );
    assert_eq!(reclaimed(&record, 10), None);
    let closed = LaunchRecord {
        closed_at: Some(9),
        ..record.clone()
    };
    assert_eq!(
        reclaimed(&closed, 10),
        Some(LaunchRecord {
            closed_at: None,
            ..closed.clone()
        }),
        "a claim is never closed"
    );
    let plain = LaunchRecord {
        client_pid: None,
        ..record.clone()
    };
    assert_eq!(reclaimed(&plain, 20), None);

    assert_eq!(live_client(Some(&record), |pid| pid == 10), Some(10));
    assert_eq!(live_client(Some(&record), |_| false), None);
    assert_eq!(live_client(Some(&plain), |_| true), None);
    assert_eq!(live_client(None, |_| true), None);

    let thread = Uuid::new_v4();
    assert_eq!(
        Resume::Codex { thread }.session_id(),
        format!("codex:{thread}")
    );
    let session = Uuid::new_v4();
    assert_eq!(
        Resume::Claude {
            session,
            name: "n".into()
        }
        .session_id(),
        format!("claude:{session}")
    );
}

/* REQ-028: #82 S5, B-6 as amended: a process is a session's Codex client
only when the Codex program (first, or second after a listed interpreter:
the npm node form, a sh stand-in) resumes that thread as the first uuid
after the `resume` subcommand, whatever its prompt says (the app server
too); a uuid in the prompt, another thread, the app-server subcommand, an
unlisted interpreter or launcher, another program, a plain start, a uuid
flag value before the thread, a path with spaces and an ended process
(empty line) are not. */
#[test]
fn knows_a_sessions_own_codex_client() {
    let thread = Uuid::new_v4();
    let other = Uuid::new_v4();
    let program = std::path::Path::new("codex");
    let is = |line: String| is_client_of(&line, program, &thread);
    let flags = "--remote unix:// -m gpt-x -c model_reasoning_effort=high";
    assert!(is(format!("codex resume {flags} {thread} Kick off")));
    assert!(is(format!("/opt/bin/codex resume {flags} {thread}")));
    assert!(is(format!(
        "node /usr/local/bin/codex resume {flags} {thread} go"
    )));
    assert!(is(format!("/bin/sh /tmp/tools/codex resume {thread}")));
    assert!(
        is_client_of(
            &format!("/usr/bin/python3 /t/codex-x resume {thread}"),
            std::path::Path::new("/t/codex-x"),
            &thread
        ),
        "the configured program's file name"
    );

    assert!(!is(format!("codex resume {flags} {other} check {thread}")));
    assert!(!is(format!("codex resume {flags} {other}")));
    assert!(!is(format!("codex app-server resume {thread}")));
    assert!(!is(format!("codex app-server {thread}")));
    assert!(
        is(format!(
            "codex resume {flags} {thread} Never close the app-server"
        )),
        "the prompt may name the app server"
    );
    assert!(
        !is(format!("codex resume -c id={other} {other} {thread}")),
        "a uuid before the thread refuses"
    );
    assert!(
        !is(format!("/Apps/My Tools/codex resume {thread}")),
        "a path with spaces refuses"
    );
    assert!(!is(format!("ruby /usr/local/bin/codex resume {thread}")));
    assert!(
        !is(format!(
            "/usr/local/Cellar/python@3.14/3.14.0/Frameworks/Python.framework/Versions/3.14/Resources/Python.app/Contents/MacOS/Python /t/codex resume {thread}"
        )),
        "macOS framework Python is not on the list"
    );
    assert!(!is(format!("/usr/bin/env codex resume {thread}")));
    assert!(!is(format!("node /usr/local/bin/other resume {thread}")));
    assert!(!is(format!("codex-hold resume {thread}")));
    assert!(!is(format!("codex --remote unix:// {thread}")));
    assert!(!is(format!("codex {thread} resume {thread}")));
    assert!(!is(String::new()));
}

/* REQ-049: #82 S6 (B-4): after a restart a session whose record names a
client is back only under a live client of its own, never under the app
server's pid; any other session under its own process. */
#[test]
fn a_client_session_is_back_only_under_a_client() {
    let record = |client: Option<u32>| LaunchRecord {
        agent: Agent::Codex,
        role: "qa".into(),
        model: None,
        effort: None,
        by_user: true,
        flags: String::new(),
        cwd: "/w/mono".into(),
        name: "mono-qa-1".into(),
        prompt: "go".into(),
        last_seen: 5,
        client_pid: client,
        closed_at: None,
    };
    let client = record(Some(71));
    assert_eq!(back_pid(Some(&client), 700, Some(72)), Some(72));
    assert_eq!(
        back_pid(Some(&client), 700, None),
        None,
        "never the app server"
    );
    assert_eq!(back_pid(Some(&record(None)), 700, None), Some(700));
    assert_eq!(back_pid(None, 700, None), Some(700));
    assert_eq!(
        RestartRefusal::NoClient("mono-qa-1".into()).to_string(),
        "mono-qa-1 has no Codex client of its own any more; restart it in its terminal"
    );
}

/* REQ-049: M-2, #82 (root's decision): a Codex session of the app server
whose restart did not come back stays marked until it is back under a client
of its own, or a real scan no longer finds its thread; never by time, and
never on a failed scan. Any other session is told until it is listed again,
for FAILED_SHOWN_SECS. */
#[test]
fn a_failed_client_restart_ends_only_when_back_or_gone() {
    let later = FAILED_SHOWN_SECS * 10;
    assert!(
        failed_kept(true, Some(None), true, 0, later),
        "never by time"
    );
    assert!(!failed_kept(true, Some(Some(72)), true, 0, 1), "back");
    assert!(!failed_kept(true, None, true, 0, 1), "its thread is gone");
    assert!(
        failed_kept(true, None, false, 0, later),
        "a failed scan proves nothing"
    );
    assert!(
        !failed_kept(false, Some(Some(9)), true, 0, 1),
        "listed again"
    );
    assert!(failed_kept(false, None, true, 0, FAILED_SHOWN_SECS - 1));
    assert!(!failed_kept(false, None, true, 0, FAILED_SHOWN_SECS));
}

/* REQ-049: P-1: the no-launch-record reason says exactly why. */
#[test]
fn says_why_a_session_cannot_restart() {
    assert_eq!(
        RestartRefusal::NoRecord.to_string(),
        "No launch record: this session was started before restarts existed, or not by the bridge, so its start arguments are not known."
    );
    assert_eq!(
        RestartRefusal::Paired {
            name: "x".into(),
            host: "laptop-b".into()
        }
        .to_string(),
        "x is on laptop-b; restart it there"
    );
}

/* REQ-057: AC-2: a restart of a session that holds root is refused with
the same text as its close. */
#[test]
fn a_root_holder_is_refused_restart_with_the_close_text() {
    let holds = super::super::stop::HoldsRoot("boss".into());
    let text = "boss holds root; the bridge does not close or restart it";
    assert_eq!(RestartRefusal::from(holds.clone()).to_string(), text);
    assert_eq!(super::super::SpawnError::from(holds).to_string(), text);
}

/* REQ-057: AC-3 (N-4): a listing marks the session that holds root and
gives the one text, with no restart offered; other views carry no flag. */
#[test]
fn a_root_holder_is_listed_as_holding_root() {
    assert_eq!(
        serde_json::to_value(root_view("boss")).unwrap(),
        serde_json::json!({
            "holds_root": true,
            "refused": "boss holds root; the bridge does not close or restart it"
        })
    );
    let offered = crate::discovery::RestartView {
        ok: Some(true),
        refused: None,
        holds_root: None,
    };
    assert_eq!(
        serde_json::to_value(offered).unwrap(),
        serde_json::json!({"ok": true})
    );
}

proptest! {
    /* REQ-049: AC-3: a session that is not live is restarting exactly
    within its window: its messages wait before the deadline and it has
    ended (REQ-038) from the deadline on. */
    #[test]
    fn the_restarting_window_ends_at_its_deadline(start in 0u64..1_000_000, after in 0u64..400) {
        let until = start + RESTART_WINDOW_SECS;
        let now = start + after;
        prop_assert_eq!(restarting(Some(until), now), after < RESTART_WINDOW_SECS);
        prop_assert!(!restarting(None, now));
    }
}

/* REQ-049: P-1: a listing offers a restart for a session with a launch
record in a process of its own, and says why not otherwise. */
#[test]
fn lists_whether_a_session_can_restart() {
    assert_eq!(listed_restart("a", true, false), Ok(()));
    assert_eq!(
        listed_restart("a", false, false),
        Err(RestartRefusal::NoRecord)
    );
    assert_eq!(
        listed_restart("a", true, true),
        Err(RestartRefusal::SharedProcess("a".into()))
    );
}

/* REQ-049: R-6 (review finding 2): a restart's model and effort are the
dialog's when given ("" is no pick: the new role's default, else the
agent's); left alone, the record's value only when it was picked at the
start, so a value the old role's defaults gave yields to the new role's. */
#[test]
fn a_restart_keeps_only_picks_made_at_the_start() {
    use crate::spawn::choice::{self, RoleDefaults, Source};
    let picked = |value: &str, source| Chosen {
        value: value.into(),
        source,
    };
    let from_role = picked("old-model", Source::Role);
    let from_spawn = picked("own-model", Source::Spawn);
    assert_eq!(restart_pick(None, Some(&from_role)), None);
    assert_eq!(
        restart_pick(None, Some(&from_spawn)),
        Some("own-model".into())
    );
    assert_eq!(restart_pick(None, None), None);
    assert_eq!(restart_pick(Some(String::new()), Some(&from_spawn)), None);
    assert_eq!(
        restart_pick(Some("given".into()), Some(&from_role)),
        Some("given".into())
    );

    // Restarted with another role: its default, from the role.
    let reviewer =
        RoleDefaults::parse(None, (Some("new-model"), Some("low")), (None, None)).unwrap();
    let model = restart_pick(None, Some(&from_role));
    let effort = restart_pick(None, Some(&picked("high", Source::Role)));
    let choice = choice::resolve(
        Some(Agent::Claude),
        model.as_deref(),
        effort.as_deref(),
        &reviewer,
    )
    .unwrap();
    let (model, effort) = Chosen::of(&choice);
    assert_eq!(model, Some(picked("new-model", Source::Role)));
    assert_eq!(effort, Some(picked("low", Source::Role)));
    // An explicit model stays the start's own pick.
    let choice = choice::resolve(
        Some(Agent::Claude),
        restart_pick(Some("mine".into()), Some(&from_role)).as_deref(),
        None,
        &reviewer,
    )
    .unwrap();
    assert_eq!(Chosen::of(&choice).0, Some(picked("mine", Source::Spawn)));
}

/* REQ-049: AC-8, D-6: a restart whose session ignores SIGTERM says once
that nothing else was changed; another failed stop names its cause; a
session that ended anyway says it did not restart. */
#[test]
fn a_failed_stop_says_nothing_else_was_changed_once() {
    let stubborn = stop_failure_text("mono-qa-1", true, &StopFailure::DidNotExit);
    assert_eq!(
        stubborn,
        "mono-qa-1 did not exit within 10 s; nothing else was changed"
    );
    assert_eq!(stubborn.matches("nothing else was changed").count(), 1);
    assert_eq!(
        stop_failure_text(
            "mono-qa-1",
            true,
            &StopFailure::Other("No such process".into())
        ),
        "mono-qa-1 was not restarted; nothing else was changed: No such process"
    );
    assert_eq!(
        stop_failure_text("mono-qa-1", false, &StopFailure::DidNotExit),
        "mono-qa-1 ended and did not restart"
    );
    assert_eq!(
        stop_failure_text("mono-qa-1", false, &StopFailure::Other("gone".into())),
        "mono-qa-1 ended and did not restart: gone"
    );
}

/* REQ-028: #82 B-5, OQ-2 (S7): a session the bridge closed is marked in its
record, and stays hidden while its thread is still discovered (the app
server keeps it loaded); once the thread is no longer discovered its mark
ends, so a thread resumed later by hand is listed again; only a round that
really scanned the session's agent ends it. Unmarking restores the record. */
#[test]
fn a_closed_session_stays_hidden_while_its_thread_is_discovered() {
    let record = LaunchRecord {
        agent: Agent::Codex,
        role: "dev".into(),
        model: None,
        effort: None,
        by_user: false,
        flags: String::new(),
        cwd: "/w/mono".into(),
        name: "mono-dev-1".into(),
        prompt: "go".into(),
        last_seen: 1_000,
        client_pid: Some(42),
        closed_at: None,
    };
    let closed = marked_closed(&record, Some(1_005));
    assert_eq!(closed.closed_at, Some(1_005));
    assert_eq!(marked_closed(&closed, None), record);
    let launches = Launches {
        sessions: [
            ("codex:shown".to_owned(), record.clone()),
            ("codex:closed".to_owned(), closed.clone()),
            ("codex:gone".to_owned(), closed),
        ]
        .into(),
    };
    let discovered: std::collections::BTreeSet<&str> =
        ["codex:shown", "codex:closed", "codex:other"].into();
    let (hidden, ended) = hidden_closed(&launches, &discovered, &|_| true);
    assert_eq!(hidden, ["codex:closed".to_owned()].into());
    assert_eq!(ended, ["codex:gone".to_owned()]);
    // A round that did not scan Codex (its part kept from the last round,
    // which no longer lists a hidden session) ends no mark (S7 r2).
    let kept: std::collections::BTreeSet<&str> = ["codex:shown"].into();
    let (hidden, ended) = hidden_closed(&launches, &kept, &|id| !id.starts_with("codex:"));
    assert!(hidden.is_empty(), "{hidden:?}");
    assert!(ended.is_empty(), "{ended:?}");
}
