use crate::Result;
use sha2::{Digest, Sha256};
use std::{
    fs::{Metadata, OpenOptions},
    io::Read,
    path::Path,
};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

#[cfg(windows)]
pub(super) fn is_link(info: &Metadata) -> bool {
    info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
pub(super) fn is_link(info: &Metadata) -> bool {
    info.is_symlink()
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn lowercase_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn read_bounded(path: &Path, maximum: u64, label: &str) -> Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    // A FIFO must not block before it can be rejected by the descriptor check.
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let file = options.open(path)?;
    let info = file.metadata()?;
    let size = info.len();
    if !info.is_file() || is_link(&info) || size > maximum {
        return Err(format!("Expected a bounded {label} file").into());
    }
    let mut bytes = Vec::with_capacity((size + 1).try_into()?);
    file.take(size + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len())? != size {
        return Err(format!("{label} size changed while reading").into());
    }
    Ok(bytes)
}
