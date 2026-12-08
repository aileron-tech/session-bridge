//! A started session's model and effort (REQ-045). Pure: the values a role
//! keeps per agent, which one a spawn uses (the spawn's own, else the role's
//! default for that agent, else none), and the agent flags they become.
//!
//! A model is checked by form only (no agent offers a stable list): one safe
//! argument that can never be read as a flag. Efforts are the agents' own
//! values: Claude Code 2.1.332 (`--effort`), and codex-cli 0.172.0
//! (`ReasoningEffort`, vendor/codex/codex-rs/protocol/src/openai_models.rs:74,
//! without its `Custom` variant). Update them with those versions.
use super::{Agent, SpawnError, allowed_flag, config_key, flag_parts};
use serde::{Deserialize, Serialize};

/// The longest model name accepted.
pub const MODEL_MAX: usize = 100;

/// A model name: 1 to 100 of letters, digits, `.`, `_`, `:`, `/`, `@` or
/// `-`, starting with a letter or digit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Model(String);
impl Model {
    pub fn parse(text: &str) -> Result<Model, SpawnError> {
        let well_formed = (1..=MODEL_MAX).contains(&text.len())
            && text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._:/@-".contains(c));
        if well_formed {
            Ok(Model(text.to_owned()))
        } else {
            Err(SpawnError::Model)
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Model {
    type Error = SpawnError;
    fn try_from(text: String) -> Result<Model, SpawnError> {
        Model::parse(&text)
    }
}
impl From<Model> for String {
    fn from(model: Model) -> String {
        model.0
    }
}

/// An agent's effort levels: their names, in the agent's order.
pub trait Level: Copy + Eq + Sized + 'static {
    const AGENT: Agent;
    const ALL: &'static [Self];
    fn name(self) -> &'static str;
    fn parse(text: &str) -> Result<Self, SpawnError> {
        Self::ALL
            .iter()
            .copied()
            .find(|level| level.name() == text)
            .ok_or_else(|| SpawnError::Effort {
                agent: Self::AGENT.program(),
                allowed: Self::ALL
                    .iter()
                    .map(|l| l.name())
                    .collect::<Vec<_>>()
                    .join(", "),
            })
    }
}

/// Claude Code's `--effort` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClaudeEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}
impl Level for ClaudeEffort {
    const AGENT: Agent = Agent::Claude;
    const ALL: &'static [Self] = &[Self::Low, Self::Medium, Self::High, Self::Xhigh, Self::Max];
    fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

/// Codex's `model_reasoning_effort` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodexEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Ultra,
    Persistent,
}
impl Level for CodexEffort {
    const AGENT: Agent = Agent::Codex;
    const ALL: &'static [Self] = &[
        Self::None,
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::Xhigh,
        Self::Max,
        Self::Ultra,
        Self::Persistent,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Ultra => "ultra",
            Self::Persistent => "persistent",
        }
    }
}

/// Antigravity CLI (`agy`) `--effort` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AntigravityEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}
impl Level for AntigravityEffort {
    const AGENT: Agent = Agent::Antigravity;
    const ALL: &'static [Self] = &[Self::Low, Self::Medium, Self::High, Self::Xhigh, Self::Max];
    fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

/// One agent's defaults within a role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound(deserialize = "E: Deserialize<'de>"))]
pub struct Defaults<E> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Model>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<E>,
}
impl<E> Default for Defaults<E> {
    fn default() -> Self {
        Defaults {
            model: None,
            effort: None,
        }
    }
}
impl<E> Defaults<E> {
    pub fn is_empty(&self) -> bool {
        self.model.is_none() && self.effort.is_none()
    }
}

/// A role's start defaults: its agent, and per agent a model and an effort
/// (a model name means nothing to the other agent). Each is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Agent>,
    #[serde(default, skip_serializing_if = "Defaults::is_empty")]
    pub claude: Defaults<ClaudeEffort>,
    #[serde(default, skip_serializing_if = "Defaults::is_empty")]
    pub codex: Defaults<CodexEffort>,
    #[serde(default, skip_serializing_if = "Defaults::is_empty")]
    pub antigravity: Defaults<AntigravityEffort>,
}
impl RoleDefaults {
    pub fn is_empty(&self) -> bool {
        self.agent.is_none()
            && self.claude.is_empty()
            && self.codex.is_empty()
            && self.antigravity.is_empty()
    }
    /// Defaults from the admin page's fields: each value checked, nothing
    /// kept when one is refused (AC-4).
    pub fn parse(
        agent: Option<Agent>,
        claude: (Option<&str>, Option<&str>),
        codex: (Option<&str>, Option<&str>),
    ) -> Result<RoleDefaults, SpawnError> {
        Ok(RoleDefaults {
            agent,
            claude: Defaults {
                model: claude.0.map(Model::parse).transpose()?,
                effort: claude.1.map(ClaudeEffort::parse).transpose()?,
            },
            codex: Defaults {
                model: codex.0.map(Model::parse).transpose()?,
                effort: codex.1.map(CodexEffort::parse).transpose()?,
            },
            antigravity: Defaults::default(),
        })
    }
    /// Adds validated Antigravity model and effort defaults.
    pub fn with_antigravity(
        mut self,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<RoleDefaults, SpawnError> {
        self.antigravity = Defaults {
            model: model.map(Model::parse).transpose()?,
            effort: effort.map(AntigravityEffort::parse).transpose()?,
        };
        Ok(self)
    }
}

/// Where a used value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Spawn,
    Role,
}

/// One agent's model and effort used, each with its source; none means the
/// agent's own default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentChoice<E> {
    pub model: Option<(Model, Source)>,
    pub effort: Option<(E, Source)>,
}
impl<E> Default for AgentChoice<E> {
    fn default() -> Self {
        AgentChoice {
            model: None,
            effort: None,
        }
    }
}

/// What a spawn runs with, per agent, so an effort is always the agent's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunChoice {
    Claude(AgentChoice<ClaudeEffort>),
    Codex(AgentChoice<CodexEffort>),
    Antigravity(AgentChoice<AntigravityEffort>),
}
impl RunChoice {
    /// The agent's own model and effort: today's arguments.
    pub fn plain(agent: Agent) -> RunChoice {
        match agent {
            Agent::Claude => RunChoice::Claude(AgentChoice::default()),
            Agent::Codex => RunChoice::Codex(AgentChoice::default()),
            Agent::Antigravity => RunChoice::Antigravity(AgentChoice::default()),
        }
    }
    pub fn agent(&self) -> Agent {
        match self {
            RunChoice::Claude(_) => Agent::Claude,
            RunChoice::Codex(_) => Agent::Codex,
            RunChoice::Antigravity(_) => Agent::Antigravity,
        }
    }
    pub fn model(&self) -> Option<&(Model, Source)> {
        match self {
            RunChoice::Claude(c) => c.model.as_ref(),
            RunChoice::Codex(c) => c.model.as_ref(),
            RunChoice::Antigravity(c) => c.model.as_ref(),
        }
    }
    /// The effort's name and source.
    pub fn effort(&self) -> Option<(&'static str, Source)> {
        match self {
            RunChoice::Claude(c) => c.effort.map(|(e, s)| (e.name(), s)),
            RunChoice::Codex(c) => c.effort.map(|(e, s)| (e.name(), s)),
            RunChoice::Antigravity(c) => c.effort.map(|(e, s)| (e.name(), s)),
        }
    }
}

fn pick<T>(spawn: Option<T>, default: Option<T>) -> Option<(T, Source)> {
    spawn
        .map(|v| (v, Source::Spawn))
        .or_else(|| default.map(|v| (v, Source::Role)))
}

/// The spawn's model and effort (read as `E`), else the defaults.
fn agent_choice<E: Level>(
    model: Option<Model>,
    effort: Option<&str>,
    defaults: &Defaults<E>,
) -> Result<AgentChoice<E>, SpawnError> {
    Ok(AgentChoice {
        model: pick(model, defaults.model.clone()),
        effort: pick(effort.map(E::parse).transpose()?, defaults.effort),
    })
}

/// The choice for a spawn: the given agent, else the role's; then the
/// spawn's model and effort, else that agent's role defaults. The effort is
/// read as one of the resolved agent's values.
pub fn resolve(
    agent: Option<Agent>,
    model: Option<&str>,
    effort: Option<&str>,
    defaults: &RoleDefaults,
) -> Result<RunChoice, SpawnError> {
    let agent = agent.or(defaults.agent).ok_or(SpawnError::NoAgent)?;
    let model = model.map(Model::parse).transpose()?;
    Ok(match agent {
        Agent::Claude => RunChoice::Claude(agent_choice(model, effort, &defaults.claude)?),
        Agent::Codex => RunChoice::Codex(agent_choice(model, effort, &defaults.codex)?),
        Agent::Antigravity => {
            RunChoice::Antigravity(agent_choice(model, effort, &defaults.antigravity)?)
        }
    })
}

/// The agent flags for a choice, each value its own argument.
pub fn choice_flags(choice: &RunChoice) -> Vec<String> {
    let mut args = Vec::new();
    if let Some((model, _)) = choice.model() {
        let flag = match choice.agent() {
            Agent::Claude | Agent::Antigravity => "--model",
            Agent::Codex => "-m",
        };
        args.extend([flag.to_owned(), model.as_str().to_owned()]);
    }
    if let Some((effort, _)) = choice.effort() {
        match choice.agent() {
            Agent::Claude | Agent::Antigravity => {
                args.extend(["--effort".to_owned(), effort.to_owned()])
            }
            Agent::Codex => args.extend([
                "-c".to_owned(),
                format!("model_reasoning_effort=\"{effort}\""),
            ]),
        }
    }
    args
}

/// A setting a spawn may choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Model,
    Effort,
    Approval,
    Search,
}

/// Whether the flag `name` with `value` sets `setting` for `agent`.
fn sets(agent: Agent, setting: Setting, name: &str, value: Option<&str>) -> bool {
    let key = || value.map(config_key);
    let config = matches!(name, "-c" | "--config");
    match (agent, setting) {
        (Agent::Claude | Agent::Antigravity, Setting::Model) => name == "--model",
        (Agent::Claude | Agent::Antigravity, Setting::Effort) => name == "--effort",
        (Agent::Codex, Setting::Model) => {
            matches!(name, "-m" | "--model") || (config && key().as_deref() == Some("model"))
        }
        (Agent::Codex, Setting::Effort) => {
            config && key().as_deref() == Some("model_reasoning_effort")
        }
        (Agent::Codex, Setting::Approval) => config && key().as_deref() == Some("approval_policy"),
        (Agent::Codex, Setting::Search) => {
            name == "--search"
                || (config
                    && matches!(
                        key().as_deref(),
                        Some(
                            "web_search"
                                | "features.web_search"
                                | "features.web_search_cached"
                                | "features.web_search_request"
                        )
                    ))
                || (matches!(name, "--enable" | "--disable")
                    && matches!(
                        value,
                        Some("web_search" | "web_search_cached" | "web_search_request")
                    ))
        }
        (Agent::Claude | Agent::Antigravity, Setting::Approval | Setting::Search) => false,
    }
}

/// `words` (extra flags that passed `check_flags`) without the flags that
/// set `setting`, each with its value; the other words keep their order.
pub fn strip_setting(agent: Agent, words: &[String], setting: Setting) -> Vec<String> {
    let mut kept = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let (name, attached) = flag_parts(&words[i]);
        let takes_value = allowed_flag(agent, &name).unwrap_or(false);
        let next = (takes_value && attached.is_none())
            .then(|| words.get(i + 1))
            .flatten();
        let value = attached.as_deref().or(next.map(String::as_str));
        let span = if next.is_some() { 2 } else { 1 };
        if !sets(agent, setting, &name, value) {
            kept.extend(words[i..i + span].iter().cloned());
        }
        i += span;
    }
    kept
}

#[cfg(test)]
#[path = "choice_tests.rs"]
mod tests;
