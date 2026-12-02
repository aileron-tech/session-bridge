//! Permission overrides for a remote Codex thread. Codex 0.173 ignores
//! these CLI choices on remote resume; apply them through its settings API.
use super::{SpawnError, flag_parts};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct Workspace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writable_roots: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network_access: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exclude_tmpdir_env_var: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exclude_slash_tmp: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NativeDefaults {
    #[serde(default)]
    sandbox_workspace_write: Option<Workspace>,
    #[serde(default)]
    approvals_reviewer: Option<Reviewer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Approval {
    Never,
    OnRequest,
    Untrusted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Sandbox {
    ReadOnly,
    WorkspaceWrite {
        #[serde(flatten)]
        workspace: Workspace,
    },
    DangerFullAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reviewer {
    User,
    #[serde(alias = "guardian_subagent")]
    AutoReview,
}

/// Only explicit launch choices; absent fields retain native configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<Approval>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<Sandbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approvals_reviewer: Option<Reviewer>,
}

impl Permissions {
    /// Resolve explicit workspace mode and the reviewer from current native
    /// config, never from a previous turn's potentially broader permissions.
    pub fn resolve(mut self, defaults: NativeDefaults) -> Self {
        self.approvals_reviewer = self
            .approvals_reviewer
            .or(defaults.approvals_reviewer)
            .or(Some(Reviewer::User));
        if let Some(Sandbox::WorkspaceWrite { workspace }) = &mut self.sandbox_policy {
            let configured = defaults.sandbox_workspace_write.unwrap_or_default();
            workspace.writable_roots = workspace
                .writable_roots
                .take()
                .or(configured.writable_roots);
            workspace.network_access = workspace.network_access.or(configured.network_access);
            workspace.exclude_tmpdir_env_var = workspace
                .exclude_tmpdir_env_var
                .or(configured.exclude_tmpdir_env_var);
            workspace.exclude_slash_tmp =
                workspace.exclude_slash_tmp.or(configured.exclude_slash_tmp);
        }
        self
    }
}

/// Native remote resume restores prior settings, not today's configured
/// defaults. Refuse an incomplete reset before stopping the existing client.
pub fn for_restart(args: &[String]) -> Result<Permissions, SpawnError> {
    match from_args(args)? {
        Some(policy) if policy.approval_policy.is_some() && policy.sandbox_policy.is_some() => Ok(policy),
        _ => Err(SpawnError::Flags("Remote Codex cannot reset configured permission defaults on restart. Choose Never ask with workspace sandbox, Auto review, or Bypass all; or specify both approval_policy and sandbox_mode in Run extra flags. To use native defaults, start a new session. The existing client was not stopped.".into())),
    }
}

fn unsupported(key: &str, value: &str) -> SpawnError {
    SpawnError::Flags(format!(
        "unsupported remote Codex {key}: {value}; choose a Run approval mode"
    ))
}

fn approval(value: &str) -> Result<Approval, SpawnError> {
    match value {
        "never" => Ok(Approval::Never),
        "on-request" => Ok(Approval::OnRequest),
        "untrusted" => Ok(Approval::Untrusted),
        _ => Err(unsupported("approval_policy", value)),
    }
}

fn sandbox(value: &str) -> Result<Sandbox, SpawnError> {
    match value {
        "read-only" => Ok(Sandbox::ReadOnly),
        "workspace-write" => Ok(Sandbox::WorkspaceWrite {
            workspace: Workspace::default(),
        }),
        "danger-full-access" => Ok(Sandbox::DangerFullAccess),
        _ => Err(unsupported("sandbox_mode", value)),
    }
}

/// Resolve the permission subset of validated argv. Explicit permission
/// switches win over config overrides, as Codex's CLI does. Other flags
/// are consumed with their values so an image/model value cannot be a flag.
pub fn from_args(args: &[String]) -> Result<Option<Permissions>, SpawnError> {
    let mut config = Permissions::default();
    let mut switches = Permissions::default();
    let mut workspace = Workspace::default();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let (name, attached) = flag_parts(word);
        let takes_value = matches!(
            name.as_str(),
            "-a" | "--ask-for-approval" | "-s" | "--sandbox" | "--remote"
        ) || super::allowed_flag(super::Agent::Codex, &name) == Some(true);
        let value = if takes_value {
            Some(
                attached
                    .or_else(|| words.next().cloned())
                    .ok_or_else(|| unsupported(&name, "missing value"))?,
            )
        } else {
            None
        };
        match name.as_str() {
            "--yolo" | "--dangerously-bypass-approvals-and-sandbox" => {
                switches.approval_policy = Some(Approval::Never);
                switches.sandbox_policy = Some(Sandbox::DangerFullAccess);
            }
            "--approve-for-me" => {
                switches.approval_policy = Some(Approval::OnRequest);
                switches.sandbox_policy = Some(Sandbox::WorkspaceWrite {
                    workspace: Workspace::default(),
                });
                switches.approvals_reviewer = Some(Reviewer::AutoReview);
            }
            "-a" | "--ask-for-approval" => {
                switches.approval_policy = Some(approval(value.as_deref().unwrap_or_default())?);
            }
            "-s" | "--sandbox" => {
                switches.sandbox_policy = Some(sandbox(value.as_deref().unwrap_or_default())?);
            }
            "-c" | "--config" => {
                let Some((key, raw)) = value.as_deref().and_then(|v| v.split_once('=')) else {
                    continue;
                };
                let key = key.trim().trim_matches(['\'', '"']);
                let parsed = raw.parse::<toml_edit::Value>().ok();
                let value = parsed
                    .as_ref()
                    .and_then(toml_edit::Value::as_str)
                    .unwrap_or(raw)
                    .trim();
                match key {
                    "approval_policy" => config.approval_policy = Some(approval(value)?),
                    "sandbox_mode" => config.sandbox_policy = Some(sandbox(value)?),
                    "approvals_reviewer" => {
                        config.approvals_reviewer = Some(match value {
                            "user" => Reviewer::User,
                            "auto_review" | "guardian_subagent" => Reviewer::AutoReview,
                            _ => return Err(unsupported(key, value)),
                        })
                    }
                    "sandbox_workspace_write.network_access" => {
                        workspace.network_access = Some(
                            parsed
                                .as_ref()
                                .and_then(toml_edit::Value::as_bool)
                                .ok_or_else(|| unsupported(key, value))?,
                        )
                    }
                    "sandbox_workspace_write.exclude_tmpdir_env_var" => {
                        workspace.exclude_tmpdir_env_var = Some(
                            parsed
                                .as_ref()
                                .and_then(toml_edit::Value::as_bool)
                                .ok_or_else(|| unsupported(key, value))?,
                        )
                    }
                    "sandbox_workspace_write.exclude_slash_tmp" => {
                        workspace.exclude_slash_tmp = Some(
                            parsed
                                .as_ref()
                                .and_then(toml_edit::Value::as_bool)
                                .ok_or_else(|| unsupported(key, value))?,
                        )
                    }
                    "sandbox_workspace_write.writable_roots" => {
                        let array = parsed
                            .as_ref()
                            .and_then(toml_edit::Value::as_array)
                            .ok_or_else(|| unsupported(key, value))?;
                        workspace.writable_roots = Some(
                            array
                                .iter()
                                .map(|v| {
                                    v.as_str()
                                        .map(str::to_owned)
                                        .ok_or_else(|| unsupported(key, value))
                                })
                                .collect::<Result<_, _>>()?,
                        );
                    }
                    key if key.starts_with("approval_policy.")
                        || key.starts_with("sandbox_workspace_write") =>
                    {
                        return Err(unsupported(key, value));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let mut permissions = Permissions {
        approval_policy: switches.approval_policy.or(config.approval_policy),
        sandbox_policy: switches.sandbox_policy.or(config.sandbox_policy),
        approvals_reviewer: switches.approvals_reviewer.or(config.approvals_reviewer),
    };
    if let Some(Sandbox::WorkspaceWrite {
        workspace: selected,
    }) = &mut permissions.sandbox_policy
    {
        *selected = workspace;
    } else if workspace != Workspace::default() {
        return Err(unsupported(
            "sandbox_workspace_write",
            "requires explicit workspace-write sandbox mode",
        ));
    }
    Ok((permissions != Permissions::default()).then_some(permissions))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(line: &str) -> Option<Permissions> {
        from_args(&super::super::split_flags(line).unwrap()).unwrap()
    }

    /* REQ-034, REQ-049: Issue #171: no guessed defaults or stale bypass
    when a remote restart asks for an incomplete permission reset. */
    #[test]
    fn restart_requires_explicit_approval_and_sandbox() {
        for line in [
            "--search",
            "-a on-request",
            "-a never",
            "-s workspace-write",
        ] {
            assert!(
                for_restart(&super::super::split_flags(line).unwrap()).is_err(),
                "{line}"
            );
        }
        for line in [
            "--yolo",
            "--approve-for-me",
            "-a never -s workspace-write",
            "-c approval_policy=on-request -c sandbox_mode=read-only",
        ] {
            assert!(
                for_restart(&super::super::split_flags(line).unwrap()).is_ok(),
                "{line}"
            );
        }
    }

    /* REQ-034: Issue #171: explicit workspace mode preserves native roots
    and network settings; explicit launch overrides win and reviewer resets. */
    #[test]
    fn resolves_workspace_and_reviewer_from_native_config() {
        let defaults: NativeDefaults = serde_json::from_value(serde_json::json!({
            "approvals_reviewer": "user", "sandbox_workspace_write": {
                "writable_roots": ["/configured"], "network_access": true,
                "exclude_tmpdir_env_var": true, "exclude_slash_tmp": true
            }
        }))
        .unwrap();
        let policy = parse(
            "-a on-request -s workspace-write -c sandbox_workspace_write.network_access=false",
        )
        .unwrap()
        .resolve(defaults);
        assert_eq!(
            serde_json::to_value(policy).unwrap(),
            serde_json::json!({
                "approvalPolicy": "on-request", "approvalsReviewer": "user", "sandboxPolicy": {
                    "type": "workspaceWrite", "writableRoots": ["/configured"], "networkAccess": false,
                    "excludeTmpdirEnvVar": true, "excludeSlashTmp": true
                }
            })
        );
        assert_eq!(
            parse("--approve-for-me")
                .unwrap()
                .resolve(NativeDefaults::default())
                .approvals_reviewer,
            Some(Reviewer::AutoReview)
        );
    }

    /* REQ-034: Issue #171: native settings receive the actual launch policy,
    including explicit config choices and permission-switch precedence. */
    #[test]
    fn resolves_remote_permission_choices() {
        assert_eq!(parse("--remote unix:// --search"), None);
        assert_eq!(
            parse("-c approval_policy=on-request"),
            Some(Permissions {
                approval_policy: Some(Approval::OnRequest),
                ..Permissions::default()
            })
        );
        assert_eq!(
            parse("--yolo -c approval_policy=on-request"),
            Some(Permissions {
                approval_policy: Some(Approval::Never),
                sandbox_policy: Some(Sandbox::DangerFullAccess),
                ..Permissions::default()
            })
        );
        assert_eq!(
            parse("--approve-for-me"),
            Some(Permissions {
                approval_policy: Some(Approval::OnRequest),
                sandbox_policy: Some(Sandbox::WorkspaceWrite {
                    workspace: Workspace::default()
                }),
                approvals_reviewer: Some(Reviewer::AutoReview)
            })
        );
        assert_eq!(
            parse("-a never -s workspace-write"),
            Some(Permissions {
                approval_policy: Some(Approval::Never),
                sandbox_policy: Some(Sandbox::WorkspaceWrite {
                    workspace: Workspace::default()
                }),
                ..Permissions::default()
            })
        );
        assert_eq!(
            parse("--config=approval_policy=\"on-request\" -c sandbox_mode=read-only"),
            Some(Permissions {
                approval_policy: Some(Approval::OnRequest),
                sandbox_policy: Some(Sandbox::ReadOnly),
                ..Permissions::default()
            })
        );
        assert_eq!(parse("-m --yolo -i --approve-for-me"), None);
        assert!(
            from_args(&super::super::split_flags("-c approval_policy=unknown").unwrap()).is_err()
        );
    }
}
