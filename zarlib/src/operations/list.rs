use super::common::*;
use crate::{
    ArchivePath, BLOCK_FLAG_ENCRYPTED, BLOCK_FLAG_UNCOMPRESSED, BlockFrame, CommitValidationLimits,
    ContainerHeader, EntryMetadata, Toc, TocChange, ValidatedCommit,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArchiveEntryDetails {
    /// Estimated using the arithmetic mean of the file's block compression ratios.
    pub compressed_size: Option<u64>,
    /// Compressed-to-uncompressed ratio, before rounding the estimated byte count.
    pub compression_ratio: Option<f64>,
    pub owner: Option<u32>,
    pub owner_name: Option<String>,
    pub group: Option<u32>,
    pub group_name: Option<String>,
    pub permissions: Option<u32>,
    pub metadata_platform: Option<String>,
    pub modified_unix_millis: Option<i64>,
    pub created_unix_millis: Option<i64>,
    pub accessed_unix_millis: Option<i64>,
}

pub fn list_archive_with_details(
    path: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
) -> Result<(Toc, BTreeMap<ArchivePath, ArchiveEntryDetails>), Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    list_archive_with_details_and_passwords(path, to, &passwords)
}

pub fn list_archive_with_details_and_passwords(
    path: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
) -> Result<(Toc, BTreeMap<ArchivePath, ArchiveEntryDetails>), Box<dyn std::error::Error>> {
    list_archive_with_initial_details(
        path,
        to,
        passwords,
        Toc::default(),
        BTreeMap::new(),
        false,
        None,
    )
}

/// Lists the entries and metadata produced by the selected commits.
pub fn list_archive_with_details_and_selection(
    path: &str,
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
) -> Result<(Toc, BTreeMap<ArchivePath, ArchiveEntryDetails>), Box<dyn std::error::Error>> {
    list_archive_with_initial_details(
        path,
        selection.to,
        passwords,
        Toc::default(),
        BTreeMap::new(),
        false,
        Some(selection),
    )
}

/// Lists the current state after applying a separate archive's commits over a base archive.
pub fn list_archive_with_overlay_and_passwords(
    base: &str,
    overlay: &str,
    passwords: &PasswordSet,
) -> Result<(Toc, BTreeMap<ArchivePath, ArchiveEntryDetails>), Box<dyn std::error::Error>> {
    list_archive_with_overlay_through_and_passwords(base, overlay, None, passwords)
}

/// Lists the combined archive state through an optional base or overlay commit.
pub fn list_archive_with_overlay_through_and_passwords(
    base: &str,
    overlay: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
) -> Result<(Toc, BTreeMap<ArchivePath, ArchiveEntryDetails>), Box<dyn std::error::Error>> {
    if let Some(id) = to {
        let requested = parse_commit_id(id)?;
        if super::info::info_archive(base, false)?
            .iter()
            .any(|commit| commit.id == requested)
        {
            return list_archive_with_details_and_passwords(base, Some(id), passwords);
        }
    }
    let (toc, details) = list_archive_with_details_and_passwords(base, None, passwords)?;
    list_archive_with_initial_details(overlay, to, passwords, toc, details, true, None)
}

fn list_archive_with_initial_details(
    path: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    mut toc: Toc,
    mut details: BTreeMap<ArchivePath, ArchiveEntryDetails>,
    overlay: bool,
    selection: Option<super::CommitSelection<'_>>,
) -> Result<(Toc, BTreeMap<ArchivePath, ArchiveEntryDetails>), Box<dyn std::error::Error>> {
    let mut file = File::open(path)?;
    let container = ContainerHeader::read_from(&mut file)?;
    let limits = CommitValidationLimits::default();
    let mut header_offset = container.first_header_offset;
    let requested_id = to.map(parse_commit_id).transpose()?;
    let mut matching_commits = 0_u32;
    let mut stopped_at_to = false;
    let mut commit_ids = HashSet::new();
    let mut selector = selection
        .map(super::commit_selection::CommitSelector::new)
        .transpose()?;

    while header_offset != 0 {
        let (commit_header, data_start, next_header_offset) =
            read_commit_at_offset(&mut file, header_offset, limits)?;
        if !commit_ids.insert(commit_header.commit_id) {
            return Err(crate::TocError::DuplicateCommitId(commit_header.commit_id).into());
        }
        if requested_id == Some(commit_header.commit_id) {
            matching_commits += 1;
            if matching_commits > 1 {
                return Err("--to commit ID is ambiguous".into());
            }
        }
        if stopped_at_to {
            if let Some(selector) = &mut selector {
                selector.observe(commit_header.commit_id, None, &[])?;
            }
            header_offset = next_header_offset;
            continue;
        }
        file.seek(SeekFrom::Start(header_offset))?;
        let (validated, key) = read_header_with_passwords(&mut file, limits, passwords)?;
        let selected = match &mut selector {
            Some(selector) => selector.observe(
                commit_header.commit_id,
                validated.logical_header.as_ref(),
                &validated.extensions,
            )?,
            None => true,
        };
        let header = validated.logical_header;
        if header.is_none() && !validated.encryption.is_header_encrypted() {
            return Err("commit header is missing its logical header".into());
        }

        file.seek(SeekFrom::Start(data_start))?;
        let mut block_reader = BufReader::with_capacity(128 * 1024, &mut file);
        let mut block_sizes = HashMap::new();
        let mut remaining = validated.commit_header.data_section_size;
        let mut blocks_seen = 0_u64;
        while remaining > 0 {
            if blocks_seen >= limits.max_blocks {
                return Err(crate::FramingError::InvalidSize.into());
            }
            let before = block_reader.stream_position()?;
            let (metadata, prefix, prefix_len) = BlockFrame::read_metadata_and_prefix_from(
                &mut block_reader,
                limits.max_frame_payload_size,
            )?;
            let consumed = block_reader
                .stream_position()?
                .checked_sub(before)
                .ok_or("block offset underflow")?;
            if consumed == 0 || consumed > remaining || consumed != metadata.encoded_size {
                return Err(crate::FramingError::InvalidSize.into());
            }
            let uncompressed_size = if metadata.flags & BLOCK_FLAG_ENCRYPTED != 0 {
                if let Some(key) = &key {
                    let algorithm = encryption_algorithm(&validated.encryption)
                        .ok_or("missing encryption algorithm")?;
                    let cur_pos = block_reader.stream_position()?;
                    block_reader.seek(SeekFrom::Start(before))?;
                    let frame =
                        BlockFrame::read_from(&mut block_reader, limits.max_frame_payload_size)?;
                    let len = frame
                        .uncompressed_encrypted(
                            &validated.commit_header,
                            key,
                            algorithm,
                            limits.max_uncompressed_block_size,
                        )?
                        .len() as u64;
                    block_reader.seek(SeekFrom::Start(cur_pos))?;
                    Some(len)
                } else {
                    None
                }
            } else if metadata.flags & BLOCK_FLAG_UNCOMPRESSED != 0 {
                if metadata.payload_size as usize > limits.max_uncompressed_block_size {
                    return Err(crate::FramingError::InvalidSize.into());
                }
                Some(u64::from(metadata.payload_size))
            } else {
                let size = match zstd::zstd_safe::get_frame_content_size(&prefix[..prefix_len]) {
                    Ok(Some(size)) => size,
                    _ => {
                        let cur_pos = block_reader.stream_position()?;
                        block_reader.seek(SeekFrom::Start(before))?;
                        let frame = BlockFrame::read_from(
                            &mut block_reader,
                            limits.max_frame_payload_size,
                        )?;
                        let len = frame
                            .uncompressed_at_most(limits.max_uncompressed_block_size)?
                            .len() as u64;
                        block_reader.seek(SeekFrom::Start(cur_pos))?;
                        len
                    }
                };
                if size > limits.max_uncompressed_block_size as u64 {
                    return Err(crate::FramingError::InvalidSize.into());
                }
                Some(size)
            };
            if block_sizes
                .insert(
                    metadata.block_index,
                    (u64::from(metadata.payload_size), uncompressed_size),
                )
                .is_some()
            {
                return Err(crate::FramingError::InvalidSize.into());
            }
            remaining -= consumed;
            blocks_seen += 1;
        }
        drop(block_reader);

        let block_indices = block_sizes.keys().copied().collect::<HashSet<_>>();
        if let Some(header) = header {
            Toc::check_available_blocks(&header.changes, &block_indices)?;
            if overlay {
                toc.apply_overlay_commit(validated.commit_header.commit_id, &header.changes)?;
            } else {
                toc.apply_selected_archive_commit(
                    validated.commit_header.commit_id,
                    &header.changes,
                    selected,
                )?;
            }
            if selected {
                apply_entry_details(
                    &mut details,
                    &header.changes,
                    &header.entry_metadata,
                    &block_sizes,
                )?;
            }
        }
        if requested_id == Some(validated.commit_header.commit_id) {
            stopped_at_to = true;
        }
        header_offset = next_header_offset;
    }

    if requested_id.is_some() && matching_commits == 0 {
        return Err("--to commit ID was not found".into());
    }
    if let Some(selector) = selector {
        selector.finish()?;
    }

    Ok((toc, details))
}

fn apply_entry_details(
    details: &mut BTreeMap<ArchivePath, ArchiveEntryDetails>,
    changes: &[TocChange],
    metadata: &[EntryMetadata],
    block_sizes: &HashMap<u32, (u64, Option<u64>)>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Later records win, matching the previous reverse linear search.
    let metadata: HashMap<&ArchivePath, &EntryMetadata> =
        metadata.iter().map(|entry| (&entry.path, entry)).collect();
    for change in changes {
        match change {
            TocChange::PutFile { path, entry } => {
                let mut ratios = Vec::with_capacity(entry.block_indices.len());
                for index in &entry.block_indices {
                    if entry.source_commit.is_some() {
                        break;
                    }
                    let (compressed, uncompressed) =
                        block_sizes.get(index).ok_or("missing block frame size")?;
                    match uncompressed {
                        Some(0) => return Err("file references an empty block".into()),
                        Some(size) => ratios.push(*compressed as f64 / *size as f64),
                        None => break,
                    }
                }
                let ratio = if entry.size == 0 {
                    None
                } else if ratios.len() == entry.block_indices.len() && !ratios.is_empty() {
                    Some(ratios.iter().sum::<f64>() / ratios.len() as f64)
                } else {
                    None
                };
                let compressed_size = if entry.size == 0 {
                    Some(0)
                } else if let Some(ratio) = ratio {
                    let estimate = (ratio * entry.size as f64).round();
                    if !estimate.is_finite() || estimate >= u64::MAX as f64 {
                        return Err("file compressed size overflow".into());
                    }
                    Some(estimate as u64)
                } else {
                    None
                };
                details.insert(
                    path.clone(),
                    entry_details(path, &metadata, compressed_size, ratio),
                );
            }
            TocChange::PutDirectory { path }
            | TocChange::PutSymlink { path, .. }
            | TocChange::PutWindowsReparsePoint { path, .. }
            | TocChange::PutNamedPipe { path }
            | TocChange::PutUnixSocket { path }
            | TocChange::PutDevice { path, .. } => {
                details.insert(path.clone(), entry_details(path, &metadata, None, None));
            }
            TocChange::PutHardLink { path, .. } => {
                details.insert(path.clone(), entry_details(path, &metadata, None, None));
            }
            TocChange::RemoveFile { path } => {
                details.remove(path);
            }
            TocChange::RemoveDirectory { path } => {
                details.retain(|entry_path, _| {
                    entry_path != path
                        && !entry_path
                            .as_str()
                            .strip_prefix(path.as_str())
                            .is_some_and(|suffix| suffix.starts_with('/'))
                });
            }
        }
    }
    Ok(())
}

fn entry_details(
    path: &ArchivePath,
    metadata: &HashMap<&ArchivePath, &EntryMetadata>,
    compressed_size: Option<u64>,
    compression_ratio: Option<f64>,
) -> ArchiveEntryDetails {
    let entry_metadata = metadata.get(path).copied();
    ArchiveEntryDetails {
        compressed_size,
        compression_ratio,
        owner: entry_metadata.and_then(|entry| entry.owner),
        owner_name: entry_metadata.and_then(|entry| entry.owner_name.clone()),
        group: entry_metadata.and_then(|entry| entry.group),
        group_name: entry_metadata.and_then(|entry| entry.group_name.clone()),
        permissions: entry_metadata.and_then(|entry| entry.permissions),
        metadata_platform: entry_metadata.map(|entry| entry.platform.clone()),
        modified_unix_millis: entry_metadata.and_then(|entry| entry.modified_unix_millis),
        created_unix_millis: entry_metadata.and_then(|entry| entry.created_unix_millis),
        accessed_unix_millis: entry_metadata.and_then(|entry| entry.accessed_unix_millis),
    }
}

pub fn load_toc(file: &mut File) -> Result<Toc, Box<dyn std::error::Error>> {
    let container = ContainerHeader::read_from(file)?;
    let limits = CommitValidationLimits::default();
    let mut toc = Toc::default();
    let mut header_offset = container.first_header_offset;
    while header_offset != 0 {
        let (commit_header, _data_start, next_header_offset) =
            read_commit_at_offset(file, header_offset, limits)?;
        let validated = ValidatedCommit::read_body(file, commit_header, limits)?;
        if let Some(header) = validated.logical_header {
            Toc::check_available_blocks(&header.changes, &validated.block_indices)?;
            toc.apply_archive_commit_replay(validated.commit_header.commit_id, &header.changes)?;
        } else {
            return Err("cannot build archive TOC from a header-encrypted commit".into());
        }
        header_offset = next_header_offset;
    }
    Ok(toc)
}

pub fn list_archive(
    path: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    list_archive_with_passwords(path, to, &passwords)
}

pub fn list_archive_with_passwords(
    path: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
) -> Result<Toc, Box<dyn std::error::Error>> {
    load_toc_through_with_passwords(path, to, passwords)
}

pub fn load_toc_through(
    archive: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    load_toc_through_with_passwords(archive, to, &passwords)
}

/// Builds the visible archive state. Commits with encrypted headers are skipped
/// when their passwords are unavailable; later removals of entries from those
/// commits are treated as removals of unknown paths.
pub fn load_toc_through_with_passwords(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
) -> Result<Toc, Box<dyn std::error::Error>> {
    load_toc_through_with_passwords_and_progress(archive, to, passwords, None)
}

pub fn load_toc_through_with_progress(
    archive: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
    progress: Option<&ProgressReporter<'_>>,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    load_toc_through_with_passwords_and_progress(archive, to, &passwords, progress)
}

pub fn load_toc_through_with_passwords_and_progress(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
) -> Result<Toc, Box<dyn std::error::Error>> {
    load_toc_with_initial_state(archive, to, passwords, progress, Toc::default(), false)
}

pub(crate) fn load_overlay_toc(
    base: &str,
    overlay: &str,
    passwords: &PasswordSet,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let toc = load_toc_with_initial_state(base, None, passwords, None, Toc::default(), true)?;
    load_toc_with_initial_state(overlay, None, passwords, None, toc, true)
}

fn load_toc_with_initial_state(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
    mut toc: Toc,
    require_headers: bool,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let mut file = File::open(archive)?;
    let container = ContainerHeader::read_from(&mut file)?;
    let requested_id = to.map(parse_commit_id).transpose()?;
    let mut matches = 0_u32;
    let mut stopped_at_to = false;
    let limits = CommitValidationLimits::default();

    let mut header_offset = container.first_header_offset;
    while header_offset != 0 {
        if let Some(progress) = progress {
            progress.check_cancelled()?;
        }
        let (commit_header, _data_start, next_header_offset) =
            read_commit_at_offset(&mut file, header_offset, limits)?;
        if requested_id == Some(commit_header.commit_id) {
            matches += 1;
            if matches > 1 {
                return Err("--to commit ID is ambiguous".into());
            }
        }
        if stopped_at_to {
            header_offset = next_header_offset;
            continue;
        }
        let body_start = file.stream_position()?;
        file.seek(SeekFrom::Start(header_offset))?;
        let (validated, _) = read_header_with_passwords(&mut file, limits, passwords)?;
        if let Some(progress) = progress {
            let header_end = file.stream_position()?;
            progress.inc(header_end.saturating_sub(body_start));
            progress.set_message(format!(
                "Reading header for commit {:08x}",
                u32::from_le_bytes(validated.commit_header.commit_id)
            ));
        }
        if let Some(header) = validated.logical_header.as_ref() {
            toc.apply_archive_commit_replay(validated.commit_header.commit_id, &header.changes)?;
        } else if require_headers && validated.encryption.is_header_encrypted() {
            return Err(format!(
                "password required for commit {:08x}",
                u32::from_le_bytes(validated.commit_header.commit_id)
            )
            .into());
        } else if !validated.encryption.is_header_encrypted() {
            return Err("commit header is missing its logical header".into());
        }
        if requested_id == Some(validated.commit_header.commit_id) {
            stopped_at_to = true;
        }
        header_offset = next_header_offset;
    }

    if requested_id.is_some() && matches == 0 {
        return Err("--to commit ID was not found".into());
    }
    Ok(toc)
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::*;
    use crate::{EntryMetadata, FileEntry};

    fn path(value: &str) -> ArchivePath {
        ArchivePath::new(value).unwrap()
    }

    #[test]
    fn entry_details_estimate_sizes_apply_metadata_and_remove_paths() {
        let file_path = path("dir/file");
        let empty_path = path("empty");
        let linked_path = path("link");
        let removed_path = path("dir/removed");
        let changes = vec![
            TocChange::PutFile {
                path: file_path.clone(),
                entry: FileEntry::new(100, vec![0, 1]).unwrap(),
            },
            TocChange::PutFile {
                path: empty_path.clone(),
                entry: FileEntry::new(0, vec![]).unwrap(),
            },
            TocChange::PutFile {
                path: path("referenced"),
                entry: FileEntry {
                    size: 12,
                    block_indices: vec![99],
                    offset_in_block: None,
                    checksum: None,
                    source_commit: Some([1, 2, 3, 4]),
                },
            },
            TocChange::PutDirectory { path: path("dir") },
            TocChange::PutSymlink {
                path: linked_path.clone(),
                target: "dir/file".into(),
            },
            TocChange::PutNamedPipe { path: path("pipe") },
            TocChange::PutDevice {
                path: path("device"),
                kind: crate::DeviceKind::Character,
                major: 1,
                minor: 2,
            },
            TocChange::RemoveFile {
                path: removed_path.clone(),
            },
        ];
        let metadata = vec![EntryMetadata {
            path: file_path.clone(),
            platform: "unix".into(),
            owner: Some(10),
            owner_name: Some("owner".into()),
            group: Some(20),
            group_name: Some("group".into()),
            permissions: Some(0o644),
            modified_unix_millis: Some(30),
            created_unix_millis: Some(40),
            accessed_unix_millis: Some(50),
        }];
        let block_sizes = HashMap::from([(0, (25, Some(50))), (1, (40, Some(50)))]);
        let mut details = BTreeMap::new();
        details.insert(removed_path, ArchiveEntryDetails::default());

        apply_entry_details(&mut details, &changes, &metadata, &block_sizes).unwrap();

        let file = &details[&file_path];
        assert_eq!(file.compressed_size, Some(65));
        assert_eq!(file.compression_ratio, Some(0.65));
        assert_eq!(file.owner, Some(10));
        assert_eq!(file.owner_name.as_deref(), Some("owner"));
        assert_eq!(file.group, Some(20));
        assert_eq!(file.group_name.as_deref(), Some("group"));
        assert_eq!(file.permissions, Some(0o644));
        assert_eq!(file.metadata_platform.as_deref(), Some("unix"));
        assert_eq!(file.modified_unix_millis, Some(30));
        assert_eq!(file.created_unix_millis, Some(40));
        assert_eq!(file.accessed_unix_millis, Some(50));
        assert_eq!(details[&empty_path].compressed_size, Some(0));
        assert_eq!(details[&linked_path].compression_ratio, None);
        assert!(!details.contains_key(&path("dir/removed")));
        assert!(details.contains_key(&path("referenced")));
    }

    #[test]
    fn entry_details_reject_missing_empty_and_overflowing_block_sizes() {
        let p = path("file");
        let mut details = BTreeMap::new();
        let metadata = [];
        for (entry, block_sizes, expected) in [
            (
                FileEntry::new(1, vec![1]).unwrap(),
                HashMap::new(),
                "missing block frame size",
            ),
            (
                FileEntry::new(1, vec![1]).unwrap(),
                HashMap::from([(1, (1, Some(0)))]),
                "file references an empty block",
            ),
            (
                FileEntry::new(u64::MAX, vec![1]).unwrap(),
                HashMap::from([(1, (20, Some(1)))]),
                "file compressed size overflow",
            ),
        ] {
            let changes = [TocChange::PutFile {
                path: p.clone(),
                entry,
            }];
            let error =
                apply_entry_details(&mut details, &changes, &metadata, &block_sizes).unwrap_err();
            assert_eq!(error.to_string(), expected);
        }
    }
}
