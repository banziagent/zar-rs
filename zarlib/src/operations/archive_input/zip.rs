//! ZIP source archive reader.

use crate::ArchivePath;
use crate::operations::common::{ProgressReporter, copy_interruptibly};
use crate::operations::pipeline::TreeEntry;
use ::zip::ZipArchive;
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};

use super::common::{
    ImportedUnixSpecialKind, ensure_cached_directory, imported_reparse_point, imported_symlink,
    imported_unix_special_entry, read_imported_link_data, unix_special_entry_kind,
};

pub(super) fn import_zip_special_entry(
    path: ArchivePath,
    kind: ImportedUnixSpecialKind,
    reader: &mut (impl Read + ?Sized),
    size: u64,
) -> Result<Option<TreeEntry>, Box<dyn std::error::Error>> {
    let payload = read_imported_link_data(reader, size)?;
    Ok(Some(imported_unix_special_entry(path, kind, &payload)?))
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
pub(in crate::operations) fn extract_zip(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_zip_with_password(source, destination, progress, None, 1)
}

pub(super) fn extract_zip_with_password(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
    workers: usize,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    #[cfg(target_os = "wasi")]
    let _ = workers;
    #[cfg(not(target_os = "wasi"))]
    if workers > 1 {
        return extract_zip_parallel_workers(source, destination, progress, password, workers);
    }
    let mut archive = ZipArchive::new(File::open(source)?)?;
    let mut created_directories = HashSet::new();
    let mut special_entries = Vec::new();
    for index in 0..archive.len() {
        if let Some(entry) = extract_zip_entry(
            &mut archive,
            index,
            destination,
            progress,
            &mut created_directories,
            password,
        )? {
            special_entries.push(entry);
        }
    }
    Ok(special_entries)
}

pub(in crate::operations) fn extract_zip_parallel_with_password(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_zip_with_password(
        source,
        destination,
        progress,
        password,
        crate::operations::common::compression_worker_count(
            crate::operations::common::CREATE_BLOCK_SIZE,
        ),
    )
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
#[cfg(not(target_os = "wasi"))]
pub(super) fn extract_zip_with_workers(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    workers: usize,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_zip_with_password(source, destination, progress, None, workers)
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn extract_zip_parallel_workers(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
    workers: usize,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    use rayon::prelude::*;

    progress.check_cancelled()?;
    let count = ZipArchive::new(File::open(source)?)?.len();
    let workers = workers.min(count);
    if workers <= 1 {
        return extract_zip_with_password(source, destination, progress, password, 1);
    }
    let pool = crate::operations::worker_priority::worker_pool(
        workers,
        "zarlib-zip",
        crate::operations::worker_priority::worker_priority(),
    )?;
    let results = pool.install(|| {
        (0..workers)
            .into_par_iter()
            .map(|worker| {
                let result = || -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
                    progress.check_cancelled()?;
                    let mut archive = ZipArchive::new(File::open(source)?)?;
                    let mut created_directories = HashSet::new();
                    let mut special_entries = Vec::new();
                    for index in (worker..count).step_by(workers) {
                        if let Some(entry) = extract_zip_entry(
                            &mut archive,
                            index,
                            destination,
                            progress,
                            &mut created_directories,
                            password,
                        )? {
                            special_entries.push(entry);
                        }
                    }
                    Ok(special_entries)
                };
                result().map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, _>>()
    })?;
    Ok(results.into_iter().flatten().collect())
}

pub(super) fn extract_zip_entry(
    archive: &mut ZipArchive<File>,
    index: usize,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    created_directories: &mut HashSet<PathBuf>,
    password: Option<&[u8]>,
) -> Result<Option<TreeEntry>, Box<dyn std::error::Error>> {
    progress.check_cancelled()?;
    let encrypted = archive.by_index_data(index)?.encrypted();
    let mut entry = if encrypted {
        let password = password.ok_or("encrypted ZIP source requires an input password")?;
        archive.by_index_decrypt(index, password)?
    } else {
        archive.by_index(index)?
    };
    let entry_name = entry.name()?.into_owned();
    let entry_size = entry.size();
    let unix_mode = entry.unix_mode().unwrap_or_default();
    let windows_attributes = entry.external_attributes() & 0xffff;
    let is_symlink = unix_mode & 0o170000 == 0o120000;
    let is_reparse_point = windows_attributes & 0x400 != 0;
    let entry_is_directory = entry.is_dir();
    let path = if entry_is_directory {
        entry_name.strip_suffix('/').unwrap_or(&entry_name)
    } else {
        &entry_name
    };
    let archive_path = ArchivePath::new(path.to_owned())
        .map_err(|error| format!("invalid ZIP entry path {entry_name:?}: {error}"))?;

    if is_symlink || is_reparse_point {
        let payload = read_imported_link_data(&mut entry, entry_size)?;
        let special = if is_symlink {
            imported_symlink(archive_path, &payload)?
        } else {
            let is_directory = windows_attributes & 0x10 != 0 || entry_is_directory;
            imported_reparse_point(archive_path, &payload, is_directory)?
        };
        return Ok(Some(special));
    }

    if entry.system() == ::zip::System::Unix
        && !is_symlink
        && !is_reparse_point
        && !entry_is_directory
        && let Some(kind) = unix_special_entry_kind(unix_mode)
    {
        return import_zip_special_entry(archive_path, kind, &mut entry, entry_size);
    }

    let destination_path = destination.join(archive_path.as_str());
    if entry_is_directory {
        ensure_cached_directory(&destination_path, created_directories)?;
        return Ok(None);
    }

    let parent = destination_path
        .parent()
        .ok_or("ZIP entry has no parent directory")?;
    ensure_cached_directory(parent, created_directories)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination_path)
        .map_err(|error| {
            format!(
                "cannot create ZIP entry {entry_name:?} without overwriting another entry: {error}"
            )
        })?;
    let copied = copy_interruptibly(&mut entry, &mut output, progress)?;
    if copied != entry_size {
        return Err(format!(
            "ZIP entry {entry_name:?} contained {copied} bytes, expected {}",
            entry_size
        )
        .into());
    }
    Ok(None)
}
