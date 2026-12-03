//! Downloads and installation of an update (REQ-023), with the system curl
//! (macOS, Windows 10 and later, Linux). A binary whose SHA-256 differs from the
//! release's SHA256SUMS is deleted, never installed.
use super::{Plan, Release, checksum_for, plan, plan_releases};
use crate::{
    daemon::Config,
    install::{self, ServiceState},
    platform, store,
};
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use tokio::process::Command;

/// The GitHub API address of the latest release.
pub const LATEST: &str = "https://api.github.com/repos/aileron-tech/session-bridge/releases/latest";
const RELEASES: &str = "https://api.github.com/repos/aileron-tech/session-bridge/releases";
const RUNNING: &str = env!("CARGO_PKG_VERSION");

async fn download(url: &str, to: &Path) -> Result<()> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output = Command::new(curl)
        .args(["-fsSL", "--max-time", "300", "-A", "session-bridge"])
        .args(["-H", "Accept: application/vnd.github+json", "-o"])
        .arg(to)
        .arg(url)
        .output()
        .await
        .context("curl is needed to download updates")?;
    anyhow::ensure!(
        output.status.success(),
        "Download failed ({url}): {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

fn workspace(config: &Config) -> Result<std::path::PathBuf> {
    let dir = config.state.join("update");
    store::ensure_private_dir(&dir)?;
    Ok(dir)
}

#[derive(serde::Deserialize)]
struct CatalogRelease {
    #[serde(flatten)]
    release: Release,
    draft: bool,
    prerelease: bool,
}

async fn catalog(url: &str, path: &Path) -> Result<Vec<Release>> {
    let mut releases = Vec::new();
    let mut page = 1u64;
    loop {
        download(&format!("{url}?per_page=100&page={page}"), path).await?;
        let entries: Vec<CatalogRelease> = serde_json::from_slice(&fs::read(path)?)
            .context("The release list is not in the expected format")?;
        let finished = entries.len() < 100;
        releases.extend(
            entries
                .into_iter()
                .filter(|entry| !entry.draft && !entry.prerelease)
                .map(|entry| entry.release),
        );
        if finished {
            return Ok(releases);
        }
        page += 1;
    }
}

/// The newest compatible release and what it means for the running version.
pub async fn check(config: &Config) -> Result<Plan> {
    let path = workspace(config)?.join("latest.json");
    if !config.releases_override {
        let releases = catalog(RELEASES, &path).await?;
        return Ok(plan_releases(
            RUNNING,
            &releases,
            std::env::consts::OS,
            std::env::consts::ARCH,
        )?);
    }
    download(&config.releases, &path).await?;
    let release: Release = serde_json::from_slice(&fs::read(&path)?)
        .context("The release list is not in the expected format")?;
    Ok(plan(
        RUNNING,
        &release,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )?)
}

/// Installs the latest release when it is newer. With this home's service
/// installed, the new binary installs itself (executable, service definition,
/// MCP entries) and restarts the service; otherwise it replaces the installed
/// executable in `~/.local/bin`.
pub async fn update(config: &Config, home: &Path) -> Result<String> {
    install::default_state_only(config)?;
    let (version, binary, sums) = match check(config).await? {
        Plan::UpToDate { version } => return Ok(format!("session-bridge {version} is up to date")),
        Plan::Update {
            version,
            binary,
            sums,
        } => (version, binary, sums),
    };
    let dir = workspace(config)?;
    let new = dir.join(&binary.name);
    let list = dir.join("SHA256SUMS");
    download(&binary.browser_download_url, &new).await?;
    download(&sums.browser_download_url, &list).await?;
    let expected = checksum_for(&fs::read_to_string(&list)?, &binary.name)
        .with_context(|| format!("SHA256SUMS does not list {}", binary.name))?;
    let actual: [u8; 32] = Sha256::digest(fs::read(&new)?).into();
    if actual != expected {
        fs::remove_file(&new)?;
        anyhow::bail!("Checksum mismatch for {}: not installing it", binary.name);
    }
    platform::set_mode(&new, 0o755)?;
    if config.supervised && install::service_state(home).await? == ServiceState::Installed {
        let status = Command::new(&new).arg("install").status().await?;
        anyhow::ensure!(
            status.success(),
            "Installing {version} failed; the previous version still runs"
        );
        return Ok(format!("Updated to {version}; the service restarted"));
    }
    let bin = home.join(".local").join("bin");
    fs::create_dir_all(&bin)?;
    let executable = bin.join(install::EXECUTABLE);
    install::replace_executable(&new, &executable)?;
    Ok(format!(
        "Updated {} to {version}; restart a bridge that runs from a shell to use it",
        executable.display()
    ))
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    use axum::{Json, Router, extract::Query, routing::get};
    use std::{
        collections::HashMap,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    /* REQ-023: every catalog page is read; drafts and prereleases do not win over a stable compatible release. */
    #[tokio::test]
    async fn filters_stable_releases_across_pages() {
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let app = Router::new().route("/releases", get(move |Query(query): Query<HashMap<String, String>>| {
            let calls = observed.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                if query.get("page").map(String::as_str) == Some("1") {
                    let mut page = vec![serde_json::json!({"tag_name":"v99.0.0", "draft":false, "prerelease":true, "assets":[]}); 98];
                    page.push(serde_json::json!({"tag_name":"v98.0.0", "draft":true, "prerelease":false, "assets":[]}));
                    page.push(serde_json::json!({"tag_name":"v0.9.1", "draft":false, "prerelease":false, "assets":[]}));
                    Json(page)
                } else {
                    Json(vec![serde_json::json!({"tag_name":"v0.9.0", "draft":false, "prerelease":false, "assets":[{"name":"session-bridge-x86_64-unknown-linux-gnu","browser_download_url":"https://example.com/bin"},{"name":"SHA256SUMS","browser_download_url":"https://example.com/sums"}]})])
                }
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/releases", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let releases = catalog(&url, &dir.path().join("page.json")).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(releases.len(), 2);
        assert!(
            matches!(super::super::plan_releases("0.8.0", &releases, "linux", "x86_64"), Ok(Plan::Update { version, .. }) if version == "0.9.0")
        );
        server.abort();
    }
}
