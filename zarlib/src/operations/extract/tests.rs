//! Tests for archive extraction.

use super::*;
use std::fs::OpenOptions;

#[cfg(unix)]
#[test]
fn special_entry_timestamps_do_not_follow_symlinks() {
    use std::os::unix::fs::symlink;
    use std::time::{Duration, UNIX_EPOCH};

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("target");
    let link = dir.path().join("link");
    std::fs::write(&file, b"target").unwrap();
    symlink("target", &link).unwrap();
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    let metadata = entry_date_metadata(
        &ArchivePath::new("link").unwrap(),
        Some(1_600_000_000_123),
        None,
        Some(1_500_000_000_456),
    );
    restore_special_timestamps(dir.path(), &link, Some(&metadata), None).unwrap();
    let link_metadata = std::fs::symlink_metadata(&link).unwrap();
    assert_eq!(
        link_metadata.modified().unwrap(),
        UNIX_EPOCH + Duration::from_millis(1_600_000_000_123)
    );
    assert_eq!(
        link_metadata.accessed().unwrap(),
        UNIX_EPOCH + Duration::from_millis(1_500_000_000_456)
    );
    assert_eq!(std::fs::metadata(file).unwrap().modified().unwrap(), before);
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn unsupported_creation_time_warns_and_other_times_are_restored() {
    #[derive(Default)]
    struct Warnings(std::sync::Mutex<Vec<String>>);
    impl Progress for Warnings {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn warning(&self, message: &str) {
            self.0.lock().unwrap().push(message.to_owned());
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("file");
    std::fs::write(&target, b"test").unwrap();
    let file = File::open(&target).unwrap();
    let mut metadata = entry_date_metadata(
        &ArchivePath::new("file").unwrap(),
        Some(-1_500),
        Some(1_600_000_000_000),
        None,
    );
    metadata.platform = "another-platform".to_owned();
    let warnings = Warnings::default();
    restore_file_timestamps(&file, Some(&metadata), &target, Some(&warnings)).unwrap();
    assert_eq!(
        file.metadata().unwrap().modified().unwrap(),
        std::time::UNIX_EPOCH - std::time::Duration::from_millis(1_500)
    );
    assert_eq!(warnings.0.lock().unwrap().len(), 1);
    assert!(warnings.0.lock().unwrap()[0].contains("creation time"));
}

#[cfg(any(windows, target_vendor = "apple"))]
#[test]
fn creation_time_is_restored_for_files() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("file");
    std::fs::write(&target, b"test").unwrap();
    let file = OpenOptions::new().write(true).open(&target).unwrap();
    let metadata = entry_date_metadata(
        &ArchivePath::new("file").unwrap(),
        Some(1_600_000_100_000),
        Some(1_600_000_000_000),
        None,
    );
    restore_file_timestamps(&file, Some(&metadata), &target, None).unwrap();
    let restored = file.metadata().unwrap();
    assert_eq!(
        restored.created().unwrap(),
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000)
    );
    assert_eq!(
        restored.modified().unwrap(),
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_100)
    );
}

#[cfg(unix)]
#[test]
fn foreign_metadata_is_skipped_with_warnings() {
    use std::os::unix::fs::PermissionsExt;

    #[derive(Default)]
    struct WarningProgress(std::sync::Mutex<Vec<String>>);
    impl Progress for WarningProgress {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn warning(&self, message: &str) {
            self.0.lock().unwrap().push(message.to_owned());
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("file");
    std::fs::write(&target, b"content").unwrap();
    let original_mode = std::fs::metadata(&target).unwrap().permissions().mode();
    let file = File::open(&target).unwrap();
    let metadata = EntryMetadata {
        path: ArchivePath::new("file").unwrap(),
        platform: "foreign-platform".to_owned(),
        owner: None,
        owner_name: None,
        group: None,
        group_name: None,
        permissions: Some(0),
        modified_unix_millis: None,
        created_unix_millis: None,
        accessed_unix_millis: None,
    };
    let progress = WarningProgress::default();
    apply_metadata(&file, Some(&metadata), &target, Some(&progress)).unwrap();
    apply_special_metadata(&target, Some(&metadata), true, Some(&progress)).unwrap();
    let warnings = progress.0.lock().unwrap();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings
            .iter()
            .all(|warning| warning.contains("foreign-platform"))
    );
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode(),
        original_mode
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"content");
}

#[cfg(unix)]
#[test]
fn special_entry_creation_handles_existing_directories_and_rejects_escape() {
    use std::os::unix::fs::FileTypeExt;

    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path();
    let target = destination.join("existing");
    std::fs::create_dir(&target).unwrap();
    let error = create_special_entry(
        destination,
        &target,
        &ExtractedKind::NamedPipe,
        ExistingPolicy::Error,
    )
    .unwrap_err();
    assert_eq!(
        error.downcast_ref::<io::Error>().unwrap().kind(),
        io::ErrorKind::AlreadyExists
    );
    create_special_entry(
        destination,
        &target,
        &ExtractedKind::NamedPipe,
        ExistingPolicy::Overwrite,
    )
    .unwrap();
    assert!(
        std::fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_fifo()
    );
    let socket_target = destination.join("archived.sock");
    create_special_entry(
        destination,
        &socket_target,
        &ExtractedKind::UnixSocket,
        ExistingPolicy::Error,
    )
    .unwrap();
    assert!(
        std::fs::symlink_metadata(&socket_target)
            .unwrap()
            .file_type()
            .is_socket()
    );
    let error = create_special_entry(
        destination,
        &destination.join("escape"),
        &ExtractedKind::Symlink("../outside".into()),
        ExistingPolicy::Error,
    )
    .unwrap_err();
    assert!(error.to_string().contains("outside") || error.to_string().contains("escape"));
    assert!(!destination.join("escape").exists());
}

#[test]
fn cached_headers_preserve_references_and_still_validate_selected_data() {
    for to in [None, Some("00000001")] {
        for corrupt_data in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let input = directory.path().join("input.txt");
            let archive = directory.path().join("archive.zar");
            let contents = b"contents from the original commit";
            std::fs::write(&input, contents).unwrap();
            let archive_name = archive.to_str().unwrap();
            crate::operations::create_archive(archive_name, &[input]).unwrap();
            crate::operations::rename_archive_entry(
                archive_name,
                &ArchivePath::new("input.txt").unwrap(),
                &ArchivePath::new("renamed.txt").unwrap(),
            )
            .unwrap();
            let path = if to.is_some() {
                "input.txt"
            } else {
                "renamed.txt"
            };
            let filters =
                FilterSet::from_patterns(&[path.to_owned()], &[], &[], &[], &[] as &[PathBuf])
                    .unwrap();
            let passwords = PasswordSet::default();
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&archive)
                .unwrap();
            let headers = load_extraction_headers(&mut file, to, &passwords, None).unwrap();
            let expected_toc = headers.toc.clone();
            let data_start = headers.commits[0].data_start;
            let header_offset =
                data_start + headers.commits[0].validated.commit_header.data_section_size;
            // Preparation must use its validated snapshot, not reread this header.
            file.seek(SeekFrom::Start(header_offset)).unwrap();
            file.write_all(&[0]).unwrap();
            if corrupt_data {
                file.seek(SeekFrom::Start(data_start + 12)).unwrap();
                let mut byte = [0];
                file.read_exact(&mut byte).unwrap();
                file.seek(SeekFrom::Start(data_start + 12)).unwrap();
                file.write_all(&[byte[0] ^ 1]).unwrap();
            }
            drop(file);
            let state = load_extraction_state_impl(
                archive_name,
                to,
                &passwords,
                None,
                Some(&filters),
                Some(headers),
                false,
                None,
            );
            if corrupt_data {
                assert!(state.is_err());
            } else {
                let (toc, sources, _) = state.unwrap();
                assert_eq!(toc, expected_toc);
                assert_eq!(sources.len(), 1);
                let entry = &sources[&ArchivePath::new(path).unwrap()].entry;
                assert_eq!(entry.source_commit.is_some(), to.is_none());
                let output = directory.path().join("output.txt");
                extract_single_file_from_state(archive_name, path, &output, &toc, &sources, true)
                    .unwrap();
                assert_eq!(std::fs::read(output).unwrap(), contents);
            }
        }
    }
}

#[test]
fn prepared_extraction_honors_cancellation() {
    struct Cancelled;
    impl Progress for Cancelled {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            true
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    std::fs::write(&archive, b"archive").unwrap();
    let result = PreparedExtraction::new_with_progress(
        archive.to_str().unwrap(),
        None,
        &PasswordSet::default(),
        Some(&Cancelled),
    );
    assert!(result.unwrap_err().to_string().contains("cancelled"));
}

#[test]
fn prepared_extraction_rejects_archive_changes() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"original").unwrap();
    super::super::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let prepared =
        PreparedExtraction::new(archive.to_str().unwrap(), None, &PasswordSet::default()).unwrap();
    let output = directory.path().join("single.txt");
    prepared.extract_single_file("input.txt", &output).unwrap();
    assert_eq!(std::fs::read(output).unwrap(), b"original");

    std::fs::write(&archive, b"changed archive").unwrap();
    assert!(
        prepared
            .extract_single_file("input.txt", &directory.path().join("changed.txt"))
            .is_err()
    );

    let destination = directory.path().join("extracted");
    let options = ExtractionOptions {
        dry_run: false,
        to: None,
        collision_policy: CollisionPolicy::Error,
        existing_policy: ExistingPolicy::Error,
        restore_metadata: false,
        restore_symlinks: false,
        allow_external_link_targets: false,
        restore_devices: false,
        strip_top_level: false,
    };
    assert!(
        prepared
            .extract(&destination, options, None, &FilterSet::default())
            .is_err()
    );
}

#[test]
fn prepared_extraction_rejects_modification_time_change() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"original").unwrap();
    super::super::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let prepared =
        PreparedExtraction::new(archive.to_str().unwrap(), None, &PasswordSet::default()).unwrap();
    let modified = std::fs::metadata(&archive).unwrap().modified().unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&archive)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new().set_modified(modified + std::time::Duration::from_secs(2)),
        )
        .unwrap();
    assert!(
        prepared
            .extract_single_file("input.txt", &directory.path().join("output.txt"))
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn prepared_extraction_rejects_same_size_replacement_with_same_mtime() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    let replacement = directory.path().join("replacement.zar");
    std::fs::write(&input, b"original").unwrap();
    super::super::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let prepared =
        PreparedExtraction::new(archive.to_str().unwrap(), None, &PasswordSet::default()).unwrap();
    let metadata = std::fs::metadata(&archive).unwrap();
    std::fs::copy(&archive, &replacement).unwrap();
    OpenOptions::new()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
        .unwrap();
    std::fs::rename(&replacement, &archive).unwrap();
    let new_metadata = std::fs::metadata(&archive).unwrap();
    assert_eq!(new_metadata.len(), metadata.len());
    assert_eq!(
        new_metadata.modified().unwrap(),
        metadata.modified().unwrap()
    );
    let error = prepared.read_file_range("input.txt", 0, 8).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("archive changed since validation")
    );
}

#[cfg(unix)]
#[test]
fn destination_directory_creation_refuses_symlink() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let actual = directory.path().join("actual");
    let link = directory.path().join("link");
    std::fs::create_dir(&actual).unwrap();
    symlink(&actual, &link).unwrap();
    let error = create_destination_directory(&link).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("refusing destination symlink"));
    assert!(std::fs::read_dir(actual).unwrap().next().is_none());
}

#[test]
fn special_targets_reject_links_outside_extraction_root() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("destination");
    let target = destination.join("nested/link");
    for safe in ["file", "./file", "../sibling"] {
        let source = ExtractedSource::symlink(safe.to_owned(), None);
        validate_special_target(&target, &destination, &source.kind).unwrap();
    }
    for unsafe_target in ["../../escape", "/absolute"] {
        let source = ExtractedSource::symlink(unsafe_target.to_owned(), None);
        assert!(validate_special_target(&target, &destination, &source.kind).is_err());
    }
    assert!(
        validate_special_target(
            &directory.path().join("outside/link"),
            &destination,
            &ExtractedSource::symlink("file".to_owned(), None).kind,
        )
        .is_err()
    );
    for source in [
        ExtractedSource::named_pipe(None),
        ExtractedSource::device(DeviceKind::Character, 1, 2, None),
    ] {
        validate_special_target(&target, &destination, &source.kind).unwrap();
    }
}

#[test]
fn windows_reparse_targets_require_explicit_external_target_opt_in() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("destination");
    let target_path = destination.join("link");
    let encode_target = |target: &str| {
        let words = target.encode_utf16().collect::<Vec<_>>();
        let length = (words.len() * 2) as u16;
        let mut data = Vec::new();
        data.extend_from_slice(&0_u16.to_le_bytes());
        data.extend_from_slice(&length.to_le_bytes());
        data.extend_from_slice(&length.to_le_bytes());
        data.extend_from_slice(&length.to_le_bytes());
        data.extend_from_slice(&1_u32.to_le_bytes());
        for word in words.iter().copied().chain(words.iter().copied()) {
            data.extend_from_slice(&word.to_le_bytes());
        }
        data
    };
    for unsafe_target in [r"..\..\escape", r"\??\C:\outside"] {
        let data = encode_target(unsafe_target);
        let source = ExtractedSource::windows_reparse_point(
            crate::windows_reparse::SYMLINK_TAG,
            data.clone(),
            false,
            false,
            None,
        );
        assert!(
            validate_special_target(&target_path, &destination, &source.kind).is_err(),
            "expected {unsafe_target} to be rejected by default"
        );
        let allowed = ExtractedSource::windows_reparse_point(
            crate::windows_reparse::SYMLINK_TAG,
            data,
            false,
            true,
            None,
        );
        validate_special_target(&target_path, &destination, &allowed.kind).unwrap();
    }
}

#[test]
fn block_validation_enforces_size_limits_and_encryption_keys() {
    let header = CommitHeader::new(0, [1; 4], 0, 64).unwrap();
    let limits = CommitValidationLimits::default();
    let small_limits = CommitValidationLimits {
        max_uncompressed_block_size: 4,
        ..limits
    };
    let stored = BlockFrame::from_stored(1, b"plain text").unwrap();
    assert!(
        validate_extraction_frame(0, stored.clone(), &header, None, None, small_limits, None)
            .is_err()
    );
    let (_, block) =
        validate_extraction_frame(0, stored, &header, None, None, limits, None).unwrap();
    assert_eq!(block.uncompressed_size, 10);

    let contents = vec![b'x'; 1024];
    let compressed = BlockFrame::from_uncompressed(2, &contents, 3).unwrap();
    assert_eq!(compressed.flags & crate::BLOCK_FLAG_UNCOMPRESSED, 0);
    assert!(
        validate_extraction_frame(
            0,
            compressed.clone(),
            &header,
            None,
            None,
            small_limits,
            None,
        )
        .is_err()
    );
    let (_, block) =
        validate_extraction_frame(0, compressed, &header, None, None, limits, None).unwrap();
    assert_eq!(block.uncompressed_size, contents.len());

    let key = Zeroizing::new([7; DEK_SIZE]);
    let algorithm = ContentAead::Aes256Gcm;
    let encrypted =
        BlockFrame::from_uncompressed_encrypted(3, &contents, 3, &header, &key, algorithm).unwrap();
    assert!(
        validate_extraction_frame(0, encrypted.clone(), &header, None, None, limits, None).is_err()
    );
    let wrong_key = Zeroizing::new([8; DEK_SIZE]);
    assert!(
        validate_extraction_frame(
            0,
            encrypted.clone(),
            &header,
            Some(algorithm),
            Some(&wrong_key),
            limits,
            None,
        )
        .is_err()
    );
    let (_, block) = validate_extraction_frame(
        0,
        encrypted.clone(),
        &header,
        Some(algorithm),
        Some(&key),
        limits,
        None,
    )
    .unwrap();
    let mut file = tempfile::tempfile().unwrap();
    encrypted.write_to(&mut file).unwrap();
    assert_eq!(
        decode_extraction_block(&mut file, &block).unwrap(),
        contents
    );
    let mut missing_algorithm = block.clone();
    missing_algorithm.algorithm = None;
    assert!(
        decode_extraction_block(&mut file, &missing_algorithm)
            .unwrap_err()
            .to_string()
            .contains("no content algorithm")
    );
    let mut missing_key = block;
    missing_key.dek = None;
    assert!(
        decode_extraction_block(&mut file, &missing_key)
            .unwrap_err()
            .to_string()
            .contains("not been unlocked")
    );
}

#[cfg(not(unix))]
#[test]
fn unsupported_special_entries_are_not_created() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("special");
    for kind in [
        ExtractedKind::Symlink("file".to_owned()),
        ExtractedKind::NamedPipe,
        ExtractedKind::Device {
            kind: DeviceKind::Block,
            major: 1,
            minor: 2,
        },
    ] {
        assert!(
            create_special_entry(directory.path(), &target, &kind, ExistingPolicy::Error).is_err()
        );
        assert!(!target.exists());
    }
}

#[cfg(windows)]
#[test]
fn windows_metadata_skips_foreign_platform_and_restores_readonly() {
    #[derive(Default)]
    struct WarningProgress(std::sync::Mutex<Vec<String>>);

    impl Progress for WarningProgress {
        fn message(&self, _: &str) {}

        fn advance(&self, _: u64) {}

        fn warning(&self, message: &str) {
            self.0.lock().unwrap().push(message.to_owned());
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("output");
    std::fs::write(&target, b"content").unwrap();
    let file = File::open(&target).unwrap();
    let mut metadata = EntryMetadata {
        path: ArchivePath::new("output").unwrap(),
        platform: "foreign-platform".to_owned(),
        owner: None,
        owner_name: None,
        group: None,
        group_name: None,
        permissions: Some(1),
        modified_unix_millis: None,
        created_unix_millis: None,
        accessed_unix_millis: None,
    };
    let progress = WarningProgress::default();
    apply_metadata(&file, Some(&metadata), &target, Some(&progress)).unwrap();
    apply_special_metadata(&target, Some(&metadata), true, Some(&progress)).unwrap();
    restore_directory_metadata(
        directory.path(),
        &[
            (directory.path().to_path_buf(), Some(metadata.clone())),
            (target.clone(), None),
        ],
        Some(&progress),
    )
    .unwrap();
    let warnings = progress.0.lock().unwrap();
    assert_eq!(warnings.len(), 3);
    assert!(
        warnings
            .iter()
            .all(|warning| warning.contains("foreign-platform"))
    );
    drop(warnings);
    assert!(!std::fs::metadata(&target).unwrap().permissions().readonly());
    assert!(
        !std::fs::metadata(directory.path())
            .unwrap()
            .permissions()
            .readonly()
    );

    metadata.platform = platform_identifier().to_owned();
    apply_special_metadata(&target, Some(&metadata), false, None).unwrap();
    apply_special_metadata(&target, None, true, None).unwrap();
    assert!(!std::fs::metadata(&target).unwrap().permissions().readonly());
    apply_special_metadata(&target, Some(&metadata), true, None).unwrap();
    assert!(std::fs::metadata(&target).unwrap().permissions().readonly());
    metadata.permissions = Some(0);
    apply_metadata(&file, Some(&metadata), &target, None).unwrap();
    assert!(!std::fs::metadata(&target).unwrap().permissions().readonly());
}

#[test]
fn regular_extraction_rejects_changed_sources_and_skips_existing_files() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("sample.bin");
    let archive = directory.path().join("sample.zar");
    std::fs::write(&input, b"sample file contents").unwrap();
    crate::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let archive_path = archive.to_str().unwrap();
    let (_, sources, _) = load_extraction_state(archive_path, None, None).unwrap();
    let source = &sources[&ArchivePath::new("sample.bin").unwrap()];
    assert!(!source.blocks.is_empty());
    assert!(source.entry.checksum.is_some());
    let output = directory.path().join("output.bin");
    let mut reader = ExtractionReader::open(archive_path, true).unwrap();

    let mut changed = source.clone();
    changed.blocks[0].uncompressed_size += 1;
    let error = extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        &changed,
        ExistingPolicy::Overwrite,
        false,
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("block changed"));

    reader.clear_block_cache();
    let mut changed = source.clone();
    changed.blocks[0].block_index += 1;
    let error = extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        &changed,
        ExistingPolicy::Overwrite,
        false,
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("block index changed"));

    let mut changed = source.clone();
    changed.entry.checksum = changed.entry.checksum.map(|checksum| checksum ^ 1);
    reader.validate_blocks = false;
    let error = extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        &changed,
        ExistingPolicy::Overwrite,
        false,
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("checksum mismatch"));
    reader.validate_blocks = true;

    let mut changed = source.clone();
    changed.blocks.clear();
    let error = extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        &changed,
        ExistingPolicy::Overwrite,
        false,
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("decoded size mismatch"));

    reader.clear_block_cache();
    let mut changed = source.clone();
    changed.entry.offset_in_block = Some(u32::MAX);
    let error = extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        &changed,
        ExistingPolicy::Overwrite,
        false,
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("packed file range"));

    std::fs::write(&output, b"keep existing").unwrap();
    extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        source,
        ExistingPolicy::Skip,
        false,
        None,
    )
    .unwrap();
    assert_eq!(std::fs::read(output).unwrap(), b"keep existing");
}

#[test]
fn extraction_reader_caches_decoded_blocks_by_offset() {
    let directory = tempfile::tempdir().unwrap();
    let archive_path = directory.path().join("archive.zar");
    let mut archive = File::create(&archive_path).unwrap();
    let frame = BlockFrame::from_stored(7, b"shared block").unwrap();
    let offset = archive.stream_position().unwrap();
    frame.write_to(&mut archive).unwrap();
    archive.flush().unwrap();

    let block = ExtractedBlock {
        offset,
        block_index: 7,
        encoded_size: frame.encoded_size().unwrap() as u64,
        uncompressed_size: b"shared block".len(),
        commit_header: CommitHeader::new(0, [1; 4], 0, 64).unwrap(),
        algorithm: None,
        dek: None,
    };
    let mut reader = ExtractionReader::open(archive_path.to_str().unwrap(), true).unwrap();
    let decoded = decode_extraction_block_with_validation(
        &mut reader.archive,
        &block,
        reader.validate_blocks,
    )
    .unwrap();
    reader
        .cache_decoded_block(block.offset, decoded, false)
        .unwrap();
    assert!(reader.block_cache.contains_key(&offset));
    assert_eq!(reader.block_cache.len(), 1);
    assert_eq!(reader.block_cache_bytes, b"shared block".len());
    assert_eq!(
        reader.block_cache.get(&offset).unwrap().contents.as_slice(),
        b"shared block"
    );
}

#[test]
fn extraction_reader_evicts_blocks_to_respect_worker_cache_limit() {
    let directory = tempfile::tempdir().unwrap();
    let archive_path = directory.path().join("archive.zar");
    let contents = vec![b'x'; 20 * 1024 * 1024];
    let first_frame = BlockFrame::from_stored(8, &contents).unwrap();
    let second_frame = BlockFrame::from_stored(9, &contents).unwrap();
    let mut archive = File::create(&archive_path).unwrap();
    let first_offset = archive.stream_position().unwrap();
    first_frame.write_to(&mut archive).unwrap();
    let second_offset = archive.stream_position().unwrap();
    second_frame.write_to(&mut archive).unwrap();
    archive.flush().unwrap();

    let make_block = |offset, block_index, frame: &BlockFrame| ExtractedBlock {
        offset,
        block_index,
        encoded_size: frame.encoded_size().unwrap() as u64,
        uncompressed_size: contents.len(),
        commit_header: CommitHeader::new(0, [2; 4], 0, 64).unwrap(),
        algorithm: None,
        dek: None,
    };
    let first = make_block(first_offset, 8, &first_frame);
    let second = make_block(second_offset, 9, &second_frame);
    let mut reader = ExtractionReader::open(archive_path.to_str().unwrap(), true).unwrap();
    for block in [&first, &second] {
        let decoded = decode_extraction_block_with_validation(
            &mut reader.archive,
            block,
            reader.validate_blocks,
        )
        .unwrap();
        reader
            .cache_decoded_block(block.offset, decoded, false)
            .unwrap();
    }
    assert!(!reader.block_cache.contains_key(&first_offset));
    assert!(reader.block_cache.contains_key(&second_offset));
    assert!(reader.block_cache_bytes <= MAX_WORKER_EXTRACTION_CACHE_BYTES);
}

#[test]
fn shared_cache_replacement_keeps_lru_accounting_consistent() {
    let cache = SharedBlockCache::new(16);
    let block = |size| SharedBlock {
        contents: vec![0; size],
        wipe: false,
        fully_decoded: true,
    };
    cache.insert(1, block(4));
    cache.insert(2, block(4));
    cache.insert(2, block(4));
    {
        let inner = cache.inner.lock().unwrap();
        assert_eq!(inner.bytes, 8);
        assert_eq!(inner.order.len(), inner.blocks.len());
        assert_eq!(inner.order.back(), Some(&2));
    }

    cache.insert(3, block(12));
    assert!(cache.get(1).is_none());
    assert!(cache.get(2).is_some());
    assert!(cache.get(3).is_some());
    let inner = cache.inner.lock().unwrap();
    assert_eq!(inner.bytes, 16);
    assert_eq!(inner.order.len(), inner.blocks.len());
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn extraction_group_chunking_bounds_duplicate_decoding() {
    let source = |block_size: usize, encrypted: bool| ExtractedSource {
        entry: FileEntry::new(block_size as u64, vec![0]).unwrap(),
        blocks: vec![ExtractedBlock {
            offset: 0,
            block_index: 0,
            encoded_size: 1,
            uncompressed_size: block_size,
            commit_header: CommitHeader::new(0, [0; 4], 0, 64).unwrap(),
            algorithm: None,
            dek: encrypted.then(|| Zeroizing::new([0; DEK_SIZE])),
        }],
        metadata: None,
        kind: ExtractedKind::File,
        hard_link_group: None,
    };
    let group = |block_size: usize, encrypted: bool| {
        (0..128)
            .map(|index| {
                (
                    PathBuf::from(format!("file-{index}")),
                    source(block_size, encrypted),
                )
            })
            .collect::<Vec<_>>()
    };

    let plain = group(4096, false);
    assert_eq!(extraction_group_chunk_size(&plain, 1), plain.len());
    assert_eq!(
        extraction_group_chunk_size(&plain[..MIN_GROUP_SPLIT_FILES - 1], 8),
        MIN_GROUP_SPLIT_FILES - 1
    );
    let plain_chunk = extraction_group_chunk_size(&plain, 8);
    assert!(plain_chunk < plain.len());
    let encrypted = group(4096, true);
    assert!(extraction_group_chunk_size(&encrypted, 8) >= plain_chunk);
    let huge = group(MAX_GROUP_DECODE_BYTES * 2, false);
    assert_eq!(extraction_group_chunk_size(&huge, 8), huge.len());
}

#[test]
fn packed_small_files_extract_correctly_in_parallel_groups() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let mut inputs = Vec::new();
    let mut expected = Vec::new();
    for index in 0..512 {
        let name = format!("file-{index:04}.txt");
        let contents = format!("value-{index}-").repeat(2).into_bytes();
        let input = directory.path().join(&name);
        std::fs::write(&input, &contents).unwrap();
        inputs.push(input);
        expected.push((name, contents));
    }
    crate::operations::create_archive_with_encoding(
        archive.to_str().unwrap(),
        &inputs,
        false,
        EncodingOptions {
            block_size: 64 * 1024,
            compression_level: 1,
        },
    )
    .unwrap();

    let destination = directory.path().join("output");
    extract_archive(archive.to_str().unwrap(), &destination, false).unwrap();
    for (name, contents) in expected {
        assert_eq!(std::fs::read(destination.join(name)).unwrap(), contents);
    }
}

#[test]
fn validation_cache_retains_decoded_blocks_and_enforces_identity() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.bin");
    let archive = directory.path().join("archive.zar");
    // Incompressible data is stored with BLOCK_FLAG_UNCOMPRESSED, which
    // validation can retain without any extra decoding work.
    let mut state = 0x1234_5678_9abc_def0_u64;
    let contents: Vec<u8> = (0..65_536)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    std::fs::write(&input, &contents).unwrap();
    crate::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

    let cache = std::sync::Arc::new(SharedBlockCache::new(SHARED_VALIDATION_CACHE_BYTES));
    let (_, sources, _) = load_extraction_state_impl(
        archive.to_str().unwrap(),
        None,
        &PasswordSet::default(),
        None,
        None,
        None,
        false,
        Some(cache.as_ref()),
    )
    .unwrap();
    let source = &sources[&ArchivePath::new("input.bin").unwrap()];
    assert_eq!(source.blocks.len(), 1);
    let shared = cache.get(source.blocks[0].offset).expect("block retained");
    assert!(shared.fully_decoded);
    assert!(!shared.wipe);
    assert_eq!(shared.contents, contents);

    // A reader over the unchanged archive trusts the retained block.
    let mut reader =
        ExtractionReader::open_with_shared_cache(archive.to_str().unwrap(), true, cache.clone())
            .unwrap();
    assert!(reader.shared_cache.is_some());
    let output = directory.path().join("output.bin");
    extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        source,
        ExistingPolicy::Error,
        false,
        None,
    )
    .unwrap();
    assert_eq!(std::fs::read(&output).unwrap(), contents);

    // Once the archive changes, the retained blocks are no longer trusted.
    let mut file = OpenOptions::new().append(true).open(&archive).unwrap();
    file.write_all(&[0]).unwrap();
    drop(file);
    let reader =
        ExtractionReader::open_with_shared_cache(archive.to_str().unwrap(), true, cache).unwrap();
    assert!(reader.shared_cache.is_none());
}

#[test]
fn encrypted_validation_cache_reuses_decrypted_payloads() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.bin");
    let archive = directory.path().join("archive.zar");
    let contents = vec![b'x'; 65_536];
    std::fs::write(&input, &contents).unwrap();
    let password = b"test password";
    crate::operations::create_archive_with_password(
        archive.to_str().unwrap(),
        &[input],
        false,
        EncodingOptions::default(),
        Some(password),
    )
    .unwrap();
    let passwords = PasswordSet::new(Some(password.to_vec()));

    let cache = std::sync::Arc::new(SharedBlockCache::new(SHARED_VALIDATION_CACHE_BYTES));
    let (_, sources, _) = load_extraction_state_impl(
        archive.to_str().unwrap(),
        None,
        &passwords,
        None,
        None,
        None,
        false,
        Some(cache.as_ref()),
    )
    .unwrap();
    let source = &sources[&ArchivePath::new("input.bin").unwrap()];
    assert_eq!(source.blocks.len(), 1);
    let shared = cache.get(source.blocks[0].offset).expect("block retained");
    assert!(shared.wipe);
    // Compressible data keeps its zstd frame header size, so validation
    // only decrypted the payload and extraction just decompresses it.
    assert!(!shared.fully_decoded);

    let mut reader =
        ExtractionReader::open_with_shared_cache(archive.to_str().unwrap(), true, cache).unwrap();
    assert!(reader.shared_cache.is_some());
    let output = directory.path().join("output.bin");
    extract_regular_file(
        &mut reader,
        directory.path(),
        &output,
        source,
        ExistingPolicy::Error,
        false,
        None,
    )
    .unwrap();
    assert_eq!(std::fs::read(&output).unwrap(), contents);

    // The public extraction path uses the same cache end to end.
    let destination = directory.path().join("full");
    extract_archive_with_passwords_progress_and_filters(
        archive.to_str().unwrap(),
        &destination,
        ExtractionOptions {
            dry_run: false,
            to: None,
            collision_policy: CollisionPolicy::Error,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: false,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        },
        &passwords,
        None,
        &FilterSet::default(),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(destination.join("input.bin")).unwrap(),
        contents
    );
}

#[test]
fn extraction_option_controls_output_block_checksum() {
    struct ChangeChecksum {
        archive: PathBuf,
        offset: u64,
    }

    impl Progress for ChangeChecksum {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn reset_phase(&self, message: &str, _: u64) {
            if message == "Extracting files" {
                let mut file = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&self.archive)
                    .unwrap();
                file.seek(SeekFrom::Start(self.offset + 12)).unwrap();
                let mut byte = [0];
                file.read_exact(&mut byte).unwrap();
                file.seek(SeekFrom::Start(self.offset + 12)).unwrap();
                file.write_all(&[byte[0] ^ 1]).unwrap();
            }
        }
    }

    for prepared in [false, true] {
        for validate in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let input = directory.path().join("input.txt");
            let archive = directory.path().join("archive.zar");
            std::fs::write(&input, b"sample contents").unwrap();
            crate::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
            let archive_path = archive.to_str().unwrap();
            let (_, sources, _) = load_extraction_state(archive_path, None, None).unwrap();
            let offset = sources[&ArchivePath::new("input.txt").unwrap()].blocks[0].offset;
            let state = prepared.then(|| {
                PreparedExtraction::new(archive_path, None, &PasswordSet::default()).unwrap()
            });
            let progress = ChangeChecksum {
                archive: archive.clone(),
                offset,
            };
            let destination = directory.path().join("output");
            let options = ExtractionOptions {
                dry_run: false,
                to: None,
                collision_policy: CollisionPolicy::Error,
                existing_policy: ExistingPolicy::Error,
                restore_metadata: false,
                restore_symlinks: false,
                allow_external_link_targets: false,
                restore_devices: false,
                strip_top_level: false,
            };
            let filters = FilterSet::default();
            let result = if let Some(state) = state {
                state.extract_with_block_validation(
                    &destination,
                    options,
                    Some(&progress),
                    &filters,
                    validate,
                )
            } else {
                extract_archive_with_validation_options(
                    archive_path,
                    &destination,
                    options,
                    &PasswordSet::default(),
                    Some(&progress),
                    &filters,
                    ExtractionFrameValidation {
                        skip_unselected: false,
                        validate_on_read: validate,
                    },
                )
            };
            if validate {
                assert!(result.is_err());
            } else {
                result.unwrap();
                assert_eq!(
                    std::fs::read(destination.join("input.txt")).unwrap(),
                    b"sample contents"
                );
            }
        }
    }
}

#[test]
fn single_block_references_reuse_decoded_data() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.bin");
    let archive = directory.path().join("archive.zar");
    let contents = vec![b'x'; 65_536];
    std::fs::write(&input, &contents).unwrap();
    crate::operations::create_archive_with_encoding(
        archive.to_str().unwrap(),
        &[input],
        false,
        EncodingOptions {
            block_size: 65_536,
            compression_level: 1,
        },
    )
    .unwrap();
    let (_, sources, _) = load_extraction_state(archive.to_str().unwrap(), None, None).unwrap();
    let source = &sources[&ArchivePath::new("input.bin").unwrap()];
    assert_eq!(source.blocks.len(), 1);
    assert!(source.entry.offset_in_block.is_none());
    let mut reader = ExtractionReader::open(archive.to_str().unwrap(), true).unwrap();
    let first = directory.path().join("first.bin");
    extract_regular_file(
        &mut reader,
        directory.path(),
        &first,
        source,
        ExistingPolicy::Error,
        false,
        None,
    )
    .unwrap();
    let mut writer = OpenOptions::new().write(true).open(&archive).unwrap();
    writer
        .seek(SeekFrom::Start(source.blocks[0].offset))
        .unwrap();
    writer.write_all(&[0]).unwrap();
    drop(writer);
    let second = directory.path().join("second.bin");
    extract_regular_file(
        &mut reader,
        directory.path(),
        &second,
        source,
        ExistingPolicy::Error,
        false,
        None,
    )
    .unwrap();
    assert_eq!(std::fs::read(first).unwrap(), contents);
    assert_eq!(std::fs::read(second).unwrap(), contents);
}

#[test]
fn extraction_reuses_single_block_for_multiple_files() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct CorruptAfterFirstRead {
        archive: PathBuf,
        offset: u64,
        extracting: AtomicBool,
        corrupted: AtomicBool,
    }

    impl Progress for CorruptAfterFirstRead {
        fn message(&self, _: &str) {}

        fn reset_phase(&self, message: &str, _: u64) {
            self.extracting
                .store(message == "Extracting files", Ordering::SeqCst);
        }

        fn advance(&self, amount: u64) {
            if self.extracting.load(Ordering::SeqCst)
                && amount == 3
                && !self.corrupted.swap(true, Ordering::SeqCst)
            {
                let mut file = OpenOptions::new().write(true).open(&self.archive).unwrap();
                file.seek(SeekFrom::Start(self.offset)).unwrap();
                file.write_all(&[0]).unwrap();
            }
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let inputs = ["first", "second", "third"].map(|name| {
        let path = directory.path().join(name);
        std::fs::write(&path, b"abc").unwrap();
        path
    });
    crate::operations::create_archive(archive.to_str().unwrap(), &inputs).unwrap();
    let (_, sources, _) = load_extraction_state(archive.to_str().unwrap(), None, None).unwrap();
    let blocks: Vec<_> = sources
        .values()
        .map(|source| {
            assert!(source.entry.offset_in_block.is_some());
            assert_eq!(source.blocks.len(), 1);
            source.blocks[0].offset
        })
        .collect();
    assert_eq!(blocks.len(), 3);
    assert!(blocks.iter().all(|offset| *offset == blocks[0]));
    let progress = CorruptAfterFirstRead {
        archive: archive.clone(),
        offset: blocks[0],
        extracting: AtomicBool::new(false),
        corrupted: AtomicBool::new(false),
    };
    let destination = directory.path().join("output");
    extract_archive_with_progress(
        archive.to_str().unwrap(),
        &destination,
        ExtractionOptions {
            dry_run: false,
            to: None,
            collision_policy: CollisionPolicy::Error,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: false,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        },
        None,
        Some(&progress),
    )
    .unwrap();
    assert!(progress.corrupted.load(Ordering::SeqCst));
    for name in ["first", "second", "third"] {
        assert_eq!(std::fs::read(destination.join(name)).unwrap(), b"abc");
    }
}

#[test]
fn extraction_summary_and_internal_error_helpers_cover_boundaries() {
    let mut toc = Toc::default();
    let path = |value| ArchivePath::new(value).unwrap();
    toc.apply_commit(&[
        TocChange::PutDirectory { path: path("dir") },
        TocChange::PutFile {
            path: path("empty"),
            entry: FileEntry::new(0, Vec::new()).unwrap(),
        },
        TocChange::PutFile {
            path: path("tiny"),
            entry: FileEntry::new(8, vec![0]).unwrap(),
        },
        TocChange::PutFile {
            path: path("small"),
            entry: FileEntry::new(9, vec![1]).unwrap(),
        },
        TocChange::PutFile {
            path: path("big"),
            entry: FileEntry::new(8 * 1024 * 1024, vec![2]).unwrap(),
        },
        TocChange::PutSymlink {
            path: path("link"),
            target: "target".to_owned(),
        },
        TocChange::PutWindowsReparsePoint {
            path: path("reparse"),
            tag: crate::windows_reparse::SYMLINK_TAG,
            data: crate::windows_reparse::payload_from_target(
                crate::windows_reparse::SYMLINK_TAG,
                "target",
            )
            .unwrap(),
            is_directory: false,
        },
        TocChange::PutNamedPipe { path: path("pipe") },
        TocChange::PutUnixSocket {
            path: path("socket"),
        },
        TocChange::PutDevice {
            path: path("device"),
            kind: DeviceKind::Character,
            major: 1,
            minor: 2,
        },
    ])
    .unwrap();
    let summary = summarize_toc(&toc, true, true).unwrap();
    assert_eq!(summary.empty_files, 1);
    assert_eq!(summary.tiny_files, 1);
    assert_eq!(summary.small_files, 1);
    assert_eq!(summary.big_files, 1);
    assert_eq!(summary.directories, 1);
    assert_eq!(summary.symlinks, 2);
    assert_eq!(summary.named_pipes, 1);
    assert_eq!(summary.other_special, 1);
    assert_eq!(summary.devices, 1);
    assert_eq!(summarize_toc(&toc, false, false).unwrap().symlinks, 0);

    let wrapped = ExtractionFailure::wrap(io::Error::other("wrapped"));
    assert_eq!(wrapped.to_string(), "wrapped");
    assert!(std::error::Error::source(&wrapped).is_some());
    let plain = ExtractionFailure::from_error("plain failure".into());
    assert_eq!(plain.to_string(), "plain failure");
    assert!(std::error::Error::source(&plain).is_none());
    let io_failure =
        ExtractionFailure::from_error(io::Error::new(io::ErrorKind::NotFound, "missing").into());
    assert!(std::error::Error::source(&io_failure).is_some());
    assert_eq!(escape_glob("a*[b]?{c}"), "a[*][[]b][?][{]c}");
}

#[test]
fn extraction_path_helpers_validate_ranges_and_preserve_policies() {
    assert_eq!(
        entry_block_range(&FileEntry::new(4, vec![1]).unwrap(), 1, 8).unwrap(),
        0..8
    );
    assert_eq!(
        entry_block_range(
            &FileEntry::new(3, vec![1]).unwrap().with_block_offset(2),
            1,
            8,
        )
        .unwrap(),
        2..5
    );
    assert!(
        entry_block_range(
            &FileEntry::new(3, vec![1]).unwrap().with_block_offset(2),
            2,
            8,
        )
        .is_err()
    );
    assert!(
        entry_block_range(
            &FileEntry::new(8, vec![1])
                .unwrap()
                .with_block_offset(u32::MAX),
            1,
            8,
        )
        .is_err()
    );
    assert_eq!(extraction_collision_key("A/File", true), "A/File");
    assert_eq!(extraction_collision_key("A/File", false), "a/file");
    let mut reserved = ["out/file (1).txt".to_owned()].into();
    assert_eq!(
        next_renamed_path(Path::new("out/file.txt"), &mut reserved, true),
        Path::new("out/file (2).txt")
    );
    assert_eq!(
        next_renamed_path(Path::new("out/README"), &mut reserved, true),
        Path::new("out/README (1)")
    );
    assert!(validate_interactive_policies(true, CollisionPolicy::Ask, ExistingPolicy::Ask).is_ok());

    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("destination");
    std::fs::create_dir(&destination).unwrap();
    let target = destination.join("file");
    std::fs::write(&target, b"original").unwrap();
    let mut output =
        create_extraction_file(&destination, &target, ExistingPolicy::Overwrite).unwrap();
    output.write_all(b"new").unwrap();
    drop(output);
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert!(create_extraction_file(&destination, &target, ExistingPolicy::Error).is_err());
    assert!(create_extraction_file(&destination, &target, ExistingPolicy::Skip).is_err());

    let source = ExtractedSource::symlink("target".to_owned(), None);
    assert!(
        validate_destination_paths(
            &destination,
            &[],
            &[(target.clone(), source.clone())],
            ExistingPolicy::Error,
        )
        .is_err()
    );
    std::fs::remove_file(&target).unwrap();
    assert!(
        validate_destination_paths(
            &directory.path().join("not-a-dir"),
            &[],
            &[],
            ExistingPolicy::Error,
        )
        .is_ok()
    );
    assert!(
        validate_destination_paths(
            &destination,
            &[],
            &[(target.clone(), source)],
            ExistingPolicy::Error,
        )
        .is_ok()
    );
}

#[cfg(unix)]
#[test]
fn path_validation_and_destination_walk_reject_escape_and_symlink_components() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("destination");
    let outside = directory.path().join("outside");
    std::fs::create_dir(&destination).unwrap();
    std::fs::create_dir(&outside).unwrap();
    for safe in ["file", "./file", "../neighbor/file"] {
        validate_link_target(safe, &destination, &destination.join("nested/link")).unwrap();
    }
    for unsafe_target in ["/absolute", "../../escape"] {
        assert!(
            validate_link_target(unsafe_target, &destination, &destination.join("link")).is_err()
        );
    }
    assert!(validate_link_target("file", &destination, &outside.join("link")).is_err());

    let link = destination.join("linked-dir");
    symlink(&outside, &link).unwrap();
    let error = open_destination_root(&link).unwrap_err();
    assert!(matches!(
        error.raw_os_error(),
        Some(libc::ELOOP | libc::ENOTDIR)
    ));
    assert!(open_parent_directory(&destination, &outside.join("file"), false).is_err());
    assert!(
        open_parent_directory_for_creation(&destination, &destination.join("nested/file")).is_ok()
    );

    let mut checked = HashSet::new();
    assert!(
        reject_symlink_components_cached(&destination, &link.join("file"), &mut checked,).is_err()
    );
    let valid = destination.join("safe");
    std::fs::create_dir(&valid).unwrap();
    assert!(
        reject_symlink_components_cached(&destination, &valid.join("file"), &mut checked).is_ok()
    );
}

#[test]
fn windows_link_and_destination_type_validation_cover_distinct_cases() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("destination");
    std::fs::create_dir(&destination).unwrap();
    let target = destination.join("link");
    let encode = |name: &str| {
        let words = name.encode_utf16().collect::<Vec<_>>();
        let length = (words.len() * 2) as u16;
        let mut data = Vec::new();
        data.extend_from_slice(&0_u16.to_le_bytes());
        data.extend_from_slice(&length.to_le_bytes());
        data.extend_from_slice(&length.to_le_bytes());
        data.extend_from_slice(&length.to_le_bytes());
        data.extend_from_slice(&1_u32.to_le_bytes());
        for word in words.iter().copied().chain(words.iter().copied()) {
            data.extend_from_slice(&word.to_le_bytes());
        }
        data
    };
    let relative = encode("target");
    validate_windows_link_targets(
        crate::windows_reparse::SYMLINK_TAG,
        &relative,
        &destination,
        &target,
        false,
    )
    .unwrap();
    for external in [r"C:\outside", r"\rooted"] {
        let data = encode(external);
        assert!(
            validate_windows_link_targets(
                crate::windows_reparse::SYMLINK_TAG,
                &data,
                &destination,
                &target,
                false,
            )
            .is_err()
        );
        validate_windows_link_targets(
            crate::windows_reparse::SYMLINK_TAG,
            &data,
            &destination,
            &target,
            true,
        )
        .unwrap();
    }

    let existing = directory.path().join("existing");
    std::fs::write(&existing, b"file").unwrap();
    let pipe = ExtractedSource::named_pipe(None);
    assert!(
        validate_destination_paths(
            directory.path(),
            &[],
            &[(existing.clone(), pipe)],
            ExistingPolicy::Overwrite,
        )
        .is_err()
    );
    let regular = ExtractedSource {
        entry: FileEntry::new(4, vec![1]).unwrap(),
        blocks: Vec::new(),
        metadata: None,
        kind: ExtractedKind::File,
        hard_link_group: None,
    };
    validate_destination_paths(
        directory.path(),
        &[],
        &[(existing.clone(), regular.clone())],
        ExistingPolicy::Overwrite,
    )
    .unwrap();
    validate_destination_paths(
        directory.path(),
        &[],
        &[(existing, regular)],
        ExistingPolicy::Error,
    )
    .unwrap();
    let existing_directory = directory.path().join("existing-directory");
    std::fs::create_dir(&existing_directory).unwrap();
    assert!(
        validate_destination_paths(
            directory.path(),
            &[],
            &[(
                existing_directory,
                ExtractedSource {
                    entry: FileEntry::new(0, Vec::new()).unwrap(),
                    blocks: Vec::new(),
                    metadata: None,
                    kind: ExtractedKind::File,
                    hard_link_group: None,
                }
            )],
            ExistingPolicy::Error,
        )
        .is_err()
    );
}

#[cfg(unix)]
#[test]
fn high_level_external_zip_extraction_restores_special_entries_and_policies() {
    use std::io::Write;

    let directory = tempfile::tempdir().unwrap();
    let external = directory.path().join("source.zip");
    let mut zip = zip::ZipWriter::new(File::create(&external).unwrap());
    zip.add_directory("nested/", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.start_file("nested/data.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"external archive data").unwrap();
    zip.add_symlink(
        "nested/link",
        "data.txt",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.finish().unwrap();

    let destination = directory.path().join("out");
    let options = ExtractionOptions {
        dry_run: false,
        to: None,
        collision_policy: CollisionPolicy::Rename,
        existing_policy: ExistingPolicy::Error,
        restore_metadata: false,
        restore_symlinks: true,
        allow_external_link_targets: false,
        restore_devices: true,
        strip_top_level: false,
    };
    let plan = extract_archive_with_progress_and_filters(
        external.to_str().unwrap(),
        &destination,
        options,
        None,
        None,
        &FilterSet::default(),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(destination.join("nested/data.txt")).unwrap(),
        b"external archive data"
    );
    assert_eq!(
        std::fs::read_link(destination.join("nested/link")).unwrap(),
        Path::new("data.txt")
    );
    assert!(plan.directories.contains(&destination.join("nested")));

    let error = extract_archive_with_progress_and_filters(
        external.to_str().unwrap(),
        &destination,
        options,
        None,
        None,
        &FilterSet::default(),
    )
    .err()
    .unwrap();
    assert!(
        error.to_string().contains("already exists")
            || error.to_string().contains("without overwriting")
    );

    let missing = directory.path().join("missing.zip");
    assert!(
        extract_archive_with_progress_and_filters(
            missing.to_str().unwrap(),
            &directory.path().join("missing-out"),
            options,
            None,
            None,
            &FilterSet::default(),
        )
        .is_err()
    );
}

#[test]
fn external_archive_skip_and_confirmation_decisions_preserve_files() {
    use std::io::Write;

    struct Decide(OverwriteDecision);
    impl Progress for Decide {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_interactive(&self) -> bool {
            true
        }
        fn confirm_overwrite(
            &self,
            _: &str,
        ) -> Result<OverwriteDecision, Box<dyn std::error::Error>> {
            Ok(self.0)
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("input.zip");
    let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
    zip.start_file("file.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"archive data").unwrap();
    zip.finish().unwrap();

    for decision in [OverwriteDecision::No, OverwriteDecision::Never] {
        let destination = directory.path().join(format!("skip-{decision:?}"));
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(destination.join("file.txt"), b"existing").unwrap();
        let progress = Decide(decision);
        extract_archive_with_progress_and_filters(
            archive.to_str().unwrap(),
            &destination,
            ExtractionOptions {
                dry_run: false,
                to: None,
                collision_policy: CollisionPolicy::Error,
                existing_policy: ExistingPolicy::Ask,
                restore_metadata: false,
                restore_symlinks: false,
                allow_external_link_targets: false,
                restore_devices: false,
                strip_top_level: false,
            },
            None,
            Some(&progress),
            &FilterSet::default(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(destination.join("file.txt")).unwrap(),
            b"existing"
        );
    }
}

#[cfg(unix)]
#[test]
fn direct_external_extraction_preserves_files_and_cleans_errors() {
    fn append_file<W: Write>(archive: &mut tar::Builder<W>, path: &str, contents: &[u8]) {
        let mut header = tar::Header::new_gnu();
        header.set_path(path).unwrap();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive.append(&header, contents).unwrap();
    }

    fn append_link<W: Write>(
        archive: &mut tar::Builder<W>,
        kind: tar::EntryType,
        path: &str,
        target: &str,
    ) {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_path(path).unwrap();
        header.set_link_name(target).unwrap();
        header.set_size(0);
        header.set_mode(0o777);
        header.set_cksum();
        archive.append(&header, io::empty()).unwrap();
    }

    let directory = tempfile::tempdir().unwrap();
    let valid = directory.path().join("valid.tar");
    let mut builder = tar::Builder::new(File::create(&valid).unwrap());
    append_file(&mut builder, "nested/data.txt", b"payload");
    append_link(
        &mut builder,
        tar::EntryType::Symlink,
        "nested/link",
        "data.txt",
    );
    append_link(
        &mut builder,
        tar::EntryType::Link,
        "nested/hard",
        "nested/data.txt",
    );
    builder.finish().unwrap();

    let duplicate = directory.path().join("duplicate.tar");
    let mut builder = tar::Builder::new(File::create(&duplicate).unwrap());
    append_file(&mut builder, "duplicate.txt", b"first");
    append_file(&mut builder, "duplicate.txt", b"second");
    builder.finish().unwrap();

    let options = || ExtractionOptions {
        dry_run: false,
        to: None,
        collision_policy: CollisionPolicy::Error,
        existing_policy: ExistingPolicy::Error,
        restore_metadata: false,
        restore_symlinks: false,
        allow_external_link_targets: false,
        restore_devices: false,
        strip_top_level: false,
    };
    for (name, existing) in [("new", false), ("empty", true)] {
        let destination = directory.path().join(name);
        if existing {
            std::fs::create_dir(&destination).unwrap();
        }
        let plan = extract_archive_with_progress_and_filters(
            valid.to_str().unwrap(),
            &destination,
            options(),
            None,
            None,
            &FilterSet::default(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(destination.join("nested/data.txt")).unwrap(),
            b"payload"
        );
        assert_eq!(
            std::fs::read(destination.join("nested/hard")).unwrap(),
            b"payload"
        );
        assert!(!destination.join("nested/link").exists());
        assert!(plan.directories.contains(&destination.join("nested")));
    }

    for (name, existing) in [("error-new", false), ("error-empty", true)] {
        let destination = directory.path().join(name);
        if existing {
            std::fs::create_dir(&destination).unwrap();
        }
        assert!(
            extract_archive_with_progress_and_filters(
                duplicate.to_str().unwrap(),
                &destination,
                options(),
                None,
                None,
                &FilterSet::default(),
            )
            .is_err()
        );
        if existing {
            assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
        } else {
            assert!(!destination.exists());
        }
    }
}

#[test]
fn direct_7z_extraction_collects_entries_and_cleans_errors() {
    let directory = tempfile::tempdir().unwrap();
    let valid = directory.path().join("valid.7z");
    let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&valid).unwrap()).unwrap();
    let mut entry = sevenz_turbo::ArchiveEntry::new_file("nested/data.txt");
    entry.last_modified_date = sevenz_turbo::NtTime::try_from(
        std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_600_000_000_123),
    )
    .unwrap();
    entry.has_last_modified_date = true;
    writer
        .push_archive_entry(entry, Some(&b"payload"[..]))
        .unwrap();
    let mut link = sevenz_turbo::ArchiveEntry::new_file("nested/link");
    link.has_windows_attributes = true;
    link.windows_attributes = (0o120000 << 16) | 0x400;
    writer
        .push_archive_entry(link, Some(&b"data.txt"[..]))
        .unwrap();
    writer
        .push_archive_entry(
            sevenz_turbo::ArchiveEntry::new_file("nested/link"),
            Some(&b"regular"[..]),
        )
        .unwrap();
    writer.finish().unwrap();

    let collected_root = directory.path().join("collected");
    std::fs::create_dir(&collected_root).unwrap();
    let mut collected = Vec::new();
    let special = extract_7z_with_password_and_entries(
        &valid,
        &collected_root,
        &ProgressReporter(None),
        None,
        &mut collected,
    )
    .unwrap();
    let data = collected
        .iter()
        .find(|entry| entry.archive_path == "nested/data.txt")
        .unwrap();
    assert_eq!(data.modified_unix_millis, Some(1_600_000_000_123));
    assert_eq!(special.len(), 1);

    let options = || ExtractionOptions {
        dry_run: false,
        to: None,
        collision_policy: CollisionPolicy::Error,
        existing_policy: ExistingPolicy::Error,
        restore_metadata: false,
        restore_symlinks: false,
        allow_external_link_targets: false,
        restore_devices: false,
        strip_top_level: false,
    };
    let destination = directory.path().join("out");
    let plan = extract_archive_with_progress_and_filters(
        valid.to_str().unwrap(),
        &destination,
        options(),
        None,
        None,
        &FilterSet::default(),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(destination.join("nested/data.txt")).unwrap(),
        b"payload"
    );
    assert_eq!(
        std::fs::read(destination.join("nested/link")).unwrap(),
        b"regular"
    );
    assert!(plan.directories.contains(&destination.join("nested")));

    let invalid = directory.path().join("invalid.7z");
    let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&invalid).unwrap()).unwrap();
    writer
        .push_archive_entry(
            sevenz_turbo::ArchiveEntry::new_file("partial.txt"),
            Some(&b"partial"[..]),
        )
        .unwrap();
    let mut anti = sevenz_turbo::ArchiveEntry::new_file("deleted");
    anti.has_stream = false;
    anti.is_anti_item = true;
    writer.push_archive_entry(anti, None::<&[u8]>).unwrap();
    writer.finish().unwrap();

    for (name, existing) in [("error-new", false), ("error-empty", true)] {
        let destination = directory.path().join(name);
        if existing {
            std::fs::create_dir(&destination).unwrap();
        }
        assert!(
            extract_archive_with_progress_and_filters(
                invalid.to_str().unwrap(),
                &destination,
                options(),
                None,
                None,
                &FilterSet::default(),
            )
            .is_err()
        );
        if existing {
            assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
        } else {
            assert!(!destination.exists());
        }
    }
}

#[test]
fn direct_external_destination_rejects_nonempty_and_restored_links() {
    let directory = tempfile::tempdir().unwrap();
    let options = ExtractionOptions {
        dry_run: false,
        to: None,
        collision_policy: CollisionPolicy::Error,
        existing_policy: ExistingPolicy::Error,
        restore_metadata: false,
        restore_symlinks: false,
        allow_external_link_targets: false,
        restore_devices: false,
        strip_top_level: false,
    };
    for (index, kind) in [ImportArchiveKind::Tar, ImportArchiveKind::SevenZip]
        .into_iter()
        .enumerate()
    {
        let destination = directory.path().join(format!("out-{index}"));
        assert!(
            direct_external_destination(&destination, options, &FilterSet::default(), kind)
                .unwrap()
                .is_some()
        );
        std::fs::write(destination.join("keep"), b"existing").unwrap();
        assert!(
            direct_external_destination(&destination, options, &FilterSet::default(), kind)
                .unwrap()
                .is_none()
        );

        let links = directory.path().join(format!("links-{index}"));
        assert!(
            direct_external_destination(
                &links,
                ExtractionOptions {
                    restore_symlinks: true,
                    ..options
                },
                &FilterSet::default(),
                kind,
            )
            .unwrap()
            .is_none()
        );
        assert!(!links.exists());
    }
}
