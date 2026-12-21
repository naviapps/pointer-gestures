//! Verify the inventory and provenance of a v2 Pointer Gestures Web package.

mod input_file;
#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "producer"))]
mod producer;
#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "producer"))]
mod registry_notices;

#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "producer"))]
pub use producer::{build_package, validate_wasm, verify_package};

use input_file::{is_link, lowercase_hex, read_bounded, sha256};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    path::{Path, PathBuf},
};

const PROVENANCE: &str = "provenance.json";
const PACKAGE_JSON: &str = "package.json";
/// The generated WebAssembly module name.
pub const WASM: &str = "pointer_gestures_wasm_bg.wasm";
const NOTICES: &str = "THIRD_PARTY_NOTICES/";
/// Maximum length of the provenance receipt in bytes.
pub const MAX_PROVENANCE: u64 = 4 * 1024 * 1024;
const MAX_PACKAGE_JSON: u64 = 64 * 1024;
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_PACKAGE: u64 = 64 * 1024 * 1024;
const MAX_OUTPUTS: usize = 512;
const MAX_PATH_DEPTH: usize = 16;
const REQUIRED_OUTPUTS: &[&str] = &[
    "LICENSE",
    "README.md",
    PACKAGE_JSON,
    "index.js",
    "index.d.ts",
    "pointer_gestures_wasm.js",
    "pointer_gestures_wasm.d.ts",
    WASM,
    "pointer_gestures_wasm_bg.wasm.d.ts",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Provenance {
    schema_version: u64,
    source_repository: String,
    source_revision: Value,
    target: String,
    outputs: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct PackageMetadata {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    main: String,
    types: String,
}

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Evidence from a verified directory.
#[derive(Debug)]
pub struct Verified {
    pub file_count: usize,
    pub notices: BTreeMap<String, Vec<u8>>,
    pub source_revision: String,
    pub provenance_sha256: String,
    /// Literal bytes of the checked provenance receipt.
    pub provenance: Vec<u8>,
}

/// File bytes and their SHA-256 from one successful package verification.
#[derive(Debug)]
pub struct VerifiedFile {
    bytes: Vec<u8>,
    sha256: String,
}

impl VerifiedFile {
    /// Borrow the bytes that were checked against the package receipt.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Transfer the verified bytes and the digest that matched the receipt.
    pub fn into_parts(self) -> (Vec<u8>, String) {
        (self.bytes, self.sha256)
    }
}

/// Package evidence and the requested files from the same verification pass.
#[derive(Debug)]
pub struct VerifiedFiles {
    pub file_count: usize,
    pub source_revision: String,
    pub provenance_sha256: String,
    pub provenance: Vec<u8>,
    pub files: BTreeMap<String, VerifiedFile>,
}

/// Evidence that two builds published the same package receipt.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReproducedPackage {
    pub file_count: usize,
    pub provenance_sha256: String,
    pub wasm_sha256: String,
}

// Serde's ordinary map deserialization replaces repeated keys. Check these
// throughout the JSON objects, including optional fields.
struct UniqueKeys;

impl<'de> Deserialize<'de> for UniqueKeys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for UniqueKeys {
    type Value = Self;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON with unique object keys")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> std::result::Result<Self, M::Error> {
        let mut keys = BTreeSet::new();
        while let Some(key) = fields.next_key::<String>()? {
            if !keys.insert(key) {
                return Err(de::Error::custom("duplicate object key"));
            }
            fields.next_value::<Self>()?;
        }
        Ok(self)
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut elements: S) -> std::result::Result<Self, S::Error> {
        while elements.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self, E> {
        Ok(self)
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<Self, E> {
        Ok(self)
    }
}

fn parse_json<T: DeserializeOwned>(bytes: &[u8], label: &str) -> Result<T> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    (&mut deserializer)
        .deserialize_map(UniqueKeys)
        .and_then(|_| deserializer.end())
        .and_then(|()| serde_json::from_slice(bytes))
        .map_err(|error| format!("Invalid SDK {label} JSON: {error}").into())
}

fn safe_path(name: &str) -> bool {
    name.len() <= 512
        && name.split('/').count() <= MAX_PATH_DEPTH
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.ends_with([' ', '.'])
                && !part.bytes().any(|byte| {
                    byte.is_ascii_control()
                        || matches!(byte, b'\\' | b':' | b'<' | b'>' | b'"' | b'|' | b'?' | b'*')
                })
                && !windows_device_name(part)
        })
}

fn windows_device_name(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            stem.strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT")),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
}

fn expected_directories<'a>(
    names: impl IntoIterator<Item = &'a String>,
) -> Result<BTreeSet<String>> {
    let mut paths = BTreeSet::from([PROVENANCE.to_owned()]);
    let mut directories = BTreeSet::new();
    for name in names {
        if !safe_path(name) {
            return Err(format!("Unsafe package path: {name:?}").into());
        }
        if !paths.insert(name.to_ascii_lowercase()) {
            return Err(format!("Invalid provenance output: {name}").into());
        }
        let mut relative = name.as_str();
        while let Some((parent, _)) = relative.rsplit_once('/') {
            directories.insert(parent.to_owned());
            relative = parent;
        }
    }
    for name in &directories {
        if !paths.insert(name.to_ascii_lowercase()) {
            return Err(format!("Conflicting SDK package path: {name}").into());
        }
    }
    Ok(directories)
}

fn read_package_file(path: &Path, name: &str, remaining: u64) -> Result<Vec<u8>> {
    let maximum = match name {
        PROVENANCE => MAX_PROVENANCE,
        PACKAGE_JSON => MAX_PACKAGE_JSON,
        _ => MAX_FILE,
    };
    read_bounded(path, remaining.min(maximum), name)
        .map_err(|error| format!("Could not read SDK package file {name:?}: {error}").into())
}

fn verify_metadata(bytes: &[u8]) -> Result<()> {
    let metadata: PackageMetadata = parse_json(bytes, "package")?;
    if metadata.name != "@naviapps/pointer-gestures"
        || metadata.kind != "module"
        || metadata.main != "./index.js"
        || metadata.types != "./index.d.ts"
    {
        return Err("Unexpected SDK package identity or entry points".into());
    }
    Ok(())
}

fn verify_required_outputs<T>(outputs: &BTreeMap<String, T>) -> Result<()> {
    for &name in REQUIRED_OUTPUTS {
        if !outputs.contains_key(name) {
            return Err(format!("Package is missing {name}").into());
        }
    }
    if !outputs.keys().any(|name| is_third_party_notice(name)) {
        return Err("Package is missing third-party notices".into());
    }
    Ok(())
}

/// Check the complete package, optionally pinning its source revision and receipt digest.
pub fn inspect(package: &Path, revision: Option<&str>, digest: Option<&str>) -> Result<Verified> {
    let checked = inspect_files(package, revision, digest, |name| {
        name == "LICENSE" || is_third_party_notice(name)
    })?;
    Ok(Verified {
        file_count: checked.file_count,
        notices: checked
            .files
            .into_iter()
            .map(|(name, file)| (name, file.bytes))
            .collect(),
        source_revision: checked.source_revision,
        provenance_sha256: checked.provenance_sha256,
        provenance: checked.provenance,
    })
}

/// Verify the complete package and retain the bytes and digest of each selected file.
pub fn inspect_files(
    package: &Path,
    revision: Option<&str>,
    digest: Option<&str>,
    keep: impl Fn(&str) -> bool,
) -> Result<VerifiedFiles> {
    if revision.is_some_and(|value| !lowercase_hex(value, 40))
        || digest.is_some_and(|value| !lowercase_hex(value, 64))
    {
        return Err("Expected a full SDK source revision and provenance SHA-256".into());
    }
    // Strip trailing separators before checking whether the root is a symlink.
    let package: PathBuf = package.components().collect();
    verify_directory(&package)?;
    let receipt = read_package_file(&package.join(PROVENANCE), PROVENANCE, MAX_PACKAGE)?;
    let provenance_sha256 = sha256(&receipt);
    let mismatch = "Prepared SDK does not match its pinned revision or manifest";
    if digest.is_some_and(|expected| expected != provenance_sha256) {
        return Err(mismatch.into());
    }
    let provenance: Provenance = parse_json(&receipt, "provenance")?;
    if provenance.schema_version != 2
        || provenance.source_repository != "https://github.com/naviapps/pointer-gestures"
        || provenance.target != "wasm32-unknown-unknown"
    {
        return Err("Unexpected SDK source repository, revision, schema or target".into());
    }
    let source_revision = provenance
        .source_revision
        .as_str()
        .filter(|value| lowercase_hex(value, 40))
        .ok_or("Unexpected SDK source repository, revision, schema or target")?;
    if revision.is_some_and(|expected| expected != source_revision) {
        return Err(mismatch.into());
    }
    if provenance.outputs.len() > MAX_OUTPUTS {
        return Err("SDK provenance lists too many outputs".into());
    }
    let expected_directories = expected_directories(provenance.outputs.keys())?;
    for (name, value) in &provenance.outputs {
        if !value
            .as_str()
            .is_some_and(|digest| lowercase_hex(digest, 64))
        {
            return Err(format!("Invalid provenance output: {name}").into());
        }
    }
    verify_required_outputs(&provenance.outputs)?;
    let mut outputs = provenance.outputs;
    outputs.insert(
        PROVENANCE.to_owned(),
        Value::String(provenance_sha256.clone()),
    );
    let file_count = outputs.len();
    let mut files = BTreeMap::new();
    let mut remaining = MAX_PACKAGE;
    walk_package(&package, Some(&expected_directories), |path, name| {
        let expected = outputs
            .remove(name)
            .ok_or_else(|| format!("Unexpected package file: {name:?}"))?;
        let bytes = read_package_file(path, name, remaining)?;
        remaining -= u64::try_from(bytes.len())?;
        let sha256 = sha256(&bytes);
        if expected.as_str() != Some(sha256.as_str()) {
            return Err(format!("Package checksum mismatch: {name}").into());
        }
        if name == PACKAGE_JSON {
            verify_metadata(&bytes)?;
        }
        if keep(name) {
            files.insert(name.to_owned(), VerifiedFile { bytes, sha256 });
        }
        Ok(())
    })?;
    if let Some((name, _)) = outputs.first_key_value() {
        return Err(format!("Manifest file is missing: {name}").into());
    }
    Ok(VerifiedFiles {
        file_count,
        files,
        source_revision: source_revision.to_owned(),
        provenance_sha256,
        provenance: receipt,
    })
}

/// Compare the literal receipts from two already-verified package builds.
pub fn compare_provenance(first: &Path, second: &Path) -> Result<ReproducedPackage> {
    let read_receipt = |package: &Path| {
        let package: PathBuf = package.components().collect();
        verify_directory(&package)?;
        read_package_file(&package.join(PROVENANCE), PROVENANCE, MAX_PACKAGE)
    };
    compare_receipts(&read_receipt(first)?, &read_receipt(second)?)
}

/// Compare literal provenance that the producer has already verified and published.
pub fn compare_receipts(first: &[u8], second: &[u8]) -> Result<ReproducedPackage> {
    let Provenance { outputs, .. } = parse_json(first, "provenance")?;
    if first != second {
        let other: Provenance = parse_json(second, "provenance")?;
        let names = outputs
            .keys()
            .chain(other.outputs.keys())
            .collect::<BTreeSet<_>>();
        let different = names
            .into_iter()
            .filter(|&name| outputs.get(name) != other.outputs.get(name))
            .map(String::as_str)
            .chain([PROVENANCE])
            .collect::<Vec<_>>();
        return Err(format!(
            "Web SDK files differ across source paths: {}",
            different.join(", ")
        )
        .into());
    }
    let wasm_sha256 = outputs
        .get(WASM)
        .and_then(Value::as_str)
        .filter(|digest| lowercase_hex(digest, 64))
        .ok_or("Invalid SDK WebAssembly output hash")?;
    Ok(ReproducedPackage {
        file_count: outputs.len() + 1,
        provenance_sha256: sha256(first),
        wasm_sha256: wasm_sha256.to_owned(),
    })
}

/// Hash package files for a provenance receipt. The receipt itself is excluded.
pub fn inventory(package: &Path) -> Result<BTreeMap<String, String>> {
    Ok(inventory_files(package, |_, _| Ok(()))?.0)
}

fn inventory_files(
    package: &Path,
    mut observe: impl FnMut(&str, Vec<u8>) -> Result<()>,
) -> Result<(BTreeMap<String, String>, u64)> {
    let package: PathBuf = package.components().collect();
    let mut outputs = BTreeMap::new();
    let mut remaining = MAX_PACKAGE;
    let directories = walk_package(&package, None, |path, name| {
        let bytes = read_package_file(path, name, remaining)?;
        remaining -= u64::try_from(bytes.len())?;
        if name != PROVENANCE {
            outputs.insert(name.to_owned(), sha256(&bytes));
            observe(name, bytes)?;
        }
        Ok(())
    })?;
    let expected_directories = expected_directories(outputs.keys())?;
    if let Some(name) = directories.difference(&expected_directories).next() {
        return Err(format!("Unexpected SDK package directory: {name:?}").into());
    }
    Ok((outputs, remaining))
}

fn verify_directory(path: &Path) -> Result<()> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err("Expected an SDK package directory without symlinks".into());
    }
    Ok(())
}

fn walk_package(
    package: &Path,
    expected_directories: Option<&BTreeSet<String>>,
    mut visit: impl FnMut(&Path, &str) -> Result<()>,
) -> Result<BTreeSet<String>> {
    let mut directories = BTreeSet::new();
    let mut file_count = 0;
    let mut pending = vec![(package.to_owned(), String::new())];
    while let Some((directory, parent)) = pending.pop() {
        verify_directory(&directory)?;
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let filename = entry.file_name();
            let component = filename
                .to_str()
                .ok_or("Expected a UTF-8 SDK package path")?;
            let name = if parent.is_empty() {
                component.to_owned()
            } else {
                format!("{parent}/{component}")
            };
            if !safe_path(&name) {
                return Err(format!("Unsafe package path: {name:?}").into());
            }
            let metadata = entry.metadata()?;
            if is_link(&metadata) || !(metadata.is_file() || metadata.is_dir()) {
                return Err(
                    format!("SDK package contains a symlink or special file: {name:?}").into(),
                );
            }
            if metadata.is_dir() {
                if expected_directories.is_some_and(|expected| !expected.contains(&name)) {
                    return Err(format!("Unexpected SDK package directory: {name:?}").into());
                }
                directories.insert(name.clone());
                if directories.len() > MAX_OUTPUTS * (MAX_PATH_DEPTH - 1) {
                    return Err("SDK package contains too many directories".into());
                }
                pending.push((entry.path(), name));
            } else {
                file_count += usize::from(name != PROVENANCE);
                if file_count > MAX_OUTPUTS {
                    return Err("SDK package contains too many files".into());
                }
                visit(&entry.path(), &name)?;
            }
        }
    }
    Ok(directories)
}

fn is_third_party_notice(name: &str) -> bool {
    name.starts_with(NOTICES) && !name.ends_with(".json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    const REVISION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const LICENSE: &str = "THIRD_PARTY_NOTICES/Rust/LICENSE-MIT";
    const NOTICE_METADATA: &str = "THIRD_PARTY_NOTICES/Rust/provenance.json";
    const METADATA: &[u8] = br#"{
        "name":"@naviapps/pointer-gestures", "type":"module",
        "main":"./index.js", "types":"./index.d.ts"
    }"#;

    fn files() -> BTreeMap<&'static str, &'static [u8]> {
        let mut files = REQUIRED_OUTPUTS
            .iter()
            .map(|&name| (name, b"Fixture\n".as_slice()))
            .collect::<BTreeMap<_, _>>();
        files.extend([
            (PACKAGE_JSON, METADATA),
            ("index.js", b"throw new Error('Do not run SDK code');\n"),
            (LICENSE, b"Rust license\r\n"),
            (NOTICE_METADATA, b"{}\n"),
        ]);
        files
    }

    fn seal(package: &Path, files: BTreeMap<&str, &[u8]>) -> Result<String> {
        let mut outputs = BTreeMap::new();
        for (name, bytes) in files {
            let path = package.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, bytes)?;
            outputs.insert(name, sha256(bytes));
        }
        let receipt = serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "sourceRepository": "https://github.com/naviapps/pointer-gestures",
            "sourceRevision": REVISION,
            "target": "wasm32-unknown-unknown",
            "outputs": outputs,
        }))?;
        fs::write(package.join(PROVENANCE), &receipt)?;
        Ok(sha256(&receipt))
    }

    fn rejection(package: &Path, digest: &str, message: &str) {
        let error = inspect(package, Some(REVISION), Some(digest))
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{error}");
    }

    #[test]
    fn verifies_v2_packages_without_executing_package_files() -> Result<()> {
        for legacy in [false, true] {
            let directory = tempdir()?;
            let package = directory.path();
            let mut files = files();
            if legacy {
                files.insert(
                    "verify-package.mjs",
                    b"throw new Error('Do not run verifier');\n",
                );
            }
            let digest = seal(package, files.clone())?;
            let verified = inspect(package, Some(REVISION), Some(&digest))?;
            assert_eq!(verified.file_count, files.len() + 1);
            assert_eq!(verified.source_revision, REVISION);
            assert_eq!(verified.provenance_sha256, digest);
            assert_eq!(verified.provenance, fs::read(package.join(PROVENANCE))?);
            assert_eq!(
                inventory(package)?,
                files
                    .iter()
                    .map(|(&name, &bytes)| (name.to_owned(), sha256(bytes)))
                    .collect(),
            );
            assert_eq!(
                verified.notices,
                BTreeMap::from([
                    ("LICENSE".to_owned(), files["LICENSE"].to_vec()),
                    (LICENSE.to_owned(), files[LICENSE].to_vec()),
                ]),
            );
        }
        Ok(())
    }

    #[test]
    fn retains_exact_bytes_and_digests_after_verifying_every_file() -> Result<()> {
        let directory = tempdir()?;
        let package = directory.path();
        let digest = seal(package, files())?;
        let selected = inspect_files(package, Some(REVISION), Some(&digest), |name| {
            matches!(name, "index.js" | PROVENANCE)
        })?;
        assert_eq!(selected.provenance_sha256, digest);
        assert_eq!(selected.file_count, files().len() + 1);
        assert_eq!(selected.files.len(), 2);
        let script = &selected.files["index.js"];
        assert_eq!(script.bytes(), files()["index.js"]);
        assert_eq!(script.sha256, sha256(files()["index.js"]));
        let provenance = &selected.files[PROVENANCE];
        assert_eq!(provenance.bytes(), fs::read(package.join(PROVENANCE))?);
        assert_eq!(provenance.sha256, digest);

        fs::write(package.join(LICENSE), "different notice")?;
        let error = inspect_files(package, None, None, |name| name == "index.js").unwrap_err();
        assert!(error.to_string().contains("Package checksum mismatch"));
        Ok(())
    }

    #[test]
    fn compares_literal_receipts_and_identifies_different_outputs() -> Result<()> {
        let first = tempdir()?;
        let second = tempdir()?;
        let digest = seal(first.path(), files())?;
        seal(second.path(), files())?;
        let comparison = compare_provenance(first.path(), second.path())?;
        assert_eq!(comparison.provenance_sha256, digest);
        assert_eq!(comparison.file_count, files().len() + 1);
        assert_eq!(comparison.wasm_sha256, sha256(files()[WASM]));

        let path = second.path().join(PROVENANCE);
        let mut different = fs::read(&path)?;
        different.push(b'\n');
        fs::write(&path, different)?;
        let error = compare_provenance(first.path(), second.path()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Web SDK files differ across source paths: provenance.json",
        );

        let mut changed = files();
        changed.remove(LICENSE);
        changed.insert("a.txt", b"additional output");
        changed.insert("index.js", b"changed output");
        seal(second.path(), changed)?;
        let error = compare_provenance(first.path(), second.path()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Web SDK files differ across source paths: THIRD_PARTY_NOTICES/Rust/LICENSE-MIT, a.txt, index.js, provenance.json",
        );
        Ok(())
    }

    #[test]
    fn requires_the_pinned_revision_and_literal_receipt_bytes() -> Result<()> {
        let directory = tempdir()?;
        let package = directory.path();
        let digest = seal(package, files())?;
        let error = inspect(package, Some(&"b".repeat(40)), None).unwrap_err();
        assert!(error.to_string().contains("pinned revision or manifest"));

        let path = package.join(PROVENANCE);
        let receipt = fs::read_to_string(&path)?;
        fs::write(&path, format!("{receipt}\n"))?;
        let error = inspect(package, None, Some(&digest)).unwrap_err();
        assert!(error.to_string().contains("pinned revision or manifest"));
        inspect(package, Some(REVISION), None)?;
        inspect(package, None, None)?;

        let malformed = b"{";
        fs::write(path, malformed)?;
        rejection(package, &sha256(malformed), "Invalid SDK provenance JSON");
        Ok(())
    }

    #[test]
    fn retains_large_provenance_without_reserializing_it() -> Result<()> {
        let directory = tempdir()?;
        let package = directory.path();
        seal(package, files())?;
        let path = package.join(PROVENANCE);
        let mut receipt = fs::read(&path)?;
        // JSON allows trailing whitespace and the pin covers those literal bytes.
        receipt.resize(1024 * 1024 + 1, b' ');
        fs::write(path, &receipt)?;
        let verified = inspect(package, Some(REVISION), Some(&sha256(&receipt)))?;
        assert_eq!(verified.provenance, receipt);
        Ok(())
    }

    #[test]
    fn rejects_duplicate_keys_and_invalid_package_metadata() -> Result<()> {
        let directory = tempdir()?;
        let package = directory.path();
        let mut files = files();
        files.insert(
            PACKAGE_JSON,
            br#"{"name":"@naviapps/pointer-gestures","type":"module","main":"./index.js",
                "types":"./index.d.ts","exports":{".":{},".":{}}}"#,
        );
        let digest = seal(package, files.clone())?;
        rejection(package, &digest, "duplicate object key");

        files.insert(
            PACKAGE_JSON,
            br#"{"name":"@naviapps/pointer-gestures","type":"module","main":"./other.js",
                "types":"./index.d.ts"}"#,
        );
        let digest = seal(package, files)?;
        rejection(
            package,
            &digest,
            "Unexpected SDK package identity or entry points",
        );

        let path = package.join(PROVENANCE);
        let receipt = fs::read_to_string(&path)?.replace(
            r#""index.js":"#,
            &format!(r#""\u0069ndex.js":"{}","index.js":"#, "0".repeat(64)),
        );
        fs::write(path, &receipt)?;
        rejection(package, &sha256(receipt.as_bytes()), "duplicate object key");
        Ok(())
    }

    #[test]
    fn rejects_invalid_provenance_identity_and_hashes() -> Result<()> {
        let directory = tempdir()?;
        let package = directory.path();
        seal(package, files())?;
        let path = package.join(PROVENANCE);
        let good: Value = serde_json::from_slice(&fs::read(&path)?)?;
        let cases = [
            ("sourceRepository", json!("https://example.invalid/sdk")),
            ("target", json!("aarch64-apple-darwin")),
            ("sourceRevision", json!("main")),
            ("sourceRevision", json!([REVISION])),
            ("schemaVersion", json!(1)),
        ];
        for (name, invalid) in cases {
            let mut receipt = good.clone();
            receipt[name] = invalid;
            let bytes = serde_json::to_vec(&receipt)?;
            fs::write(&path, &bytes)?;
            rejection(package, &sha256(&bytes), "Unexpected SDK source");
        }
        for invalid in [json!("A".repeat(64)), json!(["a".repeat(64)])] {
            let mut receipt = good.clone();
            receipt["outputs"]["index.js"] = invalid;
            let bytes = serde_json::to_vec(&receipt)?;
            fs::write(&path, &bytes)?;
            rejection(
                package,
                &sha256(&bytes),
                "Invalid provenance output: index.js",
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_path_aliases() {
        for name in [
            "dir/../LICENSE",
            "dir//file",
            "file/",
            "/file",
            "dir\\file",
            "dir:file",
            "dir\nfile",
            "dir./file",
            "dir/file ",
            "dir/com¹.txt",
            "nul.txt",
            "dir/file?",
            PROVENANCE,
        ] {
            assert!(expected_directories(&[name.to_owned()]).is_err(), "{name}");
        }
        for pair in [
            ["file", "File"],
            ["File/one", "file/two"],
            ["file", "File/one"],
        ] {
            assert!(
                expected_directories(&pair.map(str::to_owned)).is_err(),
                "{pair:?}"
            );
        }
    }

    #[test]
    fn rejects_altered_missing_and_unlisted_outputs() -> Result<()> {
        let directory = tempdir()?;
        let package = directory.path();
        let mut files = files();
        let digest = seal(package, files.clone())?;
        fs::write(package.join("index.js"), b"Altered")?;
        rejection(package, &digest, "Package checksum mismatch: index.js");
        fs::remove_file(package.join("index.js"))?;
        rejection(package, &digest, "Manifest file is missing: index.js");

        let digest = seal(package, files.clone())?;
        fs::write(package.join("unlisted"), b"Unlisted")?;
        rejection(package, &digest, "Unexpected package file");
        fs::remove_file(package.join("unlisted"))?;
        fs::create_dir(package.join("unlisted"))?;
        rejection(package, &digest, "Unexpected SDK package directory");
        assert!(
            inventory(package)
                .unwrap_err()
                .to_string()
                .contains("Unexpected SDK package directory")
        );
        fs::remove_dir(package.join("unlisted"))?;

        files.remove("index.d.ts");
        let digest = seal(package, files)?;
        rejection(package, &digest, "Package is missing index.d.ts");
        Ok(())
    }

    #[test]
    fn inventory_limits_file_size_count_and_path_depth() -> Result<()> {
        let directory = tempdir()?;
        let package = directory.path();
        let output = package.join("output");
        fs::File::create(&output)?.set_len(MAX_FILE + 1)?;
        assert!(
            inventory(package)
                .unwrap_err()
                .to_string()
                .contains("Expected a bounded output file")
        );
        fs::remove_file(output)?;

        for index in 0..=MAX_OUTPUTS {
            fs::File::create(package.join(format!("output-{index}")))?;
        }
        assert!(
            inventory(package)
                .unwrap_err()
                .to_string()
                .contains("too many files")
        );

        let deep = tempdir()?;
        let path = deep.path().join("a/".repeat(MAX_PATH_DEPTH + 1));
        fs::create_dir_all(path)?;
        assert!(
            inventory(deep.path())
                .unwrap_err()
                .to_string()
                .contains("Unsafe package path")
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_links_and_special_files() -> Result<()> {
        use std::ffi::CString;
        use std::os::unix::{ffi::OsStrExt, fs::symlink};

        let directory = tempdir()?;
        let root = directory.path();
        let package = root.join("package");
        let digest = seal(&package, files())?;
        let alias = root.join("alias");
        symlink(&package, &alias)?;
        rejection(&alias.join(""), &digest, "directory without symlinks");

        let notice_directory = package.join("THIRD_PARTY_NOTICES");
        let outside = root.join("notices");
        fs::rename(&notice_directory, &outside)?;
        symlink(outside, &notice_directory)?;
        rejection(&package, &digest, "symlink or special file");

        fs::remove_file(notice_directory)?;
        seal(&package, files())?;
        let path = package.join("index.js");
        fs::remove_file(&path)?;
        let path = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: path is NUL-terminated and lives through the call.
        if unsafe { libc::mkfifo(path.as_ptr(), 0o600) } == -1 {
            return Err(std::io::Error::last_os_error().into());
        }
        rejection(&package, &digest, "symlink or special file");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn rejects_junctions_at_the_package_root_and_in_the_inventory() -> Result<()> {
        use std::process::Command;

        fn junction(root: &Path, alias: &str, target: &str) -> Result<()> {
            let output = Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/j", alias, target])
                .current_dir(root)
                .output()?;
            assert!(output.status.success(), "{output:?}");
            assert!(is_link(&root.join(alias).symlink_metadata()?));
            Ok(())
        }

        let directory = tempdir()?;
        let root = directory.path();
        let package = root.join("package");
        let digest = seal(&package, files())?;
        inspect(&package, Some(REVISION), Some(&digest))?;
        junction(root, "alias", "package")?;
        rejection(
            &root.join("alias").join(""),
            &digest,
            "directory without symlinks",
        );
        fs::remove_dir(root.join("alias"))?;

        let notice_directory = package.join("THIRD_PARTY_NOTICES");
        let outside = root.join("notices");
        fs::rename(&notice_directory, &outside)?;
        junction(root, r"package\THIRD_PARTY_NOTICES", "notices")?;
        rejection(&package, &digest, "symlink or special file");
        assert!(
            inventory(&package)
                .unwrap_err()
                .to_string()
                .contains("symlink or special file")
        );
        fs::remove_dir(notice_directory)?;
        Ok(())
    }
}
