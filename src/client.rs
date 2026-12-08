use crate::{
    daemon::Config,
    install,
    protocol::{Reply, Request},
    transport,
};
use anyhow::{Context, Result};
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// The process id of the running service.
pub async fn service_pid(config: &Config) -> Result<u32> {
    let mut stream = transport::connect(&config.socket()).await?;
    transport::write_frame(&mut stream, &Request::Health).await?;
    match transport::read_frame(&mut stream).await? {
        Reply::Health { pid } => Ok(pid),
        _ => anyhow::bail!("Unexpected daemon health response"),
    }
}
async fn probe(config: &Config) -> Result<()> {
    service_pid(config).await.map(|_| ())
}
/// How long a client waits for a bridge that is starting (REQ-050).
const START_WAIT: Duration = Duration::from_secs(30);

/// Waits until the bridge answers, at most `wait`.
async fn wait_until_up(config: &Config, wait: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + wait;
    while tokio::time::Instant::now() < deadline {
        if probe(config).await.is_ok() {
            return true;
        }
        sleep(Duration::from_millis(100)).await;
    }
    false
}

pub async fn ensure_running(config: &Config) -> Result<()> {
    ensure_running_within(config, START_WAIT).await
}
async fn ensure_running_within(config: &Config, wait: Duration) -> Result<()> {
    if probe(config).await.is_ok() {
        return Ok(());
    }
    // A bridge holds the lock while it starts (REQ-050): wait for it, and
    // never start a second one.
    if crate::platform::lock_held(&config.state.join("daemon.lock")) {
        anyhow::ensure!(
            wait_until_up(config, wait).await,
            "The bridge is still starting after {} s; inspect daemon.stderr.log",
            wait.as_secs()
        );
        return Ok(());
    }
    anyhow::ensure!(
        config.supervised,
        "No bridge is running for {}. Start one in a shell: session-bridge daemon",
        config.state.display()
    );
    install::start_service().await?;
    anyhow::ensure!(
        wait_until_up(config, wait).await,
        "Bridge did not recover within {} seconds; inspect daemon.stderr.log",
        wait.as_secs()
    );
    Ok(())
}
/// Like [`call`], but returns the bridge's reply as JSON without reading it
/// into this version's types: the MCP server forwards it as it is, so a
/// session's long-running MCP server keeps working when the bridge is
/// updated and replies with fields or states it does not know.
pub async fn call_value(config: &Config, request: &Request) -> Result<serde_json::Value> {
    ensure_running(config).await?;
    let mut stream = transport::connect(&config.socket()).await?;
    transport::write_frame(&mut stream, request).await?;
    // Do not retry a send after a response timeout: the daemon may have persisted it.
    let reply: serde_json::Value =
        timeout(Duration::from_secs(30), transport::read_frame(&mut stream))
            .await
            .context("Bridge response timed out; check status before resending")??;
    if reply["result"] == "error" {
        anyhow::bail!(
            "{}",
            reply["message"]
                .as_str()
                .unwrap_or("The bridge refused the request")
        );
    }
    Ok(reply)
}
pub async fn call(config: &Config, request: &Request) -> Result<Reply> {
    ensure_running(config).await?;
    let mut stream = transport::connect(&config.socket()).await?;
    transport::write_frame(&mut stream, request).await?;
    // Do not retry a send after a response timeout: the daemon may have persisted it.
    let reply = timeout(Duration::from_secs(30), transport::read_frame(&mut stream))
        .await
        .context("Bridge response timed out; check status before resending")??;
    if let Reply::Error { message } = &reply {
        anyhow::bail!("{message}");
    }
    Ok(reply)
}

#[cfg(test)]
mod start_tests {
    use super::*;
    use fs2::FileExt;

    fn unsupervised(state: &std::path::Path) -> Config {
        Config {
            supervised: false,
            tray: false,
            releases: String::new(),
            crontab: String::new(),
            ssh: String::new(),
            terminal: None,
            state: state.to_path_buf(),
            data: state.to_path_buf(),
            home: state.to_path_buf(),
            sources: crate::discovery::Sources {
                codex_home: state.join(".codex"),
                claude_home: state.join(".claude"),
                antigravity_home: state.join(".gemini/antigravity"),
                gemini_config: state.join(".gemini/config"),
            },
            codex: "codex".into(),
            notify: false,
        }
    }

    /* REQ-050: AC-5: with the daemon's lock held and no control socket, a
    client waits the whole start wait and then fails with the "still
    starting" text, never trying to start a service; with no lock held an
    unsupervised client fails at once with the existing text. */
    #[tokio::test]
    async fn waits_for_a_starting_bridge_and_starts_none() {
        let dir = tempfile::tempdir().unwrap();
        let config = unsupervised(dir.path());
        let started = tokio::time::Instant::now();
        let none = ensure_running_within(&config, Duration::from_secs(3))
            .await
            .unwrap_err()
            .to_string();
        assert!(none.starts_with("No bridge is running for"), "{none}");
        assert!(started.elapsed() < Duration::from_secs(1));

        let holder = std::fs::File::create(dir.path().join("daemon.lock")).unwrap();
        holder.try_lock_exclusive().unwrap();
        let started = tokio::time::Instant::now();
        let starting = ensure_running_within(&config, Duration::from_secs(2))
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(
            starting,
            "The bridge is still starting after 2 s; inspect daemon.stderr.log"
        );
        assert!(started.elapsed() >= Duration::from_secs(2));
        FileExt::unlock(&holder).unwrap();
    }
}
