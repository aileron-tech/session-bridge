//! The `session-bridge spawn` arguments (REQ-028, REQ-045). Pure.
use super::Agent;

/// `session-bridge spawn <agent> <role> [--project p] [--model m]
/// [--effort e]` (REQ-045): the agent stays positional and required (D-4);
/// the flags come in any order after the positionals, each once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnArgs {
    pub agent: Agent,
    pub role: String,
    pub project: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Reads the words after `spawn`; values are checked when the bridge
/// resolves them.
pub fn parse_spawn_args(words: &[String]) -> Result<SpawnArgs, String> {
    let usage = "spawn <claude|codex|antigravity> <role> [--project <name-or-path>] [--model <model>] [--effort <effort>]";
    let [agent, role, rest @ ..] = words else {
        return Err(format!("Usage: {usage}"));
    };
    let agent = Agent::parse(agent)
        .ok_or_else(|| format!("Unknown agent {agent}: claude, codex or antigravity"))?;
    let mut parsed = SpawnArgs {
        agent,
        role: role.clone(),
        project: None,
        model: None,
        effort: None,
    };
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let slot = match flag.as_str() {
            "--project" => &mut parsed.project,
            "--model" => &mut parsed.model,
            "--effort" => &mut parsed.effort,
            _ => return Err(format!("Unknown argument {flag}. Usage: {usage}")),
        };
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        if slot.replace(value.clone()).is_some() {
            return Err(format!("{flag} is given twice"));
        }
    }
    Ok(parsed)
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
