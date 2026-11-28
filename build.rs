//! Build check of the phone app's vendored crypto library (REQ-047 S-3,
//! AC-5): every file under `src/phone/web/vendor/` must be listed in its
//! `SHA256SUMS` with that hash, and every listed file must exist; anything
//! else fails the build. The checked `.js` files, copied as checked into
//! `OUT_DIR`, are embedded for serving.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

const VENDOR: &str = "src/phone/web/vendor";

fn files(root: &Path, dir: &Path, found: &mut Vec<String>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("vendor entry").path();
        if path.is_dir() {
            files(root, &path, found);
        } else {
            let relative = path.strip_prefix(root).expect("under vendor");
            let name = relative.to_string_lossy().replace('\\', "/");
            if name != "SHA256SUMS" {
                found.push(name);
            }
        }
    }
}

fn main() {
    let root = PathBuf::from(VENDOR);
    println!("cargo::rerun-if-changed={VENDOR}");
    let sums = fs::read_to_string(root.join("SHA256SUMS"))
        .unwrap_or_else(|e| panic!("{VENDOR}/SHA256SUMS: {e}"));
    let mut listed = BTreeMap::new();
    for line in sums.lines().filter(|l| !l.trim().is_empty()) {
        let (hash, name) = line
            .split_once("  ")
            .unwrap_or_else(|| panic!("SHA256SUMS line is not `<sha256>  <path>`: {line}"));
        assert!(
            listed
                .insert(name.to_owned(), hash.to_ascii_lowercase())
                .is_none(),
            "SHA256SUMS lists {name} twice"
        );
    }
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let mut found = Vec::new();
    files(&root, &root, &mut found);
    found.sort();
    let mut embedded = String::from(
        "/// The checked vendored scripts, by path under `/vendor/`.\npub const VENDOR: &[(&str, &[u8])] = &[\n",
    );
    for name in &found {
        let hash = listed
            .get(name)
            .unwrap_or_else(|| panic!("{VENDOR}/{name} is not listed in SHA256SUMS"));
        let bytes = fs::read(root.join(name)).expect("vendored file");
        let actual: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(
            &actual == hash,
            "{VENDOR}/{name} does not match SHA256SUMS: {actual} != {hash}"
        );
        if name.ends_with(".js") {
            // The checked bytes themselves are embedded, not the source read again.
            let copy = out.join("vendor").join(name);
            fs::create_dir_all(copy.parent().expect("vendor folder")).expect("vendor copy folder");
            fs::write(&copy, &bytes).expect("vendor copy");
            embedded.push_str(&format!(
                "    ({name:?}, include_bytes!({:?})),\n",
                copy.to_string_lossy()
            ));
        }
    }
    for name in listed.keys() {
        assert!(
            found.contains(name),
            "SHA256SUMS lists {name}, which is missing from {VENDOR}"
        );
    }
    embedded.push_str("];\n");
    fs::write(out.join("vendor_files.rs"), embedded).expect("vendor_files.rs");
}
