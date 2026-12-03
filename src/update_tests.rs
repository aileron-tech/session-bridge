use super::*;
use proptest::prelude::*;

/* REQ-023: an explicit override remains a single-release source even if it equals the default URL. */
#[test]
fn preserves_explicit_release_override_provenance() {
    let official = fetch::LATEST.to_owned();
    assert_eq!(release_source(None), (official.clone(), false));
    assert_eq!(release_source(Some(official.clone())), (official, true));
    assert_eq!(
        release_source(Some("http://localhost/latest".into())),
        ("http://localhost/latest".into(), true)
    );
}

fn asset(name: &str) -> Asset {
    Asset {
        name: name.into(),
        browser_download_url: format!("https://example.com/{name}"),
    }
}
fn release(tag: &str, names: &[&str]) -> Release {
    Release {
        tag_name: tag.into(),
        assets: names.iter().map(|n| asset(n)).collect(),
    }
}

/* REQ-023: Versions and tags compare by major, minor and patch. */
#[test]
fn reads_versions() {
    assert_eq!(version("0.3.0"), Some((0, 3, 0)));
    assert_eq!(version("v1.12.4"), Some((1, 12, 4)));
    assert_eq!(version("v1.2"), None);
    assert_eq!(version("latest"), None);
    assert_eq!(version("1.2.3.4"), None);
    assert!(version("v0.10.0") > version("v0.9.9"));
}

/* REQ-023: Each supported platform has one release asset; others have none. */
#[test]
fn names_platform_assets() {
    assert_eq!(
        asset_name("macos", "aarch64").as_deref(),
        Some("session-bridge-aarch64-apple-darwin")
    );
    assert_eq!(
        asset_name("macos", "x86_64").as_deref(),
        Some("session-bridge-x86_64-apple-darwin")
    );
    assert_eq!(
        asset_name("windows", "x86_64").as_deref(),
        Some("session-bridge-x86_64-pc-windows-msvc.exe")
    );
    assert_eq!(
        asset_name("linux", "x86_64").as_deref(),
        Some("session-bridge-x86_64-unknown-linux-gnu")
    );
    assert_eq!(asset_name("windows", "aarch64"), None);
}

/* REQ-023: Checksums are read per file name from SHA256SUMS (text or binary mode lines). */
#[test]
fn reads_checksums() {
    let a = "a".repeat(64);
    let b = "0123456789abcdef".repeat(4);
    let sums = format!(
        "{a}  session-bridge-x86_64-apple-darwin\n{b} *session-bridge-aarch64-apple-darwin\nbad line\n"
    );
    assert_eq!(
        checksum_for(&sums, "session-bridge-x86_64-apple-darwin"),
        Some([0xaa; 32])
    );
    let expected: Vec<u8> = (0..32)
        .map(|i| [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef][i % 8])
        .collect();
    assert_eq!(
        checksum_for(&sums, "session-bridge-aarch64-apple-darwin").map(|d| d.to_vec()),
        Some(expected)
    );
    assert_eq!(checksum_for(&sums, "session-bridge"), None);
    assert_eq!(checksum_for(&format!("{}  x", "z".repeat(64)), "x"), None);
}

/* REQ-023: A newer release with this platform's binary and checksums is an
update; the same or an older version is up to date; anything missing is an error. */
#[test]
fn plans_updates() {
    let name = "session-bridge-aarch64-apple-darwin";
    let full = release(
        "v0.4.0",
        &[name, "SHA256SUMS", "session-bridge-x86_64-apple-darwin"],
    );
    assert_eq!(
        plan("0.3.0", &full, "macos", "aarch64"),
        Ok(Plan::Update {
            version: "0.4.0".into(),
            binary: asset(name),
            sums: asset("SHA256SUMS"),
        })
    );
    for current in ["0.4.0", "0.5.0"] {
        assert_eq!(
            plan(current, &full, "macos", "aarch64"),
            Ok(Plan::UpToDate {
                version: current.into()
            })
        );
    }
    assert_eq!(
        plan(
            "0.3.0",
            &release("v0.4.0", &["SHA256SUMS"]),
            "macos",
            "aarch64"
        ),
        Err(UpdateError::NoBinary {
            version: "0.4.0".into(),
            asset: name.into()
        })
    );
    assert_eq!(
        plan("0.3.0", &release("v0.4.0", &[name]), "macos", "aarch64"),
        Err(UpdateError::NoChecksums("0.4.0".into()))
    );
    assert_eq!(
        plan("0.3.0", &release("nightly", &[name]), "macos", "aarch64"),
        Err(UpdateError::BadTag("nightly".into()))
    );
    assert_eq!(
        plan("0.3.0", &full, "linux", "aarch64"),
        Err(UpdateError::UnsupportedPlatform {
            os: "linux".into(),
            arch: "aarch64".into()
        })
    );
}

/* REQ-023: choose the highest compatible version, regardless of API ordering, without downgrading. */
#[test]
fn selects_the_highest_compatible_published_release() {
    let linux = "session-bridge-x86_64-unknown-linux-gnu";
    let releases = vec![
        release(
            "v0.9.1",
            &["session-bridge-aarch64-apple-darwin", "SHA256SUMS"],
        ),
        release("v0.8.0", &[linux, "SHA256SUMS"]),
        release("v0.9.0", &[linux, "SHA256SUMS"]),
    ];
    assert_eq!(
        plan_releases("0.8.0", &releases, "linux", "x86_64"),
        Ok(Plan::Update {
            version: "0.9.0".into(),
            binary: asset(linux),
            sums: asset("SHA256SUMS")
        })
    );
    assert_eq!(
        plan_releases("0.9.2", &releases, "linux", "x86_64"),
        Ok(Plan::UpToDate {
            version: "0.9.2".into()
        })
    );
}

/* REQ-023: a missing platform binary or checksum is reported rather than silently accepting an incomplete release. */
#[test]
fn compatible_selection_reports_missing_assets() {
    let name = "session-bridge-x86_64-unknown-linux-gnu";
    assert!(matches!(
        plan_releases(
            "0.8.0",
            &[release("v0.9.0", &["SHA256SUMS"])],
            "linux",
            "x86_64"
        ),
        Err(UpdateError::NoBinary { .. })
    ));
    assert_eq!(
        plan_releases("0.8.0", &[release("v0.9.0", &[name])], "linux", "x86_64"),
        Err(UpdateError::NoChecksums("0.9.0".into()))
    );
}

/* REQ-023: compatible-release selection uses each supported platform's own binary. */
#[test]
fn selects_each_supported_platform_asset() {
    for (os, arch, name) in [
        ("macos", "aarch64", "session-bridge-aarch64-apple-darwin"),
        ("macos", "x86_64", "session-bridge-x86_64-apple-darwin"),
        (
            "windows",
            "x86_64",
            "session-bridge-x86_64-pc-windows-msvc.exe",
        ),
        ("linux", "x86_64", "session-bridge-x86_64-unknown-linux-gnu"),
    ] {
        let releases = [release("v0.9.0", &[name, "SHA256SUMS"])];
        assert!(
            matches!(plan_releases("0.8.0", &releases, os, arch), Ok(Plan::Update { binary, .. }) if binary.name == name)
        );
    }
}

proptest! {
    /* REQ-023: Version order matches numeric order of the parts. */
    #[test]
    fn version_order(a in (0u64..50, 0u64..50, 0u64..50), b in (0u64..50, 0u64..50, 0u64..50)) {
        let text = |v: (u64, u64, u64)| format!("v{}.{}.{}", v.0, v.1, v.2);
        prop_assert_eq!(version(&text(a)).cmp(&version(&text(b))), a.cmp(&b));
    }
}
