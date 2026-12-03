//! QA client: reject an untrusted phone certificate with a TLS alert.
#[cfg(not(windows))]
use std::{net::SocketAddr, sync::Arc, time::Duration};

#[cfg(not(windows))]
use rustls::{CertificateError, Error, RootCertStore, pki_types::ServerName};
#[cfg(not(windows))]
use tokio::{net::TcpStream, time::timeout};
#[cfg(not(windows))]
use tokio_rustls::TlsConnector;

/* REQ-036: A phone without the profile sends an unknown-CA TLS alert. */
#[tokio::main]
#[cfg(not(windows))]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    anyhow::ensure!(args.len() == 3, "expected host and port");
    let address: SocketAddr = format!("{}:{}", args[1], args[2]).parse()?;
    let name = ServerName::try_from(args[1].clone())?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(RootCertStore::empty())
        .with_no_client_auth();
    let stream = timeout(Duration::from_secs(5), TcpStream::connect(address)).await??;
    let result = timeout(
        Duration::from_secs(5),
        TlsConnector::from(Arc::new(config)).connect(name, stream),
    )
    .await?;
    match result {
        Err(error)
            if matches!(
                error
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<Error>()),
                Some(Error::InvalidCertificate(CertificateError::UnknownIssuer))
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
        Ok(_) => anyhow::bail!("TLS accepted a certificate with an empty root store"),
    }
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Phone TLS is not available on Windows")
}
