use super::common::*;
use super::remove::append_header_only_commit;
use crate::{CommitValidationLimits, LogicalHeader, MetadataType};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::Path;

/// Keys starting with this prefix are reserved for the library.
pub const RESERVED_KEY_PREFIX: &str = "zar.";
/// Marks a custom key as removed by a later commit.
const REMOVED_KEY_PREFIX: &str = "zar.removed.";

/// Applies the custom metadata of one commit onto `target`, later commits winning.
/// Removal markers are kept so that they still hide keys set in earlier commits.
pub(crate) fn merge_custom_metadata(
    target: &mut HashMap<String, MetadataType>,
    source: &HashMap<String, MetadataType>,
) {
    for (key, value) in source {
        if let Some(removed) = key.strip_prefix(REMOVED_KEY_PREFIX) {
            target.remove(removed);
            target.insert(key.clone(), value.clone());
        } else if !key.starts_with(RESERVED_KEY_PREFIX) {
            target.remove(&format!("{REMOVED_KEY_PREFIX}{key}"));
            target.insert(key.clone(), value.clone());
        }
    }
}

/// Returns the effective custom metadata of an archive (all commits folded in order).
pub fn read_custom_metadata(
    archive: &str,
) -> Result<BTreeMap<String, MetadataType>, Box<dyn std::error::Error>> {
    let mut merged = HashMap::new();
    merge_archive_metadata(archive, &mut merged)?;
    Ok(visible_metadata(merged))
}

/// Returns effective custom metadata after applying an overlay to a base archive.
pub fn read_custom_metadata_with_overlay(
    base: &str,
    overlay: &str,
) -> Result<BTreeMap<String, MetadataType>, Box<dyn std::error::Error>> {
    let mut merged = HashMap::new();
    merge_archive_metadata(base, &mut merged)?;
    merge_archive_metadata(overlay, &mut merged)?;
    Ok(visible_metadata(merged))
}

fn merge_archive_metadata(
    archive: &str,
    merged: &mut HashMap<String, MetadataType>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open(archive)?;
    let limits = CommitValidationLimits::default();
    let mut header_offset = read_first_header_offset(&mut input)?;
    let empty_passwords = PasswordSet::default();
    while header_offset != 0 {
        let (_, _, next_header_offset) = read_commit_at_offset(&mut input, header_offset, limits)?;
        input.seek(SeekFrom::Start(header_offset))?;
        if let Ok((validated, _)) = read_header_with_passwords(&mut input, limits, &empty_passwords)
            && let Some(header) = &validated.logical_header
        {
            merge_custom_metadata(merged, &header.metadata);
        }
        header_offset = next_header_offset;
    }
    Ok(())
}

fn visible_metadata(merged: HashMap<String, MetadataType>) -> BTreeMap<String, MetadataType> {
    merged
        .into_iter()
        .filter(|(key, _)| !key.starts_with(RESERVED_KEY_PREFIX))
        .collect()
}

/// Parses `text` as an integer, then a float, and otherwise keeps it as a string.
pub fn parse_metadata_value(text: &str) -> MetadataType {
    if let Ok(value) = text.parse::<i64>() {
        MetadataType::I64(value)
    } else if let Ok(value) = text.parse::<f64>()
        && value.is_finite()
    {
        MetadataType::F64(value)
    } else {
        MetadataType::String(text.to_owned())
    }
}

pub fn format_metadata_value(value: &MetadataType) -> String {
    match value {
        MetadataType::String(text) => text.clone(),
        MetadataType::I64(number) => number.to_string(),
        MetadataType::F64(number) => number.to_string(),
    }
}

/// Appends a commit without file changes that sets and/or removes custom metadata keys.
pub fn update_custom_metadata(
    archive: &str,
    set: &[(String, MetadataType)],
    remove: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let current = read_custom_metadata(archive)?;
    update_custom_metadata_with_current(archive, set, remove, &current)
}

/// Builds an unencrypted custom metadata update on a bounded archive snapshot.
///
/// Existing history is retained. Encrypted archives and outputs exceeding
/// `max_archive_bytes` are rejected.
pub fn update_custom_metadata_from_bytes_with_limits(
    bytes: &[u8],
    set: &[(String, MetadataType)],
    remove: &[String],
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if bytes.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    let current = super::read_selected_custom_metadata_from_reader_with_limits(
        &mut std::io::Cursor::new(bytes),
        super::CommitSelection::default(),
        &PasswordSet::default(),
        limits,
    )?;
    let metadata = build_custom_metadata_update(set, remove, &current)?;
    let logical = LogicalHeader::new(Vec::new()).with_metadata(metadata);
    super::remove::append_header_to_bytes_with_limits(bytes, logical, limits, max_archive_bytes)
}

/// Builds a bounded metadata update using passwords for the existing history.
/// Encrypted history requires an explicitly encrypted new commit.
#[allow(
    clippy::too_many_arguments,
    reason = "matches the bounded mutation APIs"
)]
pub fn update_custom_metadata_from_bytes_with_passwords_and_limits(
    bytes: &[u8],
    set: &[(String, MetadataType)],
    remove: &[String],
    passwords: &PasswordSet,
    encryption: Option<(&[u8], crate::ContentAead, crate::EncryptionScope)>,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    update_custom_metadata_from_bytes_with_passwords_limits_and_progress(
        bytes,
        set,
        remove,
        passwords,
        encryption,
        limits,
        max_archive_bytes,
        password_work,
        None,
    )
}

/// Builds a bounded metadata update with read progress and cooperative cancellation.
#[allow(clippy::too_many_arguments)]
pub fn update_custom_metadata_from_bytes_with_passwords_limits_and_progress(
    bytes: &[u8],
    set: &[(String, MetadataType)],
    remove: &[String],
    passwords: &PasswordSet,
    encryption: Option<(&[u8], crate::ContentAead, crate::EncryptionScope)>,
    limits: super::ArchiveListingLimits,
    max_archive_bytes: u64,
    password_work: super::PasswordWorkLimits,
    progress: Option<&dyn super::Progress>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if bytes.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".into());
    }
    let mut cursor = std::io::Cursor::new(bytes);
    let mut reader = super::ProgressReader::new(&mut cursor, progress);
    reader.check_cancelled()?;
    super::validate_archive_password_work(
        &mut reader,
        limits.validation,
        limits.max_commits,
        password_work,
    )?;
    reader.seek(std::io::SeekFrom::Start(0))?;
    let current = super::read_selected_custom_metadata_from_reader_with_limits(
        &mut reader,
        super::CommitSelection::default(),
        passwords,
        limits,
    )?;
    let metadata = build_custom_metadata_update(set, remove, &current)?;
    let logical = LogicalHeader::new(Vec::new()).with_metadata(metadata);
    super::remove::append_header_to_bytes_with_progress(
        bytes,
        logical,
        passwords,
        encryption,
        limits,
        max_archive_bytes,
        progress,
    )
}

/// Appends a metadata change to an overlay, validating against the combined state.
pub fn update_overlay_custom_metadata(
    base: &str,
    overlay: &str,
    set: &[(String, MetadataType)],
    remove: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    ensure_archive_unencrypted(Path::new(base))?;
    let current = read_custom_metadata_with_overlay(base, overlay)?;
    update_custom_metadata_with_current(overlay, set, remove, &current)
}

fn update_custom_metadata_with_current(
    archive: &str,
    set: &[(String, MetadataType)],
    remove: &[String],
    current: &BTreeMap<String, MetadataType>,
) -> Result<(), Box<dyn std::error::Error>> {
    let archive_path = Path::new(archive);
    ensure_archive_unencrypted(archive_path)?;
    let header_metadata = build_custom_metadata_update(set, remove, current)?;
    let header_bytes = LogicalHeader::new(Vec::new())
        .with_metadata(header_metadata)
        .encode()?;
    append_header_only_commit(archive_path, &header_bytes)
}

fn build_custom_metadata_update(
    set: &[(String, MetadataType)],
    remove: &[String],
    current: &BTreeMap<String, MetadataType>,
) -> Result<HashMap<String, MetadataType>, Box<dyn std::error::Error>> {
    if set.is_empty() && remove.is_empty() {
        return Err("nothing to change".into());
    }
    let mut header_metadata = HashMap::new();
    for (key, value) in set {
        validate_key(key)?;
        if let MetadataType::String(text) = value
            && text.chars().count() > 1024
        {
            return Err(format!("metadata value for `{key}` exceeds 1024 characters").into());
        }
        if remove.contains(key) {
            return Err(format!("key `{key}` is both set and removed").into());
        }
        if header_metadata.insert(key.clone(), value.clone()).is_some() {
            return Err(format!("key `{key}` is set more than once").into());
        }
    }
    for key in remove {
        if !current.contains_key(key) {
            return Err(format!("metadata key not found: {key}").into());
        }
        header_metadata.insert(format!("{REMOVED_KEY_PREFIX}{key}"), MetadataType::I64(1));
    }
    header_metadata.extend(commit_metadata(None)?);
    Ok(header_metadata)
}

fn validate_key(key: &str) -> Result<(), Box<dyn std::error::Error>> {
    if key.is_empty() {
        return Err("metadata key must not be empty".into());
    }
    if key.starts_with(RESERVED_KEY_PREFIX) {
        return Err(format!("metadata keys must not start with `{RESERVED_KEY_PREFIX}`").into());
    }
    if key.len() > 64
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
    {
        return Err(
            "metadata keys must contain at most 64 ASCII letters, digits, underscores, or periods"
                .into(),
        );
    }
    Ok(())
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::*;

    #[test]
    fn bounded_metadata_update_preserves_history_and_data() {
        use super::super::{
            ArchiveListingLimits, CommitSelection, EncodingOptions, FilterSet, StreamInput,
        };
        let limits = ArchiveListingLimits {
            validation: CommitValidationLimits::default(),
            max_commits: 10,
            max_total_header_size: 4 * 1024 * 1024,
        };
        let mut content = std::io::Cursor::new(b"content".to_vec());
        let mut archive = std::io::Cursor::new(Vec::new());
        super::super::create_archive_from_readers(
            &mut archive,
            &mut [StreamInput {
                path: "file.txt",
                reader: &mut content,
            }],
            EncodingOptions::default(),
            None,
        )
        .unwrap();
        let first = update_custom_metadata_from_bytes_with_limits(
            archive.get_ref(),
            &[
                ("author".into(), MetadataType::String("first".into())),
                ("version".into(), MetadataType::I64(1)),
            ],
            &[],
            limits,
            1024 * 1024,
        )
        .unwrap();
        let second = update_custom_metadata_from_bytes_with_limits(
            &first,
            &[("version".into(), MetadataType::I64(2))],
            &["author".into()],
            limits,
            1024 * 1024,
        )
        .unwrap();
        let read = |selection| {
            super::super::read_selected_custom_metadata_from_reader_with_limits(
                &mut std::io::Cursor::new(&second),
                selection,
                &PasswordSet::default(),
                limits,
            )
            .unwrap()
        };
        assert_eq!(
            read(CommitSelection::default()),
            BTreeMap::from([("version".into(), MetadataType::I64(2))])
        );
        assert_eq!(
            read(CommitSelection {
                to: Some("00000002"),
                ..Default::default()
            })["author"],
            MetadataType::String("first".into())
        );
        let files = super::super::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&second),
            CommitSelection::default(),
            &PasswordSet::default(),
            &FilterSet::default(),
            limits,
            1024,
        )
        .unwrap();
        assert_eq!(files["file.txt"], b"content");
        assert!(
            update_custom_metadata_from_bytes_with_limits(
                &first,
                &[("zar.invalid".into(), MetadataType::I64(1))],
                &[],
                limits,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            update_custom_metadata_from_bytes_with_limits(
                &first,
                &[],
                &["missing".into()],
                limits,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            update_custom_metadata_from_bytes_with_limits(
                &first,
                &[("version".into(), MetadataType::I64(2))],
                &[],
                limits,
                first.len() as u64
            )
            .is_err()
        );
        let mut secret = std::io::Cursor::new(b"secret".to_vec());
        let mut encrypted = std::io::Cursor::new(Vec::new());
        super::super::create_archive_from_readers(
            &mut encrypted,
            &mut [StreamInput {
                path: "secret.txt",
                reader: &mut secret,
            }],
            EncodingOptions::default(),
            Some(super::super::StreamEncryption {
                password: b"password",
                algorithm: crate::ContentAead::Aes256Gcm,
                scope: crate::EncryptionScope::Data,
            }),
        )
        .unwrap();
        assert!(
            update_custom_metadata_from_bytes_with_limits(
                encrypted.get_ref(),
                &[("version".into(), MetadataType::I64(1))],
                &[],
                limits,
                1024 * 1024
            )
            .is_err()
        );
    }

    #[test]
    fn validates_metadata_keys_and_string_values() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"data").unwrap();
        let archive = archive.to_str().unwrap();
        super::super::create_archive(archive, &[input]).unwrap();
        let set = |key: String, value: String| {
            update_custom_metadata(archive, &[(key, MetadataType::String(value))], &[])
        };
        assert!(set("a".repeat(64), "é".repeat(1024)).is_ok());
        let before = std::fs::read(archive).unwrap();
        assert!(set("a".repeat(65), String::new()).is_err());
        assert!(set("invalid-key".into(), String::new()).is_err());
        assert!(set("unicodeé".into(), String::new()).is_err());
        assert!(set("valid".into(), "x".repeat(1025)).is_err());
        assert_eq!(std::fs::read(archive).unwrap(), before);
    }

    #[test]
    fn metadata_updates_validate_reserved_duplicate_and_removal_cases() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"data").unwrap();
        let archive = archive.to_str().unwrap();
        super::super::create_archive(archive, &[input]).unwrap();
        for key in ["", "zar.internal", "invalid-key", "nonasciié"] {
            assert!(
                update_custom_metadata(archive, &[(key.to_owned(), MetadataType::I64(1))], &[])
                    .is_err(),
                "{key:?}"
            );
        }
        assert!(
            update_custom_metadata(
                archive,
                &[
                    ("duplicate".into(), MetadataType::I64(1)),
                    ("duplicate".into(), MetadataType::I64(2)),
                ],
                &[]
            )
            .is_err()
        );
        assert!(
            update_custom_metadata(
                archive,
                &[("overlap".into(), MetadataType::I64(1))],
                &["overlap".to_owned()]
            )
            .is_err()
        );
        assert!(update_custom_metadata(archive, &[], &["missing".to_owned()]).is_err());
        assert!(update_custom_metadata(archive, &[], &[]).is_err());
        assert_eq!(parse_metadata_value("42"), MetadataType::I64(42));
        assert_eq!(parse_metadata_value("1.25"), MetadataType::F64(1.25));
        assert_eq!(
            parse_metadata_value("NaN"),
            MetadataType::String("NaN".into())
        );
        assert_eq!(format_metadata_value(&MetadataType::I64(-2)), "-2");
        assert_eq!(format_metadata_value(&MetadataType::F64(1.5)), "1.5");
    }

    #[test]
    fn custom_metadata_merge_applies_removals_and_keeps_reserved_keys_hidden() {
        let mut target = HashMap::from([
            ("custom".to_owned(), MetadataType::String("old".into())),
            (
                "zar.commit.name".to_owned(),
                MetadataType::String("hidden".into()),
            ),
        ]);
        let source = HashMap::from([
            ("zar.removed.custom".to_owned(), MetadataType::I64(1)),
            (
                "zar.commit.name".to_owned(),
                MetadataType::String("new".into()),
            ),
            ("other".to_owned(), MetadataType::String("visible".into())),
        ]);
        merge_custom_metadata(&mut target, &source);
        assert!(!target.contains_key("custom"));
        assert_eq!(
            visible_metadata(target),
            BTreeMap::from([("other".to_owned(), MetadataType::String("visible".into()))])
        );
    }
}
