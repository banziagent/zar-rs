//! 7z source archive reader.

use crate::ArchivePath;
use crate::operations::common::{
    COPY_BUFFER_SIZE, ProgressReporter, copy_interruptibly_with_buffer,
};
use crate::operations::pipeline::{TreeEntry, TreeEntryKind};
#[cfg(not(target_arch = "wasm32"))]
use sevenz_turbo::ArchiveLimits;
use sevenz_turbo::{ArchiveEntry, ArchiveReader, NtTime, Password};
#[cfg(target_arch = "wasm32")]
use std::fs::File;
use std::fs::OpenOptions;
use std::io::Read;
use std::path::Path;

use super::common::{
    ImportedUnixSpecialKind, imported_reparse_point, imported_symlink, imported_unix_special_entry,
    read_imported_link_data, unix_special_entry_kind,
};
#[cfg(not(target_arch = "wasm32"))]
use super::common::{decoder_memory_limit, decoder_worker_count};

pub(super) fn imported_7z_special_entry(
    path: ArchivePath,
    kind: ImportedUnixSpecialKind,
    reader: &mut (impl Read + ?Sized),
    size: u64,
) -> Result<TreeEntry, Box<dyn std::error::Error>> {
    let payload = read_imported_link_data(reader, size)?;
    imported_unix_special_entry(path, kind, &payload)
}

fn nt_time_unix_millis(time: NtTime, present: bool) -> Option<i64> {
    if !present {
        return None;
    }
    const UNIX_EPOCH_100NS: i128 = 116_444_736_000_000_000;
    let ticks = i128::from(u64::from(time));
    i64::try_from((ticks - UNIX_EPOCH_100NS) / 10_000).ok()
}

fn collected_7z_entry(
    entry: &ArchiveEntry,
    archive_path: &ArchivePath,
    destination_path: &Path,
    kind: TreeEntryKind,
) -> TreeEntry {
    TreeEntry {
        archive_path: archive_path.as_str().to_owned(),
        source_path: destination_path.to_path_buf(),
        kind,
        size: if entry.is_directory() {
            0
        } else {
            entry.size()
        },
        modified_unix_millis: nt_time_unix_millis(
            entry.last_modified_date,
            entry.has_last_modified_date,
        ),
        created_unix_millis: nt_time_unix_millis(entry.creation_date, entry.has_creation_date),
        accessed_unix_millis: nt_time_unix_millis(entry.access_date, entry.has_access_date),
        archive_metadata: None,
    }
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
pub(in crate::operations) fn extract_7z(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_7z_with_password(source, destination, progress, None)
}

pub(in crate::operations) fn extract_7z_with_password(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_7z_impl(source, destination, progress, password, None)
}

pub(in crate::operations) fn extract_7z_with_password_and_entries(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
    entries: &mut Vec<TreeEntry>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_7z_impl(source, destination, progress, password, Some(entries))
}

fn extract_7z_impl(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
    mut collected_entries: Option<&mut Vec<TreeEntry>>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    let password = password
        .map(|password| {
            std::str::from_utf8(password)
                .map(Password::new)
                .map_err(|error| format!("7z passwords must be valid UTF-8: {error}"))
        })
        .transpose()?
        .unwrap_or_else(Password::empty);
    #[cfg(not(target_arch = "wasm32"))]
    let (mut archive, workers) = {
        let requested_workers = u32::try_from(decoder_worker_count())
            .unwrap_or(256)
            .clamp(1, 256);
        let mut workers = requested_workers;
        let archive = match ArchiveReader::open_with_limits(
            source,
            password.clone(),
            ArchiveLimits::memory(decoder_memory_limit()),
        ) {
            Ok(archive) => archive,
            Err(sevenz_turbo::Error::MemoryLimited { .. }) => {
                workers = 1;
                ArchiveReader::open(source, password).map_err(|error| {
                    format!("cannot read 7z source {}: {error}", source.display())
                })?
            }
            Err(error) => {
                return Err(format!("cannot read 7z source {}: {error}", source.display()).into());
            }
        };
        (archive, workers)
    };
    #[cfg(target_arch = "wasm32")]
    let (mut archive, workers) = (
        ArchiveReader::new(File::open(source)?, password)
            .map_err(|error| format!("cannot read 7z source {}: {error}", source.display()))?,
        1,
    );
    archive.set_threads(workers);
    archive.set_adaptive_lzma2(workers > 1);
    let mut special_entries = Vec::new();
    let mut copy_buffer = vec![0; COPY_BUFFER_SIZE];
    archive.for_each_entries(|entry, reader| {
        progress.check_cancelled()?;
        if entry.is_anti_item() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("7z anti-items are not supported: {:?}", entry.name),
            )
            .into());
        }

        let windows_attributes = entry.windows_attributes();
        let unix_mode = windows_attributes >> 16;
        let is_symlink = entry.has_windows_attributes && unix_mode & 0o170000 == 0o120000;
        let is_reparse_point =
            entry.has_windows_attributes && windows_attributes & 0x400 != 0 && !is_symlink;
        let entry_name = &entry.name;
        let path = if entry.is_directory() {
            entry_name.strip_suffix('/').unwrap_or(entry_name)
        } else {
            entry_name
        };
        let archive_path = ArchivePath::new(path.to_owned()).map_err(|error| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid 7z entry path {entry_name:?}: {error}"),
            )
        })?;
        if is_symlink || is_reparse_point {
            let payload = read_imported_link_data(reader, entry.size()).map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
            })?;
            let special = if is_symlink {
                imported_symlink(archive_path, &payload)
            } else {
                imported_reparse_point(
                    archive_path,
                    &payload,
                    windows_attributes & 0x10 != 0 || entry.is_directory(),
                )
            }
            .map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
            })?;
            special_entries.push(special);
            return Ok(true);
        }

        if entry.has_windows_attributes
            && !entry.is_directory()
            && !is_symlink
            && let Some(kind) = unix_special_entry_kind(unix_mode)
        {
            special_entries.push(
                imported_7z_special_entry(archive_path, kind, reader, entry.size()).map_err(
                    |error| std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()),
                )?,
            );
            return Ok(true);
        }

        let destination_path = destination.join(archive_path.as_str());

        if entry.is_directory() {
            std::fs::create_dir_all(&destination_path)?;
            if let Some(entries) = collected_entries.as_deref_mut() {
                entries.push(collected_7z_entry(
                    entry,
                    &archive_path,
                    &destination_path,
                    TreeEntryKind::Directory,
                ));
            }
            return Ok(true);
        }

        let parent = destination_path
            .parent()
            .ok_or_else(|| std::io::Error::other("7z entry has no parent directory"))?;
        std::fs::create_dir_all(parent)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination_path)?;
        let copied =
            copy_interruptibly_with_buffer(reader, &mut output, progress, &mut copy_buffer)?;
        if copied != entry.size() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "7z entry {entry_name:?} contained {copied} bytes, expected {}",
                    entry.size()
                ),
            )
            .into());
        }
        if let Some(entries) = collected_entries.as_deref_mut() {
            entries.push(collected_7z_entry(
                entry,
                &archive_path,
                &destination_path,
                TreeEntryKind::File,
            ));
        }
        Ok(true)
    })?;
    Ok(special_entries)
}
