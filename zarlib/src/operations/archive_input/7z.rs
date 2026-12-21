//! 7z source archive reader.

use crate::ArchivePath;
use crate::operations::common::{ProgressReporter, copy_interruptibly};
use crate::operations::pipeline::TreeEntry;
use sevenz_turbo::{ArchiveReader, Password};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::Path;

use super::common::{
    ImportedUnixSpecialKind, imported_reparse_point, imported_symlink, imported_unix_special_entry,
    read_imported_link_data, unix_special_entry_kind,
};

pub(super) fn imported_7z_special_entry(
    path: ArchivePath,
    kind: ImportedUnixSpecialKind,
    reader: &mut (impl Read + ?Sized),
    size: u64,
) -> Result<TreeEntry, Box<dyn std::error::Error>> {
    let payload = read_imported_link_data(reader, size)?;
    imported_unix_special_entry(path, kind, &payload)
}

#[cfg(test)]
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
    let password = password
        .map(|password| {
            std::str::from_utf8(password)
                .map(Password::new)
                .map_err(|error| format!("7z passwords must be valid UTF-8: {error}"))
        })
        .transpose()?
        .unwrap_or_else(Password::empty);
    let mut archive = ArchiveReader::new(File::open(source)?, password)
        .map_err(|error| format!("cannot read 7z source {}: {error}", source.display()))?;
    let mut special_entries = Vec::new();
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
        let copied = copy_interruptibly(reader, &mut output, progress)?;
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
        Ok(true)
    })?;
    Ok(special_entries)
}
