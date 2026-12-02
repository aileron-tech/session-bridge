//! agterm's local control API; the bridge still owns the launch token and claimant.
use super::service::{BoxFuture, Launch, Spawner, UncertainOpen};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::{sleep, timeout},
};
use uuid::Uuid;

fn bundle(home: &Path) -> Option<PathBuf> {
    choose_bundle([
        home.join("Applications/agterm.app"),
        PathBuf::from("/Applications/agterm.app"),
    ])
}

fn choose_bundle(apps: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    apps.into_iter().find(|app| {
        if !app.join("Contents/MacOS/agterm").is_file() {
            return false;
        }
        let native = std::process::Command::new("/usr/bin/lipo")
            .arg(app.join("Contents/MacOS/agterm"))
            .args([
                "-verify_arch",
                if cfg!(target_arch = "aarch64") {
                    "arm64"
                } else {
                    "x86_64"
                },
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        let version = std::process::Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print :CFBundleShortVersionString"])
            .arg(app.join("Contents/Info.plist"))
            .stderr(Stdio::null())
            .output();
        native
            && version.is_ok_and(|output| {
                output.status.success()
                    && std::str::from_utf8(&output.stdout)
                        .is_ok_and(|version| supports_api(version.trim()))
            })
    })
}

pub(super) fn installed(home: &Path) -> bool {
    bundle(home).is_some()
}

pub(super) struct Agterm {
    app: PathBuf,
    socket: PathBuf,
    shell: String,
}

impl Agterm {
    pub(super) fn new(home: &Path) -> Result<Self> {
        let app = bundle(home).context(
            "Install agterm 0.45.0 or later for this Mac in ~/Applications or /Applications first",
        )?;
        let state = std::env::var_os("AGTERM_STATE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("Library/Application Support/agterm"));
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| s.starts_with('/'))
            .or_else(crate::platform::account_shell)
            .unwrap_or_else(|| "/bin/zsh".into());
        Ok(Self {
            app,
            socket: state.join("agterm.sock"),
            shell,
        })
    }

    async fn version(&self) -> Result<App> {
        exchange(&self.socket, &Request::read("version"), false)
            .await?
            .result
            .and_then(|result| result.app)
            .context("agterm returned no app version")
    }

    async fn ready(&self) -> Result<App> {
        match self.version().await {
            Ok(version) => return Ok(version),
            Err(error) if may_start_app(&error) => {}
            Err(error) => return Err(error),
        }
        let mut command = Command::new("/usr/bin/open");
        command.arg("-g").arg(&self.app);
        for name in super::SERVICE_ENV {
            command.env_remove(name);
        }
        let output = timeout(
            Duration::from_secs(10),
            command.stdin(Stdio::null()).kill_on_drop(true).output(),
        )
        .await
        .context("agterm did not start")??;
        anyhow::ensure!(
            output.status.success(),
            "Could not open agterm: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        timeout(Duration::from_secs(10), async {
            loop {
                match self.version().await {
                    Ok(version) => return Ok(version),
                    Err(error) if may_start_app(&error) => sleep(Duration::from_millis(100)).await,
                    Err(error) => return Err(error),
                }
            }
        })
        .await
        .context("Open agterm and finish its initial setup before starting a session")?
    }

    async fn start(&self, launch: &Launch) -> Result<()> {
        let version = self.ready().await?;
        anyhow::ensure!(
            supports_api(&version.version),
            "agterm 0.45.0 or later is required"
        );
        let windows = exchange(&self.socket, &Request::read("window.list"), false).await?;
        let windows = windows
            .result
            .and_then(|r| r.windows)
            .context("agterm returned no windows")?;
        let window = match local_window(&windows) {
            Some(window) => window,
            None => {
                // This creates only a local window, never sends the launch token.
                let response = exchange(&self.socket, &Request::read("window.new"), false).await?;
                let id = response
                    .result
                    .and_then(|r| r.id)
                    .context("agterm returned no new window ID")?;
                Uuid::parse_str(&id).context("agterm returned an invalid window ID")?
            }
        };
        let request = create_request(launch, window, &self.shell);
        // A lost response must never produce a second create or a terminal fallback.
        let response = exchange(&self.socket, &request, true).await?;
        let id = response
            .result
            .and_then(|r| r.id)
            .and_then(|id| Uuid::parse_str(&id).ok());
        anyhow::ensure!(
            id.is_some(),
            UncertainOpen(anyhow::anyhow!(
                "agterm acknowledged creation without a valid session ID"
            ))
        );
        Ok(())
    }
}

fn may_start_app(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            )
        })
    })
}

impl Spawner for Agterm {
    fn place(&self) -> &'static str {
        "agterm"
    }
    fn open<'a>(&'a self, launch: &'a Launch) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.start(launch))
    }
}

#[derive(Debug, Serialize)]
struct Request<'a> {
    cmd: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    args: Option<CreateArgs>,
}
impl<'a> Request<'a> {
    fn read(cmd: &'a str) -> Self {
        Self { cmd, args: None }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateArgs {
    window: Uuid,
    name: String,
    no_select: bool,
    command: String,
}

fn create_request(launch: &Launch, window: Uuid, shell: &str) -> Request<'static> {
    let line = format!(
        "exec {}",
        launch
            .argv
            .iter()
            .map(|arg| super::shell_word(arg))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let command = format!(
        "{} -lic {}",
        super::shell_word(shell),
        super::shell_word(&line)
    );
    Request {
        cmd: "session.new",
        args: Some(CreateArgs {
            window,
            name: launch.title.clone(),
            no_select: true,
            command,
        }),
    }
}

#[derive(Debug, Deserialize)]
struct Response {
    ok: bool,
    result: Option<Payload>,
    error: Option<String>,
}
#[derive(Debug, Deserialize)]
struct Payload {
    id: Option<String>,
    windows: Option<Vec<Window>>,
    app: Option<App>,
}
#[derive(Debug, Deserialize)]
struct App {
    version: String,
}
#[derive(Debug, Deserialize)]
struct Window {
    id: Uuid,
    open: bool,
    active: bool,
    remote: Option<serde::de::IgnoredAny>,
}

fn local_window(windows: &[Window]) -> Option<Uuid> {
    windows
        .iter()
        .filter(|w| w.open && w.remote.is_none())
        .max_by_key(|w| w.active)
        .map(|w| w.id)
}

fn supports_api(version: &str) -> bool {
    let numbers: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    numbers.is_some_and(|v| v.len() == 3 && (v[0], v[1], v[2]) >= (0, 45, 0))
}

async fn exchange(socket: &Path, request: &Request<'_>, may_start_agent: bool) -> Result<Response> {
    let stream = crate::platform::connect(socket)
        .await
        .context("Could not connect to agterm")?;
    let mut stream = BufReader::new(stream);
    let mut bytes = serde_json::to_vec(request)?;
    bytes.push(b'\n');
    let response: Result<Response> = async {
        stream.write_all(&bytes).await?;
        stream.flush().await?;
        let mut line = Vec::new();
        let mut bounded = stream.take(4 * 1024 * 1024 + 1);
        let count = timeout(
            Duration::from_secs(10),
            bounded.read_until(b'\n', &mut line),
        )
        .await
        .context("agterm did not answer")??;
        anyhow::ensure!(
            count > 0 && line.len() <= 4 * 1024 * 1024,
            "agterm returned no usable response"
        );
        Ok(serde_json::from_slice(&line)?)
    }
    .await;
    let response = match response {
        Err(error) if may_start_agent => return Err(UncertainOpen(error).into()),
        other => other?,
    };
    anyhow::ensure!(
        response.ok,
        "agterm refused: {}",
        response.error.as_deref().unwrap_or("no error description")
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-028: Probe real bundle metadata and executable architecture in isolated folders. */
    fn test_bundle(path: &Path, version: &str) {
        std::fs::create_dir_all(path.join("Contents/MacOS")).unwrap();
        // macOS system tools carry arm64e, while Rust's native test binary carries arm64.
        std::fs::copy(
            std::env::current_exe().unwrap(),
            path.join("Contents/MacOS/agterm"),
        )
        .unwrap();
        std::fs::write(path.join("Contents/Info.plist"), format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>")).unwrap();
    }

    /* REQ-028: A native but unsupported user installation must not become the default. */
    #[test]
    fn an_old_user_bundle_is_not_selected() {
        let home = tempfile::tempdir().unwrap();
        let old = home.path().join("Applications/agterm.app");
        test_bundle(&old, "0.44.0");
        assert_ne!(bundle(home.path()), Some(old));
    }

    /* REQ-028: An incompatible first bundle must not hide a compatible second installation. */
    #[test]
    fn skips_old_bundles_and_keeps_the_compatible_candidate() {
        let folder = tempfile::tempdir().unwrap();
        let old = folder.path().join("old.app");
        let compatible = folder.path().join("compatible.app");
        test_bundle(&old, "0.44.0");
        test_bundle(&compatible, "0.45.0");
        assert_eq!(choose_bundle([old, compatible.clone()]), Some(compatible));
    }

    /* REQ-028: App bootstrap never bypasses socket ownership or permission failures. */
    #[test]
    fn only_a_missing_or_refused_endpoint_can_start_the_app() {
        assert!(may_start_app(
            &std::io::Error::from(std::io::ErrorKind::NotFound).into()
        ));
        assert!(may_start_app(
            &std::io::Error::from(std::io::ErrorKind::ConnectionRefused).into()
        ));
        assert!(!may_start_app(
            &std::io::Error::from(std::io::ErrorKind::PermissionDenied).into()
        ));
        assert!(!may_start_app(&anyhow::anyhow!(
            "Not a private user-owned socket"
        )));
    }

    /* REQ-028: A leftover socket pathname is not a running terminal endpoint. */
    #[tokio::test]
    async fn a_stale_socket_is_not_ready() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("agterm.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        drop(listener);
        let terminal = Agterm {
            app: folder.path().join("missing.app"),
            socket,
            shell: "/bin/zsh".into(),
        };
        assert!(
            terminal.ready().await.is_err(),
            "a stale pathname was accepted without a version response"
        );
    }

    /* REQ-028: Launch commands target a pinned local window without selecting it. */
    #[test]
    fn creates_in_the_pinned_window_without_selecting() {
        let launch = Launch {
            argv: vec![
                "/a b/bridge".into(),
                "launch".into(),
                Uuid::nil().to_string(),
                "/state's dir".into(),
            ],
            title: "project-developer-1".into(),
        };
        let request =
            serde_json::to_value(create_request(&launch, Uuid::nil(), "/bin/zsh")).unwrap();
        assert_eq!(request["cmd"], "session.new");
        assert_eq!(request["args"]["noSelect"], true);
        assert_eq!(request["args"]["window"], Uuid::nil().to_string());
        assert_eq!(request["args"]["name"], launch.title);
        let args = create_request(&launch, Uuid::nil(), "/bin/zsh")
            .args
            .unwrap();
        let parsed = super::super::split_flags(&args.command).unwrap();
        assert_eq!(&parsed[..2], &["/bin/zsh", "-lic"]);
        let inner = super::super::split_flags(&parsed[2]).unwrap();
        assert_eq!(inner[0], "exec");
        assert_eq!(&inner[1..], launch.argv);
    }

    /* REQ-028: A local socket must not route a bridge token into a mirrored remote window. */
    #[test]
    fn refuses_remote_only_windows() {
        let remote: Window = serde_json::from_value(serde_json::json!({"id":Uuid::nil(),"open":true,"active":true,"remote":{"host":"other"}})).unwrap();
        let local: Window = serde_json::from_value(
            serde_json::json!({"id":Uuid::new_v4(),"open":true,"active":false}),
        )
        .unwrap();
        let id = local.id;
        assert_eq!(local_window(&[remote]), None);
        assert_eq!(local_window(&[local]), Some(id));
        assert!(supports_api("0.45.0"));
        assert!(!supports_api("0.44.9"));
        assert!(!supports_api("unknown"));
    }

    /* REQ-028: A lost create reply is uncertain, is not retried, and survives error context. */
    #[tokio::test]
    async fn a_lost_create_reply_never_retries_or_becomes_an_ordinary_failure() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("agterm.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&line).unwrap()["cmd"],
                "session.new"
            );
            reader.write_all(b"{\"ok\":true,\"result\":").await.unwrap();
            drop(reader);
            assert!(
                timeout(Duration::from_millis(100), listener.accept())
                    .await
                    .is_err()
            );
        });
        let request = create_request(
            &Launch {
                argv: vec!["bridge".into(), "launch".into(), Uuid::nil().to_string()],
                title: "test-qa-1".into(),
            },
            Uuid::nil(),
            "/bin/zsh",
        );
        let error = exchange(&socket, &request, true)
            .await
            .unwrap_err()
            .context("Could not open agterm");
        assert!(error.is::<UncertainOpen>());
        server.await.unwrap();
    }
}
