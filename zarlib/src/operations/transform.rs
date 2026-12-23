use super::common::{
    PasswordSet, TEMP_FILE_ID, TemporaryFiles, parse_commit_id, read_commit_at_offset,
    read_commit_at_offset_from_reader, read_first_header_offset,
    read_first_header_offset_from_reader, read_header_with_passwords,
    read_header_with_passwords_from_reader, unique_temp_file_id,
};
use crate::{
    BlockFrame, CommitHeader, CommitValidationLimits, ContentAead, EncryptionDescriptor,
    EncryptionScope, HEADER_OFFSET_SIZE, HeaderFrame, ValidatedCommit,
};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const TRANSFORM_COMPRESSION_LEVEL: i32 = 3;

/// Commit range, output destination, password lookup, and missing-password policy.
pub struct CommitRangeOptions<'a> {
    /// Inclusive first commit ID.
    pub from_id: &'a str,
    /// Inclusive last commit ID.
    pub to_id: &'a str,
    /// Destination archive, or `None` to replace the input archive.
    pub output: Option<&'a str>,
    /// Passwords for existing encrypted commits.
    pub passwords: &'a PasswordSet,
    /// Whether a missing password for an encrypted commit aborts the operation.
    pub strict: bool,
}

type ContentKey = Zeroizing<[u8; crate::DEK_SIZE]>;
type RewrittenCommit = (u64, Option<ContentKey>);

struct CommitInfo {
    header_offset: u64,
    data_start: u64,
    commit_header: CommitHeader,
}

/// Encrypts a bounded, unencrypted single-commit archive while preserving its metadata.
///
/// Both the encoded archive and its expanded data must fit `max_archive_bytes`.
pub fn encrypt_single_commit_from_bytes_with_limits(
    bytes: &[u8],
    password: &[u8],
    algorithm: ContentAead,
    scope: EncryptionScope,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if bytes.len() as u64 > max_archive_bytes || password.is_empty() || limits.max_commits == 0 {
        return Err("invalid archive size, password, or commit limit".into());
    }
    let mut input = io::Cursor::new(bytes);
    super::list_archive_reader_with_selection_and_limits(
        &mut input,
        super::CommitSelection::default(),
        &PasswordSet::default(),
        limits,
    )?;
    input.set_position(0);
    let header_offset = read_first_header_offset_from_reader(&mut input)?;
    let (commit_header, data_start, next) =
        read_commit_at_offset_from_reader(&mut input, header_offset, limits.validation)?;
    if next != 0 || data_start < crate::CONTAINER_HEADER_SIZE + HEADER_OFFSET_SIZE {
        return Err("archive must contain exactly one commit".into());
    }
    let commit = CommitInfo {
        header_offset,
        data_start,
        commit_header,
    };
    let frame = read_header_descriptor(&mut input, &commit, limits.validation)?;
    let (descriptor, _) = EncryptionDescriptor::decode(&frame.encryption_descriptor)?;
    if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
        return Err("input archive must be unencrypted".into());
    }
    input.seek(SeekFrom::Start(data_start))?;
    let mut remaining_expanded = max_archive_bytes;
    ValidatedCommit::read_body_with_expanded_budget(
        &mut input,
        commit.commit_header.clone(),
        limits.validation,
        None,
        &mut remaining_expanded,
    )?;
    let transform = Transform::Encrypt {
        password: Zeroizing::new(password.to_vec()),
        algorithm,
        scope,
    };
    let mut output = super::join::BoundedArchiveOutput {
        cursor: io::Cursor::new(Vec::new()),
        max_bytes: max_archive_bytes,
    };
    crate::ContainerHeader::new(0).write_to(&mut output)?;
    output.write_all(&0u64.to_le_bytes())?;
    let output_data_start = output.stream_position()?;
    let (data_size, key) = transform_commit(
        &mut input,
        &mut output,
        &commit,
        commit.commit_header.commit_id,
        &transform,
        &PasswordSet::default(),
        limits.validation,
        None,
    )?;
    let output_header = output_data_start
        .checked_add(data_size)
        .ok_or("header offset overflow")?;
    output.write_all(&output_header.to_le_bytes())?;
    output.seek(SeekFrom::Start(4))?;
    output.write_all(&output_header.to_le_bytes())?;
    validate_written_commit(
        &mut output,
        output_header,
        data_size,
        limits.validation,
        key.as_deref(),
    )?;
    let bytes = output.cursor.into_inner();
    super::list_archive_reader_with_selection_and_limits(
        &mut io::Cursor::new(&bytes),
        super::CommitSelection::default(),
        &PasswordSet::new(Some(password.to_vec())),
        limits,
    )?;
    Ok(bytes)
}

enum Transform {
    Encrypt {
        password: Zeroizing<Vec<u8>>,
        algorithm: ContentAead,
        scope: EncryptionScope,
    },
    Reencrypt {
        password: Zeroizing<Vec<u8>>,
        algorithm: ContentAead,
        scope: EncryptionScope,
    },
    Decrypt,
}

/// Encryption operation to apply to an inclusive range of commits.
pub enum CommitEncryptionChange<'a> {
    /// Encrypt every commit in the range, re-encrypting already encrypted commits.
    Encrypt {
        password: &'a [u8],
        algorithm: ContentAead,
        scope: EncryptionScope,
    },
    /// Re-encrypt only commits that are already encrypted.
    Reencrypt {
        password: &'a [u8],
        algorithm: ContentAead,
        scope: EncryptionScope,
    },
    /// Decrypt encrypted commits in the range.
    Decrypt,
}

/// Rewrites an archive's encryption within bounded encoded and expanded sizes.
///
/// Every encrypted commit must be unlockable. Cross-commit references may not
/// cross the boundary between transformed and unchanged commits.
#[allow(
    clippy::too_many_arguments,
    reason = "matches the bounded mutation APIs"
)]
pub fn change_commit_encryption_from_bytes_with_limits(
    bytes: &[u8],
    from_id: &str,
    to_id: &str,
    passwords: &PasswordSet,
    change: CommitEncryptionChange<'_>,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    change_commit_encryption_from_bytes_with_limits_and_progress(
        bytes,
        from_id,
        to_id,
        passwords,
        change,
        limits,
        max_archive_bytes,
        password_work,
        None,
    )
}

/// Changes encryption in a bounded archive with read progress and cancellation.
#[allow(clippy::too_many_arguments)]
pub fn change_commit_encryption_from_bytes_with_limits_and_progress(
    bytes: &[u8],
    from_id: &str,
    to_id: &str,
    passwords: &PasswordSet,
    change: CommitEncryptionChange<'_>,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
    progress: Option<&dyn super::Progress>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if bytes.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    let from_id = parse_commit_id(from_id)?;
    let to_id = parse_commit_id(to_id)?;
    let transform = match change {
        CommitEncryptionChange::Encrypt {
            password,
            algorithm,
            scope,
        } if !password.is_empty() => Transform::Encrypt {
            password: Zeroizing::new(password.to_vec()),
            algorithm,
            scope,
        },
        CommitEncryptionChange::Reencrypt {
            password,
            algorithm,
            scope,
        } if !password.is_empty() => Transform::Reencrypt {
            password: Zeroizing::new(password.to_vec()),
            algorithm,
            scope,
        },
        CommitEncryptionChange::Decrypt => Transform::Decrypt,
        _ => return Err("the new encryption password must not be empty".into()),
    };
    let mut cursor = io::Cursor::new(bytes);
    let mut input = super::ProgressReader::new(&mut cursor, progress);
    input.check_cancelled()?;
    super::validate_archive_password_work(
        &mut input,
        limits.validation,
        limits.max_commits,
        password_work,
    )?;
    input.seek(SeekFrom::Start(0))?;
    super::list_archive_reader_with_selection_and_limits(
        &mut input,
        super::CommitSelection::default(),
        passwords,
        limits,
    )?;
    input.seek(SeekFrom::Start(0))?;
    let mut offset = read_first_header_offset_from_reader(&mut input)?;
    let mut seen_offsets = HashSet::new();
    let mut indices = HashMap::new();
    let mut commits = Vec::new();
    let mut headers = Vec::new();
    let mut encrypted = Vec::new();
    let mut remaining = max_archive_bytes;
    let mut blocks = 0u64;
    while offset != 0 {
        if commits.len() >= limits.max_commits || !seen_offsets.insert(offset) {
            return Err("archive commit limit exceeded or commit chain contains a cycle".into());
        }
        let (header, data_start, next) =
            read_commit_at_offset_from_reader(&mut input, offset, limits.validation)?;
        if data_start < crate::CONTAINER_HEADER_SIZE + HEADER_OFFSET_SIZE
            || indices.insert(header.commit_id, commits.len()).is_some()
        {
            return Err("invalid commit layout or duplicate ID".into());
        }
        input.seek(SeekFrom::Start(offset))?;
        let (validated, key) =
            read_header_with_passwords_from_reader(&mut input, limits.validation, passwords)?;
        let is_encrypted =
            validated.encryption.is_header_encrypted() || validated.encryption.is_data_encrypted();
        if is_encrypted && key.is_none() {
            return Err("password required for encrypted commit".into());
        }
        let logical = validated.logical_header.ok_or("missing logical header")?;
        input.seek(SeekFrom::Start(data_start))?;
        let body = ValidatedCommit::read_body_with_expanded_budget(
            &mut input,
            header.clone(),
            limits.validation,
            key.as_deref(),
            &mut remaining,
        )?;
        blocks = blocks
            .checked_add(body.block_count)
            .ok_or("block count overflow")?;
        if blocks > limits.validation.max_blocks {
            return Err("archive block limit exceeded".into());
        }
        commits.push(CommitInfo {
            header_offset: offset,
            data_start,
            commit_header: header,
        });
        headers.push(logical);
        encrypted.push(is_encrypted);
        offset = next;
    }
    let first = *indices.get(&from_id).ok_or("first commit not found")?;
    let last = *indices.get(&to_id).ok_or("last commit not found")?;
    if first > last {
        return Err("first commit appears after last commit".into());
    }
    let selected: Vec<bool> = encrypted
        .iter()
        .enumerate()
        .map(|(index, is_encrypted)| {
            index >= first
                && index <= last
                && (matches!(transform, Transform::Encrypt { .. }) || *is_encrypted)
        })
        .collect();
    if !matches!(transform, Transform::Decrypt) {
        let count = u64::try_from(selected.iter().filter(|selected| **selected).count())?;
        if password_work.max_memory_kib < 65_536
            || password_work.max_iterations < 3
            || password_work.max_parallelism < 1
            || count
                .checked_mul(65_536 * 3)
                .ok_or("password work overflow")?
                > password_work.max_total_kib_iterations
        {
            return Err("new password work limit exceeded".into());
        }
    }
    for (index, header) in headers.iter().enumerate() {
        for change in &header.changes {
            if let crate::TocChange::PutFile { entry, .. } = change
                && let Some(source) = entry.source_commit
            {
                let source_index = *indices.get(&source).ok_or("missing source commit")?;
                if selected[index] != selected[source_index] {
                    return Err("cannot transform only one side of a cross-commit reference".into());
                }
            }
        }
    }
    let mut output = super::join::BoundedArchiveOutput {
        cursor: io::Cursor::new(Vec::new()),
        max_bytes: max_archive_bytes,
    };
    crate::ContainerHeader::new(0).write_to(&mut output)?;
    let mut previous = None;
    let mut output_passwords = passwords.clone();
    for (index, commit) in commits.iter().enumerate() {
        let link = output.stream_position()?;
        output.write_all(&0u64.to_le_bytes())?;
        let data_start = output.stream_position()?;
        let (data_size, key) = if selected[index] {
            let result = transform_commit(
                &mut input,
                &mut output,
                commit,
                commit.commit_header.commit_id,
                &transform,
                passwords,
                limits.validation,
                None,
            )?;
            if let Transform::Encrypt { password, .. } | Transform::Reencrypt { password, .. } =
                &transform
            {
                output_passwords
                    .insert_for_commit(commit.commit_header.commit_id, password.to_vec());
            }
            result
        } else {
            copy_file_region(
                &mut input,
                &mut output,
                commit.data_start,
                commit.commit_header.data_section_size,
            )?;
            copy_file_region(
                &mut input,
                &mut output,
                commit.header_offset,
                u64::from(commit.commit_header.header_frame_size),
            )?;
            (commit.commit_header.data_section_size, None)
        };
        let header_offset = data_start
            .checked_add(data_size)
            .ok_or("header offset overflow")?;
        let end = output.stream_position()?;
        output.seek(SeekFrom::Start(previous.unwrap_or(4)))?;
        output.write_all(&header_offset.to_le_bytes())?;
        output.seek(SeekFrom::Start(end))?;
        previous = Some(link);
        output.write_all(&header_offset.to_le_bytes())?;
        if selected[index] {
            let mut validation_reader = super::ProgressReader::new(&mut output, progress);
            validate_written_commit(
                &mut validation_reader,
                header_offset,
                data_size,
                limits.validation,
                key.as_deref(),
            )?;
            validation_reader.check_cancelled()?;
            output.seek(SeekFrom::End(0))?;
        }
    }
    let position = output.stream_position()?;
    output.seek(SeekFrom::Start(
        previous.ok_or("archive contains no commits")?,
    ))?;
    output.write_all(&0u64.to_le_bytes())?;
    output.seek(SeekFrom::Start(position))?;
    let result = output.cursor.into_inner();
    let mut result_cursor = io::Cursor::new(&result);
    let mut result_reader = super::ProgressReader::new(&mut result_cursor, progress);
    super::list_archive_reader_with_selection_and_limits(
        &mut result_reader,
        super::CommitSelection::default(),
        &output_passwords,
        limits,
    )?;
    result_reader.check_cancelled()?;
    Ok(result)
}

/// Appends an encrypted single-commit overlay to a bounded archive snapshot.
///
/// Every encrypted historical commit must be unlockable. The overlay must be
/// unencrypted and must not reference another commit. Expanded data across
/// both inputs and the encoded output are each bounded by `max_archive_bytes`.
#[allow(
    clippy::too_many_arguments,
    reason = "matches the bounded mutation APIs"
)]
pub fn append_encrypted_archive_from_bytes_with_limits(
    base: &[u8],
    overlay: &[u8],
    passwords: &PasswordSet,
    new_password: &[u8],
    algorithm: ContentAead,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    append_encrypted_archive_from_bytes_with_limits_and_progress(
        base,
        overlay,
        passwords,
        new_password,
        algorithm,
        limits,
        max_archive_bytes,
        password_work,
        None,
    )
}

/// Appends an encrypted bounded overlay with read progress and cancellation.
#[allow(clippy::too_many_arguments)]
pub fn append_encrypted_archive_from_bytes_with_limits_and_progress(
    base: &[u8],
    overlay: &[u8],
    passwords: &PasswordSet,
    new_password: &[u8],
    algorithm: ContentAead,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
    progress: Option<&dyn super::Progress>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if base.len() as u64 > max_archive_bytes
        || overlay.len() as u64 > max_archive_bytes
        || new_password.is_empty()
    {
        return Err("invalid archive size or new password".into());
    }
    let mut cursor = io::Cursor::new(base);
    let mut input = super::ProgressReader::new(&mut cursor, progress);
    input.check_cancelled()?;
    super::validate_archive_password_work(
        &mut input,
        limits.validation,
        limits.max_commits,
        password_work,
    )?;
    input.seek(SeekFrom::Start(0))?;
    super::list_archive_reader_with_selection_and_limits(
        &mut input,
        super::CommitSelection::default(),
        passwords,
        limits,
    )?;
    input.seek(SeekFrom::Start(0))?;
    let mut offset = read_first_header_offset_from_reader(&mut input)?;
    let mut offsets = HashSet::new();
    let mut ids = HashSet::new();
    let mut last_link = None;
    let mut highest = 0u32;
    let mut remaining = max_archive_bytes;
    let mut blocks = 0u64;
    while offset != 0 {
        if offsets.len() >= limits.max_commits || !offsets.insert(offset) {
            return Err("archive commit limit exceeded or commit chain contains a cycle".into());
        }
        let (header, data_start, next) =
            read_commit_at_offset_from_reader(&mut input, offset, limits.validation)?;
        if !ids.insert(header.commit_id) {
            return Err("duplicate commit ID".into());
        }
        input.seek(SeekFrom::Start(offset))?;
        let (validated, key) =
            read_header_with_passwords_from_reader(&mut input, limits.validation, passwords)?;
        if (validated.encryption.is_header_encrypted() || validated.encryption.is_data_encrypted())
            && key.is_none()
        {
            return Err("password required for encrypted commit".into());
        }
        if validated.logical_header.is_none() {
            return Err("missing logical header".into());
        }
        input.seek(SeekFrom::Start(data_start))?;
        let body = ValidatedCommit::read_body_with_expanded_budget(
            &mut input,
            header.clone(),
            limits.validation,
            key.as_deref(),
            &mut remaining,
        )?;
        blocks = blocks
            .checked_add(body.block_count)
            .ok_or("block count overflow")?;
        if blocks > limits.validation.max_blocks {
            return Err("archive block limit exceeded".into());
        }
        highest = highest.max(u32::from_le_bytes(header.commit_id));
        last_link = Some(
            data_start
                .checked_sub(HEADER_OFFSET_SIZE)
                .ok_or("invalid commit link")?,
        );
        offset = next;
    }
    if ids.is_empty() || ids.len() >= limits.max_commits {
        return Err("invalid archive commit count".into());
    }
    let commit_id = highest
        .checked_add(1)
        .ok_or("commit ID counter exhausted")?
        .to_le_bytes();
    let mut overlay_cursor = io::Cursor::new(overlay);
    let mut overlay_reader = super::ProgressReader::new(&mut overlay_cursor, progress);
    super::list_archive_reader_with_selection_and_limits(
        &mut overlay_reader,
        super::CommitSelection::default(),
        &PasswordSet::default(),
        limits,
    )?;
    overlay_reader.seek(SeekFrom::Start(0))?;
    let header_offset = read_first_header_offset_from_reader(&mut overlay_reader)?;
    let (header, data_start, next) =
        read_commit_at_offset_from_reader(&mut overlay_reader, header_offset, limits.validation)?;
    if next != 0 || data_start < crate::CONTAINER_HEADER_SIZE + HEADER_OFFSET_SIZE {
        return Err("overlay must contain exactly one commit".into());
    }
    let commit = CommitInfo {
        header_offset,
        data_start,
        commit_header: header,
    };
    let frame = read_header_descriptor(&mut overlay_reader, &commit, limits.validation)?;
    let (descriptor, _) = EncryptionDescriptor::decode(&frame.encryption_descriptor)?;
    if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
        return Err("overlay must be unencrypted".into());
    }
    let logical = crate::LogicalHeader::decode(
        &frame.uncompressed(limits.validation.max_logical_header_size)?,
    )?;
    if logical.changes.iter().any(|change| matches!(change, crate::TocChange::PutFile { entry, .. } if entry.source_commit.is_some())) {
        return Err("overlay contains cross-commit references".into());
    }
    overlay_reader.seek(SeekFrom::Start(data_start))?;
    let body = ValidatedCommit::read_body_with_expanded_budget(
        &mut overlay_reader,
        commit.commit_header.clone(),
        limits.validation,
        None,
        &mut remaining,
    )?;
    if blocks
        .checked_add(body.block_count)
        .ok_or("block count overflow")?
        > limits.validation.max_blocks
    {
        return Err("archive block limit exceeded".into());
    }
    let mut output = super::join::BoundedArchiveOutput {
        cursor: io::Cursor::new(base.to_vec()),
        max_bytes: max_archive_bytes,
    };
    output.seek(SeekFrom::End(0))?;
    output.write_all(&0u64.to_le_bytes())?;
    let output_data_start = output.stream_position()?;
    let transform = Transform::Encrypt {
        password: Zeroizing::new(new_password.to_vec()),
        algorithm,
        scope: EncryptionScope::HeaderAndData,
    };
    let (data_size, key) = transform_commit(
        &mut overlay_reader,
        &mut output,
        &commit,
        commit_id,
        &transform,
        &PasswordSet::default(),
        limits.validation,
        None,
    )?;
    let output_header = output_data_start
        .checked_add(data_size)
        .ok_or("header offset overflow")?;
    output.write_all(&output_header.to_le_bytes())?;
    output.seek(SeekFrom::Start(last_link.ok_or("archive has no commits")?))?;
    output.write_all(&output_header.to_le_bytes())?;
    let mut validation_reader = super::ProgressReader::new(&mut output, progress);
    validate_written_commit(
        &mut validation_reader,
        output_header,
        data_size,
        limits.validation,
        key.as_deref(),
    )?;
    validation_reader.check_cancelled()?;
    let bytes = output.cursor.into_inner();
    let mut output_passwords = passwords.clone();
    output_passwords.insert_for_commit(commit_id, new_password.to_vec());
    let mut result_cursor = io::Cursor::new(&bytes);
    let mut result_reader = super::ProgressReader::new(&mut result_cursor, progress);
    super::list_archive_reader_with_selection_and_limits(
        &mut result_reader,
        super::CommitSelection::default(),
        &output_passwords,
        limits,
    )?;
    result_reader.check_cancelled()?;
    Ok(bytes)
}

/// Appends a single unencrypted overlay commit to an unencrypted archive snapshot.
///
/// The overlay receives a fresh commit ID. Input and output limits apply to
/// the complete encoded archives, and the resulting history must replay.
pub fn append_archive_from_bytes_with_limits(
    base: &[u8],
    overlay: &[u8],
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    append_archive_from_bytes_with_limits_and_progress(
        base,
        overlay,
        limits,
        max_archive_bytes,
        None,
    )
}

/// Appends a bounded overlay with read progress and cancellation.
pub fn append_archive_from_bytes_with_limits_and_progress(
    base: &[u8],
    overlay: &[u8],
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    progress: Option<&dyn super::Progress>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if base.len() as u64 > max_archive_bytes || overlay.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    let passwords = PasswordSet::default();
    let mut base_cursor = io::Cursor::new(base);
    let mut overlay_cursor = io::Cursor::new(overlay);
    let mut base_reader = super::ProgressReader::new(&mut base_cursor, progress);
    let mut overlay_reader = super::ProgressReader::new(&mut overlay_cursor, progress);
    base_reader.check_cancelled()?;
    for reader in [&mut base_reader, &mut overlay_reader] {
        super::list_archive_reader_with_selection_and_limits(
            reader,
            super::CommitSelection::default(),
            &passwords,
            limits,
        )?;
        reader.seek(SeekFrom::Start(0))?;
    }
    let commits = collect_commits_from_reader(
        &mut base_reader,
        base.len() as u64,
        limits.validation,
        limits.max_commits,
    )?;
    let overlays = collect_commits_from_reader(
        &mut overlay_reader,
        overlay.len() as u64,
        limits.validation,
        1,
    )?;
    if commits.is_empty() || commits.len() >= limits.max_commits || overlays.len() != 1 {
        return Err("invalid archive commit count".into());
    }
    let mut ids = HashSet::new();
    for commit in &commits {
        if !ids.insert(commit.commit_header.commit_id) {
            return Err("base archive contains duplicate commit IDs".into());
        }
        base_reader.seek(SeekFrom::Start(commit.header_offset))?;
        let frame =
            HeaderFrame::read_from(&mut base_reader, limits.validation.max_frame_payload_size)?;
        let (descriptor, _) = EncryptionDescriptor::decode(&frame.encryption_descriptor)?;
        if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
            return Err("encrypted archives are unsupported".into());
        }
    }
    let overlay_commit = &overlays[0];
    overlay_reader.seek(SeekFrom::Start(overlay_commit.header_offset))?;
    let frame = HeaderFrame::read_from(
        &mut overlay_reader,
        limits.validation.max_frame_payload_size,
    )?;
    let (descriptor, _) = EncryptionDescriptor::decode(&frame.encryption_descriptor)?;
    if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
        return Err("encrypted archives are unsupported".into());
    }
    let mut remaining_expanded = max_archive_bytes;
    let mut blocks = 0u64;
    for (reader, history) in [
        (&mut base_reader, &commits),
        (&mut overlay_reader, &overlays),
    ] {
        for commit in history {
            reader.seek(SeekFrom::Start(commit.data_start))?;
            let body = ValidatedCommit::read_body_with_expanded_budget(
                reader,
                commit.commit_header.clone(),
                limits.validation,
                None,
                &mut remaining_expanded,
            )?;
            blocks = blocks
                .checked_add(body.block_count)
                .ok_or("block count overflow")?;
            if blocks > limits.validation.max_blocks {
                return Err("archive block limit exceeded".into());
            }
        }
    }
    let logical = frame.uncompressed(limits.validation.max_logical_header_size)?;
    let decoded = crate::LogicalHeader::decode(&logical)?;
    if decoded.changes.iter().any(|change| matches!(change, crate::TocChange::PutFile { entry, .. } if entry.source_commit.is_some())) {
        return Err("overlay contains cross-commit references".into());
    }
    let id = ids
        .iter()
        .map(|id| u32::from_le_bytes(*id))
        .max()
        .ok_or("archive has no commits")?
        .checked_add(1)
        .ok_or("commit ID counter exhausted")?
        .to_le_bytes();
    let make_header = |header| {
        HeaderFrame::from_uncompressed(
            header,
            &logical,
            frame.encryption_descriptor.clone(),
            TRANSFORM_COMPRESSION_LEVEL,
        )
    };
    let provisional = CommitHeader::new(
        overlay_commit.commit_header.flags,
        id,
        overlay_commit.commit_header.data_section_size,
        0,
    )?;
    let size = u32::try_from(make_header(provisional.clone())?.encoded_size()?)?;
    let new_header = make_header(CommitHeader::new(
        provisional.flags,
        id,
        provisional.data_section_size,
        size,
    )?)?;
    let output_size = (base.len() as u64)
        .checked_add(2 * HEADER_OFFSET_SIZE)
        .and_then(|size| size.checked_add(overlay_commit.commit_header.data_section_size))
        .and_then(|total| total.checked_add(u64::from(size)))
        .ok_or("archive size overflow")?;
    if output_size > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    let mut output = io::Cursor::new(base.to_vec());
    output.seek(SeekFrom::End(0))?;
    output.write_all(&0u64.to_le_bytes())?;
    copy_file_region(
        &mut overlay_reader,
        &mut output,
        overlay_commit.data_start,
        overlay_commit.commit_header.data_section_size,
    )?;
    let header_offset = output.position();
    new_header.write_to(&mut output)?;
    output.write_all(&header_offset.to_le_bytes())?;
    output.seek(SeekFrom::Start(
        commits
            .last()
            .ok_or("archive has no commits")?
            .data_start
            .checked_sub(HEADER_OFFSET_SIZE)
            .ok_or("invalid commit link")?,
    ))?;
    output.write_all(&header_offset.to_le_bytes())?;
    output.set_position(0);
    let mut result_reader = super::ProgressReader::new(&mut output, progress);
    super::list_archive_reader_with_selection_and_limits(
        &mut result_reader,
        super::CommitSelection::default(),
        &passwords,
        limits,
    )?;
    result_reader.check_cancelled()?;
    Ok(output.into_inner())
}

/// Removes commits from a bounded, unencrypted archive snapshot.
///
/// At least one commit must remain. Retained commits must not reference removed
/// commits, and their changes must replay successfully in their original order.
pub fn remove_archive_commits_from_bytes_with_limits(
    bytes: &[u8],
    commit_ids: &[String],
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    remove_archive_commits_from_bytes_with_passwords_and_limits(
        bytes,
        commit_ids,
        &PasswordSet::default(),
        limits,
        max_archive_bytes,
        super::PasswordWorkLimits {
            max_memory_kib: 0,
            max_iterations: 0,
            max_parallelism: 0,
            max_total_kib_iterations: 0,
        },
    )
}

/// Removes commits from a bounded archive while retaining encrypted commits unchanged.
///
/// All encrypted commits require passwords. Password-work limits apply per
/// archive traversal; validating and rewriting can require multiple traversals.
pub fn remove_archive_commits_from_bytes_with_passwords_and_limits(
    bytes: &[u8],
    commit_ids: &[String],
    passwords: &PasswordSet,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    remove_archive_commits_from_bytes_with_passwords_limits_and_progress(
        bytes,
        commit_ids,
        passwords,
        limits,
        max_archive_bytes,
        password_work,
        None,
    )
}

/// Removes bounded archive commits with read progress and cancellation.
pub fn remove_archive_commits_from_bytes_with_passwords_limits_and_progress(
    bytes: &[u8],
    commit_ids: &[String],
    passwords: &PasswordSet,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
    progress: Option<&dyn super::Progress>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if bytes.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    if commit_ids.is_empty() {
        return Err("at least one commit ID is required".into());
    }
    let mut selected = HashSet::new();
    for id in commit_ids {
        if !selected.insert(parse_commit_id(id)?) {
            return Err(format!("duplicate commit ID: {id}").into());
        }
    }
    let mut cursor = io::Cursor::new(bytes);
    let mut input = super::ProgressReader::new(&mut cursor, progress);
    input.check_cancelled()?;
    super::validate_archive_password_work(
        &mut input,
        limits.validation,
        limits.max_commits,
        password_work,
    )?;
    input.seek(SeekFrom::Start(0))?;
    super::list_archive_reader_with_selection_and_limits(
        &mut input,
        super::CommitSelection::default(),
        passwords,
        limits,
    )?;
    input.seek(SeekFrom::Start(0))?;
    let commits = collect_commits_from_reader(
        &mut input,
        bytes.len() as u64,
        limits.validation,
        limits.max_commits,
    )?;
    for id in &selected {
        if commits
            .iter()
            .filter(|commit| commit.commit_header.commit_id == *id)
            .count()
            != 1
        {
            return Err("commit ID must identify exactly one archive commit".into());
        }
    }
    if selected.len() == commits.len() {
        return Err("at least one commit must remain".into());
    }
    let mut retained_toc = crate::Toc::default();
    let mut remaining_expanded = max_archive_bytes;
    for commit in &commits {
        input.seek(SeekFrom::Start(commit.header_offset))?;
        let (header, key) =
            read_header_with_passwords_from_reader(&mut input, limits.validation, passwords)?;
        if (header.encryption.is_header_encrypted() || header.encryption.is_data_encrypted())
            && key.is_none()
        {
            return Err("password required for encrypted commit".into());
        }
        if !selected.contains(&commit.commit_header.commit_id) {
            let header = header.logical_header.ok_or("missing logical header")?;
            input.seek(SeekFrom::Start(commit.data_start))?;
            let validated = ValidatedCommit::read_body_with_expanded_budget(
                &mut input,
                commit.commit_header.clone(),
                limits.validation,
                key.as_deref(),
                &mut remaining_expanded,
            )?;
            crate::Toc::check_available_blocks(&header.changes, &validated.block_indices)?;
            retained_toc.apply_archive_commit(commit.commit_header.commit_id, &header.changes)?;
            for change in header.changes {
                if let crate::TocChange::PutFile { entry, .. } = change
                    && entry
                        .source_commit
                        .is_some_and(|source| selected.contains(&source))
                {
                    return Err("retained commit references a removed commit".into());
                }
            }
        }
    }
    let mut output = io::Cursor::new(Vec::new());
    crate::ContainerHeader::new(0).write_to(&mut output)?;
    let mut previous_next = None;
    for commit in &commits {
        if selected.contains(&commit.commit_header.commit_id) {
            continue;
        }
        let next_position = output.position();
        output.write_all(&0u64.to_le_bytes())?;
        copy_file_region(
            &mut input,
            &mut output,
            commit.data_start,
            commit.commit_header.data_section_size,
        )?;
        let header_offset = output.position();
        copy_file_region(
            &mut input,
            &mut output,
            commit.header_offset,
            u64::from(commit.commit_header.header_frame_size),
        )?;
        let end = output.position();
        output.seek(SeekFrom::Start(previous_next.unwrap_or(4)))?;
        output.write_all(&header_offset.to_le_bytes())?;
        output.set_position(end);
        output.write_all(&header_offset.to_le_bytes())?;
        previous_next = Some(next_position);
    }
    if output.position() > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    output.set_position(0);
    let mut result_reader = super::ProgressReader::new(&mut output, progress);
    super::list_archive_reader_with_selection_and_limits(
        &mut result_reader,
        super::CommitSelection::default(),
        passwords,
        limits,
    )?;
    result_reader.check_cancelled()?;
    Ok(output.into_inner())
}

/// Rewrites one unencrypted commit's details in a bounded archive snapshot.
///
/// Commit IDs and data blocks are retained. Encrypted archives and outputs
/// exceeding `max_archive_bytes` are rejected.
pub fn update_commit_details_from_bytes_with_limits(
    bytes: &[u8],
    commit_id: &str,
    update: super::CommitDetailsUpdate<'_>,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    update_commit_details_from_bytes_with_passwords_and_limits(
        bytes,
        commit_id,
        update,
        &PasswordSet::default(),
        limits,
        max_archive_bytes,
        super::PasswordWorkLimits {
            max_memory_kib: 0,
            max_iterations: 0,
            max_parallelism: 0,
            max_total_kib_iterations: 0,
        },
    )
}

/// Rewrites commit details in a bounded archive, preserving encrypted history.
///
/// All encrypted commits require passwords. The password-work limits apply per
/// archive traversal; validating and rewriting can require multiple traversals.
pub fn update_commit_details_from_bytes_with_passwords_and_limits(
    bytes: &[u8],
    commit_id: &str,
    update: super::CommitDetailsUpdate<'_>,
    passwords: &PasswordSet,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    update_commit_details_from_bytes_with_passwords_limits_and_progress(
        bytes,
        commit_id,
        update,
        passwords,
        limits,
        max_archive_bytes,
        password_work,
        None,
    )
}

/// Updates bounded commit details with read progress and cancellation.
#[allow(clippy::too_many_arguments)]
pub fn update_commit_details_from_bytes_with_passwords_limits_and_progress(
    bytes: &[u8],
    commit_id: &str,
    update: super::CommitDetailsUpdate<'_>,
    passwords: &PasswordSet,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
    progress: Option<&dyn super::Progress>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if bytes.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    if matches!(update.name, super::CommitField::Unchanged)
        && matches!(update.description, super::CommitField::Unchanged)
    {
        return Err("nothing to change".into());
    }
    super::commit_details::apply_update(&mut HashMap::new(), update)?;
    let requested = parse_commit_id(commit_id)?;
    let mut cursor = io::Cursor::new(bytes);
    let mut input = super::ProgressReader::new(&mut cursor, progress);
    input.check_cancelled()?;
    super::validate_archive_password_work(
        &mut input,
        limits.validation,
        limits.max_commits,
        password_work,
    )?;
    input.seek(SeekFrom::Start(0))?;
    super::list_archive_reader_with_selection_and_limits(
        &mut input,
        super::CommitSelection::default(),
        passwords,
        limits,
    )?;
    input.seek(SeekFrom::Start(0))?;
    let commits = collect_commits_from_reader(
        &mut input,
        bytes.len() as u64,
        limits.validation,
        limits.max_commits,
    )?;
    let matches: Vec<_> = commits
        .iter()
        .filter(|commit| commit.commit_header.commit_id == requested)
        .collect();
    if matches.len() != 1 {
        return Err("commit ID must identify exactly one archive commit".into());
    }
    let target = matches[0];
    let mut old_header = None;
    for commit in &commits {
        input.seek(SeekFrom::Start(commit.header_offset))?;
        let frame = HeaderFrame::read_from(&mut input, limits.validation.max_frame_payload_size)?;
        let (descriptor, _) = EncryptionDescriptor::decode(&frame.encryption_descriptor)?;
        if (descriptor.is_header_encrypted() || descriptor.is_data_encrypted())
            && passwords
                .password_for(&commit.commit_header.commit_id)
                .is_none()
        {
            return Err("password required for encrypted commit".into());
        }
        if commit.commit_header.commit_id == requested {
            old_header = Some(frame);
        }
    }
    let old_header = old_header.ok_or("commit not found")?;
    let (mut descriptor, extensions) =
        EncryptionDescriptor::decode(&old_header.encryption_descriptor)?;
    let key = if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
        Some(unwrap_commit_key(
            passwords
                .password_for(&requested)
                .ok_or("password required for encrypted commit")?,
            &descriptor,
        )?)
    } else {
        None
    };
    input.seek(SeekFrom::Start(target.data_start))?;
    let mut remaining_expanded = max_archive_bytes;
    ValidatedCommit::read_body_with_expanded_budget(
        &mut input,
        target.commit_header.clone(),
        limits.validation,
        key.as_deref(),
        &mut remaining_expanded,
    )?;
    let header_bytes = Zeroizing::new(if descriptor.is_header_encrypted() {
        old_header.uncompressed_encrypted(
            key.as_deref().ok_or("missing encryption key")?,
            limits.validation.max_logical_header_size,
        )?
    } else {
        old_header.uncompressed(limits.validation.max_logical_header_size)?
    });
    let mut logical = crate::LogicalHeader::decode(&header_bytes)?;
    super::commit_details::apply_update(&mut logical.metadata, update)?;
    let descriptor_bytes = crate::commit_name::descriptor_with_name(
        &descriptor.encode_with_extensions(&extensions)?,
        &logical.metadata,
    )?;
    let logical = Zeroizing::new(logical.encode()?);
    if descriptor.is_header_encrypted() {
        match &mut descriptor {
            EncryptionDescriptor::Symmetric { nonce, .. }
            | EncryptionDescriptor::Password { nonce, .. }
            | EncryptionDescriptor::Recipients { nonce, .. }
            | EncryptionDescriptor::PasswordAndRecipients { nonce, .. } => {
                *nonce = crate::generate_nonce()?
            }
            EncryptionDescriptor::Unencrypted => return Err("missing encryption descriptor".into()),
        }
    }
    let (_, extensions) = EncryptionDescriptor::decode(&descriptor_bytes)?;
    let descriptor_bytes = descriptor.encode_with_extensions(&extensions)?;
    let provisional = CommitHeader::new(
        target.commit_header.flags,
        requested,
        target.commit_header.data_section_size,
        0,
    )?;
    let make_header = |commit_header| -> Result<HeaderFrame, Box<dyn std::error::Error>> {
        if descriptor.is_header_encrypted() {
            Ok(HeaderFrame::from_uncompressed_encrypted(
                commit_header,
                &logical,
                descriptor_bytes.clone(),
                TRANSFORM_COMPRESSION_LEVEL,
                key.as_deref().ok_or("missing encryption key")?,
            )?)
        } else {
            Ok(HeaderFrame::from_uncompressed(
                commit_header,
                &logical,
                descriptor_bytes.clone(),
                TRANSFORM_COMPRESSION_LEVEL,
            )?)
        }
    };
    let size = u32::try_from(make_header(provisional.clone())?.encoded_size()?)?;
    let new_header = make_header(CommitHeader::new(
        provisional.flags,
        requested,
        provisional.data_section_size,
        size,
    )?)?;
    let output_size = commits
        .iter()
        .try_fold(crate::CONTAINER_HEADER_SIZE, |total, commit| {
            total
                .checked_add(2 * HEADER_OFFSET_SIZE)
                .and_then(|total| total.checked_add(commit.commit_header.data_section_size))
                .and_then(|total| {
                    total.checked_add(u64::from(if commit.commit_header.commit_id == requested {
                        size
                    } else {
                        commit.commit_header.header_frame_size
                    }))
                })
        })
        .ok_or("archive size overflow")?;
    if output_size > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    let mut output = io::Cursor::new(Vec::new());
    crate::ContainerHeader::new(0).write_to(&mut output)?;
    let mut previous_next = None;
    for commit in &commits {
        let next_position = output.position();
        output.write_all(&0u64.to_le_bytes())?;
        copy_file_region(
            &mut input,
            &mut output,
            commit.data_start,
            commit.commit_header.data_section_size,
        )?;
        let header_offset = output.position();
        if commit.commit_header.commit_id == requested {
            new_header.write_to(&mut output)?;
        } else {
            copy_file_region(
                &mut input,
                &mut output,
                commit.header_offset,
                u64::from(commit.commit_header.header_frame_size),
            )?;
        }
        let end = output.position();
        output.seek(SeekFrom::Start(previous_next.unwrap_or(4)))?;
        output.write_all(&header_offset.to_le_bytes())?;
        output.set_position(end);
        output.write_all(&header_offset.to_le_bytes())?;
        previous_next = Some(next_position);
    }
    output.set_position(0);
    let mut result_reader = super::ProgressReader::new(&mut output, progress);
    super::list_archive_reader_with_selection_and_limits(
        &mut result_reader,
        super::CommitSelection::default(),
        passwords,
        limits,
    )?;
    result_reader.check_cancelled()?;
    Ok(output.into_inner())
}

/// Atomically rewrites a selected commit's name and/or description.
///
/// The commit ID and data blocks are retained. Encrypted commits require their
/// password; encrypted headers are re-encrypted with a fresh nonce.
pub fn update_commit_details(
    archive: &str,
    commit_id: &str,
    update: super::CommitDetailsUpdate<'_>,
    passwords: &PasswordSet,
) -> Result<(), Box<dyn std::error::Error>> {
    if matches!(update.name, super::CommitField::Unchanged)
        && matches!(update.description, super::CommitField::Unchanged)
    {
        return Err("nothing to change".into());
    }
    let mut validation = HashMap::new();
    super::commit_details::apply_update(&mut validation, update)?;
    let requested = parse_commit_id(commit_id)?;
    let path = std::fs::canonicalize(archive)?;
    let mut input = File::open(&path)?;
    let original_metadata = input.metadata()?;
    let limits = CommitValidationLimits::default();
    let commits = collect_commits(&mut input, limits)?;
    let matches: Vec<_> = commits
        .iter()
        .filter(|commit| commit.commit_header.commit_id == requested)
        .collect();
    if matches.len() != 1 {
        return Err("commit ID must identify exactly one archive commit".into());
    }
    let target = matches[0];
    let old_header = read_header_descriptor(&mut input, target, limits)?;
    let (mut descriptor, extensions) =
        EncryptionDescriptor::decode(&old_header.encryption_descriptor)?;
    let key = if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
        let password = passwords
            .password_for(&requested)
            .ok_or("password required for encrypted commit")?;
        Some(unwrap_commit_key(password, &descriptor)?)
    } else {
        None
    };
    input.seek(SeekFrom::Start(target.data_start))?;
    if let Some(key) = &key {
        ValidatedCommit::read_body_with_key(&mut input, target.commit_header.clone(), limits, key)?;
    } else {
        ValidatedCommit::read_body(&mut input, target.commit_header.clone(), limits)?;
    }
    let bytes = Zeroizing::new(if descriptor.is_header_encrypted() {
        old_header.uncompressed_encrypted(
            key.as_deref().ok_or("missing encryption key")?,
            limits.max_logical_header_size,
        )?
    } else {
        old_header.uncompressed(limits.max_logical_header_size)?
    });
    let mut logical = crate::LogicalHeader::decode(&bytes)?;
    super::commit_details::apply_update(&mut logical.metadata, update)?;
    let descriptor_bytes = crate::commit_name::descriptor_with_name(
        &descriptor.encode_with_extensions(&extensions)?,
        &logical.metadata,
    )?;
    let bytes = Zeroizing::new(logical.encode()?);
    if descriptor.is_header_encrypted() {
        match &mut descriptor {
            EncryptionDescriptor::Symmetric { nonce, .. }
            | EncryptionDescriptor::Password { nonce, .. }
            | EncryptionDescriptor::Recipients { nonce, .. }
            | EncryptionDescriptor::PasswordAndRecipients { nonce, .. } => {
                *nonce = crate::generate_nonce()?
            }
            EncryptionDescriptor::Unencrypted => return Err("missing encryption descriptor".into()),
        }
    }
    let (_, extensions) = EncryptionDescriptor::decode(&descriptor_bytes)?;
    let descriptor_bytes = descriptor.encode_with_extensions(&extensions)?;
    let provisional = CommitHeader::new(
        target.commit_header.flags,
        requested,
        target.commit_header.data_section_size,
        0,
    )?;
    let make_header = |commit_header| -> Result<HeaderFrame, Box<dyn std::error::Error>> {
        if descriptor.is_header_encrypted() {
            Ok(HeaderFrame::from_uncompressed_encrypted(
                commit_header,
                &bytes,
                descriptor_bytes.clone(),
                TRANSFORM_COMPRESSION_LEVEL,
                key.as_deref().ok_or("missing encryption key")?,
            )?)
        } else {
            Ok(HeaderFrame::from_uncompressed(
                commit_header,
                &bytes,
                descriptor_bytes.clone(),
                TRANSFORM_COMPRESSION_LEVEL,
            )?)
        }
    };
    let size = u32::try_from(make_header(provisional.clone())?.encoded_size()?)?;
    let new_header = make_header(CommitHeader::new(
        provisional.flags,
        requested,
        provisional.data_section_size,
        size,
    )?)?;

    let parent = path.parent().ok_or("archive has no parent directory")?;
    let stem = path
        .file_name()
        .ok_or("archive has no filename")?
        .to_string_lossy();
    let id = TEMP_FILE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let staged_path = parent.join(format!(
        ".{stem}.zarc-details-{}-{id}.tmp",
        unique_temp_file_id()?
    ));
    let mut cleanup = TemporaryFiles(Vec::new());
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut staged = options.open(&staged_path)?;
    cleanup.0.push(staged_path.clone());
    crate::ContainerHeader::new(0).write_to(&mut staged)?;
    let mut previous_next = None;
    for commit in &commits {
        let next_position = staged.stream_position()?;
        staged.write_all(&0_u64.to_le_bytes())?;
        let data_start = staged.stream_position()?;
        copy_file_region(
            &mut input,
            &mut staged,
            commit.data_start,
            commit.commit_header.data_section_size,
        )?;
        let header_offset = staged.stream_position()?;
        if commit.commit_header.commit_id == requested {
            new_header.write_to(&mut staged)?;
        } else {
            copy_file_region(
                &mut input,
                &mut staged,
                commit.header_offset,
                u64::from(commit.commit_header.header_frame_size),
            )?;
        }
        let end = staged.stream_position()?;
        staged.seek(SeekFrom::Start(previous_next.unwrap_or(4)))?;
        staged.write_all(&header_offset.to_le_bytes())?;
        staged.seek(SeekFrom::Start(end))?;
        staged.write_all(&header_offset.to_le_bytes())?;
        if commit.commit_header.commit_id == requested {
            validate_written_commit(
                &mut staged,
                header_offset,
                header_offset - data_start,
                limits,
                key.as_deref(),
            )?;
            staged.seek(SeekFrom::End(0))?;
        }
        previous_next = Some(next_position);
    }
    staged.flush()?;
    #[cfg(not(target_os = "wasi"))]
    staged.set_permissions(original_metadata.permissions())?;
    drop(staged);
    validate_staged_archive(&staged_path, limits)?;
    let current_metadata = std::fs::metadata(&path)?;
    if original_metadata.len() != current_metadata.len()
        || original_metadata.modified()? != current_metadata.modified()?
    {
        return Err("archive changed while updating commit details".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (
            original_metadata.dev(),
            original_metadata.ino(),
            original_metadata.ctime(),
            original_metadata.ctime_nsec(),
        ) != (
            current_metadata.dev(),
            current_metadata.ino(),
            current_metadata.ctime(),
            current_metadata.ctime_nsec(),
        ) {
            return Err("archive changed while updating commit details".into());
        }
    }
    drop(input);
    replace_archive(&staged_path, &path)?;
    cleanup.0.clear();
    Ok(())
}

/// Encrypts commits in the inclusive commit-ID range.
///
/// Existing encrypted commits require their current password in `passwords`.
/// When `strict` is false, encrypted commits without a password are copied
/// unchanged. `output` may be omitted to replace the input archive atomically.
/// References to unchanged earlier commits are materialized in transformed
/// commits; the earlier copies retain their original protection.
/// An unchanged later commit may not reference a transformed source commit.
pub fn encrypt_archive_commits(
    archive: &str,
    range: CommitRangeOptions<'_>,
    new_password: &[u8],
    algorithm: ContentAead,
    scope: EncryptionScope,
) -> Result<(), Box<dyn std::error::Error>> {
    if new_password.is_empty() {
        return Err("the new encryption password must not be empty".into());
    }
    transform_archive_commits(
        archive,
        range,
        Transform::Encrypt {
            password: Zeroizing::new(new_password.to_vec()),
            algorithm,
            scope,
        },
    )
}

/// Decrypts commits in the inclusive commit-ID range.
///
/// When `strict` is false, encrypted commits without a password are copied
/// unchanged. `output` may be omitted to replace the input archive atomically.
/// References to unchanged earlier commits are materialized; unchanged later
/// commits may not reference a transformed source.
pub fn decrypt_archive_commits(
    archive: &str,
    range: CommitRangeOptions<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    transform_archive_commits(archive, range, Transform::Decrypt)
}

/// Re-encrypts only commits that are already encrypted in the selected range.
/// Unencrypted commits and encrypted commits outside the range are preserved.
pub fn change_encryption_for_commits(
    archive: &str,
    range: CommitRangeOptions<'_>,
    new_password: &[u8],
    algorithm: ContentAead,
    scope: EncryptionScope,
) -> Result<(), Box<dyn std::error::Error>> {
    if new_password.is_empty() {
        return Err("the new encryption password must not be empty".into());
    }
    transform_archive_commits(
        archive,
        range,
        Transform::Reencrypt {
            password: Zeroizing::new(new_password.to_vec()),
            algorithm,
            scope,
        },
    )
}

fn transform_archive_commits(
    archive: &str,
    range: CommitRangeOptions<'_>,
    transform: Transform,
) -> Result<(), Box<dyn std::error::Error>> {
    let CommitRangeOptions {
        from_id,
        to_id,
        output,
        passwords,
        strict,
    } = range;
    let from_id = parse_commit_id(from_id)?;
    let to_id = parse_commit_id(to_id)?;
    let archive_path = std::fs::canonicalize(archive)?;
    let destination = match output {
        Some(path) => resolve_output_path(Path::new(path))?,
        None => archive_path.clone(),
    };
    if paths_refer_to_same_file(&archive_path, &destination)? && output.is_some() {
        return Err("output path must not be the same as the input archive".into());
    }
    let destination_parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or("output path has no parent directory")?;
    if !destination_parent.is_dir() {
        return Err(format!(
            "output parent is not a directory: {}",
            destination_parent.display()
        )
        .into());
    }
    if destination.file_name().is_none() {
        return Err("output path has no filename".into());
    }

    let limits = CommitValidationLimits::default();
    let mut input = File::open(&archive_path)?;
    let commits = collect_commits(&mut input, limits)
        .map_err(|error| format!("could not read input commit chain: {error}"))?;
    let matching_indices = |id: &[u8; 4]| {
        commits
            .iter()
            .enumerate()
            .filter_map(|(index, commit)| (commit.commit_header.commit_id == *id).then_some(index))
            .collect::<Vec<_>>()
    };
    let from_matches = matching_indices(&from_id);
    let to_matches = matching_indices(&to_id);
    if from_matches.len() != 1 || to_matches.len() != 1 {
        return Err("commit IDs must each identify exactly one archive commit".into());
    }
    let first = from_matches[0];
    let last = to_matches[0];
    if first > last {
        return Err("--from commit must not appear after --to commit".into());
    }

    let mut selected = vec![false; commits.len()];
    for (index, commit) in commits.iter().enumerate().take(last + 1).skip(first) {
        let header = read_header_descriptor(&mut input, commit, limits)?;
        let (descriptor, _) = EncryptionDescriptor::decode(&header.encryption_descriptor)?;
        let encrypted = descriptor.is_header_encrypted() || descriptor.is_data_encrypted();
        let should_transform = match transform {
            Transform::Encrypt { .. } => true,
            Transform::Reencrypt { .. } | Transform::Decrypt => encrypted,
        };
        if encrypted
            && should_transform
            && passwords
                .password_for(&commit.commit_header.commit_id)
                .is_none()
            && strict
        {
            return Err(format!(
                "cannot transform encrypted commit {:08x} without its password",
                u32::from_le_bytes(commit.commit_header.commit_id)
            )
            .into());
        }
        selected[index] = should_transform
            && (!encrypted
                || passwords
                    .password_for(&commit.commit_header.commit_id)
                    .is_some());
    }

    let commit_indices: HashMap<_, _> = commits
        .iter()
        .enumerate()
        .map(|(index, commit)| (commit.commit_header.commit_id, index))
        .collect();
    for (index, commit) in commits.iter().enumerate() {
        input.seek(SeekFrom::Start(commit.header_offset))?;
        let (header, _) = read_header_with_passwords(&mut input, limits, passwords)?;
        if let Some(header) = header.logical_header {
            for change in header.changes {
                if let crate::TocChange::PutFile { path, entry } = change
                    && let Some(source) = entry.source_commit
                {
                    let source_index =
                        *commit_indices.get(&source).ok_or("missing source commit")?;
                    if !selected[index] && selected[source_index] {
                        return Err(format!("cannot transform only one side of cross-commit reference: commit {:08x}, path {path}, source {:08x}", u32::from_le_bytes(commit.commit_header.commit_id), u32::from_le_bytes(source)).into());
                    }
                    if selected[index]
                        && (passwords.password_for(&source).is_none()
                            && commit_is_encrypted(&mut input, &commits[source_index], limits)?
                            || passwords
                                .password_for(&commit.commit_header.commit_id)
                                .is_none()
                                && commit_is_encrypted(&mut input, commit, limits)?)
                    {
                        return Err(
                            "passwords are required for both sides of a cross-commit reference"
                                .into(),
                        );
                    }
                }
            }
        } else if selected.iter().take(index + 1).any(|selected| *selected) {
            return Err(format!("cannot check cross-commit references in encrypted commit {:08x}; provide its password", u32::from_le_bytes(commit.commit_header.commit_id)).into());
        }
    }

    let id = TEMP_FILE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let unique_id = unique_temp_file_id()?;
    let stem = destination
        .file_name()
        .ok_or("output path has no filename")?
        .to_string_lossy();
    let staged_archive =
        destination_parent.join(format!(".{stem}.zarc-transform-{unique_id}-{id}.tmp"));
    let mut cleanup = TemporaryFiles(vec![staged_archive.clone()]);
    let mut staged = OpenOptions::new()
        .write(true)
        .read(true)
        .create_new(true)
        .open(&staged_archive)?;
    crate::ContainerHeader::new(0).write_to(&mut staged)?;

    let mut previous_next_offset_position = None;
    for (index, commit) in commits.iter().enumerate() {
        let next_offset_position = staged.stream_position()?;
        staged.write_all(&0_u64.to_le_bytes())?;
        let output_data_start = staged.stream_position()?;
        let (output_data_size, output_key, did_transform) = if selected[index]
            && (commit_is_encrypted(&mut input, commit, limits)?
                && passwords
                    .password_for(&commit.commit_header.commit_id)
                    .is_none())
        {
            copy_file_region(
                &mut input,
                &mut staged,
                commit.data_start,
                commit.commit_header.data_section_size,
            )?;
            copy_file_region(
                &mut input,
                &mut staged,
                commit.header_offset,
                u64::from(commit.commit_header.header_frame_size),
            )?;
            (commit.commit_header.data_section_size, None, false)
        } else if selected[index] {
            let (data_size, key) = transform_commit(
                &mut input,
                &mut staged,
                commit,
                commit.commit_header.commit_id,
                &transform,
                passwords,
                limits,
                Some((&commits, &selected, index)),
            )
            .map_err(|error| {
                format!(
                    "could not transform commit {:08x}: {error}",
                    u32::from_le_bytes(commit.commit_header.commit_id)
                )
            })?;
            (data_size, key, true)
        } else {
            copy_file_region(
                &mut input,
                &mut staged,
                commit.data_start,
                commit.commit_header.data_section_size,
            )?;
            copy_file_region(
                &mut input,
                &mut staged,
                commit.header_offset,
                u64::from(commit.commit_header.header_frame_size),
            )?;
            (commit.commit_header.data_section_size, None, false)
        };

        let output_header_offset = output_data_start
            .checked_add(output_data_size)
            .ok_or("output header offset overflow")?;
        if selected[index] && !did_transform && !commit_is_encrypted(&mut input, commit, limits)? {
            return Err("selected commit was not transformed".into());
        }
        let current_position = staged.stream_position()?;
        if let Some(position) = previous_next_offset_position {
            staged.seek(SeekFrom::Start(position))?;
            staged.write_all(&output_header_offset.to_le_bytes())?;
            staged.seek(SeekFrom::Start(current_position))?;
        } else {
            staged.seek(SeekFrom::Start(4))?;
            staged.write_all(&output_header_offset.to_le_bytes())?;
            staged.seek(SeekFrom::Start(current_position))?;
        }
        previous_next_offset_position = Some(next_offset_position);

        staged.write_all(&output_header_offset.to_le_bytes())?;
        if output_key.is_some() {
            validate_written_commit(
                &mut staged,
                output_header_offset,
                output_data_size,
                limits,
                output_key.as_deref(),
            )
            .map_err(|error| format!("transformed commit failed validation: {error}"))?;
            staged.seek(SeekFrom::End(0))?;
        }
    }

    if let Some(position) = previous_next_offset_position {
        let current_position = staged.stream_position()?;
        staged.seek(SeekFrom::Start(position))?;
        staged.write_all(&0_u64.to_le_bytes())?;
        staged.seek(SeekFrom::Start(current_position))?;
    }
    staged.flush()?;
    drop(staged);

    validate_staged_archive(&staged_archive, limits)
        .map_err(|error| format!("staged archive failed validation: {error}"))?;
    drop(input);
    replace_archive(&staged_archive, &destination)?;
    cleanup.0.clear();
    Ok(())
}

fn collect_commits(
    input: &mut File,
    limits: CommitValidationLimits,
) -> Result<Vec<CommitInfo>, Box<dyn std::error::Error>> {
    let file_len = input.metadata()?.len();
    collect_commits_from_reader(input, file_len, limits, usize::MAX)
}

fn collect_commits_from_reader(
    input: &mut (impl Read + Seek),
    file_len: u64,
    limits: CommitValidationLimits,
    max_commits: usize,
) -> Result<Vec<CommitInfo>, Box<dyn std::error::Error>> {
    let mut header_offset = read_first_header_offset_from_reader(input)?;
    if header_offset == 0 {
        return Err("archive contains no commits".into());
    }
    let mut commits = Vec::new();
    let mut seen_offsets = HashSet::new();
    while header_offset != 0 {
        if commits.len() >= max_commits || !seen_offsets.insert(header_offset) {
            return Err("archive commit limit exceeded or commit chain contains a cycle".into());
        }
        let (commit_header, data_start, next_header_offset) =
            read_commit_at_offset_from_reader(input, header_offset, limits)?;
        if data_start < crate::CONTAINER_HEADER_SIZE + HEADER_OFFSET_SIZE {
            return Err("commit data begins before the archive data region".into());
        }
        let commit_end = header_offset
            .checked_add(u64::from(commit_header.header_frame_size))
            .and_then(|offset| offset.checked_add(HEADER_OFFSET_SIZE))
            .ok_or("commit end overflow")?;
        if commit_end > file_len {
            return Err("commit extends beyond the end of the archive".into());
        }
        ValidatedCommit::read_body(input, commit_header.clone(), limits)?;
        commits.push(CommitInfo {
            header_offset,
            data_start,
            commit_header,
        });
        header_offset = next_header_offset;
    }
    Ok(commits)
}

fn read_header_descriptor(
    input: &mut (impl Read + Seek),
    commit: &CommitInfo,
    limits: CommitValidationLimits,
) -> Result<HeaderFrame, Box<dyn std::error::Error>> {
    input.seek(SeekFrom::Start(commit.header_offset))?;
    Ok(HeaderFrame::read_from(
        input,
        limits.max_frame_payload_size,
    )?)
}

fn commit_is_encrypted(
    input: &mut File,
    commit: &CommitInfo,
    limits: CommitValidationLimits,
) -> Result<bool, Box<dyn std::error::Error>> {
    let header = read_header_descriptor(input, commit, limits)?;
    let (descriptor, _) = EncryptionDescriptor::decode(&header.encryption_descriptor)?;
    Ok(descriptor.is_header_encrypted() || descriptor.is_data_encrypted())
}

#[allow(clippy::too_many_arguments)]
fn transform_commit(
    input: &mut (impl Read + Seek),
    output: &mut (impl Write + Seek),
    commit: &CommitInfo,
    output_commit_id: [u8; 4],
    transform: &Transform,
    passwords: &PasswordSet,
    limits: CommitValidationLimits,
    materialize: Option<(&[CommitInfo], &[bool], usize)>,
) -> Result<RewrittenCommit, Box<dyn std::error::Error>> {
    let old_header = read_header_descriptor(input, commit, limits)?;
    let (old_descriptor, extensions) =
        EncryptionDescriptor::decode(&old_header.encryption_descriptor)?;
    let old_password = passwords.password_for(&commit.commit_header.commit_id);
    let old_key = if old_descriptor.is_header_encrypted() || old_descriptor.is_data_encrypted() {
        let password = old_password.ok_or_else(|| {
            format!(
                "cannot transform encrypted commit {:08x} without its password",
                u32::from_le_bytes(commit.commit_header.commit_id)
            )
        })?;
        Some(unwrap_commit_key(password, &old_descriptor)?)
    } else {
        None
    };
    input.seek(SeekFrom::Start(commit.data_start))?;
    if let Some(key) = old_key.as_ref() {
        ValidatedCommit::read_body_with_key(input, commit.commit_header.clone(), limits, key)?;
    } else {
        ValidatedCommit::read_body(input, commit.commit_header.clone(), limits)?;
    }
    let header_bytes = Zeroizing::new(if old_descriptor.is_header_encrypted() {
        old_header
            .uncompressed_encrypted(
                old_key
                    .as_deref()
                    .ok_or("encrypted header is missing its key")?,
                limits.max_logical_header_size,
            )
            .map_err(|error| format!("cannot decrypt commit header: {error}"))?
    } else {
        old_header
            .uncompressed(limits.max_logical_header_size)
            .map_err(|error| format!("cannot read commit header: {error}"))?
    });
    let mut logical_header = crate::LogicalHeader::decode(&header_bytes)?;

    let output_data_start = output.stream_position()?;
    let mut block_index = Vec::new();
    let (new_descriptor, new_key) = match transform {
        Transform::Encrypt {
            password,
            algorithm,
            scope,
        }
        | Transform::Reencrypt {
            password,
            algorithm,
            scope,
        } => {
            let key = Zeroizing::new(crate::generate_dek()?);
            let descriptor = EncryptionDescriptor::Password {
                scope: *scope,
                algorithm: *algorithm,
                nonce: crate::generate_nonce()?,
                key_wrap: crate::wrap_dek_with_password(password, &key, *algorithm, 65_536, 3, 1)?,
            };
            (descriptor, Some(key))
        }
        Transform::Decrypt => (EncryptionDescriptor::Unencrypted, None),
    };
    let descriptor_bytes = crate::commit_name::descriptor_with_name(
        &new_descriptor.encode_with_extensions(&extensions)?,
        &logical_header.metadata,
    )?;
    let provisional_header = CommitHeader::new(commit.commit_header.flags, output_commit_id, 0, 0)?;
    input.seek(SeekFrom::Start(commit.data_start))?;
    let mut limited_data = (&mut *input).take(commit.commit_header.data_section_size);
    while limited_data.limit() > 0 {
        let remaining_before = limited_data.limit();
        let frame = BlockFrame::read_from(&mut limited_data, limits.max_frame_payload_size)
            .map_err(|error| format!("cannot read block frame: {error}"))?;
        if remaining_before - limited_data.limit()
            != frame
                .encoded_size()
                .map_err(|error| format!("invalid block frame size: {error}"))?
                as u64
        {
            return Err("invalid block frame size while transforming commit".into());
        }
        let plaintext = Zeroizing::new(if frame.flags & crate::BLOCK_FLAG_ENCRYPTED != 0 {
            let key = old_key
                .as_deref()
                .ok_or("encrypted data block is missing its key")?;
            let algorithm = descriptor_algorithm(&old_descriptor)
                .ok_or("encrypted commit is missing its content algorithm")?;
            frame
                .uncompressed_encrypted(
                    &commit.commit_header,
                    key,
                    algorithm,
                    limits.max_uncompressed_block_size,
                )
                .map_err(|error| format!("cannot decrypt data block: {error}"))?
        } else {
            frame
                .uncompressed_at_most(limits.max_uncompressed_block_size)
                .map_err(|error| format!("cannot read data block: {error}"))?
        });
        let new_frame = if new_descriptor.is_data_encrypted() {
            BlockFrame::from_uncompressed_encrypted(
                frame.block_index,
                &plaintext,
                TRANSFORM_COMPRESSION_LEVEL,
                &provisional_header,
                new_key.as_deref().ok_or("new encryption key is missing")?,
                descriptor_algorithm(&new_descriptor)
                    .ok_or("new encryption algorithm is missing")?,
            )
            .map_err(|error| format!("cannot encrypt data block: {error}"))?
        } else {
            BlockFrame::from_uncompressed(
                frame.block_index,
                &plaintext,
                TRANSFORM_COMPRESSION_LEVEL,
            )
            .map_err(|error| format!("cannot encode data block: {error}"))?
        };
        let offset = output
            .stream_position()?
            .checked_sub(output_data_start)
            .ok_or("output data offset underflow")?;
        let encoded_size = u64::try_from(new_frame.encoded_size()?)?;
        new_frame.write_to(output)?;
        block_index.push(crate::HeaderBlockIndexEntry {
            index: new_frame.block_index,
            offset,
            encoded_size,
        });
    }

    if let Some((commits, selected, current_index)) = materialize {
        materialize_external_references(
            input,
            output,
            &mut logical_header,
            &mut block_index,
            output_data_start,
            &provisional_header,
            &new_descriptor,
            new_key.as_deref(),
            commits,
            selected,
            current_index,
            passwords,
            limits,
        )?;
    }

    let header_bytes = Zeroizing::new(logical_header.with_block_index(block_index).encode()?);
    let output_data_size = output
        .stream_position()?
        .checked_sub(output_data_start)
        .ok_or("output data size underflow")?;
    let commit_header_without_size = CommitHeader::new(
        commit.commit_header.flags,
        output_commit_id,
        output_data_size,
        0,
    )?;
    let probe = if new_descriptor.is_header_encrypted() {
        HeaderFrame::from_uncompressed_encrypted(
            commit_header_without_size.clone(),
            &header_bytes,
            descriptor_bytes.clone(),
            TRANSFORM_COMPRESSION_LEVEL,
            new_key.as_deref().ok_or("new encryption key is missing")?,
        )
        .map_err(|error| format!("cannot encode transformed header: {error}"))?
    } else {
        HeaderFrame::from_uncompressed(
            commit_header_without_size.clone(),
            &header_bytes,
            descriptor_bytes.clone(),
            TRANSFORM_COMPRESSION_LEVEL,
        )
        .map_err(|error| format!("cannot encode transformed header: {error}"))?
    };
    let header_frame_size = u32::try_from(
        probe
            .encoded_size()
            .map_err(|error| format!("invalid transformed header size: {error}"))?,
    )?;
    let commit_header = CommitHeader::new(
        commit_header_without_size.flags,
        commit_header_without_size.commit_id,
        commit_header_without_size.data_section_size,
        header_frame_size,
    )?;
    let header = if new_descriptor.is_header_encrypted() {
        HeaderFrame::from_uncompressed_encrypted(
            commit_header,
            &header_bytes,
            descriptor_bytes,
            TRANSFORM_COMPRESSION_LEVEL,
            new_key.as_deref().ok_or("new encryption key is missing")?,
        )
        .map_err(|error| format!("cannot encode transformed header: {error}"))?
    } else {
        HeaderFrame::from_uncompressed(
            commit_header,
            &header_bytes,
            descriptor_bytes,
            TRANSFORM_COMPRESSION_LEVEL,
        )
        .map_err(|error| format!("cannot encode transformed header: {error}"))?
    };
    header.write_to(output)?;
    Ok((output_data_size, new_key))
}

#[allow(clippy::too_many_arguments)]
fn materialize_external_references(
    input: &mut (impl Read + Seek),
    output: &mut (impl Write + Seek),
    logical_header: &mut crate::LogicalHeader,
    block_index: &mut Vec<crate::HeaderBlockIndexEntry>,
    output_data_start: u64,
    output_header: &CommitHeader,
    output_descriptor: &EncryptionDescriptor,
    output_key: Option<&[u8; crate::DEK_SIZE]>,
    commits: &[CommitInfo],
    selected: &[bool],
    current_index: usize,
    passwords: &PasswordSet,
    limits: CommitValidationLimits,
) -> Result<(), Box<dyn std::error::Error>> {
    type Slice = Option<(u32, u64)>;
    type BlockCopies = HashMap<u32, Vec<(u32, Slice)>>;
    type FileIdentity = (u64, Vec<u32>, Option<u32>, Option<u64>);
    let mut requested = HashMap::<[u8; 4], BlockCopies>::new();
    let mut assigned = HashMap::<([u8; 4], u32, Slice), u32>::new();
    let mut source_files = HashMap::<[u8; 4], HashSet<FileIdentity>>::new();
    let mut source_indices = HashMap::<[u8; 4], Option<usize>>::new();
    for (index, commit) in commits.iter().enumerate() {
        source_indices
            .entry(commit.commit_header.commit_id)
            .and_modify(|previous| *previous = None)
            .or_insert(Some(index));
    }
    let mut next_index = block_index.iter().map(|entry| entry.index).max();

    for change in &mut logical_header.changes {
        let crate::TocChange::PutFile { entry, .. } = change else {
            continue;
        };
        let Some(source) = entry.source_commit else {
            continue;
        };
        let source_index = source_indices.get(&source).and_then(|index| *index);
        let Some(source_index) = source_index.filter(|&index| index < current_index) else {
            return Err("cross-commit reference must identify one earlier source commit".into());
        };
        let source_commit = &commits[source_index];
        if selected[source_index] {
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(slot) = source_files.entry(source) {
            input.seek(SeekFrom::Start(source_commit.header_offset))?;
            let (source_header, _) =
                read_header_with_passwords_from_reader(input, limits, passwords)?;
            let source_header = source_header
                .logical_header
                .ok_or("password required to inspect cross-commit reference source")?;
            slot.insert(
                source_header
                    .changes
                    .into_iter()
                    .filter_map(|change| match change {
                        crate::TocChange::PutFile { entry, .. }
                            if entry.source_commit.is_none() =>
                        {
                            Some((
                                entry.size,
                                entry.block_indices,
                                entry.offset_in_block,
                                entry.checksum,
                            ))
                        }
                        _ => None,
                    })
                    .collect(),
            );
        }
        let identity = (
            entry.size,
            entry.block_indices.clone(),
            entry.offset_in_block,
            entry.checksum,
        );
        if !source_files[&source].contains(&identity) {
            return Err("cross-commit reference does not match a source file".into());
        }

        let slice = entry.offset_in_block.map(|offset| (offset, entry.size));
        if slice.is_some() && entry.block_indices.len() != 1 {
            return Err("packed file must reference exactly one block".into());
        }
        for index in &mut entry.block_indices {
            let key = (source, *index, slice);
            let new_index = if let Some(&existing) = assigned.get(&key) {
                existing
            } else {
                let new_index = match next_index {
                    Some(index) => index.checked_add(1).ok_or("block index overflow")?,
                    None => 0,
                };
                next_index = Some(new_index);
                assigned.insert(key, new_index);
                requested
                    .entry(source)
                    .or_default()
                    .entry(*index)
                    .or_default()
                    .push((new_index, slice));
                new_index
            };
            *index = new_index;
        }
        entry.source_commit = None;
        entry.offset_in_block = None;
    }

    if u64::try_from(block_index.len())?
        .checked_add(u64::try_from(assigned.len())?)
        .ok_or("block count overflow")?
        > limits.max_blocks
    {
        return Err("transformed commit exceeds the block limit".into());
    }
    for (source, mut wanted) in requested {
        let source_commit = commits
            .iter()
            .find(|commit| commit.commit_header.commit_id == source)
            .ok_or("missing source commit")?;
        input.seek(SeekFrom::Start(source_commit.header_offset))?;
        let (source_header, source_key) =
            read_header_with_passwords_from_reader(input, limits, passwords)?;
        if (source_header.encryption.is_header_encrypted()
            || source_header.encryption.is_data_encrypted())
            && source_key.is_none()
        {
            return Err("password required for cross-commit reference source".into());
        }
        input.seek(SeekFrom::Start(source_commit.data_start))?;
        if let Some(key) = source_key.as_deref() {
            ValidatedCommit::read_body_with_key(
                input,
                source_commit.commit_header.clone(),
                limits,
                key,
            )?;
        } else {
            ValidatedCommit::read_body(input, source_commit.commit_header.clone(), limits)?;
        }
        input.seek(SeekFrom::Start(source_commit.data_start))?;
        let mut data = (&mut *input).take(source_commit.commit_header.data_section_size);
        while data.limit() > 0 {
            let frame = BlockFrame::read_from(&mut data, limits.max_frame_payload_size)?;
            let Some(copies) = wanted.remove(&frame.block_index) else {
                continue;
            };
            let plaintext = Zeroizing::new(if frame.flags & crate::BLOCK_FLAG_ENCRYPTED != 0 {
                frame.uncompressed_encrypted(
                    &source_commit.commit_header,
                    source_key
                        .as_deref()
                        .ok_or("source encryption key is missing")?,
                    descriptor_algorithm(&source_header.encryption)
                        .ok_or("source encryption algorithm is missing")?,
                    limits.max_uncompressed_block_size,
                )?
            } else {
                frame.uncompressed_at_most(limits.max_uncompressed_block_size)?
            });
            for (index, slice) in copies {
                let bytes = if let Some((start, size)) = slice {
                    let start = usize::try_from(start)?;
                    let end = start
                        .checked_add(usize::try_from(size)?)
                        .filter(|&end| end <= plaintext.len())
                        .ok_or("packed file exceeds source block")?;
                    &plaintext[start..end]
                } else {
                    &plaintext[..]
                };
                let frame = if output_descriptor.is_data_encrypted() {
                    BlockFrame::from_uncompressed_encrypted(
                        index,
                        bytes,
                        TRANSFORM_COMPRESSION_LEVEL,
                        output_header,
                        output_key.ok_or("new encryption key is missing")?,
                        descriptor_algorithm(output_descriptor)
                            .ok_or("new encryption algorithm is missing")?,
                    )?
                } else {
                    BlockFrame::from_uncompressed(index, bytes, TRANSFORM_COMPRESSION_LEVEL)?
                };
                let offset = output
                    .stream_position()?
                    .checked_sub(output_data_start)
                    .ok_or("output data offset underflow")?;
                let encoded_size = u64::try_from(frame.encoded_size()?)?;
                frame.write_to(output)?;
                block_index.push(crate::HeaderBlockIndexEntry {
                    index,
                    offset,
                    encoded_size,
                });
            }
        }
        if !wanted.is_empty() {
            return Err("cross-commit reference source block is missing".into());
        }
    }
    Ok(())
}

fn descriptor_algorithm(descriptor: &EncryptionDescriptor) -> Option<ContentAead> {
    match descriptor {
        EncryptionDescriptor::Unencrypted => None,
        EncryptionDescriptor::Symmetric { algorithm, .. }
        | EncryptionDescriptor::Password { algorithm, .. }
        | EncryptionDescriptor::Recipients { algorithm, .. }
        | EncryptionDescriptor::PasswordAndRecipients { algorithm, .. } => Some(*algorithm),
    }
}

fn unwrap_commit_key(
    password: &[u8],
    descriptor: &EncryptionDescriptor,
) -> Result<Zeroizing<[u8; crate::DEK_SIZE]>, Box<dyn std::error::Error>> {
    let wrap = match descriptor {
        EncryptionDescriptor::Password { key_wrap, .. } => key_wrap,
        EncryptionDescriptor::PasswordAndRecipients { password, .. } => password,
        _ => return Err("encrypted commit is not unlockable with a password".into()),
    };
    Ok(crate::unwrap_dek_with_password_zeroizing(password, wrap)?)
}

fn validate_written_commit(
    staged: &mut (impl Read + Seek),
    header_offset: u64,
    data_size: u64,
    limits: CommitValidationLimits,
    key: Option<&[u8; crate::DEK_SIZE]>,
) -> Result<(), Box<dyn std::error::Error>> {
    staged.seek(SeekFrom::Start(header_offset))?;
    let header = HeaderFrame::read_from(staged, limits.max_frame_payload_size)?;
    let data_start = header_offset
        .checked_sub(data_size)
        .ok_or("staged data start underflow")?;
    staged.seek(SeekFrom::Start(data_start))?;
    if let Some(key) = key {
        ValidatedCommit::read_body_with_key(staged, header.commit_header, limits, key)?;
    } else {
        ValidatedCommit::read_body(staged, header.commit_header, limits)?;
    }
    Ok(())
}

pub(super) fn validate_staged_archive(
    path: &Path,
    limits: CommitValidationLimits,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut staged = File::open(path)?;
    let file_len = staged.metadata()?.len();
    let mut header_offset = read_first_header_offset(&mut staged)?;
    let mut seen_offsets = HashSet::new();
    while header_offset != 0 {
        if !seen_offsets.insert(header_offset) {
            return Err("staged archive commit chain contains a cycle".into());
        }
        let (commit_header, _, next_header_offset) =
            read_commit_at_offset(&mut staged, header_offset, limits)?;
        let commit_end = header_offset
            .checked_add(u64::from(commit_header.header_frame_size))
            .and_then(|offset| offset.checked_add(HEADER_OFFSET_SIZE))
            .ok_or("staged commit end overflow")?;
        if commit_end > file_len {
            return Err("staged commit extends beyond the end of the archive".into());
        }
        ValidatedCommit::read_body(&mut staged, commit_header, limits)?;
        header_offset = next_header_offset;
    }
    Ok(())
}

pub(super) fn copy_file_region(
    input: &mut (impl Read + Seek),
    output: &mut impl Write,
    offset: u64,
    size: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    input.seek(SeekFrom::Start(offset))?;
    let copied = io::copy(&mut input.take(size), output)?;
    if copied != size {
        return Err("archive ended unexpectedly while copying a commit".into());
    }
    Ok(())
}

pub(super) fn resolve_output_path(path: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let parent = absolute
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or("output path has no parent directory")?
        .canonicalize()?;
    let filename = absolute.file_name().ok_or("output path has no filename")?;
    Ok(parent.join(filename))
}

pub(super) fn paths_refer_to_same_file(
    source: &Path,
    destination: &Path,
) -> Result<bool, Box<dyn std::error::Error>> {
    if destination.exists() {
        let destination_canonical = destination.canonicalize()?;
        if source == destination_canonical {
            return Ok(true);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let source_metadata = source.metadata()?;
            let destination_metadata = destination.metadata()?;
            if source_metadata.dev() == destination_metadata.dev()
                && source_metadata.ino() == destination_metadata.ino()
            {
                return Ok(true);
            }
        }
    }
    Ok(source == destination)
}

#[cfg(unix)]
pub(super) fn replace_archive(source: &Path, destination: &Path) -> io::Result<()> {
    std::fs::rename(source, destination)
}

#[cfg(windows)]
pub(super) fn replace_archive(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "Kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    let source = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let destination = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let succeeded = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if succeeded == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn replace_archive(source: &Path, destination: &Path) -> io::Result<()> {
    std::fs::rename(source, destination)
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::{
        CommitRangeOptions, change_encryption_for_commits, decrypt_archive_commits,
        encrypt_archive_commits, update_commit_details,
    };
    use crate::operations::{
        PasswordSet, add_archive, create_archive, info_archive, list_archive_with_passwords,
    };
    use crate::{ContentAead, EncryptionScope};
    use std::fs;
    use std::path::Path;

    fn range<'a>(
        from_id: &'a str,
        to_id: &'a str,
        output: Option<&'a str>,
        passwords: &'a PasswordSet,
        strict: bool,
    ) -> CommitRangeOptions<'a> {
        CommitRangeOptions {
            from_id,
            to_id,
            output,
            passwords,
            strict,
        }
    }

    fn create_three_commit_archive(directory: &Path) -> std::path::PathBuf {
        let archive = directory.join("archive.zar");
        let first = directory.join("first.txt");
        let second = directory.join("second.txt");
        let third = directory.join("third.txt");
        fs::write(&first, "first contents").unwrap();
        fs::write(&second, "second contents").unwrap();
        fs::write(&third, "third contents").unwrap();
        create_archive(archive.to_str().unwrap(), &[first]).unwrap();
        add_archive(archive.to_str().unwrap(), &[second]).unwrap();
        add_archive(archive.to_str().unwrap(), &[third]).unwrap();
        archive
    }

    #[test]
    fn encrypts_and_decrypts_only_the_inclusive_commit_range() {
        let directory = tempfile::tempdir().unwrap();
        let archive = create_three_commit_archive(directory.path());
        let output = directory.path().join("encrypted.zar");
        let no_passwords = PasswordSet::default();

        encrypt_archive_commits(
            archive.to_str().unwrap(),
            range(
                "00000002",
                "00000003",
                Some(output.to_str().unwrap()),
                &no_passwords,
                true,
            ),
            b"new password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )
        .unwrap();

        let original_info = info_archive(archive.to_str().unwrap(), false).unwrap();
        let encrypted_info = info_archive(output.to_str().unwrap(), false).unwrap();
        assert_eq!(original_info.len(), 3);
        assert!(original_info.iter().all(|commit| !commit.header_encrypted));
        assert!(!encrypted_info[0].header_encrypted);
        assert!(encrypted_info[1].header_encrypted);
        assert!(encrypted_info[1].data_encrypted);
        assert!(encrypted_info[2].header_encrypted);

        let passwords = PasswordSet::new(Some(b"new password".to_vec()));
        list_archive_with_passwords(output.to_str().unwrap(), None, &passwords).unwrap();
        let extracted = directory.path().join("extracted.txt");
        crate::operations::extract_single_file(
            output.to_str().unwrap(),
            "second.txt",
            &extracted,
            &passwords,
        )
        .unwrap();
        assert_eq!(fs::read(&extracted).unwrap(), b"second contents");
        decrypt_archive_commits(
            output.to_str().unwrap(),
            range("00000002", "00000003", None, &passwords, true),
        )
        .unwrap();
        let decrypted_info = info_archive(output.to_str().unwrap(), false).unwrap();
        assert!(decrypted_info.iter().all(|commit| !commit.header_encrypted));
        list_archive_with_passwords(output.to_str().unwrap(), None, &PasswordSet::default())
            .unwrap();
        crate::operations::extract_single_file(
            output.to_str().unwrap(),
            "second.txt",
            &extracted,
            &PasswordSet::default(),
        )
        .unwrap();
        assert_eq!(fs::read(&extracted).unwrap(), b"second contents");
    }

    #[test]
    fn reencrypts_existing_commits_using_their_current_password() {
        let directory = tempfile::tempdir().unwrap();
        let archive = create_three_commit_archive(directory.path());
        let no_passwords = PasswordSet::default();
        encrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000002", "00000002", None, &no_passwords, true),
            b"old password",
            ContentAead::Aes256Gcm,
            EncryptionScope::Data,
        )
        .unwrap();

        let before_wrong_password = fs::read(&archive).unwrap();
        let incorrect_passwords = PasswordSet::new(Some(b"incorrect password".to_vec()));
        let wrong_password_error = encrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000002", "00000002", None, &incorrect_passwords, true),
            b"replacement password",
            ContentAead::ChaCha20Poly1305,
            EncryptionScope::Data,
        )
        .unwrap_err();
        assert!(
            wrong_password_error
                .to_string()
                .contains("authentication failed")
        );
        assert_eq!(fs::read(&archive).unwrap(), before_wrong_password);

        let old_passwords = PasswordSet::new(Some(b"old password".to_vec()));
        encrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000002", "00000002", None, &old_passwords, true),
            b"new password",
            ContentAead::ChaCha20Poly1305,
            EncryptionScope::HeaderAndData,
        )
        .unwrap();
        let info = info_archive(archive.to_str().unwrap(), false).unwrap();
        assert_eq!(
            info[1].encryption_algorithm,
            Some(ContentAead::ChaCha20Poly1305)
        );
        assert!(info[1].header_encrypted);
        assert!(info[1].data_encrypted);

        let new_passwords = PasswordSet::new(Some(b"new password".to_vec()));
        list_archive_with_passwords(archive.to_str().unwrap(), None, &new_passwords).unwrap();
        decrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000002", "00000002", None, &new_passwords, true),
        )
        .unwrap();
        assert!(
            info_archive(archive.to_str().unwrap(), false)
                .unwrap()
                .iter()
                .all(|commit| !commit.header_encrypted && !commit.data_encrypted)
        );
    }

    #[test]
    fn change_encryption_rewrites_only_encrypted_commits_in_range() {
        let directory = tempfile::tempdir().unwrap();
        let archive = create_three_commit_archive(directory.path());
        let no_passwords = PasswordSet::default();
        encrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000002", "00000002", None, &no_passwords, true),
            b"old password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )
        .unwrap();
        let old_passwords = PasswordSet::new(Some(b"old password".to_vec()));
        change_encryption_for_commits(
            archive.to_str().unwrap(),
            range("00000001", "00000003", None, &old_passwords, true),
            b"new password",
            ContentAead::ChaCha20Poly1305,
            EncryptionScope::Data,
        )
        .unwrap();

        let info = info_archive(archive.to_str().unwrap(), false).unwrap();
        assert!(!info[0].header_encrypted && !info[0].data_encrypted);
        assert!(!info[1].header_encrypted && info[1].data_encrypted);
        assert!(!info[2].header_encrypted && !info[2].data_encrypted);
        assert_eq!(
            info[1].encryption_algorithm,
            Some(ContentAead::ChaCha20Poly1305)
        );
        let new_passwords = PasswordSet::new(Some(b"new password".to_vec()));
        list_archive_with_passwords(archive.to_str().unwrap(), None, &new_passwords).unwrap();

        let output = directory.path().join("changed-copy.zar");
        let old_passwords = PasswordSet::new(Some(b"new password".to_vec()));
        change_encryption_for_commits(
            archive.to_str().unwrap(),
            range(
                "00000002",
                "00000002",
                Some(output.to_str().unwrap()),
                &old_passwords,
                true,
            ),
            b"copy password",
            ContentAead::Aes256Gcm,
            EncryptionScope::Header,
        )
        .unwrap();
        let output_info = info_archive(output.to_str().unwrap(), false).unwrap();
        assert!(!output_info[0].header_encrypted && !output_info[0].data_encrypted);
        assert!(output_info[1].header_encrypted && !output_info[1].data_encrypted);
        assert!(!output_info[2].header_encrypted && !output_info[2].data_encrypted);
        list_archive_with_passwords(
            output.to_str().unwrap(),
            None,
            &PasswordSet::new(Some(b"copy password".to_vec())),
        )
        .unwrap();
        assert!(info_archive(archive.to_str().unwrap(), false).unwrap()[1].data_encrypted);
    }

    #[test]
    fn change_encryption_rejects_missing_or_incorrect_current_password_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let archive = create_three_commit_archive(directory.path());
        let no_passwords = PasswordSet::default();
        encrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000002", "00000002", None, &no_passwords, true),
            b"old password",
            ContentAead::Aes256Gcm,
            EncryptionScope::Data,
        )
        .unwrap();
        let before = fs::read(&archive).unwrap();
        let missing_error = change_encryption_for_commits(
            archive.to_str().unwrap(),
            range("00000002", "00000002", None, &no_passwords, true),
            b"new password",
            ContentAead::Aes256Gcm,
            EncryptionScope::Data,
        )
        .unwrap_err();
        assert!(missing_error.to_string().contains("without its password"));
        assert_eq!(fs::read(&archive).unwrap(), before);

        let wrong_passwords = PasswordSet::new(Some(b"wrong password".to_vec()));
        assert!(
            change_encryption_for_commits(
                archive.to_str().unwrap(),
                range("00000002", "00000002", None, &wrong_passwords, true),
                b"new password",
                ContentAead::Aes256Gcm,
                EncryptionScope::Data,
            )
            .is_err()
        );
        assert_eq!(fs::read(&archive).unwrap(), before);
    }

    #[test]
    fn strict_missing_password_fails_and_non_strict_copies_the_commit() {
        let directory = tempfile::tempdir().unwrap();
        let archive = create_three_commit_archive(directory.path());
        let no_passwords = PasswordSet::default();
        encrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000001", "00000001", None, &no_passwords, true),
            b"root password",
            ContentAead::Aes256Gcm,
            EncryptionScope::Header,
        )
        .unwrap();
        let before = fs::read(&archive).unwrap();

        let strict_error = decrypt_archive_commits(
            archive.to_str().unwrap(),
            range("00000001", "00000001", None, &no_passwords, true),
        )
        .unwrap_err();
        assert!(strict_error.to_string().contains("without its password"));
        assert_eq!(fs::read(&archive).unwrap(), before);

        let output = directory.path().join("partial.zar");
        decrypt_archive_commits(
            archive.to_str().unwrap(),
            range(
                "00000001",
                "00000001",
                Some(output.to_str().unwrap()),
                &no_passwords,
                false,
            ),
        )
        .unwrap();
        let info = info_archive(output.to_str().unwrap(), false).unwrap();
        assert!(info[0].header_encrypted);
        assert_eq!(info.len(), 3);

        let root_passwords = PasswordSet::new(Some(b"root password".to_vec()));
        list_archive_with_passwords(output.to_str().unwrap(), None, &root_passwords).unwrap();
        decrypt_archive_commits(
            output.to_str().unwrap(),
            range("00000001", "00000001", None, &root_passwords, true),
        )
        .unwrap();
        assert!(info_archive(archive.to_str().unwrap(), false).unwrap()[0].header_encrypted);
        assert!(!info_archive(output.to_str().unwrap(), false).unwrap()[0].header_encrypted);
    }

    #[test]
    fn rejects_invalid_ranges_and_same_destination_paths() {
        let directory = tempfile::tempdir().unwrap();
        let archive = create_three_commit_archive(directory.path());
        let archive_path = archive.to_str().unwrap();
        let no_passwords = PasswordSet::default();

        let reversed = decrypt_archive_commits(
            archive_path,
            range("00000003", "00000001", None, &no_passwords, true),
        )
        .unwrap_err();
        assert!(reversed.to_string().contains("must not appear after"));

        let missing = decrypt_archive_commits(
            archive_path,
            range("00000004", "00000004", None, &no_passwords, true),
        )
        .unwrap_err();
        assert!(missing.to_string().contains("identify exactly one"));

        let same_path = decrypt_archive_commits(
            archive_path,
            range(
                "00000001",
                "00000001",
                Some(&format!("{}/./archive.zar", directory.path().display())),
                &no_passwords,
                true,
            ),
        )
        .unwrap_err();
        assert!(same_path.to_string().contains("must not be the same"));
    }

    #[test]
    fn transform_entrypoints_reject_invalid_ids_and_empty_passwords() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("archive.zar");
        let passwords = PasswordSet::default();
        let range = |from_id, to_id| CommitRangeOptions {
            from_id,
            to_id,
            output: None,
            passwords: &passwords,
            strict: false,
        };

        assert!(
            encrypt_archive_commits(
                archive.to_str().unwrap(),
                range("00000001", "00000001"),
                b"",
                ContentAead::Aes256Gcm,
                EncryptionScope::Data,
            )
            .unwrap_err()
            .to_string()
            .contains("password must not be empty")
        );
        assert!(
            change_encryption_for_commits(
                archive.to_str().unwrap(),
                range("00000001", "00000001"),
                b"",
                ContentAead::Aes256Gcm,
                EncryptionScope::Data,
            )
            .is_err()
        );
        assert!(
            decrypt_archive_commits(archive.to_str().unwrap(), range("invalid", "00000001"))
                .unwrap_err()
                .to_string()
                .contains("exactly 8 hexadecimal digits")
        );

        assert!(
            update_commit_details(
                archive.to_str().unwrap(),
                "00000001",
                crate::operations::CommitDetailsUpdate {
                    name: crate::operations::CommitField::Unchanged,
                    description: crate::operations::CommitField::Unchanged,
                },
                &passwords,
            )
            .unwrap_err()
            .to_string()
            .contains("nothing to change")
        );
        assert!(
            update_commit_details(
                archive.to_str().unwrap(),
                "00000001",
                crate::operations::CommitDetailsUpdate {
                    name: crate::operations::CommitField::Set("invalid name"),
                    description: crate::operations::CommitField::Unchanged,
                },
                &passwords,
            )
            .is_err()
        );
    }
}
