use super::*;
use proptest::prelude::*;

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

fn defaults() -> RoleDefaults {
    RoleDefaults {
        agent: Some(Agent::Codex),
        claude: Defaults {
            model: Some(Model::parse("opus").unwrap()),
            effort: Some(ClaudeEffort::High),
        },
        codex: Defaults {
            model: Some(Model::parse("gpt-5.5-codex").unwrap()),
            effort: Some(CodexEffort::Minimal),
        },
        antigravity: Defaults::default(),
    }
}

/* REQ-045: AC-4: a model is one safe argument (letters, digits, . _ : / @ -,
starting with a letter or digit, at most 100); an effort is one of the agent's
values, and a refused one names the allowed values. */
#[test]
fn refuses_malformed_models_and_unknown_efforts() {
    for good in [
        "opus",
        "claude-opus-5-5",
        "gpt-5.5-codex",
        "org/model:tag",
        "m@v1",
        "9b",
    ] {
        assert!(Model::parse(good).is_ok(), "{good}");
    }
    let long = "a".repeat(101);
    for bad in [
        "-x",
        "--model",
        "",
        "a b",
        "a;b",
        "a=b",
        "a\"b",
        "é",
        long.as_str(),
    ] {
        assert_eq!(Model::parse(bad), Err(SpawnError::Model), "{bad:?}");
    }
    assert!(Model::parse(&"a".repeat(100)).is_ok());

    let claude = ClaudeEffort::parse("ultra").unwrap_err();
    assert_eq!(
        claude.to_string(),
        "A claude effort is one of: low, medium, high, xhigh, max"
    );
    let codex = CodexEffort::parse("Custom").unwrap_err();
    assert_eq!(
        codex.to_string(),
        "A codex effort is one of: none, minimal, low, medium, high, xhigh, max, ultra, persistent"
    );
    assert_eq!(CodexEffort::parse("ultra"), Ok(CodexEffort::Ultra));
    assert!(ClaudeEffort::parse("High").is_err(), "names are exact");
}

/* REQ-045: AC-4, AC-1: role defaults keep only valid values in roles.json:
a hand-edited invalid model or effort is not read back. */
#[test]
fn role_defaults_round_trip_and_refuse_invalid_values() {
    let d = defaults();
    let json = serde_json::to_string(&d).unwrap();
    assert_eq!(
        json,
        r#"{"agent":"codex","claude":{"model":"opus","effort":"high"},"codex":{"model":"gpt-5.5-codex","effort":"minimal"}}"#
    );
    assert_eq!(serde_json::from_str::<RoleDefaults>(&json).unwrap(), d);
    assert_eq!(
        serde_json::to_string(&RoleDefaults::default()).unwrap(),
        "{}"
    );
    assert!(serde_json::from_str::<RoleDefaults>(r#"{"claude":{"model":"-x"}}"#).is_err());
    assert!(serde_json::from_str::<RoleDefaults>(r#"{"claude":{"effort":"ultra"}}"#).is_err());
}

/* REQ-045: AC-7: the agent is the spawn's, else the role's default; with
neither the spawn is refused. */
#[test]
fn the_agent_comes_from_the_spawn_else_the_role() {
    let d = defaults();
    assert_eq!(resolve(None, None, None, &d).unwrap().agent(), Agent::Codex);
    assert_eq!(
        resolve(Some(Agent::Claude), None, None, &d)
            .unwrap()
            .agent(),
        Agent::Claude
    );
    let err = resolve(None, None, None, &RoleDefaults::default()).unwrap_err();
    assert_eq!(err, SpawnError::NoAgent);
    assert_eq!(
        err.to_string(),
        "choose an agent: the role has no default agent"
    );
}

/* REQ-045: AC-8: Claude gets --model and --effort, Codex -m and
-c model_reasoning_effort="<e>"; each value is its own argument. */
#[test]
fn choice_flags_are_the_agents_own() {
    let claude = resolve(
        Some(Agent::Claude),
        Some("sonnet"),
        Some("xhigh"),
        &RoleDefaults::default(),
    )
    .unwrap();
    assert_eq!(
        choice_flags(&claude),
        strings(&["--model", "sonnet", "--effort", "xhigh"])
    );
    let codex = resolve(
        Some(Agent::Codex),
        Some("gpt-5.5"),
        Some("persistent"),
        &RoleDefaults::default(),
    )
    .unwrap();
    assert_eq!(
        choice_flags(&codex),
        strings(&[
            "-m",
            "gpt-5.5",
            "-c",
            "model_reasoning_effort=\"persistent\""
        ])
    );
    assert!(choice_flags(&RunChoice::plain(Agent::Claude)).is_empty());
    assert!(choice_flags(&RunChoice::plain(Agent::Codex)).is_empty());
    // An effort for the other agent is refused, not passed.
    assert!(
        resolve(
            Some(Agent::Claude),
            None,
            Some("minimal"),
            &RoleDefaults::default()
        )
        .is_err()
    );
    assert!(
        resolve(
            Some(Agent::Codex),
            Some("-x"),
            None,
            &RoleDefaults::default()
        )
        .is_err()
    );
}

/* REQ-045: AC-10: a chosen setting removes the same setting from the user's
extra flags, in every spelling, and keeps every other word in order. */
#[test]
fn strips_the_chosen_setting_in_every_spelling() {
    let claude = strings(&[
        "--verbose",
        "--model",
        "opus",
        "--add-dir",
        "/x",
        "--model=sonnet",
        "--effort",
        "low",
        "--effort=max",
        "--fallback-model",
        "haiku",
    ]);
    assert_eq!(
        strip_setting(Agent::Claude, &claude, Setting::Model),
        strings(&[
            "--verbose",
            "--add-dir",
            "/x",
            "--effort",
            "low",
            "--effort=max",
            "--fallback-model",
            "haiku"
        ])
    );
    assert_eq!(
        strip_setting(Agent::Claude, &claude, Setting::Effort),
        strings(&[
            "--verbose",
            "--model",
            "opus",
            "--add-dir",
            "/x",
            "--model=sonnet",
            "--fallback-model",
            "haiku"
        ])
    );
    let codex = strings(&[
        "--search",
        "-m",
        "a",
        "-mb",
        "--model",
        "c",
        "--model=d",
        "-c",
        "model=\"e\"",
        "--config=model=f",
        "-cmodel=g",
        "-c",
        "model_reasoning_effort=\"high\"",
        "--config",
        "model_reasoning_effort=low",
        "-c",
        "model_provider=\"x\"",
        "--enable",
        "web",
    ]);
    assert_eq!(
        strip_setting(Agent::Codex, &codex, Setting::Model),
        strings(&[
            "--search",
            "-c",
            "model_reasoning_effort=\"high\"",
            "--config",
            "model_reasoning_effort=low",
            "-c",
            "model_provider=\"x\"",
            "--enable",
            "web",
        ])
    );
    assert_eq!(
        strip_setting(Agent::Codex, &codex, Setting::Effort),
        strings(&[
            "--search",
            "-m",
            "a",
            "-mb",
            "--model",
            "c",
            "--model=d",
            "-c",
            "model=\"e\"",
            "--config=model=f",
            "-cmodel=g",
            "-c",
            "model_provider=\"x\"",
            "--enable",
            "web",
        ])
    );
}

fn maybe<T: std::fmt::Debug + Clone>(
    s: impl Strategy<Value = T>,
) -> impl Strategy<Value = Option<T>> {
    prop::option::of(s)
}

proptest! {
    /* REQ-045: AC-5: for every combination of spawn value set or not and
    role default set or not, the value used is the spawn's, else the default
    for that agent, else none, with its source; a default of the other agent
    never applies. */
    #[test]
    fn spawn_value_else_role_default_else_none(
        codex_agent in any::<bool>(),
        spawn_model in maybe("[a-z][a-z0-9.-]{0,12}"),
        spawn_effort in maybe(0usize..5),
        claude_model in maybe("[a-z][a-z0-9.-]{0,12}"),
        claude_effort in maybe(0usize..5),
        codex_model in maybe("[a-z][a-z0-9.-]{0,12}"),
        codex_effort in maybe(0usize..9),
    ) {
        let agent = if codex_agent { Agent::Codex } else { Agent::Claude };
        let d = RoleDefaults {
            agent: None,
            claude: Defaults {
                model: claude_model.as_deref().map(|m| Model::parse(m).unwrap()),
                effort: claude_effort.map(|i| ClaudeEffort::ALL[i]),
            },
            codex: Defaults {
                model: codex_model.as_deref().map(|m| Model::parse(m).unwrap()),
                effort: codex_effort.map(|i| CodexEffort::ALL[i]),
            },
            antigravity: Defaults::default(),
        };
        // A spawn effort valid for both agents' lists (Claude has 5 values).
        let spawn_effort_name = spawn_effort.map(|i| ClaudeEffort::ALL[i].name());
        let choice = resolve(Some(agent), spawn_model.as_deref(), spawn_effort_name, &d).unwrap();
        prop_assert_eq!(choice.agent(), agent);

        let (own_model, own_effort) = match agent {
            Agent::Claude => (claude_model.clone(), claude_effort.map(|i| ClaudeEffort::ALL[i].name())),
            Agent::Codex => (codex_model.clone(), codex_effort.map(|i| CodexEffort::ALL[i].name())),
            Agent::Antigravity => (None, None),
        };
        let want_model = spawn_model.clone().map(|m| (m, Source::Spawn))
            .or(own_model.map(|m| (m, Source::Role)));
        let got_model = choice.model().map(|(m, s)| (m.as_str().to_owned(), *s));
        prop_assert_eq!(got_model, want_model);
        let want_effort = spawn_effort_name.map(|e| (e, Source::Spawn))
            .or(own_effort.map(|e| (e, Source::Role)));
        let got_effort = choice.effort();
        prop_assert_eq!(got_effort, want_effort);
        // The effort is always the resolved agent's kind.
        prop_assert_eq!(matches!(choice, RunChoice::Codex(_)), codex_agent);
        // Nothing chosen and nothing defaulted: no flags at all (AC-6).
        if choice.model().is_none() && choice.effort().is_none() {
            prop_assert!(choice_flags(&choice).is_empty());
        }
    }
}
