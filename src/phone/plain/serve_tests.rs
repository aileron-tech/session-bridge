use super::*;

/// Every URL-like target in a page or script: `src=`, `href=`, `import ...
/// from`, dynamic `import(` and `fetch(`.
fn targets(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for marker in [
        "src=\"",
        "href=\"",
        "from \"",
        "from '",
        "import(\"",
        "import('",
        "fetch(\"",
        "fetch('",
    ] {
        let mut rest = text;
        while let Some(at) = rest.find(marker) {
            rest = &rest[at + marker.len()..];
            let end = rest.find(['"', '\'']).unwrap_or(rest.len());
            found.push(rest[..end].to_owned());
        }
    }
    found
}

/* REQ-047: AC-5, S-2: the served pages carry the import map inline exactly
once and nothing else inline; the CSP allows scripts from this listener and
that import map by the hash of the bytes as served, and connects to no
other host. REQ-051: AC-13: images only from this listener or blobs. */
#[test]
fn inlines_the_import_map_under_its_hash() {
    use sha2::Digest;
    for page in [PAGE, PAIR_PAGE] {
        let served = with_import_map(page);
        assert!(!served.contains(MARKER));
        let start = served.find("<script type=\"importmap\">").unwrap()
            + "<script type=\"importmap\">".len();
        let end = start + served[start..].find("</script>").unwrap();
        let hash =
            data_encoding::BASE64.encode(&sha2::Sha256::digest(&served.as_bytes()[start..end]));
        assert!(
            policy().contains(&format!("script-src 'self' 'sha256-{hash}';")),
            "{}",
            policy()
        );
        assert_eq!(served.matches("<script type=\"importmap\">").count(), 1);
        assert!(!served.contains("<script>"), "no other inline script");
    }
    let policy = policy();
    for directive in [
        "default-src 'none'",
        "connect-src 'self'",
        "base-uri 'none'",
        "object-src 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(policy.contains(directive), "{directive}");
    }
    assert!(!policy.contains("strict-dynamic") && !policy.contains("unsafe"));
    // REQ-051 AC-13: images only from the page itself or blobs it made from
    // the bridge's bytes; no data: URL and no other host.
    assert!(policy.contains("img-src 'self' blob:;"), "{policy}");
}

/* REQ-047: AC-5: the served pages and scripts, and the vendored library,
reference no other host; the vendored scripts are the checked ones (the
build compares them with SHA256SUMS). */
#[test]
fn references_no_other_host() {
    let mut texts: Vec<(String, String)> = vec![
        ("index.html".into(), with_import_map(PAGE)),
        ("pair.html".into(), with_import_map(PAIR_PAGE)),
        ("phone.js".into(), SCRIPT.into()),
        ("importmap.json".into(), IMPORT_MAP.into()),
    ];
    texts.extend(
        PLAIN_SCRIPTS
            .iter()
            .map(|(n, t)| ((*n).to_owned(), (*t).to_owned())),
    );
    texts.extend(
        VENDOR
            .iter()
            .map(|(n, b)| ((*n).to_owned(), String::from_utf8_lossy(b).into_owned())),
    );
    for (name, text) in &texts {
        for target in targets(text) {
            assert!(
                !target.contains("://") && !target.starts_with("//"),
                "{name} references {target}"
            );
        }
    }
    assert!(IMPORT_MAP.contains("\"/vendor/noble-curves/\""));
    let sums = include_str!("../web/vendor/SHA256SUMS");
    let listed_js = sums.lines().filter(|l| l.ends_with(".js")).count();
    assert_eq!(VENDOR.len(), listed_js);
}
