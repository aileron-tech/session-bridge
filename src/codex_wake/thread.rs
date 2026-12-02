//! Creates and names a Codex thread on the user's app server, and stops a
//! thread's running turn (#82): the bridge makes the thread a session it
//! starts will resume, so it knows the thread id before the client runs. A
//! thread made by `thread/start` alone has no rollout and cannot be resumed;
//! `thread/name/set` writes it. Remote launch permissions are applied with
//! `thread/settings/update`: Codex 0.173 ignores those flags on remote resume.
//! `thread/start` itself retains native defaults (REQ-034). Building and
//! reading the messages is pure; the socket is infra.
use serde_json::{Map, Value, json};
use std::{fmt, path::PathBuf};
use uuid::Uuid;

/// Creates a thread in `cwd`, with the model and reasoning effort when
/// chosen. Never approvalPolicy or sandbox.
pub fn thread_start(id: u64, cwd: &str, model: Option<&str>, effort: Option<&str>) -> Value {
    let mut params = Map::new();
    params.insert("cwd".into(), json!(cwd));
    if let Some(model) = model {
        params.insert("model".into(), json!(model));
    }
    if let Some(effort) = effort {
        params.insert("config".into(), json!({"model_reasoning_effort": effort}));
    }
    json!({"id": id, "method": "thread/start", "params": params})
}
/// Names `thread`; this also writes its rollout.
pub fn thread_name_set(id: u64, thread: &Uuid, name: &str) -> Value {
    json!({"id": id, "method": "thread/name/set", "params": {
        "threadId": thread.to_string(), "name": name
    }})
}
/// Stops the running turn `turn` of `thread`.
pub fn turn_interrupt(id: u64, thread: &Uuid, turn: &str) -> Value {
    json!({"id": id, "method": "turn/interrupt", "params": {
        "threadId": thread.to_string(), "turnId": turn
    }})
}

/// Apply only explicit launch permission choices to this owned thread.
pub fn thread_permissions(
    id: u64,
    thread: &Uuid,
    permissions: &crate::spawn::permissions::Permissions,
) -> Value {
    #[derive(serde::Serialize)]
    struct Params<'a> {
        #[serde(rename = "threadId")]
        thread: &'a Uuid,
        #[serde(flatten)]
        permissions: &'a crate::spawn::permissions::Permissions,
    }
    json!({"id": id, "method": "thread/settings/update", "params": Params { thread, permissions }})
}

/// Resume without starting a turn, then apply future-turn settings before
/// the terminal client resumes. This also handles an unloaded restart.
#[cfg(unix)]
pub async fn set_permissions(
    socket: &std::path::Path,
    thread: &Uuid,
    cwd: &std::path::Path,
    permissions: &crate::spawn::permissions::Permissions,
) -> anyhow::Result<()> {
    use anyhow::Context;
    let run = async {
        let mut session = super::session::Session::open(socket).await?;
        #[derive(serde::Deserialize)]
        struct ConfigResponse {
            config: crate::spawn::permissions::NativeDefaults,
        }
        let response = session.call(2, json!({"id": 2, "method": "config/read", "params": {"cwd": cwd, "includeLayers": false}})).await?
            .map_err(|why| anyhow::anyhow!("Codex refused config/read: {why}"))?;
        let defaults: ConfigResponse = serde_json::from_value(response)
            .context("Codex returned malformed permission configuration")?;
        let permissions = permissions.clone().resolve(defaults.config);
        for (id, request) in [
            (
                3,
                json!({"id": 3, "method": "thread/resume", "params": {"threadId": thread}}),
            ),
            (4, thread_permissions(4, thread, &permissions)),
        ] {
            let method = request["method"]
                .as_str()
                .unwrap_or("thread settings")
                .to_owned();
            session
                .call(id, request)
                .await?
                .map_err(|why| anyhow::anyhow!("Codex refused {method}: {why}"))?;
        }
        Ok(())
    };
    tokio::time::timeout(super::LIMIT, run)
        .await
        .context("Codex did not apply the launch permissions in time")?
}

#[cfg(not(unix))]
pub async fn set_permissions(
    _socket: &std::path::Path,
    _thread: &Uuid,
    _cwd: &std::path::Path,
    _permissions: &crate::spawn::permissions::Permissions,
) -> anyhow::Result<()> {
    anyhow::bail!("Remote Codex permission settings are not available on this system")
}

/// A thread `thread/start` created: its id and its rollout's path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedThread {
    pub id: Uuid,
    pub path: PathBuf,
}
/// The thread in a `thread/start` result, if its id is a uuid and it names
/// a path. Pure.
pub fn started_thread(result: &Value) -> Option<StartedThread> {
    let thread = result.get("thread")?;
    let id = Uuid::parse_str(thread.get("id")?.as_str()?).ok()?;
    let path = thread.get("path")?.as_str().filter(|p| !p.is_empty())?;
    Some(StartedThread {
        id,
        path: PathBuf::from(path),
    })
}

/// Why no usable thread was created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadFailure {
    /// No app server on the socket, or the connection failed.
    Unreachable(String),
    /// Codex refused `step` (the method) with its reason.
    Refused { step: &'static str, why: String },
    /// Codex did not answer within the limit.
    TimedOut,
    /// The `thread/start` result had no thread id or path.
    Malformed,
    /// The thread was named, but its rollout is not at `path`.
    NoRollout(PathBuf),
}
impl fmt::Display for ThreadFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(why) => write!(f, "{why}"),
            Self::Refused { step, why } => write!(f, "Codex refused {step}: {why}"),
            Self::TimedOut => write!(f, "Codex app server did not answer in time"),
            Self::Malformed => write!(f, "Codex answered thread/start without a thread"),
            Self::NoRollout(path) => {
                write!(
                    f,
                    "Codex wrote no rollout for the thread at {}",
                    path.display()
                )
            }
        }
    }
}

/// What stopping a thread's running turn did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interrupt {
    /// The turn with this id was stopped.
    Interrupted(String),
    /// No turn runs (it ended, or the thread is not loaded).
    NoActiveTurn,
    Refused(String),
}

/// Creates a thread in `cwd` and names it `name` over one connection, and
/// gives its id only once its rollout exists (a thread without one cannot
/// be resumed).
#[cfg(unix)]
pub async fn create_thread(
    socket: &std::path::Path,
    cwd: &str,
    model: Option<&str>,
    effort: Option<&str>,
    name: &str,
) -> Result<Uuid, ThreadFailure> {
    let unreachable = |e: anyhow::Error| ThreadFailure::Unreachable(format!("{e:#}"));
    let run = async {
        let mut session = super::session::Session::open(socket)
            .await
            .map_err(unreachable)?;
        let started = session
            .call(2, thread_start(2, cwd, model, effort))
            .await
            .map_err(unreachable)?
            .map_err(|why| ThreadFailure::Refused {
                step: "thread/start",
                why,
            })?;
        let thread = started_thread(&started).ok_or(ThreadFailure::Malformed)?;
        session
            .call(3, thread_name_set(3, &thread.id, name))
            .await
            .map_err(unreachable)?
            .map_err(|why| ThreadFailure::Refused {
                step: "thread/name/set",
                why,
            })?;
        if !tokio::fs::try_exists(&thread.path).await.unwrap_or(false) {
            return Err(ThreadFailure::NoRollout(thread.path));
        }
        Ok(thread.id)
    };
    tokio::time::timeout(super::LIMIT, run)
        .await
        .map_err(|_| ThreadFailure::TimedOut)?
}

/// Stops the running turn of `thread`, if one runs.
#[cfg(unix)]
pub async fn interrupt(socket: &std::path::Path, thread: &Uuid) -> anyhow::Result<Interrupt> {
    use anyhow::Context;
    let run = async {
        let mut session = super::session::Session::open(socket).await?;
        let turns = match session.call(2, super::turns_list(2, thread)).await? {
            Ok(turns) => turns,
            Err(why) => return Ok(Interrupt::Refused(why)),
        };
        let Some(turn) = super::active_turn(&turns) else {
            return Ok(Interrupt::NoActiveTurn);
        };
        Ok(
            match session.call(3, turn_interrupt(3, thread, &turn)).await? {
                Ok(_) => Interrupt::Interrupted(turn),
                Err(why) => Interrupt::Refused(why),
            },
        )
    };
    tokio::time::timeout(super::LIMIT, run)
        .await
        .context("Codex app server did not answer in time")?
}

#[cfg(not(unix))]
pub async fn create_thread(
    _socket: &std::path::Path,
    _cwd: &str,
    _model: Option<&str>,
    _effort: Option<&str>,
    _name: &str,
) -> Result<Uuid, ThreadFailure> {
    Err(ThreadFailure::Unreachable(
        "Creating Codex threads is not available on this system".into(),
    ))
}
#[cfg(not(unix))]
pub async fn interrupt(_socket: &std::path::Path, _thread: &Uuid) -> anyhow::Result<Interrupt> {
    anyhow::bail!("Stopping Codex turns is not available on this system")
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-041: thread/start carries the directory, and the model and effort
    only when chosen; never approvalPolicy or sandbox, which stay with the
    client's flags (REQ-034). */
    #[test]
    fn thread_start_carries_no_approvals() {
        let full = thread_start(2, "/w/mono", Some("gpt-x"), Some("high"));
        assert_eq!(
            full,
            json!({"id": 2, "method": "thread/start", "params": {
                "cwd": "/w/mono", "model": "gpt-x",
                "config": {"model_reasoning_effort": "high"}
            }})
        );
        let keys: Vec<&String> = full["params"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["config", "cwd", "model"]);
        assert_eq!(
            thread_start(4, "/w", None, None),
            json!({"id": 4, "method": "thread/start", "params": {"cwd": "/w"}})
        );
        for params in [
            full["params"].clone(),
            thread_start(4, "/w", None, None)["params"].clone(),
        ] {
            assert!(params.get("approvalPolicy").is_none(), "{params}");
            assert!(params.get("sandbox").is_none(), "{params}");
        }
    }

    /* REQ-028: The thread is named by its id and the bridge's name, and a
    running turn is stopped by its id. */
    #[test]
    fn builds_name_and_interrupt() {
        let thread = Uuid::nil();
        assert_eq!(
            thread_name_set(3, &thread, "mono-reviewer-1"),
            json!({"id": 3, "method": "thread/name/set", "params": {
                "threadId": thread.to_string(), "name": "mono-reviewer-1"
            }})
        );
        assert_eq!(
            turn_interrupt(3, &thread, "t9"),
            json!({"id": 3, "method": "turn/interrupt", "params": {
                "threadId": thread.to_string(), "turnId": "t9"
            }})
        );
    }

    /* REQ-028: A thread/start result gives the thread's id and rollout path;
    a missing or malformed id, or a missing path, gives none. */
    #[test]
    fn reads_the_started_thread() {
        let id = "01a2296e-e275-7c33-b595-6cae09c362d5";
        let good = json!({"thread": {"id": id, "path": "/h/sessions/rollout.jsonl", "name": null}});
        assert_eq!(
            started_thread(&good),
            Some(StartedThread {
                id: Uuid::parse_str(id).unwrap(),
                path: PathBuf::from("/h/sessions/rollout.jsonl"),
            })
        );
        assert_eq!(started_thread(&json!({"thread": {"path": "/p"}})), None);
        assert_eq!(
            started_thread(&json!({"thread": {"id": "not-a-uuid", "path": "/p"}})),
            None
        );
        assert_eq!(started_thread(&json!({"thread": {"id": id}})), None);
        assert_eq!(
            started_thread(&json!({"thread": {"id": id, "path": ""}})),
            None
        );
        assert_eq!(started_thread(&json!({})), None);
        assert_eq!(started_thread(&Value::Null), None);
        assert_eq!(
            ThreadFailure::Refused {
                step: "thread/start",
                why: "no".into()
            }
            .to_string(),
            "Codex refused thread/start: no"
        );
    }
}
