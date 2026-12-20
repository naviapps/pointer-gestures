use crate::{Result, expected_directories, verify_directory};
use sdk_cargo_registry::{PackageRequest, VerifiedPackage, verify};
use serde::Serialize;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub(super) struct Package {
    pub(super) name: String,
    pub(super) version: String,
    pub(super) source: String,
    pub(super) manifest_path: PathBuf,
    pub(super) license: Option<String>,
}

#[derive(Serialize)]
struct Dependency {
    source: String,
    license: Option<String>,
}

/// Stage original notices for compiled registry crates and report their package identities.
pub(super) fn stage_registry_notices(
    destination: &Path,
    lockfile: &[u8],
    requested: Vec<Package>,
) -> Result<impl Serialize> {
    verify_directory(destination)?;
    let packages = requested
        .iter()
        .map(|package| PackageRequest {
            name: &package.name,
            version: &package.version,
            source: &package.source,
            manifest_path: &package.manifest_path,
        })
        .collect::<Vec<_>>();
    let checked =
        verify(lockfile, &packages).map_err(|error| -> Box<dyn std::error::Error> { error })?;
    stage_verified_notices(destination, requested, checked)
}

fn stage_verified_notices(
    destination: &Path,
    requested: Vec<Package>,
    checked: Vec<VerifiedPackage>,
) -> Result<BTreeMap<String, Dependency>> {
    let mut dependencies = BTreeMap::new();
    let mut notices = Vec::new();
    for (package, original) in requested.into_iter().zip(checked) {
        let label = format!("{}-{}", original.name, original.version);
        if original.notices.is_empty() {
            return Err(format!(
                "Missing upstream license notices for browser dependency: {label}"
            )
            .into());
        }
        let Entry::Vacant(dependency) = dependencies.entry(label.clone()) else {
            return Err(format!("Duplicate browser dependency notice directory: {label}").into());
        };
        dependency.insert(Dependency {
            source: package.source,
            license: package.license,
        });
        notices.extend(
            original
                .notices
                .into_iter()
                .map(|notice| (format!("{label}/{}", notice.path), notice.contents)),
        );
    }
    for path in expected_directories(notices.iter().map(|(name, _)| name))? {
        fs::create_dir(destination.join(path))?;
    }
    for (relative, bytes) in notices {
        File::create_new(destination.join(relative))?.write_all(&bytes)?;
    }
    Ok(dependencies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdk_cargo_registry::Notice;

    fn package(name: &str, path: Option<&str>) -> (Package, VerifiedPackage) {
        let version = "1.0.0";
        (
            Package {
                name: name.to_owned(),
                version: version.to_owned(),
                source: "registry+https://github.com/rust-lang/crates.io-index".to_owned(),
                manifest_path: PathBuf::new(),
                license: Some("MIT".to_owned()),
            },
            VerifiedPackage {
                name: name.to_owned(),
                version: version.to_owned(),
                notices: path
                    .map(|path| Notice {
                        path: path.to_owned(),
                        contents: b"original\r\n".to_vec(),
                    })
                    .into_iter()
                    .collect(),
            },
        )
    }

    #[test]
    fn stages_original_bytes_at_nested_notice_paths() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let (request, checked) = package("fixture", Some("legal/original.txt"));
        let dependencies = stage_verified_notices(directory.path(), vec![request], vec![checked])?;
        assert!(dependencies.contains_key("fixture-1.0.0"));
        let notice = directory.path().join("fixture-1.0.0/legal/original.txt");
        assert_eq!(fs::read(notice)?, b"original\r\n");
        Ok(())
    }

    #[test]
    fn rejects_empty_and_unsafe_notice_sets_before_staging() -> Result<()> {
        let directory = tempfile::tempdir()?;
        for path in [None, Some("legal/AUX")] {
            let (valid, valid_checked) = package("valid", Some("LICENSE"));
            let (invalid, invalid_checked) = package("invalid", path);
            let result = stage_verified_notices(
                directory.path(),
                vec![valid, invalid],
                vec![valid_checked, invalid_checked],
            );
            assert!(result.is_err());
            assert!(directory.path().read_dir()?.next().is_none());
        }
        Ok(())
    }
}
