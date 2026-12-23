use super::commit_selection::CommitSelector;
use super::common::{
    PasswordSet, parse_commit_id, read_commit_at_offset_from_reader,
    read_first_header_offset_from_reader, read_header_with_passwords_from_reader,
};
use super::{ArchiveListingLimits, CommitSelection};
use crate::{
    CommitHeader, EncryptionDescriptor, HEADER_OFFSET_SIZE, HeaderFrame, TocChange, ValidatedHeader,
};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use zeroize::Zeroizing;

struct SelectedCommit {
    header_offset: u64,
    data_start: u64,
    header: ValidatedHeader,
    key: Option<Zeroizing<[u8; crate::DEK_SIZE]>>,
    included: bool,
}

/// A selection of original commits, plus the number of unavailable references omitted.
pub struct CopiedCommits {
    pub archive: Vec<u8>,
    pub skipped_files: usize,
}

/// Checks that every archive header is readable and every encrypted commit is unlocked.
///
/// Data blocks and file checksums must still be validated by the receiver.
pub fn validate_raw_archive_headers(
    bytes: &[u8],
    passwords: &PasswordSet,
    limits: ArchiveListingLimits,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut input = Cursor::new(bytes);
    let mut offset = read_first_header_offset_from_reader(&mut input)?;
    let mut offsets = HashSet::new();
    let mut ids = HashSet::new();
    let mut total_header_size = 0_u64;
    if offset == 0 {
        return Err("archive contains no commits".into());
    }
    while offset != 0 {
        if offsets.len() >= limits.max_commits || !offsets.insert(offset) {
            return Err("archive commit limit exceeded or commit chain contains a cycle".into());
        }
        let (commit, data_start, next) =
            read_commit_at_offset_from_reader(&mut input, offset, limits.validation)?;
        let end = offset
            .checked_add(u64::from(commit.header_frame_size))
            .and_then(|value| value.checked_add(HEADER_OFFSET_SIZE))
            .ok_or("commit end overflow")?;
        if data_start < crate::CONTAINER_HEADER_SIZE + HEADER_OFFSET_SIZE
            || end > bytes.len() as u64
            || !ids.insert(commit.commit_id)
        {
            return Err("invalid commit range or duplicate commit ID".into());
        }
        input.seek(SeekFrom::Start(offset))?;
        let (header, key) =
            read_header_with_passwords_from_reader(&mut input, limits.validation, passwords)?;
        if header.logical_header.is_none()
            || (header.encryption.is_data_encrypted() && key.is_none())
        {
            return Err("password required for encrypted commit".into());
        }
        total_header_size = total_header_size
            .checked_add(header.header_uncompressed_size.unwrap_or(0))
            .ok_or("archive header size overflow")?;
        if total_header_size > limits.max_total_header_size {
            return Err("archive header size limit exceeded".into());
        }
        offset = next;
    }
    Ok(())
}

/// Copies selected commits and accessible dependencies without recompressing data blocks.
///
/// A selected commit must be unlocked. Files referencing an encrypted dependency
/// without a password are omitted, requiring their commit headers to be rewritten.
/// Accessible dependencies are included in full, including their other entries.
pub fn copy_selected_commits_from_bytes_with_limits(
    bytes: &[u8],
    selection: CommitSelection<'_>,
    passwords: &PasswordSet,
    limits: ArchiveListingLimits,
    max_archive_bytes: u64,
) -> Result<CopiedCommits, Box<dyn std::error::Error>> {
    if bytes.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    let mut input = Cursor::new(bytes);
    let mut offset = read_first_header_offset_from_reader(&mut input)?;
    let mut selector = CommitSelector::new(selection)?;
    let mut commits = Vec::new();
    let mut offsets = HashSet::new();
    let mut by_id = HashMap::new();
    let mut total_header_size = 0_u64;
    let last_id = selection.to.map(parse_commit_id).transpose()?;
    let mut past_selection = false;
    while offset != 0 {
        if offsets.len() >= limits.max_commits || !offsets.insert(offset) {
            return Err("archive commit limit exceeded or commit chain contains a cycle".into());
        }
        let (commit, data_start, next) =
            read_commit_at_offset_from_reader(&mut input, offset, limits.validation)?;
        let end = offset
            .checked_add(u64::from(commit.header_frame_size))
            .and_then(|value| value.checked_add(HEADER_OFFSET_SIZE))
            .ok_or("commit end overflow")?;
        if data_start < crate::CONTAINER_HEADER_SIZE + HEADER_OFFSET_SIZE
            || end > bytes.len() as u64
        {
            return Err("invalid commit range".into());
        }
        if past_selection {
            selector.observe(commit.commit_id, None, &[])?;
            offset = next;
            continue;
        }
        input.seek(SeekFrom::Start(offset))?;
        let (header, key) =
            read_header_with_passwords_from_reader(&mut input, limits.validation, passwords)?;
        total_header_size = total_header_size
            .checked_add(header.header_uncompressed_size.unwrap_or(0))
            .ok_or("archive header size overflow")?;
        if total_header_size > limits.max_total_header_size {
            return Err("archive header size limit exceeded".into());
        }
        let selected = selector.observe(
            commit.commit_id,
            header.logical_header.as_ref(),
            &header.extensions,
        )?;
        if selected
            && (header.logical_header.is_none()
                || (header.encryption.is_data_encrypted() && key.is_none()))
        {
            return Err("password required for selected commit".into());
        }
        by_id.insert(commit.commit_id, commits.len());
        commits.push(SelectedCommit {
            header_offset: offset,
            data_start,
            header,
            key,
            included: selected,
        });
        past_selection = last_id == Some(commit.commit_id);
        offset = next;
    }
    selector.finish()?;
    let mut pending: Vec<_> = commits
        .iter()
        .enumerate()
        .filter_map(|(index, commit)| commit.included.then_some(index))
        .collect();
    if pending.is_empty() {
        let mut archive = Cursor::new(Vec::new());
        super::create_archive_from_readers(
            &mut archive,
            &mut [],
            super::EncodingOptions::default(),
            None,
        )?;
        if archive.get_ref().len() as u64 > max_archive_bytes {
            return Err("archive size limit exceeded".into());
        }
        return Ok(CopiedCommits {
            archive: archive.into_inner(),
            skipped_files: 0,
        });
    }
    let mut unavailable = HashSet::new();
    while let Some(index) = pending.pop() {
        let header = commits[index]
            .header
            .logical_header
            .as_ref()
            .ok_or("missing selected header")?;
        let sources: Vec<_> = header
            .changes
            .iter()
            .filter_map(|change| match change {
                TocChange::PutFile { entry, .. } => entry.source_commit,
                _ => None,
            })
            .collect();
        for source in sources {
            let source_index = *by_id.get(&source).ok_or("missing source commit")?;
            if source_index >= index {
                return Err("invalid source commit order".into());
            }
            let source_commit = &mut commits[source_index];
            if source_commit.header.logical_header.is_none()
                || (source_commit.header.encryption.is_data_encrypted()
                    && source_commit.key.is_none())
            {
                unavailable.insert(source);
            } else if !source_commit.included {
                source_commit.included = true;
                pending.push(source_index);
            }
        }
    }

    let mut output = super::join::BoundedArchiveOutput {
        cursor: Cursor::new(Vec::new()),
        max_bytes: max_archive_bytes,
    };
    crate::ContainerHeader::new(0).write_to(&mut output)?;
    let mut previous_next = None;
    let mut skipped_files = 0;
    let mut directories = HashSet::new();
    for commit in commits.iter().filter(|commit| commit.included) {
        let logical = commit
            .header
            .logical_header
            .as_ref()
            .ok_or("missing selected header")?;
        let skipped = if unavailable.is_empty() {
            0
        } else {
            logical
                .changes
                .iter()
                .filter(|change| {
                    matches!(change, TocChange::PutFile { entry, .. } if entry.source_commit.is_some_and(|id| unavailable.contains(&id)))
                })
                .count()
        };
        skipped_files += skipped;
        let rewritten = if unavailable.is_empty() {
            None
        } else {
            let mut changes = (skipped > 0).then(Vec::new);
            for change in &logical.changes {
                let change = match change {
                    TocChange::PutFile { path, entry }
                        if entry
                            .source_commit
                            .is_some_and(|id| unavailable.contains(&id)) =>
                    {
                        if !directories.contains(path) {
                            changes
                                .as_mut()
                                .ok_or("missing rewritten changes")?
                                .push(TocChange::RemoveFile { path: path.clone() });
                        }
                        continue;
                    }
                    _ => change,
                };
                match change {
                    TocChange::PutDirectory { path } => {
                        directories.insert(path.clone());
                    }
                    TocChange::RemoveDirectory { path } => {
                        directories.retain(|existing: &crate::ArchivePath| {
                            existing != path
                                && !existing
                                    .as_str()
                                    .strip_prefix(path.as_str())
                                    .is_some_and(|suffix| suffix.starts_with('/'))
                        });
                    }
                    TocChange::PutFile { path, .. }
                    | TocChange::PutSymlink { path, .. }
                    | TocChange::PutWindowsReparsePoint { path, .. }
                    | TocChange::PutNamedPipe { path }
                    | TocChange::PutUnixSocket { path }
                    | TocChange::PutHardLink { path, .. }
                    | TocChange::PutDevice { path, .. }
                    | TocChange::RemoveFile { path } => {
                        directories.remove(path);
                    }
                }
                if let Some(changes) = &mut changes {
                    changes.push(change.clone());
                }
            }
            changes
        };
        let next_position = output.stream_position()?;
        output.write_all(&0_u64.to_le_bytes())?;
        input.seek(SeekFrom::Start(commit.data_start))?;
        let copied = std::io::copy(
            &mut (&mut input).take(commit.header.commit_header.data_section_size),
            &mut output,
        )?;
        if copied != commit.header.commit_header.data_section_size {
            return Err("truncated commit data".into());
        }
        let new_header_offset = output.stream_position()?;
        if skipped == 0 {
            input.seek(SeekFrom::Start(commit.header_offset))?;
            let size = u64::from(commit.header.commit_header.header_frame_size);
            if std::io::copy(&mut (&mut input).take(size), &mut output)? != size {
                return Err("truncated commit header".into());
            }
        } else {
            let mut logical = logical.clone();
            logical.changes = rewritten.ok_or("missing rewritten changes")?;
            let paths: HashSet<_> = logical
                .changes
                .iter()
                .filter_map(|change| match change {
                    TocChange::PutFile { path, .. }
                    | TocChange::PutDirectory { path }
                    | TocChange::PutSymlink { path, .. }
                    | TocChange::PutNamedPipe { path }
                    | TocChange::PutUnixSocket { path }
                    | TocChange::PutHardLink { path, .. }
                    | TocChange::PutDevice { path, .. } => Some(path),
                    _ => None,
                })
                .collect();
            logical
                .entry_metadata
                .retain(|metadata| paths.contains(&metadata.path));
            let mut descriptor = commit.header.encryption.clone();
            if descriptor.is_header_encrypted() {
                match &mut descriptor {
                    EncryptionDescriptor::Symmetric { nonce, .. }
                    | EncryptionDescriptor::Password { nonce, .. }
                    | EncryptionDescriptor::Recipients { nonce, .. }
                    | EncryptionDescriptor::PasswordAndRecipients { nonce, .. } => {
                        *nonce = crate::generate_nonce()?;
                    }
                    EncryptionDescriptor::Unencrypted => {
                        return Err("missing encryption descriptor".into());
                    }
                }
            }
            let descriptor = descriptor.encode_with_extensions(&commit.header.extensions)?;
            let logical = Zeroizing::new(logical.encode()?);
            let original = &commit.header.commit_header;
            let make_header = |header| -> Result<HeaderFrame, Box<dyn std::error::Error>> {
                Ok(if commit.header.encryption.is_header_encrypted() {
                    HeaderFrame::from_uncompressed_encrypted(
                        header,
                        &logical,
                        descriptor.clone(),
                        3,
                        commit.key.as_deref().ok_or("missing header key")?,
                    )?
                } else {
                    HeaderFrame::from_uncompressed(header, &logical, descriptor.clone(), 3)?
                })
            };
            let provisional = CommitHeader::new(
                original.flags,
                original.commit_id,
                original.data_section_size,
                0,
            )?;
            let size = u32::try_from(make_header(provisional)?.encoded_size()?)?;
            make_header(CommitHeader::new(
                original.flags,
                original.commit_id,
                original.data_section_size,
                size,
            )?)?
            .write_to(&mut output)?;
        }
        output.write_all(&new_header_offset.to_le_bytes())?;
        let end = output.stream_position()?;
        output.seek(SeekFrom::Start(previous_next.unwrap_or(4)))?;
        output.write_all(&new_header_offset.to_le_bytes())?;
        output.seek(SeekFrom::Start(end))?;
        previous_next = Some(next_position);
    }
    output.seek(SeekFrom::Start(0))?;
    super::list_archive_reader_with_selection_and_limits(
        &mut output,
        CommitSelection::default(),
        passwords,
        limits,
    )?;
    Ok(CopiedCommits {
        archive: output.cursor.into_inner(),
        skipped_files,
    })
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::*;
    use crate::CommitValidationLimits;

    fn limits() -> ArchiveListingLimits {
        ArchiveListingLimits {
            validation: CommitValidationLimits::default(),
            max_commits: 10,
            max_total_header_size: 4 * 1024 * 1024,
        }
    }

    fn archive_bytes() -> Vec<u8> {
        let mut contents = Cursor::new(b"selected".as_slice());
        let mut archive = Cursor::new(Vec::new());
        super::super::create_archive_from_readers(
            &mut archive,
            &mut [super::super::StreamInput {
                path: "file.txt",
                reader: &mut contents,
            }],
            super::super::EncodingOptions::default(),
            None,
        )
        .unwrap();
        archive.into_inner()
    }

    #[test]
    fn raw_header_validation_rejects_empty_archives_and_commit_limits() {
        let mut empty = Cursor::new(Vec::new());
        crate::ContainerHeader::new(0).write_to(&mut empty).unwrap();
        assert!(
            validate_raw_archive_headers(empty.get_ref(), &PasswordSet::default(), limits(),)
                .unwrap_err()
                .to_string()
                .contains("no commits")
        );

        let bytes = archive_bytes();
        let restricted_limits = ArchiveListingLimits {
            max_commits: 0,
            ..limits()
        };
        assert!(
            validate_raw_archive_headers(&bytes, &PasswordSet::default(), restricted_limits)
                .unwrap_err()
                .to_string()
                .contains("commit limit")
        );
        validate_raw_archive_headers(&bytes, &PasswordSet::default(), limits()).unwrap();
        let header_limited = ArchiveListingLimits {
            max_total_header_size: 1,
            ..limits()
        };
        assert!(
            validate_raw_archive_headers(&bytes, &PasswordSet::default(), header_limited)
                .unwrap_err()
                .to_string()
                .contains("header size limit")
        );
    }

    #[test]
    fn selected_copy_enforces_archive_size_and_commit_selection() {
        let bytes = archive_bytes();
        assert!(
            copy_selected_commits_from_bytes_with_limits(
                &bytes,
                CommitSelection::default(),
                &PasswordSet::default(),
                limits(),
                (bytes.len() - 1) as u64,
            )
            .err()
            .unwrap()
            .to_string()
            .contains("archive size limit")
        );
        let header_limited = ArchiveListingLimits {
            max_total_header_size: 1,
            ..limits()
        };
        assert!(
            copy_selected_commits_from_bytes_with_limits(
                &bytes,
                CommitSelection::default(),
                &PasswordSet::default(),
                header_limited,
                bytes.len() as u64,
            )
            .err()
            .unwrap()
            .to_string()
            .contains("header size limit")
        );

        let error = copy_selected_commits_from_bytes_with_limits(
            &bytes,
            CommitSelection {
                from: Some("not-a-commit"),
                ..CommitSelection::default()
            },
            &PasswordSet::default(),
            limits(),
            bytes.len() as u64,
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("commit"));

        let copied = copy_selected_commits_from_bytes_with_limits(
            &bytes,
            CommitSelection {
                from: Some("00000001"),
                to: Some("00000001"),
                ..CommitSelection::default()
            },
            &PasswordSet::default(),
            limits(),
            bytes.len() as u64 * 2,
        )
        .unwrap();
        assert_eq!(copied.skipped_files, 0);
        let contents = super::super::extract_archive_reader_to_memory_with_limits(
            &mut Cursor::new(copied.archive),
            CommitSelection::default(),
            &PasswordSet::default(),
            &super::super::FilterSet::default(),
            limits(),
            64,
        )
        .unwrap();
        assert_eq!(contents["file.txt"], b"selected");

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.zar");
        std::fs::write(directory.path().join("first.txt"), b"first").unwrap();
        super::super::create_archive(
            path.to_str().unwrap(),
            &[directory.path().join("first.txt")],
        )
        .unwrap();
        std::fs::write(directory.path().join("second.txt"), b"second").unwrap();
        super::super::add_archive(
            path.to_str().unwrap(),
            &[directory.path().join("second.txt")],
        )
        .unwrap();
        let history = std::fs::read(&path).unwrap();
        let first_only = copy_selected_commits_from_bytes_with_limits(
            &history,
            CommitSelection {
                from: Some("00000001"),
                to: Some("00000001"),
                ..CommitSelection::default()
            },
            &PasswordSet::default(),
            limits(),
            history.len() as u64 * 2,
        )
        .unwrap();
        assert_eq!(first_only.skipped_files, 0);
        let ids = super::super::list_commit_ids_from_reader_with_limits(
            &mut Cursor::new(first_only.archive),
            limits().validation,
            10,
        )
        .unwrap();
        assert_eq!(ids, [1_u32.to_le_bytes()]);

        let unmatched = ["does-not-match".to_owned()];
        let empty = copy_selected_commits_from_bytes_with_limits(
            &bytes,
            CommitSelection {
                names: &unmatched,
                ..CommitSelection::default()
            },
            &PasswordSet::default(),
            limits(),
            bytes.len() as u64 * 2,
        )
        .unwrap();
        assert_eq!(empty.skipped_files, 0);
        assert!(empty.archive.len() as u64 <= bytes.len() as u64 * 2);
    }
}
