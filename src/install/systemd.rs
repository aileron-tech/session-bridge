// Linux supervision through the invoking user's systemd manager.
use super::ServiceState;
use std::path::Path;

fn classify_unit(
    expected: &Path,
    load_state: &str,
    fragment: &str,
) -> Result<ServiceState, &'static str> {
    let path = fragment.trim();
    if load_state == "not-found" && path.is_empty() {
        Ok(ServiceState::NotInstalled)
    } else if load_state != "loaded" || path.is_empty() {
        Err("Cannot determine the owner of the systemd unit")
    } else if Path::new(path) == expected {
        Ok(ServiceState::Installed)
    } else {
        Ok(ServiceState::Elsewhere(path.into()))
    }
}

fn quote_value(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('%', "%%")
    )
}

fn quote_unit(value: &str) -> String {
    quote_value(value)
}

fn working_directory(value: &str) -> Result<String, &'static str> {
    if !Path::new(value).is_absolute()
        || value.contains(['\n', '\r', '\0'])
        || value.trim_end() != value
    {
        return Err("The systemd working directory is not a valid absolute path");
    }
    Ok(value.replace('%', "%%"))
}

async fn manager_output(
    program: &Path,
    args: &[&str],
    timeout: std::time::Duration,
) -> anyhow::Result<std::process::Output> {
    use anyhow::Context;
    use tokio::io::AsyncReadExt;
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("Starting {}", program.display()))?;
    let mut stdout = child.stdout.take().context("No manager stdout")?;
    let mut stderr = child.stderr.take().context("No manager stderr")?;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let result = tokio::time::timeout(timeout, async {
        tokio::try_join!(
            child.wait(),
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err)
        )
    })
    .await;
    let (status, _, _) = match result {
        Ok(result) => result?,
        Err(_) => {
            child
                .kill()
                .await
                .context("Stopping timed out manager command")?;
            anyhow::bail!("{} timed out", program.display());
        }
    };
    anyhow::ensure!(
        status.success(),
        "{} failed: {}{}",
        program.display(),
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    Ok(std::process::Output {
        status,
        stdout: out,
        stderr: err,
    })
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{classify_unit, manager_output, quote_unit, quote_value, working_directory};
    use crate::{
        daemon::Config,
        install::{ServiceState, Unregistered},
    };
    use anyhow::{Context, Result};
    use std::time::Duration;
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    const UNIT: &str = "session-bridge.service";
    const SYSTEMCTL: &str = "/usr/bin/systemctl";
    pub const EXECUTABLE: &str = "session-bridge";
    pub const SUPERVISOR: &str = "systemd --user";
    pub const CODEX_REQUIRED: bool = true;

    async fn manager(args: &[&str]) -> Result<std::process::Output> {
        manager_output(Path::new(SYSTEMCTL), args, Duration::from_secs(10)).await
    }

    pub fn definition(home: &Path) -> PathBuf {
        home.join(".config/systemd/user").join(UNIT)
    }

    pub async fn prepare(_config: &Config) -> Result<()> {
        Ok(())
    }

    pub fn replace_executable(temporary: &Path, executable: &Path) -> Result<()> {
        Ok(fs::rename(temporary, executable)?)
    }

    pub async fn state(home: &Path) -> Result<ServiceState> {
        let output = manager(&[
            "--user",
            "show",
            UNIT,
            "--all",
            "--property=FragmentPath",
            "--property=LoadState",
        ])
        .await?;
        let output = String::from_utf8_lossy(&output.stdout);
        let property = |name| output.lines().find_map(|line| line.strip_prefix(name));
        let load = property("LoadState=").context("systemctl did not report LoadState")?;
        let fragment =
            property("FragmentPath=").context("systemctl did not report FragmentPath")?;
        classify_unit(&definition(home), load, fragment).map_err(anyhow::Error::msg)
    }

    pub async fn register(config: &Config, home: &Path, executable: &Path) -> Result<()> {
        let path = definition(home);
        let parent = path.parent().context("No systemd unit directory")?;
        fs::create_dir_all(parent)?;
        let env = |name: &str, value: &str| {
            format!("Environment={}\n", quote_value(&format!("{name}={value}")))
        };
        let path_env =
            std::env::var("PATH").context("PATH is required for the systemd user service")?;
        let unit = format!(
            "[Unit]\nDescription=Session bridge\n[Service]\nType=simple\nExecStart=:{} daemon\nRestart=always\nRestartSec=5\nUMask=0077\nWorkingDirectory={}\n{}{}{}{}{}[Install]\nWantedBy=default.target\n",
            quote_unit(&executable.to_string_lossy()),
            working_directory(&home.to_string_lossy()).map_err(anyhow::Error::msg)?,
            env("HOME", &home.to_string_lossy()),
            env("PATH", &path_env),
            env("CODEX_HOME", &config.sources.codex_home.to_string_lossy()),
            env(
                "CLAUDE_CONFIG_DIR",
                &config.sources.claude_home.to_string_lossy()
            ),
            env("SESSION_BRIDGE_CODEX_BIN", &config.codex.to_string_lossy())
        );
        fs::write(&path, unit)?;
        crate::platform::set_mode(&path, 0o600)?;
        manager(&["--user", "daemon-reload"]).await?;
        manager(&["--user", "enable", &path.to_string_lossy()]).await?;
        manager(&["--user", "restart", UNIT]).await?;
        Ok(())
    }

    pub async fn stop(_config: &Config) -> Result<()> {
        manager(&["--user", "stop", UNIT]).await.map(|_| ())
    }

    pub async fn unregister(config: &Config, home: &Path) -> Result<Unregistered> {
        let loaded = match state(home).await? {
            ServiceState::Elsewhere(owner) => return Ok(Unregistered::Elsewhere(owner)),
            ServiceState::Installed => {
                stop(config).await?;
                manager(&["--user", "disable", UNIT]).await?;
                true
            }
            ServiceState::NotInstalled => false,
        };
        let path = definition(home);
        let existed = match fs::remove_file(&path) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        };
        if existed {
            manager(&["--user", "daemon-reload"]).await?;
        }
        Ok(if loaded || existed {
            Unregistered::Removed
        } else {
            Unregistered::NotInstalled
        })
    }

    pub async fn start() -> Result<()> {
        manager(&["--user", "start", UNIT]).await.map(|_| ())
    }
}

#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-021: a loaded unit from another home is not treated as this home's service. */
    #[test]
    fn identifies_the_owner_of_a_loaded_unit() {
        let own = std::path::Path::new("/home/alice/.config/systemd/user/session-bridge.service");
        assert_eq!(
            classify_unit(own, "not-found", "").unwrap(),
            super::super::ServiceState::NotInstalled
        );
        assert_eq!(
            classify_unit(own, "loaded", own.to_str().unwrap()).unwrap(),
            super::super::ServiceState::Installed
        );
        assert_eq!(
            classify_unit(own, "loaded", "/home/bob/bridge.service").unwrap(),
            super::super::ServiceState::Elsewhere("/home/bob/bridge.service".into())
        );
        assert!(classify_unit(own, "loaded", "").is_err());
        assert!(classify_unit(own, "error", "").is_err());
    }

    /* REQ-021: systemd executable paths retain literal dollar signs and specifier escapes. */
    #[test]
    fn escapes_unit_values() {
        assert_eq!(
            quote_unit("/home/a b/%x/$cash\\q\""),
            "\"/home/a b/%%x/$cash\\\\q\\\"\""
        );
    }

    /* REQ-021: WorkingDirectory is an unquoted absolute path with escaped specifiers. */
    #[test]
    fn renders_working_directory_for_systemd() {
        assert_eq!(working_directory("/home/a b/%x").unwrap(), "/home/a b/%%x");
        assert!(working_directory("/home/a\nnext").is_err());
    }

    /* REQ-021: a hung supervisor command times out and its owned child is reaped. */
    #[tokio::test]
    async fn manager_timeout_reaps_the_child() {
        use std::{fs, os::unix::fs::PermissionsExt, time::Duration};
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("manager");
        let pid = dir.path().join("pid");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho $$ > '{}'\nexec /bin/sleep 30\n",
                pid.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let error = manager_output(&script, &[], Duration::from_millis(300))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("timed out"));
        let pid: i32 = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }

    /* REQ-021: a supervisor command failure is surfaced to the caller. */
    #[tokio::test]
    async fn manager_failure_is_reported() {
        let output = manager_output(
            std::path::Path::new("/bin/sh"),
            &["-c", "echo failed >&2; exit 7"],
            std::time::Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(output.to_string().contains("failed"));
    }
}
