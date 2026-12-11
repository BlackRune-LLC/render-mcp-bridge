//! The installed Windows image and its ownership record.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use ring::digest::{Context, SHA256, digest};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

pub(crate) const NAME: &str = "RenderBridge.exe";
pub(crate) const OWNER: &str = "render-bridge-app.owner";
const STAMP: &[u8] = b"Render Bridge app v1\n";
const CONFLICT: &str = "Could not verify the existing RenderBridge.exe. The existing files were kept.";
const WRITE: &str = "Could not install RenderBridge.exe. Retry setup.";
const SHA256_BYTES: usize = 32;

pub(crate) fn open_image(path: &Path, share: u32) -> io::Result<File> {
    open_file(path, share, None)
}

fn open_file(path: &Path, share: u32, access: Option<u32>) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    if let Some(access) = access {
        options.access_mode(access);
    }
    let file = options
        .share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file"));
    }
    Ok(file)
}

fn ownership(data: &Path) -> io::Result<Vec<u8>> {
    let mut record = Vec::new();
    open_image(&data.join(OWNER), FILE_SHARE_READ.0)?
        .take((STAMP.len() + SHA256_BYTES * 2 + 1) as u64)
        .read_to_end(&mut record)?;
    let digests = record
        .strip_prefix(STAMP)
        .filter(|data| matches!(data.len(), 32 | 64))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid app ownership record"))?;
    Ok(digests.to_vec())
}

pub(crate) fn fingerprint(mut file: &File) -> io::Result<[u8; SHA256_BYTES]> {
    let mut sha = Context::new(&SHA256);
    let mut block = [0; 64 * 1024];
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            return Ok(sha.finish().as_ref().try_into().expect("SHA-256 length"));
        }
        sha.update(&block[..read]);
    }
}

pub(crate) fn installed(data: &Path) -> Result<PathBuf, String> {
    if !crate::uninstall::is_owned(data) {
        return Err(CONFLICT.into());
    }
    let executable = data.join(NAME);
    let file = open_image(&executable, FILE_SHARE_READ.0).map_err(|_| CONFLICT)?;
    verify_contents(data, &file)?;
    Ok(executable)
}

fn verify_contents(data: &Path, file: &File) -> Result<(), String> {
    let bytes = ownership(data).map_err(|_| CONFLICT)?;
    let actual = fingerprint(file).map_err(|_| CONFLICT)?;
    if bytes.chunks_exact(SHA256_BYTES).any(|saved| saved == actual) {
        Ok(())
    } else {
        Err(CONFLICT.into())
    }
}

pub(crate) fn delete_owned(data: &Path) -> Result<(), String> {
    use windows::Win32::Foundation::GENERIC_READ;

    let file = open_file(
        &data.join(NAME),
        FILE_SHARE_READ.0,
        Some(GENERIC_READ.0 | DELETE.0),
    )
    .map_err(|_| CONFLICT)?;
    verify_contents(data, &file)?;
    crate::startup::delete_by_handle(&file).map_err(|_| CONFLICT.into())
}

pub(crate) fn belongs_to(data: &Path, executable: &Path) -> bool {
    installed(data).is_ok_and(|expected| {
        matches!(
            (fs::canonicalize(executable), fs::canonicalize(expected)),
            (Ok(actual), Ok(expected)) if actual == expected
        )
    })
}

// Called under the install lock. Record both approved digests before publishing
// the executable, so a failed replacement can still verify the previous image.
pub(crate) fn install(data: &Path, source: &Path) -> Result<PathBuf, String> {
    if !crate::uninstall::is_owned(data) {
        return Err(CONFLICT.into());
    }
    let _parents = crate::uninstall::pin_install_directories(data)?;
    let executable = data.join(NAME);
    let image = fs::read(source).map_err(|_| WRITE)?;
    let next = digest(&SHA256, &image);
    let recorded = match ownership(data) {
        Ok(digests) => Some(digests),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return Err(CONFLICT.into()),
    };
    let previous = match open_image(&executable, FILE_SHARE_READ.0) {
        Ok(file) => {
            let hash = fingerprint(&file).map_err(|_| CONFLICT)?;
            if !recorded.as_deref().is_some_and(|bytes| {
                bytes.chunks_exact(SHA256_BYTES).any(|saved| saved == hash)
            }) {
                return Err(CONFLICT.into());
            }
            if hash == next.as_ref() {
                return Ok(executable);
            }
            Some(hash)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return Err(CONFLICT.into()),
    };
    let mut staged = tempfile::NamedTempFile::new_in(data).map_err(|_| WRITE)?;
    staged.write_all(&image).map_err(|_| WRITE)?;
    staged.as_file().sync_all().map_err(|_| WRITE)?;

    let mut ownership = Vec::from(STAMP);
    ownership.extend(next.as_ref());
    if let Some(previous) = previous {
        ownership.extend(previous);
    }
    let marker = data.join(OWNER);
    if recorded.is_some() {
        crate::setup::atomic_write(&marker, &ownership).map_err(|_| WRITE)?;
    } else {
        let mut record = tempfile::NamedTempFile::new_in(data).map_err(|_| WRITE)?;
        record.write_all(&ownership).map_err(|_| WRITE)?;
        record.as_file().sync_all().map_err(|_| WRITE)?;
        record.persist_noclobber(&marker).map_err(|_| WRITE)?;
    }
    if previous.is_some() {
        staged.persist(&executable).map_err(|error| {
            if matches!(error.error.raw_os_error(), Some(5 | 32 | 33)) {
                "Exit Render Bridge from the notification area, then retry the update."
            } else {
                WRITE
            }
        })?;
    } else {
        staged.persist_noclobber(&executable).map_err(|_| CONFLICT)?;
    }
    Ok(executable)
}
