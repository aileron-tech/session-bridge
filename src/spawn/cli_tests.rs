use super::*;

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

/* REQ-045: AC-13: `spawn <agent> <role>` keeps its old form and takes
--project, --model and --effort in any order, each once. */
#[test]
fn reads_the_spawn_arguments() {
    assert_eq!(
        parse_spawn_args(&words("claude qa")).unwrap(),
        SpawnArgs {
            agent: Agent::Claude,
            role: "qa".into(),
            project: None,
            model: None,
            effort: None,
        }
    );
    let all = parse_spawn_args(&words(
        "codex qa --effort high --project /w --model gpt-5.5",
    ))
    .unwrap();
    assert_eq!(all.agent, Agent::Codex);
    assert_eq!(all.project.as_deref(), Some("/w"));
    assert_eq!(all.model.as_deref(), Some("gpt-5.5"));
    assert_eq!(all.effort.as_deref(), Some("high"));
    for (bad, says) in [
        ("claude", "Usage"),
        ("gemini qa", "Unknown agent gemini"),
        ("claude qa --model", "--model needs a value"),
        ("claude qa --model a --model b", "--model is given twice"),
        (
            "claude qa --temperature 1",
            "Unknown argument --temperature",
        ),
    ] {
        let err = parse_spawn_args(&words(bad)).unwrap_err();
        assert!(err.contains(says), "{bad}: {err}");
    }
}
