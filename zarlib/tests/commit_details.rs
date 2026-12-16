use zarlib::operations::{
    AddInputOptions, CommitDetails, CommitDetailsUpdate, CommitField, CreateFilterOptions,
    CreateInputOptions, EncodingOptions, FilterSet, PasswordSet, add_archive_with_commit_details,
    create_archive_with_commit_details, info_archive_with_passwords,
    join_archive_with_encoding_progress_and_commit_details, update_commit_details,
};
use zarlib::{ContentAead, EncryptionScope};

#[test]
fn bounded_encrypted_append_uses_a_fresh_id_and_password() {
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let work = zarlib::operations::PasswordWorkLimits {
        max_memory_kib: 131_072,
        max_iterations: 4,
        max_parallelism: 4,
        max_total_kib_iterations: 65_536 * 3 * 8,
    };
    let make_archive = |path, data: &[u8]| {
        let mut content = std::io::Cursor::new(data);
        let mut archive = std::io::Cursor::new(Vec::new());
        zarlib::operations::create_archive_from_readers(
            &mut archive,
            &mut [zarlib::operations::StreamInput {
                path,
                reader: &mut content,
            }],
            EncodingOptions::default(),
            None,
        )
        .unwrap();
        archive.into_inner()
    };
    let first = make_archive("first", b"one");
    let overlay = make_archive("second", b"two");
    let base = zarlib::operations::encrypt_single_commit_from_bytes_with_limits(
        &first,
        b"old",
        ContentAead::Aes256Gcm,
        EncryptionScope::HeaderAndData,
        limits,
        1024 * 1024,
    )
    .unwrap();
    let append = zarlib::operations::append_encrypted_archive_from_bytes_with_limits;
    let passwords = PasswordSet::new(Some(b"old".to_vec()));
    let result = append(
        &base,
        &overlay,
        &passwords,
        b"new",
        ContentAead::Aes256Gcm,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    assert!(
        append(
            &base,
            &overlay,
            &PasswordSet::default(),
            b"new",
            ContentAead::Aes256Gcm,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    assert!(
        append(
            &base,
            &overlay,
            &PasswordSet::new(Some(b"wrong".to_vec())),
            b"new",
            ContentAead::Aes256Gcm,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    let mut output_passwords = passwords;
    output_passwords.insert_for_commit(2_u32.to_le_bytes(), b"new".to_vec());
    let files = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(&result),
        zarlib::operations::CommitSelection::default(),
        &output_passwords,
        &FilterSet::default(),
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(files["first"], b"one");
    assert_eq!(files["second"], b"two");
    let ids = zarlib::operations::list_commit_ids_from_reader_with_limits(
        &mut std::io::Cursor::new(result),
        limits.validation,
        10,
    )
    .unwrap();
    assert_eq!(ids, vec![1_u32.to_le_bytes(), 2_u32.to_le_bytes()]);
}

#[test]
fn bounded_reader_extraction_charges_shared_blocks_once_while_cached() {
    let paths = (0..32)
        .map(|index| format!("small-{index:02}.txt"))
        .collect::<Vec<_>>();
    let mut contents = (0..paths.len())
        .map(|_| std::io::Cursor::new(vec![b'x']))
        .collect::<Vec<_>>();
    let mut inputs = paths
        .iter()
        .zip(contents.iter_mut())
        .map(|(path, reader)| zarlib::operations::StreamInput {
            path: path.as_str(),
            reader,
        })
        .collect::<Vec<_>>();
    let mut archive = std::io::Cursor::new(Vec::new());
    zarlib::operations::create_archive_from_readers(
        &mut archive,
        &mut inputs,
        EncodingOptions::default(),
        None,
    )
    .unwrap();
    let filters =
        FilterSet::from_patterns(&paths, &[], &[], &[], &[] as &[std::path::PathBuf]).unwrap();
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 512,
        max_total_header_size: 256 * 1024 * 1024,
    };

    let extracted = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(archive.into_inner()),
        zarlib::operations::CommitSelection::default(),
        &PasswordSet::default(),
        &filters,
        limits,
        paths.len() as u64,
    )
    .unwrap();

    assert_eq!(extracted.len(), paths.len());
    assert!(extracted.values().all(|contents| contents == b"x"));
}

#[test]
fn copying_selected_commits_omits_references_to_locked_dependencies() {
    use std::io::{Seek, SeekFrom, Write};
    use zarlib::operations::{CommitSelection, StreamEncryption, StreamInput};
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let mut contents = std::io::Cursor::new(b"shared data");
    let mut archive = std::io::Cursor::new(Vec::new());
    zarlib::operations::create_archive_from_readers(
        &mut archive,
        &mut [StreamInput {
            path: "original",
            reader: &mut contents,
        }],
        EncodingOptions::default(),
        Some(StreamEncryption {
            password: b"secret",
            algorithm: ContentAead::Aes256Gcm,
            scope: EncryptionScope::HeaderAndData,
        }),
    )
    .unwrap();
    let passwords = PasswordSet::new(Some(b"secret".to_vec()));
    archive.set_position(0);
    let toc = zarlib::operations::list_archive_reader_with_selection_and_limits(
        &mut archive,
        CommitSelection::default(),
        &passwords,
        limits,
    )
    .unwrap();
    let entry = match toc
        .get(&zarlib::ArchivePath::new("original").unwrap())
        .unwrap()
    {
        zarlib::TocEntry::File(entry) => entry.clone().with_source_commit(1_u32.to_le_bytes()),
        _ => panic!("missing source file"),
    };
    let logical = zarlib::LogicalHeader::new(vec![
        zarlib::TocChange::PutFile {
            path: zarlib::ArchivePath::new("copy").unwrap(),
            entry: zarlib::FileEntry::new(0, vec![]).unwrap(),
        },
        zarlib::TocChange::PutFile {
            path: zarlib::ArchivePath::new("copy").unwrap(),
            entry: entry.clone(),
        },
        zarlib::TocChange::PutDirectory {
            path: zarlib::ArchivePath::new("directory").unwrap(),
        },
        zarlib::TocChange::PutFile {
            path: zarlib::ArchivePath::new("directory").unwrap(),
            entry,
        },
    ])
    .encode()
    .unwrap();
    let first_commit = archive.into_inner();
    assert!(
        zarlib::operations::validate_raw_archive_headers(
            &first_commit,
            &PasswordSet::default(),
            limits,
        )
        .is_err()
    );
    zarlib::operations::validate_raw_archive_headers(&first_commit, &passwords, limits).unwrap();
    let selection = CommitSelection {
        from: Some("00000002"),
        to: Some("00000002"),
        names: &[],
    };
    let copy = zarlib::operations::copy_selected_commits_from_bytes_with_limits;
    for selected_encrypted in [false, true] {
        let key = zeroize::Zeroizing::new(zarlib::generate_dek().unwrap());
        let descriptor = if selected_encrypted {
            zarlib::EncryptionDescriptor::Password {
                scope: EncryptionScope::HeaderAndData,
                algorithm: ContentAead::Aes256Gcm,
                nonce: zarlib::generate_nonce().unwrap(),
                key_wrap: zarlib::wrap_dek_with_password(
                    b"second",
                    &key,
                    ContentAead::Aes256Gcm,
                    65_536,
                    3,
                    1,
                )
                .unwrap(),
            }
            .encode()
            .unwrap()
        } else {
            zarlib::UNENCRYPTED_DESCRIPTOR.to_vec()
        };
        let make_header = |size| {
            let header = zarlib::CommitHeader::new(0, 2_u32.to_le_bytes(), 0, size).unwrap();
            if selected_encrypted {
                zarlib::HeaderFrame::from_uncompressed_encrypted(
                    header,
                    &logical,
                    descriptor.clone(),
                    3,
                    &key,
                )
                .unwrap()
            } else {
                zarlib::HeaderFrame::from_uncompressed(header, &logical, descriptor.clone(), 3)
                    .unwrap()
            }
        };
        let frame = make_header(make_header(0).encoded_size().unwrap() as u32);
        let mut archive = std::io::Cursor::new(first_commit.clone());
        archive.seek(SeekFrom::End(0)).unwrap();
        archive.write_all(&0_u64.to_le_bytes()).unwrap();
        let header_offset = archive.position();
        frame.write_to(&mut archive).unwrap();
        archive.write_all(&header_offset.to_le_bytes()).unwrap();
        archive.seek(SeekFrom::Start(12)).unwrap();
        archive.write_all(&header_offset.to_le_bytes()).unwrap();
        let bytes = archive.into_inner();
        if selected_encrypted {
            let first_only = copy(
                &bytes,
                CommitSelection {
                    from: Some("00000001"),
                    to: Some("00000001"),
                    names: &[],
                },
                &passwords,
                limits,
                1024 * 1024,
            )
            .unwrap();
            assert_eq!(first_only.skipped_files, 0);
            assert_eq!(
                zarlib::operations::list_commit_ids_from_reader_with_limits(
                    &mut std::io::Cursor::new(first_only.archive),
                    limits.validation,
                    limits.max_commits,
                )
                .unwrap(),
                vec![1_u32.to_le_bytes()]
            );
        }
        let mut locked_passwords = PasswordSet::default();
        let mut all_passwords = passwords.clone();
        if selected_encrypted {
            locked_passwords.insert_for_commit(2_u32.to_le_bytes(), b"second".to_vec());
            all_passwords.insert_for_commit(2_u32.to_le_bytes(), b"second".to_vec());
        }
        let locked = copy(&bytes, selection, &locked_passwords, limits, 1024 * 1024).unwrap();
        assert_eq!(locked.skipped_files, 2);
        let files = zarlib::operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&locked.archive),
            CommitSelection::default(),
            &locked_passwords,
            &FilterSet::default(),
            limits,
            1024 * 1024,
        )
        .unwrap();
        assert!(files.is_empty());
        let unlocked = copy(&bytes, selection, &all_passwords, limits, 1024 * 1024).unwrap();
        assert_eq!(unlocked.skipped_files, 0);
        let files = zarlib::operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&unlocked.archive),
            CommitSelection::default(),
            &all_passwords,
            &FilterSet::default(),
            limits,
            1024 * 1024,
        )
        .unwrap();
        assert_eq!(files["copy"], b"shared data");
        assert_eq!(files["directory"], b"shared data");
    }
}

#[test]
fn bounded_reader_extraction_groups_interleaved_shared_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let archive_path = dir.path().join("archive.zar");
    let mut paths = Vec::new();
    for index in 0..16 {
        for (suffix, length) in [("a", 1), ("b", 9)] {
            let path = dir.path().join(format!("{index:02}-{suffix}"));
            std::fs::write(&path, vec![index as u8; length]).unwrap();
            paths.push(path);
        }
    }
    zarlib::operations::create_archive(archive_path.to_str().unwrap(), &paths).unwrap();
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 1,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let files = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::fs::File::open(&archive_path).unwrap(),
        zarlib::operations::CommitSelection::default(),
        &PasswordSet::default(),
        &FilterSet::default(),
        limits,
        160,
    )
    .unwrap();
    for index in 0..16 {
        assert_eq!(files[&format!("{index:02}-a")], vec![index as u8; 1]);
        assert_eq!(files[&format!("{index:02}-b")], vec![index as u8; 9]);
    }
}

#[test]
fn bounded_encryption_change_preserves_ranges_and_requires_passwords() {
    use zarlib::operations::{
        CommitEncryptionChange, change_commit_encryption_from_bytes_with_limits,
    };
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let work = zarlib::operations::PasswordWorkLimits {
        max_memory_kib: 131_072,
        max_iterations: 4,
        max_parallelism: 4,
        max_total_kib_iterations: 65_536 * 3 * 8,
    };
    let make_archive = |path, data: &[u8]| {
        let mut content = std::io::Cursor::new(data);
        let mut archive = std::io::Cursor::new(Vec::new());
        zarlib::operations::create_archive_from_readers(
            &mut archive,
            &mut [zarlib::operations::StreamInput {
                path,
                reader: &mut content,
            }],
            EncodingOptions::default(),
            None,
        )
        .unwrap();
        archive.into_inner()
    };
    let first = make_archive("first", b"one");
    let overlay = make_archive("second", b"two");
    let archive = zarlib::operations::append_archive_from_bytes_with_limits(
        &first,
        &overlay,
        limits,
        1024 * 1024,
    )
    .unwrap();
    let encrypt = || CommitEncryptionChange::Encrypt {
        password: b"one",
        algorithm: ContentAead::Aes256Gcm,
        scope: EncryptionScope::HeaderAndData,
    };
    let encrypted = change_commit_encryption_from_bytes_with_limits(
        &archive,
        "00000001",
        "00000001",
        &PasswordSet::default(),
        encrypt(),
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    assert!(
        change_commit_encryption_from_bytes_with_limits(
            &encrypted,
            "00000001",
            "00000002",
            &PasswordSet::default(),
            CommitEncryptionChange::Decrypt,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    assert!(
        change_commit_encryption_from_bytes_with_limits(
            &archive,
            "00000002",
            "00000001",
            &PasswordSet::default(),
            encrypt(),
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    assert!(
        change_commit_encryption_from_bytes_with_limits(
            &archive,
            "00000001",
            "00000002",
            &PasswordSet::default(),
            encrypt(),
            limits,
            1024 * 1024,
            zarlib::operations::PasswordWorkLimits {
                max_total_kib_iterations: 65_536 * 3,
                ..work
            }
        )
        .is_err()
    );
    let old = PasswordSet::new(Some(b"one".to_vec()));
    let reencrypted = change_commit_encryption_from_bytes_with_limits(
        &encrypted,
        "00000001",
        "00000002",
        &old,
        CommitEncryptionChange::Reencrypt {
            password: b"two",
            algorithm: ContentAead::Aes256Gcm,
            scope: EncryptionScope::HeaderAndData,
        },
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    assert!(
        zarlib::operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&reencrypted),
            zarlib::operations::CommitSelection::default(),
            &old,
            &FilterSet::default(),
            limits,
            1024
        )
        .is_err()
    );
    let new = PasswordSet::new(Some(b"two".to_vec()));
    let decrypted = change_commit_encryption_from_bytes_with_limits(
        &reencrypted,
        "00000001",
        "00000002",
        &new,
        CommitEncryptionChange::Decrypt,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    let files = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(&decrypted),
        zarlib::operations::CommitSelection::default(),
        &PasswordSet::default(),
        &FilterSet::default(),
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(files["first"], b"one");
    assert_eq!(files["second"], b"two");
}

#[test]
fn bounded_single_commit_encryption_preserves_details_and_contents() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input");
    let archive = dir.path().join("archive.zar");
    std::fs::write(&input, b"contents").unwrap();
    let filters = FilterSet::default();
    create_archive_with_commit_details(
        archive.to_str().unwrap(),
        &[input],
        false,
        EncodingOptions::default(),
        None,
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &filters,
        },
        CommitDetails {
            name: Some("original"),
            description: Some("preserved"),
        },
    )
    .unwrap();
    let bytes = std::fs::read(&archive).unwrap();
    let mut source = std::io::Cursor::new(bytes);
    let offset = u64::from_le_bytes(source.get_ref()[4..12].try_into().unwrap());
    source.seek(SeekFrom::Start(offset)).unwrap();
    let frame = zarlib::HeaderFrame::read_from(&mut source, 4 * 1024 * 1024).unwrap();
    let mut logical =
        zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap()).unwrap();
    logical.metadata.insert(
        "classification".into(),
        zarlib::MetadataType::String("private".into()),
    );
    logical.entry_metadata.push(zarlib::EntryMetadata {
        path: zarlib::ArchivePath::new("input").unwrap(),
        platform: "test".into(),
        owner: Some(12),
        owner_name: Some("archive-user".into()),
        group: None,
        group_name: Some("archive-group".into()),
        permissions: Some(0o600),
        modified_unix_millis: Some(42),
        created_unix_millis: None,
        accessed_unix_millis: None,
    });
    logical.changes.push(zarlib::TocChange::PutDirectory {
        path: zarlib::ArchivePath::new("empty").unwrap(),
    });
    logical.changes.push(zarlib::TocChange::PutSymlink {
        path: zarlib::ArchivePath::new("link").unwrap(),
        target: "input".into(),
    });
    let header = &frame.commit_header;
    let make_header = |size| {
        zarlib::HeaderFrame::from_uncompressed(
            zarlib::CommitHeader::new(
                header.flags,
                header.commit_id,
                header.data_section_size,
                size,
            )
            .unwrap(),
            &logical.encode().unwrap(),
            frame.encryption_descriptor.clone(),
            3,
        )
        .unwrap()
    };
    let header = make_header(u32::try_from(make_header(0).encoded_size().unwrap()).unwrap());
    source.seek(SeekFrom::Start(offset)).unwrap();
    header.write_to(&mut source).unwrap();
    source.write_all(&offset.to_le_bytes()).unwrap();
    let length = source.position() as usize;
    source.get_mut().truncate(length);
    let bytes = source.into_inner();
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 1,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let mut contents = std::io::Cursor::new(b"contents".as_slice());
    let mut materialized = std::io::Cursor::new(Vec::new());
    zarlib::operations::create_archive_from_readers(
        &mut materialized,
        &mut [zarlib::operations::StreamInput {
            path: "input",
            reader: &mut contents,
        }],
        EncodingOptions::default(),
        None,
    )
    .unwrap();
    let copied = zarlib::operations::apply_selected_view_to_archive_from_reader_with_limits(
        &mut std::io::Cursor::new(&bytes),
        zarlib::operations::CommitSelection::default(),
        &PasswordSet::default(),
        &FilterSet::default(),
        materialized.get_ref(),
        zarlib::operations::MaterializedArchiveOptions {
            include_metadata: true,
            include_special_entries: false,
        },
        limits,
        1024 * 1024,
    )
    .unwrap();
    let copied_offset = u64::from_le_bytes(copied[4..12].try_into().unwrap());
    let mut copied_reader = std::io::Cursor::new(&copied);
    copied_reader.seek(SeekFrom::Start(copied_offset)).unwrap();
    let copied_frame = zarlib::HeaderFrame::read_from(&mut copied_reader, 4 * 1024 * 1024).unwrap();
    let copied_header =
        zarlib::LogicalHeader::decode(&copied_frame.uncompressed(4 * 1024 * 1024).unwrap())
            .unwrap();
    assert_eq!(copied_header.entry_metadata, logical.entry_metadata);
    assert_eq!(
        copied_header.metadata.get("classification"),
        logical.metadata.get("classification")
    );
    let with_special = zarlib::operations::apply_selected_view_to_archive_from_reader_with_limits(
        &mut std::io::Cursor::new(&bytes),
        zarlib::operations::CommitSelection::default(),
        &PasswordSet::default(),
        &FilterSet::default(),
        materialized.get_ref(),
        zarlib::operations::MaterializedArchiveOptions {
            include_metadata: false,
            include_special_entries: true,
        },
        limits,
        1024 * 1024,
    )
    .unwrap();
    let view = zarlib::operations::list_archive_reader_with_selection_and_limits(
        &mut std::io::Cursor::new(&with_special),
        zarlib::operations::CommitSelection::default(),
        &PasswordSet::default(),
        limits,
    )
    .unwrap();
    assert_eq!(
        view.get(&zarlib::ArchivePath::new("empty").unwrap()),
        Some(&zarlib::TocEntry::Directory)
    );
    assert_eq!(
        view.get(&zarlib::ArchivePath::new("link").unwrap()),
        Some(&zarlib::TocEntry::Symlink {
            target: "input".into()
        })
    );
    assert!(
        zarlib::operations::read_selected_custom_metadata_from_reader_with_limits(
            &mut std::io::Cursor::new(with_special),
            zarlib::operations::CommitSelection::default(),
            &PasswordSet::default(),
            limits
        )
        .unwrap()
        .is_empty()
    );
    let encrypt = zarlib::operations::encrypt_single_commit_from_bytes_with_limits;
    let output = encrypt(
        &bytes,
        b"new password",
        ContentAead::Aes256Gcm,
        EncryptionScope::HeaderAndData,
        limits,
        1024 * 1024,
    )
    .unwrap();
    std::fs::write(&archive, &output).unwrap();
    let passwords = PasswordSet::new(Some(b"new password".to_vec()));
    let info = info_archive_with_passwords(archive.to_str().unwrap(), false, &passwords).unwrap();
    assert_eq!(info[0].name.as_deref(), Some("original"));
    assert_eq!(info[0].description.as_deref(), Some("preserved"));
    let extract = |passwords| {
        zarlib::operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&output),
            zarlib::operations::CommitSelection::default(),
            passwords,
            &filters,
            limits,
            1024,
        )
    };
    assert_eq!(extract(&passwords).unwrap()["input"], b"contents");
    let custom = zarlib::operations::read_selected_custom_metadata_from_reader_with_limits(
        &mut std::io::Cursor::new(&output),
        zarlib::operations::CommitSelection::default(),
        &passwords,
        limits,
    )
    .unwrap();
    assert_eq!(
        custom["classification"],
        zarlib::MetadataType::String("private".into())
    );
    let original_entries = zarlib::operations::list_archive_reader_with_selection_and_limits(
        &mut std::io::Cursor::new(&bytes),
        zarlib::operations::CommitSelection::default(),
        &PasswordSet::default(),
        limits,
    )
    .unwrap();
    let encrypted_entries = zarlib::operations::list_archive_reader_with_selection_and_limits(
        &mut std::io::Cursor::new(&output),
        zarlib::operations::CommitSelection::default(),
        &passwords,
        limits,
    )
    .unwrap();
    assert_eq!(original_entries, encrypted_entries);
    let output_offset = u64::from_le_bytes(output[4..12].try_into().unwrap());
    let mut output_reader = std::io::Cursor::new(&output);
    output_reader.seek(SeekFrom::Start(output_offset)).unwrap();
    let encrypted_header =
        zarlib::HeaderFrame::read_from(&mut output_reader, 4 * 1024 * 1024).unwrap();
    let (descriptor, _) =
        zarlib::EncryptionDescriptor::decode(&encrypted_header.encryption_descriptor).unwrap();
    let zarlib::EncryptionDescriptor::Password { key_wrap, .. } = descriptor else {
        panic!("expected password encryption")
    };
    let key = zarlib::unwrap_dek_with_password_zeroizing(b"new password", &key_wrap).unwrap();
    let decoded = zarlib::LogicalHeader::decode(
        &encrypted_header
            .uncompressed_encrypted(&key, 4 * 1024 * 1024)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(decoded.entry_metadata, logical.entry_metadata);
    assert!(extract(&PasswordSet::default()).is_err());
    assert!(
        encrypt(
            &bytes,
            b"",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        encrypt(
            &bytes,
            b"new password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
            limits,
            bytes.len() as u64 - 1
        )
        .is_err()
    );
    assert!(
        encrypt(
            &output,
            b"new password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
            limits,
            1024 * 1024
        )
        .is_err()
    );
}

#[test]
fn bounded_commit_mutations_reject_excess_expanded_data() {
    use std::io::Cursor;
    use zarlib::operations::{
        ArchiveListingLimits, StreamInput, create_archive_from_readers,
        remove_archive_commits_from_bytes_with_limits,
        rename_archive_entries_from_bytes_with_limits,
        update_commit_details_from_bytes_with_limits,
    };
    let limits = ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let mut content = Cursor::new(vec![0u8; 8192]);
    let mut archive = Cursor::new(Vec::new());
    create_archive_from_readers(
        &mut archive,
        &mut [StreamInput {
            path: "large",
            reader: &mut content,
        }],
        EncodingOptions::default(),
        None,
    )
    .unwrap();
    let history = rename_archive_entries_from_bytes_with_limits(
        archive.get_ref(),
        &[(
            zarlib::ArchivePath::new("large").unwrap(),
            zarlib::ArchivePath::new("renamed").unwrap(),
        )],
        limits,
        1024 * 1024,
    )
    .unwrap();
    assert!(history.len() < 4096);
    assert!(
        zarlib::operations::encrypt_single_commit_from_bytes_with_limits(
            archive.get_ref(),
            b"password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
            limits,
            4096,
        )
        .is_err()
    );
    let update = CommitDetailsUpdate {
        name: CommitField::Set("updated"),
        description: CommitField::Unchanged,
    };
    assert!(
        update_commit_details_from_bytes_with_limits(&history, "00000001", update, limits, 4096)
            .is_err()
    );
    assert!(
        remove_archive_commits_from_bytes_with_limits(&history, &["00000002".into()], limits, 4096)
            .is_err()
    );
    let mut small_content = Cursor::new(b"small".to_vec());
    let mut overlay = Cursor::new(Vec::new());
    create_archive_from_readers(
        &mut overlay,
        &mut [StreamInput {
            path: "small",
            reader: &mut small_content,
        }],
        EncodingOptions::default(),
        None,
    )
    .unwrap();
    assert!(
        zarlib::operations::append_archive_from_bytes_with_limits(
            &history,
            overlay.get_ref(),
            limits,
            4096
        )
        .is_err()
    );
    let make_small_archive = |path| {
        let mut content = Cursor::new(vec![1u8; 3000]);
        let mut archive = Cursor::new(Vec::new());
        create_archive_from_readers(
            &mut archive,
            &mut [StreamInput {
                path,
                reader: &mut content,
            }],
            EncodingOptions::default(),
            None,
        )
        .unwrap();
        archive.into_inner()
    };
    let first = make_small_archive("first");
    let second = make_small_archive("second");
    assert!(
        zarlib::operations::append_archive_from_bytes_with_limits(&first, &second, limits, 4096)
            .is_err()
    );
    assert!(
        zarlib::operations::append_archive_from_bytes_with_limits(&first, &second, limits, 8192)
            .is_ok()
    );

    let directory = tempfile::tempdir().unwrap();
    let encrypted_path = directory.path().join("encrypted.zar");
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    std::fs::write(&first, vec![1u8; 3000]).unwrap();
    std::fs::write(&second, vec![2u8; 3000]).unwrap();
    let filters = FilterSet::default();
    let passwords = PasswordSet::new(Some(b"password".to_vec()));
    let encryption = Some((
        b"password".as_slice(),
        ContentAead::Aes256Gcm,
        EncryptionScope::HeaderAndData,
    ));
    create_archive_with_commit_details(
        encrypted_path.to_str().unwrap(),
        &[first],
        false,
        EncodingOptions::default(),
        encryption,
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &filters,
        },
        CommitDetails {
            name: None,
            description: None,
        },
    )
    .unwrap();
    add_archive_with_commit_details(
        encrypted_path.to_str().unwrap(),
        &[second],
        EncodingOptions::default(),
        None,
        AddInputOptions::default(),
        &filters,
        encryption,
        &passwords,
        CommitDetails {
            name: None,
            description: None,
        },
    )
    .unwrap();
    zarlib::operations::rename_archive_entry_with_encryption(
        encrypted_path.to_str().unwrap(),
        &zarlib::ArchivePath::new("second").unwrap(),
        &zarlib::ArchivePath::new("moved").unwrap(),
        encryption,
        &passwords,
    )
    .unwrap();
    let encrypted = std::fs::read(encrypted_path).unwrap();
    assert!(encrypted.len() < 4096);
    let work = zarlib::operations::PasswordWorkLimits {
        max_memory_kib: 131_072,
        max_iterations: 4,
        max_parallelism: 4,
        max_total_kib_iterations: 131_072 * 4 * 10,
    };
    assert!(
        zarlib::operations::remove_archive_commits_from_bytes_with_passwords_and_limits(
            &encrypted,
            &["00000003".into()],
            &passwords,
            limits,
            4096,
            work
        )
        .is_err()
    );
    assert!(
        zarlib::operations::remove_archive_commits_from_bytes_with_passwords_and_limits(
            &encrypted,
            &["00000003".into()],
            &passwords,
            limits,
            8192,
            work
        )
        .is_ok()
    );
}

#[test]
fn bounded_join_preserves_prefix_and_suffix_history() {
    use std::io::Cursor;
    use zarlib::operations::{
        ArchiveListingLimits, CommitSelection, StreamInput, append_archive_from_bytes_with_limits,
        create_archive_from_readers, extract_archive_reader_to_memory_with_limits,
        join_archive_from_bytes_with_limits,
    };
    let limits = ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let mut history = Vec::new();
    for (name, contents) in [
        ("one", "first"),
        ("two", "second"),
        ("three", "third"),
        ("four", "fourth"),
    ] {
        let mut content = Cursor::new(contents.as_bytes());
        let mut archive = Cursor::new(Vec::new());
        create_archive_from_readers(
            &mut archive,
            &mut [StreamInput {
                path: name,
                reader: &mut content,
            }],
            EncodingOptions::default(),
            None,
        )
        .unwrap();
        history = if history.is_empty() {
            archive.into_inner()
        } else {
            append_archive_from_bytes_with_limits(&history, archive.get_ref(), limits, 1024 * 1024)
                .unwrap()
        };
    }
    let joined =
        join_archive_from_bytes_with_limits(&history, "00000002", "00000003", limits, 1024 * 1024)
            .unwrap();
    let extract = |bytes| {
        extract_archive_reader_to_memory_with_limits(
            &mut Cursor::new(bytes),
            CommitSelection::default(),
            &PasswordSet::default(),
            &FilterSet::default(),
            limits,
            1024,
        )
        .unwrap()
    };
    assert_eq!(extract(&history), extract(&joined));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("joined.zar");
    std::fs::write(&path, joined).unwrap();
    let commits =
        info_archive_with_passwords(path.to_str().unwrap(), false, &PasswordSet::default())
            .unwrap();
    assert_eq!(
        commits
            .iter()
            .map(|commit| u32::from_le_bytes(commit.id))
            .collect::<Vec<_>>(),
        vec![1, 5, 4]
    );
}

#[test]
fn bounded_commit_details_preserve_commit_ids_and_referenced_content() {
    use std::io::Cursor;
    use zarlib::operations::{
        ArchiveListingLimits, CommitSelection, StreamInput, create_archive_from_readers,
        extract_archive_reader_to_memory_with_limits,
        rename_archive_entries_from_bytes_with_limits,
        update_commit_details_from_bytes_with_limits,
    };
    let limits = ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let mut content = Cursor::new(b"content".to_vec());
    let mut archive = Cursor::new(Vec::new());
    create_archive_from_readers(
        &mut archive,
        &mut [StreamInput {
            path: "original.txt",
            reader: &mut content,
        }],
        EncodingOptions::default(),
        None,
    )
    .unwrap();
    let original = rename_archive_entries_from_bytes_with_limits(
        archive.get_ref(),
        &[(
            zarlib::ArchivePath::new("original.txt").unwrap(),
            zarlib::ArchivePath::new("renamed.txt").unwrap(),
        )],
        limits,
        1024 * 1024,
    )
    .unwrap();
    let joined = zarlib::operations::join_archive_from_bytes_with_limits(
        &original,
        "00000001",
        "00000002",
        limits,
        1024 * 1024,
    )
    .unwrap();
    let files = extract_archive_reader_to_memory_with_limits(
        &mut Cursor::new(joined),
        CommitSelection::default(),
        &PasswordSet::default(),
        &FilterSet::default(),
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(files["renamed.txt"], b"content");
    assert!(!files.contains_key("original.txt"));
    assert!(
        zarlib::operations::join_archive_from_bytes_with_limits(
            &original,
            "00000002",
            "00000001",
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        zarlib::operations::join_archive_from_bytes_with_limits(
            &original,
            "00000001",
            "00000001",
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        zarlib::operations::join_archive_from_bytes_with_limits(
            &original,
            "00000001",
            "00000002",
            ArchiveListingLimits {
                max_commits: 1,
                ..limits
            },
            1024 * 1024
        )
        .is_err()
    );
    let mut large = Cursor::new(vec![0u8; 8192]);
    let mut compressed = Cursor::new(Vec::new());
    create_archive_from_readers(
        &mut compressed,
        &mut [StreamInput {
            path: "large",
            reader: &mut large,
        }],
        EncodingOptions::default(),
        None,
    )
    .unwrap();
    assert!(compressed.get_ref().len() < 4096);
    assert!(
        zarlib::operations::join_archive_from_bytes_with_limits(
            compressed.get_ref(),
            "00000001",
            "00000001",
            limits,
            4096
        )
        .is_err()
    );
    let appended = zarlib::operations::append_archive_from_bytes_with_limits(
        &original,
        archive.get_ref(),
        limits,
        1024 * 1024,
    )
    .unwrap();
    let files = extract_archive_reader_to_memory_with_limits(
        &mut Cursor::new(appended),
        CommitSelection::default(),
        &PasswordSet::default(),
        &FilterSet::default(),
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(files["original.txt"], b"content");
    assert_eq!(files["renamed.txt"], b"content");
    assert!(
        zarlib::operations::append_archive_from_bytes_with_limits(
            &original,
            &original,
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        zarlib::operations::append_archive_from_bytes_with_limits(
            &original,
            archive.get_ref(),
            limits,
            original.len() as u64
        )
        .is_err()
    );
    assert!(
        zarlib::operations::append_archive_from_bytes_with_limits(
            &original,
            archive.get_ref(),
            ArchiveListingLimits {
                max_commits: 2,
                ..limits
            },
            1024 * 1024
        )
        .is_err()
    );
    let remove = zarlib::operations::remove_archive_commits_from_bytes_with_limits;
    assert!(remove(&original, &["00000001".into()], limits, 1024 * 1024).is_err());
    let reverted = remove(&original, &["00000002".into()], limits, 1024 * 1024).unwrap();
    let files = extract_archive_reader_to_memory_with_limits(
        &mut Cursor::new(reverted),
        CommitSelection::default(),
        &PasswordSet::default(),
        &FilterSet::default(),
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(files["original.txt"], b"content");
    assert!(
        remove(
            &original,
            &["00000001".into(), "00000002".into()],
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        remove(
            &original,
            &["00000002".into(), "00000002".into()],
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(remove(&original, &["ffffffff".into()], limits, 1024 * 1024).is_err());
    assert!(remove(&original, &[], limits, 1024 * 1024).is_err());
    assert!(
        remove(
            &original,
            &["00000002".into()],
            limits,
            original.len() as u64 - 1
        )
        .is_err()
    );
    assert!(
        remove(
            &original,
            &["00000002".into()],
            ArchiveListingLimits {
                max_commits: 1,
                ..limits
            },
            1024 * 1024
        )
        .is_err()
    );
    let update = CommitDetailsUpdate {
        name: CommitField::Set("initial"),
        description: CommitField::Set("first commit"),
    };
    let updated = update_commit_details_from_bytes_with_limits(
        &original,
        "00000001",
        update,
        limits,
        1024 * 1024,
    )
    .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("updated.zar");
    std::fs::write(&path, &updated).unwrap();
    let info = info_archive_with_passwords(path.to_str().unwrap(), false, &PasswordSet::default())
        .unwrap();
    assert_eq!(info.len(), 2);
    assert_eq!(info[0].id, 1_u32.to_le_bytes());
    assert_eq!(info[1].id, 2_u32.to_le_bytes());
    assert_eq!(info[0].name.as_deref(), Some("initial"));
    assert_eq!(info[0].description.as_deref(), Some("first commit"));
    let cleared_name = update_commit_details_from_bytes_with_limits(
        &updated,
        "00000001",
        CommitDetailsUpdate {
            name: CommitField::Remove,
            description: CommitField::Unchanged,
        },
        limits,
        1024 * 1024,
    )
    .unwrap();
    std::fs::write(&path, &cleared_name).unwrap();
    let info = info_archive_with_passwords(path.to_str().unwrap(), false, &PasswordSet::default())
        .unwrap();
    assert_eq!(info[0].name, None);
    assert_eq!(info[0].description.as_deref(), Some("first commit"));
    let cleared_description = update_commit_details_from_bytes_with_limits(
        &updated,
        "00000001",
        CommitDetailsUpdate {
            name: CommitField::Unchanged,
            description: CommitField::Remove,
        },
        limits,
        1024 * 1024,
    )
    .unwrap();
    std::fs::write(&path, &cleared_description).unwrap();
    let info = info_archive_with_passwords(path.to_str().unwrap(), false, &PasswordSet::default())
        .unwrap();
    assert_eq!(info[0].name.as_deref(), Some("initial"));
    assert_eq!(info[0].description, None);
    let extract = |selection| {
        extract_archive_reader_to_memory_with_limits(
            &mut Cursor::new(&updated),
            selection,
            &PasswordSet::default(),
            &FilterSet::default(),
            limits,
            1024,
        )
        .unwrap()
    };
    assert_eq!(
        extract(CommitSelection::default())["renamed.txt"],
        b"content"
    );
    assert_eq!(
        extract(CommitSelection {
            to: Some("00000001"),
            ..Default::default()
        })["original.txt"],
        b"content"
    );
    assert!(
        update_commit_details_from_bytes_with_limits(
            &original,
            "ffffffff",
            update,
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        update_commit_details_from_bytes_with_limits(
            &original,
            "00000001",
            CommitDetailsUpdate::default(),
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        update_commit_details_from_bytes_with_limits(
            &original,
            "00000001",
            update,
            limits,
            original.len() as u64
        )
        .is_err()
    );
    assert!(
        update_commit_details_from_bytes_with_limits(
            &original,
            "00000001",
            update,
            ArchiveListingLimits {
                max_commits: 1,
                ..limits
            },
            1024 * 1024
        )
        .is_err()
    );
}

#[test]
fn bounded_in_memory_removal_preserves_history_and_other_files() {
    use std::io::Cursor;
    use zarlib::operations::{
        ArchiveListingLimits, CommitSelection, StreamInput, create_archive_from_readers,
        extract_archive_reader_to_memory_with_limits,
        remove_archive_entries_from_bytes_with_limits,
    };
    let mut first = Cursor::new(b"first".to_vec());
    let mut second = Cursor::new(b"second".to_vec());
    let mut inputs = [
        StreamInput {
            path: "first.txt",
            reader: &mut first,
        },
        StreamInput {
            path: "second.txt",
            reader: &mut second,
        },
    ];
    let mut archive = Cursor::new(Vec::new());
    create_archive_from_readers(&mut archive, &mut inputs, EncodingOptions::default(), None)
        .unwrap();
    let original = archive.into_inner();
    let limits = ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let path = zarlib::ArchivePath::new("first.txt").unwrap();
    let updated = remove_archive_entries_from_bytes_with_limits(
        &original,
        std::slice::from_ref(&path),
        limits,
        1024 * 1024,
    )
    .unwrap();
    let without_root = zarlib::operations::remove_archive_commits_from_bytes_with_limits(
        &updated,
        &["00000001".into()],
        limits,
        1024 * 1024,
    )
    .unwrap();
    assert!(
        extract_archive_reader_to_memory_with_limits(
            &mut Cursor::new(without_root),
            CommitSelection::default(),
            &PasswordSet::default(),
            &FilterSet::default(),
            limits,
            1024,
        )
        .unwrap()
        .is_empty()
    );
    let read = |bytes: &[u8], selection| {
        extract_archive_reader_to_memory_with_limits(
            &mut Cursor::new(bytes),
            selection,
            &PasswordSet::default(),
            &FilterSet::default(),
            limits,
            1024,
        )
        .unwrap()
    };
    let current = read(&updated, CommitSelection::default());
    assert!(!current.contains_key("first.txt"));
    assert_eq!(current["second.txt"], b"second");
    let previous = read(
        &updated,
        CommitSelection {
            to: Some("00000001"),
            ..Default::default()
        },
    );
    assert_eq!(previous["first.txt"], b"first");
    assert!(
        remove_archive_entries_from_bytes_with_limits(
            &original,
            &[path.clone(), path],
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        remove_archive_entries_from_bytes_with_limits(
            &original,
            &[zarlib::ArchivePath::new("missing").unwrap()],
            limits,
            1024 * 1024
        )
        .is_err()
    );
    assert!(
        remove_archive_entries_from_bytes_with_limits(
            &original,
            &[zarlib::ArchivePath::new("first.txt").unwrap()],
            limits,
            original.len() as u64
        )
        .is_err()
    );
    let mut secret = Cursor::new(b"secret".to_vec());
    let mut encrypted = Cursor::new(Vec::new());
    create_archive_from_readers(
        &mut encrypted,
        &mut [StreamInput {
            path: "secret.txt",
            reader: &mut secret,
        }],
        EncodingOptions::default(),
        Some(zarlib::operations::StreamEncryption {
            password: b"password",
            algorithm: ContentAead::Aes256Gcm,
            scope: EncryptionScope::Data,
        }),
    )
    .unwrap();
    assert!(
        remove_archive_entries_from_bytes_with_limits(
            encrypted.get_ref(),
            &[zarlib::ArchivePath::new("secret.txt").unwrap()],
            limits,
            1024 * 1024,
        )
        .is_err()
    );
    assert!(
        zarlib::operations::rename_archive_entries_from_bytes_with_limits(
            encrypted.get_ref(),
            &[(
                zarlib::ArchivePath::new("secret.txt").unwrap(),
                zarlib::ArchivePath::new("renamed.txt").unwrap()
            )],
            limits,
            1024 * 1024,
        )
        .is_err()
    );
    assert!(
        zarlib::operations::update_commit_details_from_bytes_with_limits(
            encrypted.get_ref(),
            "00000001",
            CommitDetailsUpdate {
                name: CommitField::Set("secret"),
                description: CommitField::Unchanged
            },
            limits,
            1024 * 1024,
        )
        .is_err()
    );
}

#[test]
fn selected_custom_metadata_replays_only_selected_commits() {
    use zarlib::MetadataType;
    use zarlib::operations::{
        ArchiveListingLimits, CommitSelection,
        read_selected_custom_metadata_from_reader_with_limits, update_custom_metadata,
    };
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("metadata.zar");
    let input = directory.path().join("file.txt");
    std::fs::write(&input, b"content").unwrap();
    let archive = path.to_str().unwrap();
    zarlib::operations::create_archive_with_encoding(
        archive,
        &[input],
        false,
        EncodingOptions::default(),
    )
    .unwrap();
    update_custom_metadata(
        archive,
        &[
            ("author".into(), MetadataType::String("me".into())),
            ("revision".into(), MetadataType::I64(3)),
        ],
        &[],
    )
    .unwrap();
    update_custom_metadata(archive, &[("revision".into(), MetadataType::I64(4))], &[]).unwrap();
    update_custom_metadata(archive, &[], &["author".into()]).unwrap();
    let bytes = std::fs::read(path).unwrap();
    let limits = ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: u64::MAX,
    };
    let read = |selection| {
        read_selected_custom_metadata_from_reader_with_limits(
            &mut std::io::Cursor::new(&bytes),
            selection,
            &PasswordSet::default(),
            limits,
        )
        .unwrap()
    };
    let all = read(CommitSelection::default());
    assert_eq!(all.len(), 1);
    assert_eq!(all["revision"], MetadataType::I64(4));
    let first = read(CommitSelection {
        to: Some("00000002"),
        ..Default::default()
    });
    assert_eq!(first["author"], MetadataType::String("me".into()));
    assert_eq!(first["revision"], MetadataType::I64(3));
    let last = read(CommitSelection {
        from: Some("00000004"),
        ..Default::default()
    });
    assert!(last.is_empty());
}

#[test]
fn bounded_encrypted_details_support_per_commit_passwords() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.zar");
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();
    let filters = FilterSet::default();
    create_archive_with_commit_details(
        path.to_str().unwrap(),
        &[first],
        false,
        EncodingOptions::default(),
        Some((
            b"first-password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )),
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &filters,
        },
        CommitDetails {
            name: Some("first"),
            description: None,
        },
    )
    .unwrap();
    add_archive_with_commit_details(
        path.to_str().unwrap(),
        &[second],
        EncodingOptions::default(),
        None,
        AddInputOptions::default(),
        &filters,
        Some((
            b"second-password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )),
        &PasswordSet::new(Some(b"first-password".to_vec())),
        CommitDetails {
            name: Some("second"),
            description: None,
        },
    )
    .unwrap();
    let original = std::fs::read(&path).unwrap();
    let mut passwords = PasswordSet::new(Some(b"first-password".to_vec()));
    passwords.insert_for_commit(2_u32.to_le_bytes(), b"second-password".to_vec());
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits::default(),
        max_commits: 10,
        max_total_header_size: 4 * 1024 * 1024,
    };
    let work = zarlib::operations::PasswordWorkLimits {
        max_memory_kib: 131_072,
        max_iterations: 4,
        max_parallelism: 4,
        max_total_kib_iterations: 131_072 * 4 * 10,
    };
    let update = CommitDetailsUpdate {
        name: CommitField::Set("renamed"),
        description: CommitField::Unchanged,
    };
    let rewrite = zarlib::operations::update_commit_details_from_bytes_with_passwords_and_limits;
    let remove = zarlib::operations::remove_archive_commits_from_bytes_with_passwords_and_limits;
    let delete_entries =
        zarlib::operations::remove_archive_entries_from_bytes_with_passwords_and_limits;
    let paths = [zarlib::ArchivePath::new("second").unwrap()];
    let new_encryption = Some((
        b"new-password".as_slice(),
        ContentAead::Aes256Gcm,
        EncryptionScope::HeaderAndData,
    ));
    assert!(
        delete_entries(
            &original,
            &paths,
            &passwords,
            None,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    assert!(
        delete_entries(
            &original,
            &paths,
            &PasswordSet::new(Some(b"wrong".to_vec())),
            new_encryption,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    assert!(
        delete_entries(
            &original,
            &paths,
            &passwords,
            new_encryption,
            limits,
            1024 * 1024,
            zarlib::operations::PasswordWorkLimits {
                max_total_kib_iterations: 0,
                ..work
            }
        )
        .is_err()
    );
    let deleted = delete_entries(
        &original,
        &paths,
        &passwords,
        new_encryption,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    let mut output_passwords = passwords.clone();
    output_passwords.insert_for_commit(3_u32.to_le_bytes(), b"new-password".to_vec());
    let deleted_view = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(deleted),
        zarlib::operations::CommitSelection::default(),
        &output_passwords,
        &filters,
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(deleted_view["first"], b"first");
    assert!(!deleted_view.contains_key("second"));
    let rename_entries =
        zarlib::operations::rename_archive_entries_from_bytes_with_passwords_and_limits;
    let moves = [(
        zarlib::ArchivePath::new("second").unwrap(),
        zarlib::ArchivePath::new("moved").unwrap(),
    )];
    assert!(
        rename_entries(
            &original,
            &moves,
            &passwords,
            None,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    let renamed = rename_entries(
        &original,
        &moves,
        &passwords,
        new_encryption,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    let renamed_view = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(renamed),
        zarlib::operations::CommitSelection::default(),
        &output_passwords,
        &filters,
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(renamed_view["moved"], b"second");
    assert!(!renamed_view.contains_key("second"));
    let update_metadata =
        zarlib::operations::update_custom_metadata_from_bytes_with_passwords_and_limits;
    let set = [(
        "classification".into(),
        zarlib::MetadataType::String("private".into()),
    )];
    assert!(
        update_metadata(
            &original,
            &set,
            &[],
            &passwords,
            None,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    let metadata_updated = update_metadata(
        &original,
        &set,
        &[],
        &passwords,
        new_encryption,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    let metadata = zarlib::operations::read_selected_custom_metadata_from_reader_with_limits(
        &mut std::io::Cursor::new(metadata_updated),
        zarlib::operations::CommitSelection::default(),
        &output_passwords,
        limits,
    )
    .unwrap();
    assert_eq!(
        metadata["classification"],
        zarlib::MetadataType::String("private".into())
    );
    let join = zarlib::operations::join_archive_from_bytes_with_passwords_and_limits;
    assert!(
        join(
            &original,
            "00000001",
            "00000002",
            &passwords,
            None,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    assert!(
        join(
            &original,
            "00000001",
            "00000002",
            &passwords,
            Some((
                b"new-password",
                ContentAead::Aes256Gcm,
                EncryptionScope::Header
            )),
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    let joined = join(
        &original,
        "00000001",
        "00000002",
        &passwords,
        new_encryption,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    let joined_view = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(joined),
        zarlib::operations::CommitSelection::default(),
        &output_passwords,
        &filters,
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(joined_view["first"], b"first");
    assert_eq!(joined_view["second"], b"second");
    assert!(
        remove(
            &original,
            &["00000002".into()],
            &PasswordSet::new(Some(b"first-password".to_vec())),
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    let removed = remove(
        &original,
        &["00000002".into()],
        &passwords,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    let retained = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(removed),
        zarlib::operations::CommitSelection::default(),
        &passwords,
        &filters,
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(retained["first"], b"first");
    assert!(!retained.contains_key("second"));
    let referenced_path = directory.path().join("referenced.zar");
    std::fs::write(&referenced_path, &original).unwrap();
    zarlib::operations::rename_archive_entry_with_encryption(
        referenced_path.to_str().unwrap(),
        &zarlib::ArchivePath::new("first").unwrap(),
        &zarlib::ArchivePath::new("moved").unwrap(),
        Some((
            b"first-password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )),
        &passwords,
    )
    .unwrap();
    let referenced = std::fs::read(referenced_path).unwrap();
    assert!(
        remove(
            &referenced,
            &["00000001".into()],
            &passwords,
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    assert!(
        rewrite(
            &original,
            "00000001",
            update,
            &PasswordSet::new(Some(b"first-password".to_vec())),
            limits,
            1024 * 1024,
            work
        )
        .is_err()
    );
    let rewritten = rewrite(
        &original,
        "00000001",
        update,
        &passwords,
        limits,
        1024 * 1024,
        work,
    )
    .unwrap();
    std::fs::write(&path, &rewritten).unwrap();
    let info = info_archive_with_passwords(path.to_str().unwrap(), false, &passwords).unwrap();
    assert_eq!(info[0].name.as_deref(), Some("renamed"));
    assert_eq!(info[1].name.as_deref(), Some("second"));
    let contents = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(rewritten),
        zarlib::operations::CommitSelection::default(),
        &passwords,
        &filters,
        limits,
        1024,
    )
    .unwrap();
    assert_eq!(contents["first"], b"first");
    assert_eq!(contents["second"], b"second");
}

#[test]
fn create_update_and_remove_commit_details_preserve_encrypted_history() {
    for (scope, algorithm) in [
        (EncryptionScope::Header, ContentAead::Aes256Gcm),
        (EncryptionScope::Data, ContentAead::Aes256Gcm),
        (
            EncryptionScope::HeaderAndData,
            ContentAead::ChaCha20Poly1305,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("archive.zar");
        let file = dir.path().join("input");
        let retained = dir.path().join("retained");
        std::fs::write(&file, b"before").unwrap();
        std::fs::write(&retained, b"retained contents").unwrap();
        let path = archive.to_str().unwrap();
        let filters = FilterSet::default();
        let encryption = Some((b"secret".as_slice(), algorithm, scope));
        let passwords = PasswordSet::new(Some(b"secret".to_vec()));
        create_archive_with_commit_details(
            path,
            &[file.clone(), retained],
            false,
            EncodingOptions::default(),
            encryption,
            None,
            CreateFilterOptions {
                input: CreateInputOptions::default(),
                filters: &filters,
            },
            CommitDetails {
                name: Some("initial"),
                description: Some("first"),
            },
        )
        .unwrap();
        let first_encrypted = std::fs::read(path).unwrap();
        let public_info =
            info_archive_with_passwords(path, false, &PasswordSet::default()).unwrap();
        assert_eq!(public_info[0].name.as_deref(), Some("initial"));
        if scope != EncryptionScope::Data {
            assert_eq!(public_info[0].description, None);
            let mut tampered = first_encrypted.clone();
            let position = tampered
                .windows(b"initial".len())
                .position(|bytes| bytes == b"initial")
                .unwrap();
            tampered[position..position + 7].copy_from_slice(b"forgery");
            let tampered_path = dir.path().join("tampered.zar");
            std::fs::write(&tampered_path, tampered).unwrap();
            assert!(
                info_archive_with_passwords(tampered_path.to_str().unwrap(), false, &passwords)
                    .is_err()
            );
        }
        let limits = zarlib::operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: 10,
            max_total_header_size: 4 * 1024 * 1024,
        };
        let work = zarlib::operations::PasswordWorkLimits {
            max_memory_kib: 131_072,
            max_iterations: 4,
            max_parallelism: 4,
            max_total_kib_iterations: 131_072 * 4 * 10,
        };
        let update = CommitDetailsUpdate {
            name: CommitField::Set("updated"),
            description: CommitField::Set("bounded"),
        };
        let rewrite =
            zarlib::operations::update_commit_details_from_bytes_with_passwords_and_limits;
        assert!(
            rewrite(
                &first_encrypted,
                "00000001",
                update,
                &PasswordSet::default(),
                limits,
                1024 * 1024,
                work
            )
            .is_err()
        );
        assert!(
            rewrite(
                &first_encrypted,
                "00000001",
                update,
                &PasswordSet::new(Some(b"wrong".to_vec())),
                limits,
                1024 * 1024,
                work
            )
            .is_err()
        );
        assert!(
            rewrite(
                &first_encrypted,
                "00000001",
                update,
                &passwords,
                limits,
                1024 * 1024,
                zarlib::operations::PasswordWorkLimits {
                    max_memory_kib: 0,
                    ..work
                }
            )
            .is_err()
        );
        let rewritten = rewrite(
            &first_encrypted,
            "00000001",
            update,
            &passwords,
            limits,
            1024 * 1024,
            work,
        )
        .unwrap();
        let rewritten_path = dir.path().join("rewritten.zar");
        std::fs::write(&rewritten_path, &rewritten).unwrap();
        let info = info_archive_with_passwords(rewritten_path.to_str().unwrap(), false, &passwords)
            .unwrap();
        assert_eq!(info[0].name.as_deref(), Some("updated"));
        assert_eq!(
            info_archive_with_passwords(
                rewritten_path.to_str().unwrap(),
                false,
                &PasswordSet::default()
            )
            .unwrap()[0]
                .name
                .as_deref(),
            Some("updated")
        );
        assert_eq!(info[0].description.as_deref(), Some("bounded"));
        let contents = zarlib::operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(rewritten),
            zarlib::operations::CommitSelection::default(),
            &passwords,
            &FilterSet::default(),
            limits,
            1024 * 1024,
        )
        .unwrap();
        assert_eq!(contents["input"], b"before");
        assert_eq!(contents["retained"], b"retained contents");
        assert_eq!(std::fs::read(path).unwrap(), first_encrypted);
        assert!(
            zarlib::operations::join_archive_from_bytes_with_limits(
                &first_encrypted,
                "00000001",
                "00000001",
                zarlib::operations::ArchiveListingLimits {
                    validation: zarlib::CommitValidationLimits::default(),
                    max_commits: 10,
                    max_total_header_size: 4 * 1024 * 1024
                },
                1024 * 1024,
            )
            .is_err()
        );
        std::fs::write(&file, b"after").unwrap();
        add_archive_with_commit_details(
            path,
            &[file],
            EncodingOptions::default(),
            None,
            AddInputOptions::default(),
            &filters,
            encryption,
            &passwords,
            CommitDetails {
                name: Some("next"),
                description: None,
            },
        )
        .unwrap();
        let before = std::fs::read(path).unwrap();
        let mut plain_input = std::io::Cursor::new(b"plain".to_vec());
        let mut plain_archive = std::io::Cursor::new(Vec::new());
        zarlib::operations::create_archive_from_readers(
            &mut plain_archive,
            &mut [zarlib::operations::StreamInput {
                path: "plain",
                reader: &mut plain_input,
            }],
            EncodingOptions::default(),
            None,
        )
        .unwrap();
        let append_limits = zarlib::operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: 10,
            max_total_header_size: 4 * 1024 * 1024,
        };
        assert!(
            zarlib::operations::append_archive_from_bytes_with_limits(
                &first_encrypted,
                plain_archive.get_ref(),
                append_limits,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            zarlib::operations::append_archive_from_bytes_with_limits(
                plain_archive.get_ref(),
                &first_encrypted,
                append_limits,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            zarlib::operations::remove_archive_commits_from_bytes_with_limits(
                &before,
                &["00000002".into()],
                zarlib::operations::ArchiveListingLimits {
                    validation: zarlib::CommitValidationLimits::default(),
                    max_commits: 10,
                    max_total_header_size: 4 * 1024 * 1024,
                },
                1024 * 1024,
            )
            .is_err()
        );
        if scope != EncryptionScope::Data {
            let limits = zarlib::operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits::default(),
                max_commits: 10,
                max_total_header_size: u64::MAX,
            };
            let work_limits = zarlib::operations::PasswordWorkLimits {
                max_memory_kib: 1_048_576,
                max_iterations: 10,
                max_parallelism: 16,
                max_total_kib_iterations: u64::MAX,
            };
            zarlib::operations::validate_archive_password_work(
                &mut std::io::Cursor::new(&before),
                limits.validation,
                limits.max_commits,
                work_limits,
            )
            .unwrap();
            assert!(
                zarlib::operations::validate_archive_password_work(
                    &mut std::io::Cursor::new(&before),
                    limits.validation,
                    1,
                    work_limits,
                )
                .is_err()
            );
            for rejected in [
                zarlib::operations::PasswordWorkLimits {
                    max_memory_kib: 1,
                    ..work_limits
                },
                zarlib::operations::PasswordWorkLimits {
                    max_iterations: 1,
                    ..work_limits
                },
                zarlib::operations::PasswordWorkLimits {
                    max_parallelism: 0,
                    ..work_limits
                },
                zarlib::operations::PasswordWorkLimits {
                    max_total_kib_iterations: 1,
                    ..work_limits
                },
                zarlib::operations::PasswordWorkLimits {
                    max_total_kib_iterations: 65_536 * 3,
                    ..work_limits
                },
            ] {
                assert!(
                    zarlib::operations::validate_archive_password_work(
                        &mut std::io::Cursor::new(&before),
                        limits.validation,
                        limits.max_commits,
                        rejected,
                    )
                    .is_err()
                );
            }
            let ids = zarlib::operations::list_commit_ids_from_reader_with_limits(
                &mut std::io::Cursor::new(&before),
                limits.validation,
                limits.max_commits,
            )
            .unwrap();
            assert_eq!(
                ids.into_iter().map(u32::from_le_bytes).collect::<Vec<_>>(),
                [1, 2]
            );
            assert_eq!(
                u32::from_le_bytes(
                    zarlib::operations::resolve_commit_name_from_reader_with_limits(
                        &mut std::io::Cursor::new(&before),
                        "initial",
                        &PasswordSet::default(),
                        limits,
                    )
                    .unwrap()
                ),
                1
            );
            assert_eq!(
                u32::from_le_bytes(
                    zarlib::operations::resolve_commit_name_from_reader_with_limits(
                        &mut std::io::Cursor::new(&before),
                        "initial",
                        &passwords,
                        limits,
                    )
                    .unwrap()
                ),
                1
            );
        }
        let update = CommitDetailsUpdate {
            name: CommitField::Set("changed_1"),
            description: CommitField::Set("new description"),
        };
        assert!(update_commit_details(path, "00000001", update, &PasswordSet::default()).is_err());
        assert!(
            update_commit_details(
                path,
                "00000001",
                update,
                &PasswordSet::new(Some(b"wrong".to_vec()))
            )
            .is_err()
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
        update_commit_details(path, "00000001", update, &passwords).unwrap();
        let public_info =
            info_archive_with_passwords(path, false, &PasswordSet::default()).unwrap();
        assert_eq!(public_info[0].name.as_deref(), Some("changed_1"));
        assert_eq!(public_info[1].name.as_deref(), Some("next"));
        if scope != EncryptionScope::Data {
            assert_eq!(public_info[0].description, None);
        }
        let names = vec!["changed_*".to_owned()];
        assert_eq!(
            zarlib::operations::selected_commit_ids(
                path,
                zarlib::operations::CommitSelection {
                    names: &names,
                    ..Default::default()
                },
                &PasswordSet::default(),
            )
            .unwrap(),
            vec![1u32.to_le_bytes()]
        );
        let info = info_archive_with_passwords(path, false, &passwords).unwrap();
        assert_eq!(info.len(), 2);
        assert_eq!(info[0].name.as_deref(), Some("changed_1"));
        assert_eq!(info[0].description.as_deref(), Some("new description"));
        assert_eq!(info[1].name.as_deref(), Some("next"));
        let diff = zarlib::operations::diff_archive_with_passwords(
            path, "00000001", "00000002", &passwords,
        )
        .unwrap();
        assert_eq!(diff.changed.len(), 1);
        let prepared =
            zarlib::operations::PreparedExtraction::new_complete(path, None, &passwords).unwrap();
        assert_eq!(prepared.read_file_range("input", 0, 100).unwrap(), b"after");
        assert_eq!(
            prepared.read_file_range("retained", 0, 100).unwrap(),
            b"retained contents"
        );
        update_commit_details(
            path,
            "00000001",
            CommitDetailsUpdate {
                name: CommitField::Remove,
                description: CommitField::Remove,
            },
            &passwords,
        )
        .unwrap();
        let info = info_archive_with_passwords(path, false, &passwords).unwrap();
        assert_eq!(info[0].name, None);
        assert_eq!(info[0].description, None);
        assert_eq!(
            info_archive_with_passwords(path, false, &PasswordSet::default()).unwrap()[0].name,
            None
        );
    }
}

#[test]
fn invalid_commit_details_do_not_change_archive() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("archive.zar");
    let file = dir.path().join("input");
    std::fs::write(&file, b"data").unwrap();
    let path = archive.to_str().unwrap();
    zarlib::operations::create_archive(path, &[file]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let before = std::fs::read(path).unwrap();
    for name in ["", "invalid-name", "x".repeat(65).as_str()] {
        assert!(
            update_commit_details(
                path,
                "00000001",
                CommitDetailsUpdate {
                    name: CommitField::Set(name),
                    ..Default::default()
                },
                &PasswordSet::default()
            )
            .is_err()
        );
    }
    for description in [
        "x".repeat(129),
        (0..9).map(|_| "line").collect::<Vec<_>>().join("\n"),
    ] {
        assert!(
            update_commit_details(
                path,
                "00000001",
                CommitDetailsUpdate {
                    description: CommitField::Set(&description),
                    ..Default::default()
                },
                &PasswordSet::default()
            )
            .is_err()
        );
    }
    assert!(
        update_commit_details(
            path,
            "ffffffff",
            CommitDetailsUpdate {
                name: CommitField::Set("valid"),
                ..Default::default()
            },
            &PasswordSet::default()
        )
        .is_err()
    );
    assert_eq!(std::fs::read(path).unwrap(), before);
    let name = "a".repeat(64);
    let description = (0..8)
        .map(|_| "é".repeat(128))
        .collect::<Vec<_>>()
        .join("\n");
    update_commit_details(
        path,
        "00000001",
        CommitDetailsUpdate {
            name: CommitField::Set(&name),
            description: CommitField::Set(&description),
        },
        &PasswordSet::default(),
    )
    .unwrap();
    let info = info_archive_with_passwords(path, false, &PasswordSet::default()).unwrap();
    assert_eq!(info[0].name.as_deref(), Some(name.as_str()));
    assert_eq!(info[0].description.as_deref(), Some(description.as_str()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn joining_commits_sets_the_requested_commit_details() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    std::fs::write(&first, b"first").unwrap();
    create_archive_with_commit_details(
        archive.to_str().unwrap(),
        std::slice::from_ref(&first),
        false,
        EncodingOptions::default(),
        None,
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &FilterSet::default(),
        },
        CommitDetails {
            name: Some("first"),
            description: Some("first description"),
        },
    )
    .unwrap();
    std::fs::write(&second, b"second").unwrap();
    add_archive_with_commit_details(
        archive.to_str().unwrap(),
        &[second],
        EncodingOptions::default(),
        None,
        AddInputOptions::default(),
        &FilterSet::default(),
        None,
        &PasswordSet::default(),
        CommitDetails {
            name: Some("second"),
            description: Some("second description"),
        },
    )
    .unwrap();

    join_archive_with_encoding_progress_and_commit_details(
        archive.to_str().unwrap(),
        "00000001",
        "00000002",
        EncodingOptions::default(),
        None,
        &PasswordSet::default(),
        CommitDetailsUpdate {
            name: CommitField::Set("combined"),
            description: CommitField::Set("combined description"),
        },
    )
    .unwrap();

    let commits =
        info_archive_with_passwords(archive.to_str().unwrap(), false, &PasswordSet::default())
            .unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].name.as_deref(), Some("combined"));
    assert_eq!(
        commits[0].description.as_deref(),
        Some("combined description")
    );
}

#[test]
fn selected_listing_uses_details_from_selected_revision() {
    use zarlib::operations::{
        CommitSelection, list_archive_with_details_and_passwords,
        list_archive_with_details_and_selection,
    };
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("archive.zar");
    let input = dir.path().join("file");
    let path = archive.to_str().unwrap();
    std::fs::write(&input, vec![b'a'; 1024]).unwrap();
    zarlib::operations::create_archive(path, std::slice::from_ref(&input)).unwrap();
    std::fs::write(&input, vec![b'b'; 2048]).unwrap();
    zarlib::operations::add_archive(path, std::slice::from_ref(&input)).unwrap();
    std::fs::write(&input, vec![b'c'; 4096]).unwrap();
    zarlib::operations::add_archive(path, &[input]).unwrap();
    let passwords = PasswordSet::default();
    let (toc, details) = list_archive_with_details_and_selection(
        path,
        CommitSelection {
            from: Some("00000002"),
            to: Some("00000002"),
            names: &[],
        },
        &passwords,
    )
    .unwrap();
    let (_, expected) =
        list_archive_with_details_and_passwords(path, Some("00000002"), &passwords).unwrap();
    assert_eq!(details, expected);
    assert!(
        matches!(toc.iter().next().unwrap().1, zarlib::TocEntry::File(file) if file.size == 2048)
    );
}

#[test]
fn commit_selection_applies_only_selected_changes_and_keeps_referenced_blocks() {
    use zarlib::operations::{
        CollisionPolicy, CommitSelection, ExistingPolicy, ExtractionFrameValidation,
        ExtractionOptions, cross_commit_references, extract_archive_to_memory_with_selection,
        extract_archive_with_selection, list_archive_with_details_and_selection,
        list_archive_with_selection,
    };

    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("archive.zar");
    let first = dir.path().join("first.txt");
    let copy = dir.path().join("copy.txt");
    let last = dir.path().join("last.txt");
    std::fs::write(&first, b"shared content").unwrap();
    let path = archive.to_str().unwrap();
    let filters = FilterSet::default();
    let passwords = PasswordSet::default();
    create_archive_with_commit_details(
        path,
        &[first],
        false,
        EncodingOptions::default(),
        None,
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &filters,
        },
        CommitDetails {
            name: Some("initial"),
            description: None,
        },
    )
    .unwrap();
    std::fs::write(&copy, b"shared content").unwrap();
    add_archive_with_commit_details(
        path,
        &[copy],
        EncodingOptions::default(),
        None,
        AddInputOptions::default(),
        &filters,
        None,
        &passwords,
        CommitDetails {
            name: Some("backup_1"),
            description: None,
        },
    )
    .unwrap();
    std::fs::write(&last, b"last").unwrap();
    add_archive_with_commit_details(
        path,
        &[last],
        EncodingOptions::default(),
        None,
        AddInputOptions::default(),
        &filters,
        None,
        &passwords,
        CommitDetails::default(),
    )
    .unwrap();
    assert_eq!(cross_commit_references(path).unwrap().len(), 1);
    let bytes = std::fs::read(path).unwrap();
    let validate = zarlib::CommitValidationLimits::default();
    let limits = zarlib::operations::ArchiveListingLimits {
        validation: validate,
        max_commits: 10,
        max_total_header_size: u64::MAX,
    };
    let ids = zarlib::operations::list_commit_ids_from_reader_with_limits(
        &mut std::io::Cursor::new(&bytes),
        limits.validation,
        limits.max_commits,
    )
    .unwrap();
    assert_eq!(
        ids.into_iter().map(u32::from_le_bytes).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert!(
        zarlib::operations::list_commit_ids_from_reader_with_limits(
            &mut std::io::Cursor::new(&bytes),
            limits.validation,
            2,
        )
        .is_err()
    );
    assert!(
        zarlib::operations::list_commit_ids_from_reader_with_limits(
            &mut std::io::Cursor::new(&bytes),
            zarlib::CommitValidationLimits {
                max_frame_payload_size: 1,
                ..limits.validation
            },
            limits.max_commits,
        )
        .is_err()
    );
    assert_eq!(
        u32::from_le_bytes(
            zarlib::operations::resolve_commit_name_from_reader_with_limits(
                &mut std::io::Cursor::new(&bytes),
                "backup_1",
                &passwords,
                limits,
            )
            .unwrap()
        ),
        2,
    );
    assert!(
        zarlib::operations::resolve_commit_name_from_reader_with_limits(
            &mut std::io::Cursor::new(&bytes),
            "missing",
            &passwords,
            limits,
        )
        .is_err()
    );
    let duplicate = dir.path().join("duplicate.zar");
    std::fs::write(&duplicate, &bytes).unwrap();
    update_commit_details(
        duplicate.to_str().unwrap(),
        "00000002",
        CommitDetailsUpdate {
            name: CommitField::Set("initial"),
            description: CommitField::Unchanged,
        },
        &passwords,
    )
    .unwrap();
    assert!(
        zarlib::operations::resolve_commit_name_from_reader_with_limits(
            &mut std::io::Cursor::new(std::fs::read(duplicate).unwrap()),
            "initial",
            &passwords,
            limits,
        )
        .is_err()
    );
    for limits in [
        zarlib::operations::ArchiveListingLimits {
            validation: validate,
            max_commits: 2,
            max_total_header_size: u64::MAX,
        },
        zarlib::operations::ArchiveListingLimits {
            validation: validate,
            max_commits: 10,
            max_total_header_size: 1,
        },
        zarlib::operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits {
                max_logical_header_size: 1,
                ..validate
            },
            max_commits: 10,
            max_total_header_size: u64::MAX,
        },
    ] {
        assert!(
            zarlib::operations::list_archive_reader_with_selection_and_limits(
                &mut std::io::Cursor::new(&bytes),
                CommitSelection::default(),
                &passwords,
                limits,
            )
            .is_err()
        );
    }
    let names = vec!["backup_*".to_owned()];
    let unmatched_names = vec!["missing-*".to_owned()];
    let empty = zarlib::operations::copy_selected_commits_from_bytes_with_limits(
        &bytes,
        CommitSelection {
            names: &unmatched_names,
            ..Default::default()
        },
        &passwords,
        limits,
        1024 * 1024,
    )
    .unwrap();
    let empty_files = zarlib::operations::extract_archive_reader_to_memory_with_limits(
        &mut std::io::Cursor::new(empty.archive),
        CommitSelection::default(),
        &passwords,
        &filters,
        limits,
        1024 * 1024,
    )
    .unwrap();
    assert!(empty_files.is_empty());
    let selections = [
        CommitSelection {
            from: Some("00000002"),
            to: Some("00000002"),
            names: &[],
        },
        CommitSelection {
            from: None,
            to: None,
            names: &names,
        },
    ];
    for selection in selections {
        let copied = zarlib::operations::copy_selected_commits_from_bytes_with_limits(
            &bytes,
            selection,
            &passwords,
            limits,
            1024 * 1024,
        )
        .unwrap();
        assert_eq!(copied.skipped_files, 0);
        assert_eq!(
            zarlib::operations::list_commit_ids_from_reader_with_limits(
                &mut std::io::Cursor::new(&copied.archive),
                limits.validation,
                limits.max_commits,
            )
            .unwrap()
            .into_iter()
            .map(u32::from_le_bytes)
            .collect::<Vec<_>>(),
            [1, 2]
        );
        let copied_files = zarlib::operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&copied.archive),
            CommitSelection::default(),
            &passwords,
            &filters,
            limits,
            1024 * 1024,
        )
        .unwrap();
        assert_eq!(copied_files["copy.txt"], b"shared content");
        assert_eq!(copied_files["first.txt"], b"shared content");
        assert!(!copied_files.contains_key("last.txt"));
        let toc = list_archive_with_selection(path, selection, &passwords).unwrap();
        let mut reader = std::io::Cursor::new(std::fs::read(path).unwrap());
        assert_eq!(
            zarlib::operations::list_archive_reader_with_selection(
                &mut reader,
                selection,
                &passwords
            )
            .unwrap(),
            toc
        );
        let (detailed_toc, details) =
            list_archive_with_details_and_selection(path, selection, &passwords).unwrap();
        assert_eq!(detailed_toc, toc);
        assert_eq!(details.len(), 1);
        assert_eq!(
            toc.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
            ["copy.txt"]
        );
        let contents = extract_archive_to_memory_with_selection(
            path, selection, &passwords, None, 0, &filters,
        )
        .unwrap();
        assert_eq!(contents.len(), 1);
        assert_eq!(contents["copy.txt"], b"shared content");
        let bytes = std::fs::read(path).unwrap();
        let limits = zarlib::operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: 10,
            max_total_header_size: 16 * 1024 * 1024,
        };
        let read = |size| {
            zarlib::operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&bytes),
                selection,
                &passwords,
                &filters,
                limits,
                size,
            )
        };
        assert_eq!(read(14).unwrap(), contents);
        assert!(read(13).is_err());
        let destination = dir.path().join(if selection.from.is_some() {
            "range"
        } else {
            "names"
        });
        extract_archive_with_selection(
            path,
            &destination,
            ExtractionOptions {
                dry_run: false,
                to: selection.to,
                collision_policy: CollisionPolicy::Rename,
                existing_policy: ExistingPolicy::Error,
                restore_metadata: false,
                restore_symlinks: false,
                allow_external_link_targets: false,
                restore_devices: false,
                strip_top_level: false,
            },
            selection,
            &passwords,
            None,
            &filters,
            ExtractionFrameValidation::default(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(destination.join("copy.txt")).unwrap(),
            b"shared content"
        );
        assert!(!destination.join("first.txt").exists());
        assert!(!destination.join("last.txt").exists());
    }

    let all_names = vec!["*".to_owned()];
    let selected = list_archive_with_selection(
        path,
        CommitSelection {
            names: &all_names,
            ..Default::default()
        },
        &passwords,
    )
    .unwrap();
    assert_eq!(selected.len(), 2);
    let tail = list_archive_with_selection(
        path,
        CommitSelection {
            from: Some("00000002"),
            ..Default::default()
        },
        &passwords,
    )
    .unwrap();
    assert_eq!(
        tail.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        ["copy.txt", "last.txt"]
    );
    let invalid_pattern = vec!["[".to_owned()];
    for selection in [
        CommitSelection {
            from: Some("00000003"),
            to: Some("00000002"),
            names: &[],
        },
        CommitSelection {
            from: Some("00000009"),
            ..Default::default()
        },
        CommitSelection {
            to: Some("00000009"),
            ..Default::default()
        },
        CommitSelection {
            from: Some("00000001"),
            names: &names,
            ..Default::default()
        },
        CommitSelection {
            names: &invalid_pattern,
            ..Default::default()
        },
    ] {
        assert!(list_archive_with_selection(path, selection, &passwords).is_err());
    }
}

#[test]
fn selected_extraction_skips_unrelated_encrypted_data_but_not_required_data() {
    use zarlib::operations::{
        CommitSelection, extract_archive_to_memory_with_selection, list_archive_with_selection,
    };

    for (duplicate, needs_password) in [(false, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("archive.zar");
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        std::fs::write(&first, b"secret data").unwrap();
        std::fs::write(
            &second,
            if duplicate {
                b"secret data"
            } else {
                b"other data!"
            },
        )
        .unwrap();
        let path = archive.to_str().unwrap();
        let filters = FilterSet::default();
        let passwords = PasswordSet::new(Some(b"password".to_vec()));
        create_archive_with_commit_details(
            path,
            &[first],
            false,
            EncodingOptions::default(),
            Some((b"password", ContentAead::Aes256Gcm, EncryptionScope::Data)),
            None,
            CreateFilterOptions {
                input: CreateInputOptions::default(),
                filters: &filters,
            },
            CommitDetails {
                name: Some("first"),
                description: None,
            },
        )
        .unwrap();
        add_archive_with_commit_details(
            path,
            &[second],
            EncodingOptions::default(),
            None,
            AddInputOptions::default(),
            &filters,
            Some((b"password", ContentAead::Aes256Gcm, EncryptionScope::Data)),
            &passwords,
            CommitDetails {
                name: Some("second"),
                description: None,
            },
        )
        .unwrap();
        let references =
            zarlib::operations::cross_commit_references_with_passwords(path, &passwords).unwrap();
        assert_eq!(references.len(), usize::from(duplicate));
        let names = vec!["second".to_owned()];
        let selection = CommitSelection {
            names: &names,
            ..Default::default()
        };
        assert_eq!(
            list_archive_with_selection(path, selection, &PasswordSet::default())
                .unwrap()
                .len(),
            1
        );
        let mut second_password = PasswordSet::default();
        second_password.insert_for_commit(2_u32.to_le_bytes(), b"password".to_vec());
        let result = extract_archive_to_memory_with_selection(
            path,
            selection,
            &second_password,
            None,
            0,
            &filters,
        );
        assert_eq!(result.is_err(), needs_password);
        let contents = extract_archive_to_memory_with_selection(
            path, selection, &passwords, None, 0, &filters,
        )
        .unwrap();
        let archive_bytes = std::fs::read(path).unwrap();
        let limits = zarlib::operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: 10,
            max_total_header_size: 16 * 1024 * 1024,
        };
        let read = |passwords| {
            zarlib::operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&archive_bytes),
                selection,
                passwords,
                &filters,
                limits,
                1024,
            )
        };
        assert_eq!(read(&second_password).is_err(), needs_password);
        assert_eq!(read(&passwords).unwrap(), contents);
        let block_limit = zarlib::operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits {
                max_uncompressed_block_size: 1,
                ..limits.validation
            },
            ..limits
        };
        assert!(
            zarlib::operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&archive_bytes),
                selection,
                &passwords,
                &filters,
                block_limit,
                1024,
            )
            .is_err()
        );
        let no_blocks = zarlib::operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits {
                max_blocks: 0,
                ..limits.validation
            },
            ..limits
        };
        assert!(
            zarlib::operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&archive_bytes),
                selection,
                &passwords,
                &filters,
                no_blocks,
                1024,
            )
            .is_err()
        );
        assert_eq!(
            contents["second"],
            if duplicate {
                b"secret data"
            } else {
                b"other data!"
            }
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    let archive = dir.path().join("archive.zar");
    std::fs::write(&file, b"secret").unwrap();
    let filters = FilterSet::default();
    create_archive_with_commit_details(
        archive.to_str().unwrap(),
        &[file],
        false,
        EncodingOptions::default(),
        Some((b"password", ContentAead::Aes256Gcm, EncryptionScope::Header)),
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &filters,
        },
        CommitDetails {
            name: Some("hidden"),
            description: None,
        },
    )
    .unwrap();
    let names = vec!["*".to_owned()];
    let mut locked_reader = std::io::Cursor::new(std::fs::read(&archive).unwrap());
    assert!(
        zarlib::operations::list_archive_reader_with_selection(
            &mut locked_reader,
            CommitSelection::default(),
            &PasswordSet::default(),
        )
        .is_err()
    );
    let selection = CommitSelection {
        names: &names,
        ..Default::default()
    };
    assert!(
        list_archive_with_selection(
            archive.to_str().unwrap(),
            selection,
            &PasswordSet::default()
        )
        .is_err()
    );
    assert_eq!(
        list_archive_with_selection(
            archive.to_str().unwrap(),
            selection,
            &PasswordSet::new(Some(b"password".to_vec()))
        )
        .unwrap()
        .len(),
        1
    );
}
