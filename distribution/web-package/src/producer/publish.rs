use crate::{MAX_PACKAGE_JSON, PACKAGE_JSON, Result, input_file::read_bounded, parse_json};
use serde::Deserialize;
use std::{
    ffi::CString,
    fs::File,
    io::{self, ErrorKind},
    os::unix::ffi::OsStrExt,
    path::Path,
};

pub(super) fn verified(
    stage: &Path,
    output: &Path,
    verify_inputs: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // Staging and destination share a filesystem. Serializing cooperating publishers
    // lets the owner check and source recheck precede a single atomic rename.
    let parent = File::open(output.parent().ok_or("Expected Web SDK output parent")?)?;
    parent.lock()?;
    let replace = match output.symlink_metadata() {
        Ok(file) if file.is_dir() => {
            #[derive(Deserialize)]
            struct Identity {
                name: String,
            }
            let identity = read_bounded(
                &output.join(PACKAGE_JSON),
                MAX_PACKAGE_JSON,
                "existing package.json",
            )
            .and_then(|bytes| parse_json::<Identity>(&bytes, "existing package.json"));
            if !identity.is_ok_and(|metadata| metadata.name == "@naviapps/pointer-gestures") {
                return Err("Refusing to replace an unowned browser package directory.".into());
            }
            true
        }
        Ok(_) => return Err("Refusing to replace an unowned browser package directory.".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    verify_inputs()?;
    let stage = CString::new(stage.as_os_str().as_bytes())?;
    let output = CString::new(output.as_os_str().as_bytes())?;
    // SAFETY: The path arguments are valid terminated strings that outlive the call.
    #[cfg(target_os = "macos")]
    let status = unsafe {
        let mode = if replace {
            libc::RENAME_SWAP
        } else {
            libc::RENAME_EXCL
        };
        libc::renamex_np(stage.as_ptr(), output.as_ptr(), mode)
    };
    // SAFETY: The path arguments are valid terminated strings that outlive the call.
    #[cfg(target_os = "linux")]
    let status = unsafe {
        let mode = if replace {
            libc::RENAME_EXCHANGE
        } else {
            libc::RENAME_NOREPLACE
        };
        libc::renameat2(
            libc::AT_FDCWD,
            stage.as_ptr(),
            libc::AT_FDCWD,
            output.as_ptr(),
            mode,
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rejected_output_leaves_previous_package_and_unowned_destination_intact() -> Result<()> {
        let root = tempfile::tempdir()?;
        let first = root.path().join("initial");
        let stage = root.path().join("stage");
        let output = root.path().join("output");
        for (path, data) in [
            (&first, b"previous".as_slice()),
            (&stage, b"replacement".as_slice()),
        ] {
            fs::create_dir(path)?;
            fs::write(
                path.join(PACKAGE_JSON),
                br#"{"name":"@naviapps/pointer-gestures"}"#,
            )?;
            fs::write(path.join("index.js"), data)?;
        }
        verified(&first, &output, || Ok(()))?;
        assert!(verified(&stage, &output, || Err("changed source".into())).is_err());
        assert_eq!(fs::read(output.join("index.js"))?, b"previous");
        verified(&stage, &output, || Ok(()))?;
        assert_eq!(fs::read(output.join("index.js"))?, b"replacement");
        assert_eq!(fs::read(stage.join("index.js"))?, b"previous");

        let unowned = root.path().join("unowned");
        fs::create_dir(&unowned)?;
        assert!(verified(&stage, &unowned, || Ok(())).is_err());
        assert!(unowned.read_dir()?.next().is_none());
        Ok(())
    }
}
