//! The installed Windows image and its ownership record.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{GENERIC_READ, HANDLE};

use ring::digest::{Context, SHA256, digest};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO,
    FILE_SHARE_READ, FileRenameInfo, SetFileInformationByHandle,
};

pub(crate) const NAME: &str = "RenderBridge.exe";
pub(crate) const OWNER: &str = "render-bridge-app.owner";
const STAMP: &[u8] = b"Render Bridge app v1\n";
const CONFLICT: &str =
    "Could not verify the existing RenderBridge.exe. The existing files were kept.";
const WRITE: &str = "Could not install RenderBridge.exe. Retry setup.";
const SHA256_BYTES: usize = 32;
const RECORD_LIMIT: usize = STAMP.len() + 512 * SHA256_BYTES;
const ROLLBACK: &str = "render-bridge-app.rollback";
const IN_USE: &str = "Exit Render Bridge from the notification area, then retry the update.";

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
    verify_regular(&file)?;
    Ok(file)
}

fn verify_regular(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        ));
    }
    Ok(())
}

fn ownership(data: &Path) -> io::Result<Vec<u8>> {
    read_digests(&open_image(&data.join(OWNER), FILE_SHARE_READ.0)?)
}

fn read_digests(file: &File) -> io::Result<Vec<u8>> {
    let mut record = Vec::new();
    file.take((RECORD_LIMIT + 1) as u64)
        .read_to_end(&mut record)?;
    let digests = record
        .strip_prefix(STAMP)
        .filter(|digests| digests.len() >= SHA256_BYTES && record.len() <= RECORD_LIMIT)
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid app ownership record")
        })?;
    // An interrupted append cannot invalidate the previously recorded versions.
    let complete_length = digests.len() - digests.len() % SHA256_BYTES;
    Ok(digests[..complete_length].to_vec())
}

fn contains_digest(record: &[u8], digest: &[u8]) -> bool {
    record
        .chunks_exact(SHA256_BYTES)
        .any(|saved| saved == digest)
}

fn append_ownership(data: &Path, digest: &[u8], previous: Option<&[u8]>) -> Result<(), String> {
    let path = data.join(OWNER);
    let opened = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&path);
    match opened {
        Ok(mut file) => {
            crate::setup_cleanup::Identity::read(&file).map_err(|_| CONFLICT)?;
            let known = read_digests(&file).map_err(|_| CONFLICT)?;
            if previous.is_some_and(|hash| !contains_digest(&known, hash)) {
                return Err(CONFLICT.into());
            }
            if !contains_digest(&known, digest) {
                let offset = STAMP.len() + known.len();
                if offset + SHA256_BYTES > RECORD_LIMIT {
                    return Err(WRITE.into());
                }
                file.seek(SeekFrom::Start(offset as u64))
                    .map_err(|_| WRITE)?;
                file.write_all(digest).map_err(|_| WRITE)?;
                file.sync_all().map_err(|_| WRITE)?;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound && previous.is_none() => {
            let mut record = tempfile::NamedTempFile::new_in(data).map_err(|_| WRITE)?;
            record.write_all(STAMP).map_err(|_| WRITE)?;
            record.write_all(digest).map_err(|_| WRITE)?;
            record.as_file().sync_all().map_err(|_| WRITE)?;
            record.persist_noclobber(&path).map_err(|_| CONFLICT)?;
        }
        Err(_) => return Err(CONFLICT.into()),
    }
    Ok(())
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
    if contains_digest(&bytes, &actual) {
        Ok(())
    } else {
        Err(CONFLICT.into())
    }
}

fn rollback_message(path: &Path) -> String {
    format!(
        "The previous Render Bridge image was kept at {}.",
        path.display()
    )
}

pub(crate) fn has_owned_rollback(data: &Path) -> Result<bool, String> {
    let path = data.join(ROLLBACK);
    let file = match open_image(&path, FILE_SHARE_READ.0) {
        Ok(file) => file,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
            ) =>
        {
            return Ok(false);
        }
        Err(_) => return Err(rollback_message(&path)),
    };
    let known = match ownership(data) {
        Ok(known) => known,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(rollback_message(&path)),
    };
    let actual = fingerprint(&file).map_err(|_| rollback_message(&path))?;
    Ok(contains_digest(&known, &actual))
}

pub(crate) fn retire_rollback(data: &Path) -> Result<(), String> {
    let path = data.join(ROLLBACK);
    let retained = || rollback_message(&path);
    let backup = open_for_move(&path).map_err(|_| retained())?;
    crate::setup_cleanup::Identity::read(&backup).map_err(|_| retained())?;
    verify_contents(data, &backup).map_err(|_| retained())?;
    crate::setup_cleanup::delete_staged_image(&backup).map_err(|_| retained())
}

pub(crate) fn delete_owned(data: &Path) -> Result<(), String> {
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

// The source handle holds DELETE access and denies delete/write sharing.
// Windows moves this specific opened file and only into an unoccupied name.
pub(crate) fn rename_without_replacing(file: &File, path: &Path) -> io::Result<()> {
    let name: Vec<u16> = path.as_os_str().encode_wide().collect();
    let offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let length = std::mem::size_of_val(name.as_slice());
    let mut buffer = vec![0_u64; (offset + length + 2).div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // The zeroed buffer is aligned for the header. The UTF-16 filename and
    // trailing NUL fit in the caller-owned buffer for the duration of the call.
    unsafe {
        (*info).FileNameLength = length as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            buffer.as_mut_ptr().cast::<u8>().add(offset).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            (buffer.len() * 8) as u32,
        )
    }
    .map_err(io::Error::other)
}

fn open_for_move(path: &Path) -> io::Result<File> {
    open_file(path, FILE_SHARE_READ.0, Some(GENERIC_READ.0 | DELETE.0))
}

fn recover_rollback(data: &Path, target: &Path, rollback: &Path) -> Result<(), String> {
    let backup = match open_for_move(rollback) {
        Ok(backup) => backup,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(CONFLICT.into()),
    };
    verify_contents(data, &backup)?;
    let retained = || {
        format!(
            "The previous Render Bridge image was kept at {}.",
            rollback.display()
        )
    };
    match fs::symlink_metadata(target) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            rename_without_replacing(&backup, target).map_err(|_| retained())
        }
        Ok(_) => {
            installed(data)?;
            crate::setup_cleanup::delete_staged_image(&backup).map_err(|_| retained())
        }
        Err(_) => Err(retained()),
    }
}

fn publish(
    data: &Path,
    target: &Path,
    rollback: &Path,
    staged: tempfile::NamedTempFile,
    previous: Option<File>,
) -> Result<(), String> {
    if let Some(previous) = &previous {
        rename_without_replacing(previous, rollback).map_err(|_| IN_USE)?;
    }
    if staged.persist_noclobber(target).is_err() {
        if let Some(previous) = &previous
            && rename_without_replacing(previous, target).is_err()
        {
            return Err(format!(
                "{CONFLICT} The previous image was kept at {}.",
                rollback.display()
            ));
        }
        return Err(CONFLICT.into());
    }
    if let Some(previous) = &previous
        && crate::setup_cleanup::delete_staged_image(previous).is_err()
    {
        let message = format!(
            "The previous Render Bridge image was kept at {}.",
            rollback.display()
        );
        let _ = crate::setup_cleanup::record_notice(data, &message);
    }
    Ok(())
}

// Called under the install lock. Keep the previous verified image recoverable
// until the new image has been committed into a free name.
pub(crate) fn install(data: &Path, source: &Path) -> Result<PathBuf, String> {
    if !crate::uninstall::is_owned(data) {
        return Err(CONFLICT.into());
    }
    let _parents = crate::uninstall::pin_install_directories(data)?;
    let target = data.join(NAME);
    let rollback = data.join(ROLLBACK);
    recover_rollback(data, &target, &rollback)?;
    let image = fs::read(source).map_err(|_| WRITE)?;
    let digest = digest(&SHA256, &image);

    let (previous, previous_hash) = match open_image(&target, FILE_SHARE_READ.0) {
        Ok(file) => {
            let known = ownership(data).map_err(|_| CONFLICT)?;
            let old = fingerprint(&file).map_err(|_| CONFLICT)?;
            if !contains_digest(&known, &old) {
                return Err(CONFLICT.into());
            }
            if old == digest.as_ref() {
                return Ok(target);
            }
            drop(file);
            let pinned = open_for_move(&target).map_err(|_| IN_USE)?;
            if fingerprint(&pinned).map_err(|_| CONFLICT)? != old {
                return Err(CONFLICT.into());
            }
            (Some(pinned), Some(old))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (None, None),
        Err(_) => return Err(CONFLICT.into()),
    };
    let mut staged = tempfile::NamedTempFile::new_in(data).map_err(|_| WRITE)?;
    staged.write_all(&image).map_err(|_| WRITE)?;
    staged.as_file().sync_all().map_err(|_| WRITE)?;
    append_ownership(
        data,
        digest.as_ref(),
        previous_hash.as_ref().map(|hash| hash.as_slice()),
    )?;
    publish(data, &target, &rollback, staged, previous)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_never_overwrites_an_unverified_destination() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join(NAME);
        let rollback = root.path().join(ROLLBACK);
        fs::write(&target, b"an unrelated file arrived after verification").unwrap();
        let staged = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        assert!(publish(root.path(), &target, &rollback, staged, None).is_err());
        assert_eq!(
            fs::read(target).unwrap(),
            b"an unrelated file arrived after verification"
        );
        assert!(!rollback.exists());
    }

    #[test]
    fn an_interrupted_replacement_recovers_the_verified_previous_image() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path();
        let target = data.join(NAME);
        let rollback = data.join(ROLLBACK);
        crate::uninstall::mark_install(data).unwrap();
        let previous = b"verified prior app";
        fs::write(&rollback, previous).unwrap();
        append_ownership(data, digest(&SHA256, previous).as_ref(), None).unwrap();
        recover_rollback(data, &target, &rollback).unwrap();
        assert_eq!(fs::read(target).unwrap(), previous);
        assert!(!rollback.exists());
    }
}
