//! Tests for archive input readers.

use crate::operations::common::{Progress, ProgressReporter};
use crate::operations::pipeline::{TreeEntry, TreeEntryKind};
use crate::{ArchivePath, DeviceKind, EntryMetadata};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::common::*;
use super::seven_zip::*;
use super::types::TarImportMetadata;
use super::zip::*;
use super::*;

#[cfg(test)]
mod import_tests {
    use super::*;
    use std::fs;

    fn append_global_pax(builder: &mut ::tar::Builder<Vec<u8>>, records: &[(&str, &[u8])]) {
        let mut contents = Vec::new();
        for (key, value) in records {
            let mut length = key.len() + value.len() + 3;
            loop {
                let updated = key.len() + value.len() + length.to_string().len() + 3;
                if updated == length {
                    break;
                }
                length = updated;
            }
            contents.extend_from_slice(format!("{length} {key}=").as_bytes());
            contents.extend_from_slice(value);
            contents.push(b'\n');
        }

        let mut header = ::tar::Header::new_ustar();
        header.set_path("GlobalHead.0").unwrap();
        header.set_entry_type(::tar::EntryType::XGlobalHeader);
        header.set_size(contents.len() as u64);
        header.set_cksum();
        builder.append(&header, &contents[..]).unwrap();
    }

    #[test]
    fn relative_gzip_import_does_not_duplicate_temporary_files_when_scanning_parent() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let mut encoder = flate2::write::GzEncoder::new(
            File::create(root.join("payload.txt.gz")).unwrap(),
            flate2::Compression::default(),
        );
        encoder.write_all(b"gzip contents").unwrap();
        encoder.finish().unwrap();
        std::fs::write(root.join("plain.txt"), b"plain").unwrap();
        let scanned = scan_input_paths(
            &[PathBuf::from("payload.txt.gz"), PathBuf::from(".")],
            &root,
            &root,
            None,
        )
        .unwrap();
        let imported: Vec<_> = scanned
            .entries
            .iter()
            .filter(|entry| entry.archive_path == "payload.txt")
            .collect();
        assert_eq!(imported.len(), 1);
        assert_eq!(
            std::fs::read(&imported[0].source_path).unwrap(),
            b"gzip contents"
        );
        assert!(
            scanned
                .entries
                .iter()
                .any(|entry| entry.archive_path == "plain.txt")
        );
        assert!(
            !scanned
                .entries
                .iter()
                .any(|entry| entry.archive_path.contains(".zarlib-archive-import-"))
        );
    }

    #[test]
    fn imports_local_pax_fields_and_warns_for_unrepresented_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = ::tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([
                ("path", b"renamed/file".as_slice()),
                ("mtime", b"-0.1239".as_slice()),
                ("atime", b"1.25".as_slice()),
                ("uid", b"42".as_slice()),
                ("gid", b"13".as_slice()),
                ("uname", b"pax-owner".as_slice()),
                ("gname", b"pax-group".as_slice()),
                ("SCHILY.mode", b"100640".as_slice()),
                ("LIBARCHIVE.creationtime", b"2.5".as_slice()),
                ("SCHILY.xattr.user.note", b"present".as_slice()),
            ])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_size(4);
        header.set_mode(0o644);
        header.set_uid(1);
        header.set_gid(2);
        header.set_mtime(9);
        builder
            .append_data(&mut header, "original", &b"data"[..])
            .unwrap();
        builder
            .append_pax_extensions([("linkpath", b"renamed/file".as_slice())])
            .unwrap();
        let mut link_header = ::tar::Header::new_ustar();
        link_header.set_entry_type(::tar::EntryType::Symlink);
        link_header.set_size(0);
        link_header.set_link_name("incorrect").unwrap();
        builder
            .append_data(&mut link_header, "renamed/link", &[][..])
            .unwrap();

        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();

        assert_eq!(std::fs::read(output.join("renamed/file")).unwrap(), b"data");
        assert_eq!(
            std::fs::read_link(output.join("renamed/link")).unwrap(),
            PathBuf::from("renamed/file")
        );
        let metadata = &imported.entries["renamed/file"];
        assert_eq!(metadata.owner, Some(42));
        assert_eq!(metadata.owner_name.as_deref(), Some("pax-owner"));
        assert_eq!(metadata.group, Some(13));
        assert_eq!(metadata.group_name.as_deref(), Some("pax-group"));
        assert_eq!(metadata.permissions, Some(0o640));
        assert_eq!(metadata.modified_unix_millis, Some(-123));
        assert_eq!(metadata.accessed_unix_millis, Some(1250));
        assert_eq!(metadata.created_unix_millis, Some(2500));
        assert!(
            imported
                .warnings
                .iter()
                .any(|warning| warning.contains("SCHILY.xattr.user.note"))
        );
    }

    #[test]
    fn applies_global_pax_fields_with_local_overrides() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = ::tar::Builder::new(Vec::new());
        append_global_pax(
            &mut builder,
            &[
                ("mtime", b"1.75"),
                ("uid", b"23"),
                ("uname", b"global-owner"),
                ("gname", b"global-group"),
            ],
        );
        builder
            .append_pax_extensions([
                ("mtime", b"2.125".as_slice()),
                ("uid", b"42".as_slice()),
                ("uname", b"local-owner".as_slice()),
            ])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "local", &b"a"[..])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "global", &b"b"[..])
            .unwrap();

        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();
        assert_eq!(imported.entries["local"].modified_unix_millis, Some(2125));
        assert_eq!(imported.entries["local"].owner, Some(42));
        assert_eq!(
            imported.entries["local"].owner_name.as_deref(),
            Some("local-owner")
        );
        assert_eq!(
            imported.entries["local"].group_name.as_deref(),
            Some("global-group")
        );
        assert_eq!(imported.entries["global"].modified_unix_millis, Some(1750));
        assert_eq!(imported.entries["global"].owner, Some(23));
        assert_eq!(
            imported.entries["global"].owner_name.as_deref(),
            Some("global-owner")
        );
        assert_eq!(
            imported.entries["global"].group_name.as_deref(),
            Some("global-group")
        );
    }

    #[test]
    fn falls_back_to_tar_header_owner_and_group_names() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = ::tar::Builder::new(Vec::new());
        let mut header = ::tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        header.set_username("header-owner").unwrap();
        header.set_groupname("header-group").unwrap();
        builder
            .append_data(&mut header, "entry", &b"x"[..])
            .unwrap();

        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();
        assert_eq!(
            imported.entries["entry"].owner_name.as_deref(),
            Some("header-owner")
        );
        assert_eq!(
            imported.entries["entry"].group_name.as_deref(),
            Some("header-group")
        );
    }

    #[test]
    fn attaches_pax_metadata_to_scanned_archive_entries() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = ::tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([
                ("mtime", b"4.75".as_slice()),
                ("SCHILY.xattr.user.note", b"present".as_slice()),
            ])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder.append_data(&mut header, "file", &b"x"[..]).unwrap();
        let archive = builder.into_inner().unwrap();
        let source = directory.path().join("input.tar");
        std::fs::write(&source, archive).unwrap();

        let scanned = scan_input_paths(
            std::slice::from_ref(&source),
            directory.path(),
            directory.path(),
            None,
        )
        .unwrap();
        let entry = scanned
            .entries
            .iter()
            .find(|entry| entry.archive_path == "file")
            .unwrap();
        assert_eq!(entry.modified_unix_millis, Some(4750));
        assert_eq!(
            entry
                .archive_metadata
                .as_ref()
                .unwrap()
                .modified_unix_millis,
            Some(4750)
        );
        assert!(
            scanned
                .warnings
                .iter()
                .any(|warning| warning.contains("SCHILY.xattr.user.note"))
        );
    }

    #[test]
    fn rejects_global_pax_size_overrides() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = ::tar::Builder::new(Vec::new());
        append_global_pax(&mut builder, &[("size", b"0")]);
        let mut header = ::tar::Header::new_ustar();
        header.set_size(0);
        header.set_mode(0o644);
        builder.append_data(&mut header, "file", &[][..]).unwrap();
        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();

        let error = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("global PAX size"));
        assert!(!output.join("file").exists());
    }

    #[test]
    fn parses_pax_timestamps_without_floating_point_rounding() {
        assert_eq!(parse_pax_timestamp("1.2349").unwrap(), 1234);
        assert_eq!(parse_pax_timestamp("-0.1239").unwrap(), -123);
        assert_eq!(parse_pax_timestamp("-1.5").unwrap(), -1500);
        assert!(parse_pax_timestamp("1e3").is_err());
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn parallel_tar_gzip_extraction_verifies_concatenated_members() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let mut tar_builder = ::tar::Builder::new(Vec::new());
        let mut header = ::tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        tar_builder
            .append_data(&mut header, "payload", &b"data"[..])
            .unwrap();
        let tar_bytes = tar_builder.into_inner().unwrap();

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&tar_bytes).unwrap();
        let mut gzip = encoder.finish().unwrap();
        let empty_member =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default())
                .finish()
                .unwrap();
        gzip.extend_from_slice(&empty_member);

        let source = directory.path().join("archive.tar.gz");
        std::fs::write(&source, &gzip).unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        extract_tar_gzip(&source, &output, &ProgressReporter(None)).unwrap();
        assert_eq!(std::fs::read(output.join("payload")).unwrap(), b"data");

        let mut corrupted = gzip;
        let crc_index = corrupted.len() - 8;
        corrupted[crc_index] ^= 1;
        std::fs::write(&source, corrupted).unwrap();
        let corrupt_output = directory.path().join("corrupt-output");
        std::fs::create_dir(&corrupt_output).unwrap();
        let error =
            extract_tar_gzip(&source, &corrupt_output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("CRC32"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn xz_reader_parallel_and_memory_fallback_round_trip() {
        use std::io::Write as _;

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.xz");
        let data = (0..256 * 1024)
            .map(|index| (index % 251) as u8)
            .collect::<Vec<_>>();
        let options = lzma_turbo::LzmaEncProps::xz_preset(1, false)
            .unwrap()
            .with_dict_size(64 * 1024);
        let mut writer = lzma_turbo::XzWriter::new(Vec::new(), &options).unwrap();
        writer.set_block_size(64 * 1024);
        writer.set_threads(2);
        writer.write_all(&data).unwrap();
        let compressed = writer.finish().unwrap();
        fs::write(&source, compressed).unwrap();

        let inspector = lzma_turbo::XzParallelReader::with_options(
            File::open(&source).unwrap(),
            lzma_turbo::XzOptions::default().with_threads(2),
        )
        .unwrap();
        assert!(inspector.block_count() > 1);
        for memory_limit in [u64::MAX, 1] {
            let mut reader = open_xz_reader_with_budget(&source, 4, memory_limit).unwrap();
            let mut decoded = Vec::new();
            reader.read_to_end(&mut decoded).unwrap();
            assert_eq!(decoded, data);
        }
    }

    #[test]
    fn seven_zip_import_handles_directories_and_reparse_points() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.7z");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&source).unwrap()).unwrap();
        writer
            .push_archive_entry(
                sevenz_turbo::ArchiveEntry::new_directory("empty"),
                None::<&[u8]>,
            )
            .unwrap();
        writer.finish().unwrap();
        extract_7z(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(output.join("empty").is_dir());

        let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&source).unwrap()).unwrap();
        let mut entry = sevenz_turbo::ArchiveEntry::new_file("link");
        entry.has_windows_attributes = true;
        entry.windows_attributes = 0x400;
        writer
            .push_archive_entry(entry, Some(&b"target"[..]))
            .unwrap();
        writer.finish().unwrap();
        let links = extract_7z(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(matches!(
            &links[0].kind,
            TreeEntryKind::WindowsReparsePoint {
                tag: crate::windows_reparse::SYMLINK_TAG,
                is_directory: false,
                ..
            }
        ));
        assert!(!output.join("link").exists());

        let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&source).unwrap()).unwrap();
        let mut entry = sevenz_turbo::ArchiveEntry::new_file("deleted");
        entry.has_stream = false;
        entry.is_anti_item = true;
        writer.push_archive_entry(entry, None::<&[u8]>).unwrap();
        writer.finish().unwrap();
        let error = extract_7z(&source, &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("anti-items are not supported"));
        assert!(!output.join("deleted").exists());
    }

    #[test]
    fn zip_imports_symbolic_links_and_rejects_duplicate_entries() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.zip");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut writer = ::zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .add_symlink("link", "target", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        let links = extract_zip(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(matches!(
            &links[0].kind,
            TreeEntryKind::Symlink { target } if target == "target"
        ));
        assert!(!output.join("link").exists());

        let mut writer = ::zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file(
                "junction",
                ::zip::write::SimpleFileOptions::default().external_attributes(0x410),
            )
            .unwrap();
        writer.write_all(br"C:\target").unwrap();
        writer.finish().unwrap();
        let imported = extract_zip(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(matches!(
            &imported[0].kind,
            TreeEntryKind::WindowsReparsePoint {
                tag: crate::windows_reparse::MOUNT_POINT_TAG,
                is_directory: true,
                data,
            } if crate::windows_reparse::link_targets(
                crate::windows_reparse::MOUNT_POINT_TAG,
                data
            )
            .unwrap()
            .contains(&r"C:\target".to_owned())
        ));

        let mut writer = ::zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file("file", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"archive contents").unwrap();
        writer.finish().unwrap();
        std::fs::write(output.join("file"), b"existing contents").unwrap();
        let error = extract_zip(&source, &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("without overwriting"));
        assert_eq!(
            std::fs::read(output.join("file")).unwrap(),
            b"existing contents"
        );
    }

    #[test]
    fn encrypted_rar_imports_with_per_input_passwords_and_preserves_contents() {
        for version in [rars::ArchiveVersion::Rar29, rars::ArchiveVersion::Rar50] {
            for header_encryption in [false, true] {
                let directory = tempfile::tempdir().unwrap();
                let source = directory.path().join("encrypted.rar");
                let output = directory.path().join("extracted");
                fs::create_dir(&output).unwrap();
                let password = b"rar-import-password";
                let mut builder = rars::Builder::new(version)
                    .solid(false)
                    .password(Some(password.to_vec()))
                    .header_encryption(header_encryption);
                builder
                    .add_bytes(
                        b"hello.txt".to_vec(),
                        b"encrypted RAR payload".to_vec(),
                        None,
                        None,
                    )
                    .unwrap();
                fs::write(&source, builder.to_bytes().unwrap()).unwrap();

                let mut passwords = InputArchivePasswords::default();
                passwords.insert(&source, password);
                extract_rar_with_password(
                    &source,
                    &output,
                    &ProgressReporter(None),
                    passwords.get(&source),
                )
                .unwrap_or_else(|error| {
                    panic!("RAR {version:?}, headers encrypted={header_encryption}: {error}")
                });
                assert_eq!(
                    fs::read(output.join("hello.txt")).unwrap(),
                    b"encrypted RAR payload",
                    "RAR {version:?}, headers encrypted={header_encryption}"
                );

                let wrong_output = directory.path().join("wrong-password");
                fs::create_dir(&wrong_output).unwrap();
                let error = extract_rar_with_password(
                    &source,
                    &wrong_output,
                    &ProgressReporter(None),
                    Some(b"wrong-password"),
                )
                .unwrap_err();
                assert!(
                    error.to_string().to_ascii_lowercase().contains("password")
                        || error.to_string().to_ascii_lowercase().contains("crc"),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn imports_encrypted_zip_and_7z_with_per_input_passwords() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let zip_path = directory.path().join("secret.zip");
        let mut zip_writer = ::zip::ZipWriter::new(File::create(&zip_path).unwrap());
        zip_writer
            .start_file(
                "zip-secret.txt",
                ::zip::write::SimpleFileOptions::default()
                    .with_aes_encryption(::zip::AesMode::Aes256, "zip-password"),
            )
            .unwrap();
        zip_writer.write_all(b"zip contents").unwrap();
        zip_writer.finish().unwrap();

        let sevenz_path = directory.path().join("secret.7z");
        let mut sevenz_writer =
            sevenz_turbo::ArchiveWriter::new(File::create(&sevenz_path).unwrap()).unwrap();
        sevenz_writer.set_content_methods(vec![
            sevenz_turbo::encoder_options::AesEncoderOptions::new(sevenz_turbo::Password::new(
                "7z-password",
            ))
            .into(),
            sevenz_turbo::EncoderMethod::LZMA2.into(),
        ]);
        sevenz_writer
            .push_archive_entry(
                sevenz_turbo::ArchiveEntry::new_file("7z-secret.txt"),
                Some(&b"7z contents"[..]),
            )
            .unwrap();
        sevenz_writer.finish().unwrap();

        let rar_path = directory.path().join("rar4-password.rar");
        let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/rars-0.13.0/tests/fixtures/rar15_40/encrypted");
        let rar_fixture = fixture_dir.join("rar4_password.rar");
        if rar_fixture.is_file() {
            fs::copy(&rar_fixture, &rar_path).unwrap();
        } else {
            let mut rar_builder = rars::Builder::new(rars::ArchiveVersion::Rar50)
                .password(Some(b"rar-password".to_vec()));
            rar_builder
                .add_bytes(
                    b"rar-secret.txt".to_vec(),
                    b"rar contents".to_vec(),
                    None,
                    None,
                )
                .unwrap();
            fs::write(&rar_path, rar_builder.to_bytes().unwrap()).unwrap();
        }

        let inputs = [zip_path.clone(), sevenz_path.clone(), rar_path.clone()];
        let mut passwords = InputArchivePasswords::default();
        passwords.insert(&zip_path, b"zip-password");
        passwords.insert(&sevenz_path, b"7z-password");
        let rar_password = if rar_fixture.is_file() {
            b"password".as_slice()
        } else {
            b"rar-password".as_slice()
        };
        passwords.insert(&rar_path, rar_password);
        let scanned = scan_input_paths_with_passwords(
            &inputs,
            directory.path(),
            directory.path(),
            None,
            &passwords,
        )
        .unwrap();
        let entries = scanned
            .entries
            .iter()
            .map(|entry| (entry.archive_path.as_str(), entry))
            .collect::<HashMap<_, _>>();
        assert_eq!(
            std::fs::read(&entries["zip-secret.txt"].source_path).unwrap(),
            b"zip contents"
        );
        assert_eq!(
            std::fs::read(&entries["7z-secret.txt"].source_path).unwrap(),
            b"7z contents"
        );

        let wrong_passwords = InputArchivePasswords::default();
        assert!(
            scan_input_paths_with_passwords(
                &inputs,
                directory.path(),
                directory.path(),
                None,
                &wrong_passwords,
            )
            .err()
            .unwrap()
            .to_string()
            .contains("password")
        );
    }

    #[test]
    fn imports_zip_bzip2_zstd_xz_ppmd_and_lzma_methods() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("methods.zip");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let methods = [
            (::zip::CompressionMethod::Bzip2, 12),
            (::zip::CompressionMethod::Zstd, 93),
            (::zip::CompressionMethod::Xz, 95),
            (::zip::CompressionMethod::Ppmd, 98),
        ];
        let mut writer = ::zip::ZipWriter::new(File::create(&archive_path).unwrap());
        for (method, method_code) in methods {
            let name = format!("method-{method_code}.txt");
            writer
                .start_file(
                    name,
                    ::zip::write::SimpleFileOptions::default()
                        .compression_method(method)
                        .compression_level(Some(6)),
                )
                .unwrap();
            writer.write_all(b"ZIP import codec test data").unwrap();
        }
        writer.finish().unwrap();

        extract_zip(&archive_path, &output, &ProgressReporter(None)).unwrap();
        for (_, method_code) in methods {
            let name = format!("method-{method_code}.txt");
            assert_eq!(
                std::fs::read(output.join(name)).unwrap(),
                b"ZIP import codec test data"
            );
        }
    }

    #[cfg(feature = "foreign-archives")]
    #[test]
    fn imports_deflate64_zip_exported_by_zarlib() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("deflate64-input.txt");
        let zar = directory.path().join("deflate64-source.zar");
        let external = directory.path().join("deflate64.zip");
        let extracted = directory.path().join("deflate64-output");
        std::fs::write(&input, b"ZIP method 9 import data").unwrap();
        super::super::super::create::create_archive(
            zar.to_str().unwrap(),
            std::slice::from_ref(&input),
        )
        .unwrap();
        super::super::super::export::export_archive_with_progress(
            zar.to_str().unwrap(),
            &external,
            super::super::super::export::ExportOptions {
                compression_method: Some(
                    super::super::super::export::ExportCompressionMethod::Deflate64,
                ),
                ..Default::default()
            },
            &super::super::super::common::PasswordSet::default(),
            None,
        )
        .unwrap();
        std::fs::create_dir(&extracted).unwrap();
        extract_zip(&external, &extracted, &ProgressReporter(None)).unwrap();
        assert_eq!(
            std::fs::read(extracted.join("deflate64-input.txt")).unwrap(),
            b"ZIP method 9 import data"
        );
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn parallel_zip_extraction_checks_contents_paths_and_cancellation() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CancelDuringExtraction(AtomicUsize);
        impl Progress for CancelDuringExtraction {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn is_cancelled(&self) -> bool {
                self.0.fetch_add(1, Ordering::Relaxed) >= 3
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.zip");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut writer = ::zip::ZipWriter::new(File::create(&source).unwrap());
        for index in 0..12 {
            writer
                .start_file(
                    format!("nested/{index}.txt"),
                    ::zip::write::SimpleFileOptions::default()
                        .compression_method(::zip::CompressionMethod::Deflated),
                )
                .unwrap();
            writer
                .write_all(format!("content {index}").as_bytes())
                .unwrap();
        }
        writer.finish().unwrap();
        extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3).unwrap();
        for index in 0..12 {
            assert_eq!(
                std::fs::read(output.join(format!("nested/{index}.txt"))).unwrap(),
                format!("content {index}").as_bytes()
            );
        }
        assert!(
            extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3)
                .unwrap_err()
                .to_string()
                .contains("without overwriting")
        );

        let cancelled_output = directory.path().join("cancelled");
        std::fs::create_dir(&cancelled_output).unwrap();
        let cancelled = CancelDuringExtraction(AtomicUsize::new(0));
        assert!(
            extract_zip_with_workers(
                &source,
                &cancelled_output,
                &ProgressReporter(Some(&cancelled)),
                3,
            )
            .unwrap_err()
            .to_string()
            .contains("cancelled")
        );

        let mut writer = ::zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file("../escape", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"unsafe").unwrap();
        writer
            .add_symlink("link", "target", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        assert!(extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3).is_err());
        assert!(!directory.path().join("escape").exists());
        assert!(!output.join("link").exists());

        let mut writer = ::zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file("other", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer
            .add_symlink("link", "target", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        let links = extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3).unwrap();
        assert!(matches!(
            &links[0].kind,
            TreeEntryKind::Symlink { target } if target == "target"
        ));
        assert!(!output.join("link").exists());
    }

    #[test]
    fn tar_paths_normalize_current_directories_and_reject_invalid_components() {
        assert!(tar_archive_path("./", true).unwrap().is_none());
        assert_eq!(
            tar_archive_path("./nested/./file", false)
                .unwrap()
                .unwrap()
                .as_str(),
            "nested/file"
        );
        assert_eq!(
            tar_archive_path("nested/", true).unwrap().unwrap().as_str(),
            "nested"
        );
        for invalid in [
            "",
            "../outside",
            "nested/../outside",
            "nested//file",
            "/absolute",
        ] {
            assert!(tar_archive_path(invalid, false).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn imports_tar_hardlinks_and_special_entries() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = ::tar::Builder::new(Vec::new());
        let mut hard_link = ::tar::Header::new_gnu();
        hard_link.set_entry_type(::tar::EntryType::Link);
        hard_link.set_size(0);
        hard_link.set_mode(0o644);
        hard_link.set_link_name("target").unwrap();
        builder
            .append_data(&mut hard_link, "hard-link", &[][..])
            .unwrap();
        builder
            .append_pax_extensions([
                ("uname", b"archive-owner".as_slice()),
                ("gname", b"archive-group".as_slice()),
            ])
            .unwrap();
        let mut target = ::tar::Header::new_gnu();
        target.set_size(1);
        target.set_mode(0o644);
        builder
            .append_data(&mut target, "target", &b"x"[..])
            .unwrap();

        builder
            .append_pax_extensions([("SCHILY.filetype", b"socket".as_slice())])
            .unwrap();
        let mut socket = ::tar::Header::new_ustar();
        socket.set_size(0);
        socket.set_mode(0o755);
        builder.append_data(&mut socket, "socket", &[][..]).unwrap();

        let mut fifo = ::tar::Header::new_gnu();
        fifo.set_entry_type(::tar::EntryType::Fifo);
        fifo.set_size(0);
        fifo.set_mode(0o644);
        builder.append_data(&mut fifo, "fifo", &[][..]).unwrap();

        builder
            .append_pax_extensions([
                ("SCHILY.devmajor", b"14".as_slice()),
                ("SCHILY.devminor", b"99".as_slice()),
            ])
            .unwrap();
        let mut character_device = ::tar::Header::new_gnu();
        character_device.set_entry_type(::tar::EntryType::character_special());
        character_device.set_size(0);
        character_device.set_mode(0o600);
        character_device.set_device_major(1).unwrap();
        character_device.set_device_minor(2).unwrap();
        builder
            .append_data(&mut character_device, "character-device", &[][..])
            .unwrap();

        let mut block_device = ::tar::Header::new_gnu();
        block_device.set_entry_type(::tar::EntryType::block_special());
        block_device.set_size(0);
        block_device.set_mode(0o600);
        block_device.set_device_major(3).unwrap();
        block_device.set_device_minor(4).unwrap();
        builder
            .append_data(&mut block_device, "block-device", &[][..])
            .unwrap();

        let source = directory.path().join("types.tar");
        std::fs::write(&source, builder.into_inner().unwrap()).unwrap();
        let scanned = scan_input_paths(
            std::slice::from_ref(&source),
            directory.path(),
            directory.path(),
            None,
        )
        .unwrap();
        let entries = scanned
            .entries
            .iter()
            .map(|entry| (entry.archive_path.as_str(), entry))
            .collect::<HashMap<_, _>>();
        assert!(matches!(&entries["socket"].kind, TreeEntryKind::UnixSocket));
        assert!(matches!(&entries["fifo"].kind, TreeEntryKind::NamedPipe));
        assert!(matches!(
            &entries["character-device"].kind,
            TreeEntryKind::Device {
                kind: DeviceKind::Character,
                major: 14,
                minor: 99,
            }
        ));
        assert!(matches!(
            &entries["block-device"].kind,
            TreeEntryKind::Device {
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            }
        ));

        let target_metadata = std::fs::symlink_metadata(&entries["target"].source_path).unwrap();
        let hard_link_metadata =
            std::fs::symlink_metadata(&entries["hard-link"].source_path).unwrap();
        assert_eq!(
            super::super::super::pipeline::get_hard_link_id(
                &entries["target"].source_path,
                &target_metadata
            ),
            super::super::super::pipeline::get_hard_link_id(
                &entries["hard-link"].source_path,
                &hard_link_metadata
            )
        );
        assert_eq!(
            entries["target"]
                .archive_metadata
                .as_ref()
                .unwrap()
                .owner_name
                .as_deref(),
            Some("archive-owner")
        );
        assert_eq!(
            entries["target"]
                .archive_metadata
                .as_ref()
                .unwrap()
                .group_name
                .as_deref(),
            Some("archive-group")
        );
        assert!(scanned.warnings.is_empty());

        let archive = directory.path().join("imported.zar");
        crate::operations::create_archive_with_password_progress_and_special_files(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
            false,
            Default::default(),
            None,
            None,
            crate::operations::CreateInputOptions {
                save_metadata: true,
                include_special_files: true,
                ..Default::default()
            },
        )
        .unwrap();
        let (toc, details) =
            crate::operations::list_archive_with_details(archive.to_str().unwrap(), None, None)
                .unwrap();
        assert_eq!(
            toc.get(&ArchivePath::new("socket").unwrap()),
            Some(&crate::TocEntry::UnixSocket)
        );
        assert_eq!(
            toc.get(&ArchivePath::new("fifo").unwrap()),
            Some(&crate::TocEntry::NamedPipe)
        );
        assert_eq!(
            toc.get(&ArchivePath::new("character-device").unwrap()),
            Some(&crate::TocEntry::Device {
                kind: DeviceKind::Character,
                major: 14,
                minor: 99,
            })
        );
        assert_eq!(
            toc.get(&ArchivePath::new("block-device").unwrap()),
            Some(&crate::TocEntry::Device {
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            })
        );
        assert_eq!(
            toc.get(&ArchivePath::new("target").unwrap()),
            toc.get(&ArchivePath::new("hard-link").unwrap())
        );
        assert_eq!(
            toc.hard_link_group(&ArchivePath::new("target").unwrap()),
            toc.hard_link_group(&ArchivePath::new("hard-link").unwrap())
        );
        assert_eq!(
            details[&ArchivePath::new("target").unwrap()]
                .owner_name
                .as_deref(),
            Some("archive-owner")
        );
        assert_eq!(
            details[&ArchivePath::new("target").unwrap()]
                .group_name
                .as_deref(),
            Some("archive-group")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            let linked_archive = directory.path().join("hard-links.zar");
            crate::operations::create_archive_with_password_progress_and_special_files(
                linked_archive.to_str().unwrap(),
                std::slice::from_ref(&source),
                false,
                Default::default(),
                None,
                None,
                crate::operations::CreateInputOptions {
                    save_metadata: true,
                    include_special_files: false,
                    ..Default::default()
                },
            )
            .unwrap();
            let extracted = directory.path().join("extracted");
            crate::operations::extract_archive(linked_archive.to_str().unwrap(), &extracted, false)
                .unwrap();
            let target = std::fs::metadata(extracted.join("target")).unwrap();
            let hard_link = std::fs::metadata(extracted.join("hard-link")).unwrap();
            assert_eq!(target.ino(), hard_link.ino());

            let filters = crate::operations::filters::FilterSet::from_patterns(
                &["hard-link".to_owned()],
                &[],
                &[],
                &[],
                &[] as &[std::path::PathBuf],
            )
            .unwrap();
            let filtered_extracted = directory.path().join("filtered-extracted");
            crate::operations::extract_archive_with_progress_and_filters(
                linked_archive.to_str().unwrap(),
                &filtered_extracted,
                crate::operations::extract::ExtractionOptions {
                    dry_run: false,
                    to: None,
                    collision_policy: crate::operations::extract::CollisionPolicy::Rename,
                    existing_policy: crate::operations::extract::ExistingPolicy::Error,
                    restore_metadata: false,
                    restore_symlinks: false,
                    allow_external_link_targets: false,
                    restore_devices: false,
                    strip_top_level: false,
                },
                None,
                None,
                &filters,
            )
            .unwrap();
            assert!(!filtered_extracted.join("target").exists());
            assert_eq!(
                std::fs::read(filtered_extracted.join("hard-link")).unwrap(),
                b"x"
            );

            let commits =
                crate::operations::info_archive(linked_archive.to_str().unwrap(), false).unwrap();
            let commit_id = format!("{:08x}", u32::from_le_bytes(commits[0].id));
            crate::operations::join_archive_with_encoding(
                linked_archive.to_str().unwrap(),
                &commit_id,
                &commit_id,
                Default::default(),
            )
            .unwrap();
            let joined_extracted = directory.path().join("joined-extracted");
            crate::operations::extract_archive(
                linked_archive.to_str().unwrap(),
                &joined_extracted,
                false,
            )
            .unwrap();
            let target = std::fs::metadata(joined_extracted.join("target")).unwrap();
            let hard_link = std::fs::metadata(joined_extracted.join("hard-link")).unwrap();
            assert_eq!(target.ino(), hard_link.ino());

            crate::operations::rename_archive_entry(
                linked_archive.to_str().unwrap(),
                &ArchivePath::new("hard-link").unwrap(),
                &ArchivePath::new("renamed-hard-link").unwrap(),
            )
            .unwrap();
            let renamed_extracted = directory.path().join("renamed-extracted");
            crate::operations::extract_archive(
                linked_archive.to_str().unwrap(),
                &renamed_extracted,
                false,
            )
            .unwrap();
            let target = std::fs::metadata(renamed_extracted.join("target")).unwrap();
            let renamed = std::fs::metadata(renamed_extracted.join("renamed-hard-link")).unwrap();
            assert_eq!(target.ino(), renamed.ino());
        }
    }

    #[test]
    fn tar_and_zip_import_directories_and_refuse_overwrite() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut builder = ::tar::Builder::new(Vec::new());
        let mut header = ::tar::Header::new_gnu();
        header.set_entry_type(::tar::EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o755);
        builder
            .append_data(&mut header, "nested/", &[][..])
            .unwrap();
        let mut header = ::tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "nested/file", &b"data"[..])
            .unwrap();
        let tar = builder.into_inner().unwrap();
        extract_tar(&tar[..], &output, &ProgressReporter(None)).unwrap();
        assert_eq!(std::fs::read(output.join("nested/file")).unwrap(), b"data");
        let error = extract_tar(&tar[..], &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("without overwriting"));

        let zip = directory.path().join("input.zip");
        let mut writer = ::zip::ZipWriter::new(File::create(&zip).unwrap());
        writer
            .add_directory("empty/", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer
            .start_file("empty/file", ::zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"zip data").unwrap();
        writer.finish().unwrap();
        extract_zip(&zip, &output, &ProgressReporter(None)).unwrap();
        assert_eq!(
            std::fs::read(output.join("empty/file")).unwrap(),
            b"zip data"
        );
    }

    fn archive_with_links(links: &[(&str, &str)], files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = ::tar::Builder::new(Vec::new());
        for (path, target) in links {
            let mut header = ::tar::Header::new_gnu();
            header.set_entry_type(::tar::EntryType::Link);
            header.set_size(0);
            header.set_mode(0o644);
            header.set_link_name(target).unwrap();
            builder.append_data(&mut header, path, &[][..]).unwrap();
        }
        for (path, contents) in files {
            let mut header = ::tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            builder.append_data(&mut header, path, *contents).unwrap();
        }
        builder.into_inner().unwrap()
    }

    #[test]
    fn resolves_forward_hard_links_and_rejects_cycles_and_invalid_parents() {
        let directory = tempfile::tempdir().unwrap();
        let progress = ProgressReporter(None);
        let forward = archive_with_links(
            &[("nested/final", "middle"), ("middle", "target")],
            &[("target", b"linked data")],
        );
        let output = directory.path().join("forward");
        std::fs::create_dir(&output).unwrap();
        extract_tar(&forward[..], &output, &progress).unwrap();
        assert_eq!(
            std::fs::read(output.join("nested/final")).unwrap(),
            b"linked data"
        );
        assert_eq!(
            std::fs::read(output.join("middle")).unwrap(),
            b"linked data"
        );

        let cycle = archive_with_links(&[("first", "second"), ("second", "first")], &[]);
        let output = directory.path().join("cycle");
        std::fs::create_dir(&output).unwrap();
        let error = extract_tar(&cycle[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("no regular-file target"));

        let invalid_parent = archive_with_links(
            &[("parent/link", "target")],
            &[("parent", b"not a directory"), ("target", b"data")],
        );
        let output = directory.path().join("invalid-parent");
        std::fs::create_dir(&output).unwrap();
        let error = extract_tar(&invalid_parent[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("parent is not a directory"));

        let directory_target = archive_with_links(&[("link", "target")], &[]);
        let output = directory.path().join("directory-target");
        std::fs::create_dir_all(output.join("target")).unwrap();
        let error = extract_tar(&directory_target[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("target is not a regular file"));
        assert!(output.join("target").is_dir());
        assert!(!output.join("link").exists());

        let existing_link = archive_with_links(&[("link", "target")], &[("target", b"data")]);
        let output = directory.path().join("existing-link");
        std::fs::create_dir(&output).unwrap();
        std::fs::write(output.join("link"), b"existing").unwrap();
        let error = extract_tar(&existing_link[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("without overwriting"));
        assert_eq!(std::fs::read(output.join("link")).unwrap(), b"existing");
    }
}

#[cfg(test)]
mod rar_path_tests {
    use super::*;

    struct ImportProgress {
        cancelled: bool,
    }

    impl Progress for ImportProgress {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            self.cancelled
        }
    }

    #[test]
    fn rar_import_with_progress_honors_cancellation() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.rar");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50);
        builder
            .add_bytes(
                b"nested/file".to_vec(),
                b"RAR contents".to_vec(),
                None,
                None,
            )
            .unwrap();
        std::fs::write(&source, builder.to_bytes().unwrap()).unwrap();
        let progress = ImportProgress { cancelled: false };
        extract_rar_with_password(&source, &output, &ProgressReporter(Some(&progress)), None)
            .unwrap();
        assert_eq!(
            std::fs::read(output.join("nested/file")).unwrap(),
            b"RAR contents"
        );

        let cancelled = ImportProgress { cancelled: true };
        let error =
            extract_rar_with_password(&source, &output, &ProgressReporter(Some(&cancelled)), None)
                .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert_eq!(
            std::fs::read(output.join("nested/file")).unwrap(),
            b"RAR contents"
        );
    }

    #[test]
    fn validates_rar_member_paths() {
        assert_eq!(
            rar_entry_path(br"nested\file.txt", false).unwrap().as_str(),
            "nested/file.txt"
        );
        assert_eq!(rar_entry_path(b"nested/", true).unwrap().as_str(), "nested");
        for path in [
            b"../outside".as_slice(),
            b"/absolute",
            br"C:\outside",
            br"nested\..\outside",
            b"bad\xff",
        ] {
            assert!(rar_entry_path(path, false).is_err(), "{path:?}");
        }
    }
}

#[cfg(test)]
mod iso_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn rejects_iso_with_truncated_file_payload() {
        let directory = tempfile::tempdir().unwrap();
        let iso_path = directory.path().join("truncated.iso");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut image = Vec::new();
        flate2::read::GzDecoder::new(
            &include_bytes!("../../../tests/fixtures/iso-large.iso.gz")[..],
        )
        .read_to_end(&mut image)
        .unwrap();
        let iso = libmkiso::IsoReader::open_with_options(
            io::Cursor::new(&image),
            libmkiso::IsoReadOptions {
                namespace: libmkiso::IsoNamespace::PreferRockRidge,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, index) = iso.into_parts();
        let extent = index
            .entries
            .iter()
            .zip(&index.extents)
            .find(|(entry, _)| entry.name == "large.bin")
            .unwrap()
            .1
            .first()
            .unwrap();
        let truncated_length = usize::try_from(extent.offset + extent.size - 1).unwrap();
        std::fs::write(&iso_path, &image[..truncated_length]).unwrap();
        let error = extract_iso(&iso_path, &output, &ProgressReporter(None)).unwrap_err();
        assert!(
            error.to_string().contains("truncated ISO volume"),
            "{error}"
        );
        assert!(!output.join("large.bin").exists());
    }

    struct CancellingProgress(AtomicUsize);

    impl Progress for CancellingProgress {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed) >= 5
        }
    }

    #[test]
    fn cancels_iso_index_reads() {
        let directory = tempfile::tempdir().unwrap();
        let iso = directory.path().join("input.iso");
        let mut fixture = flate2::read::GzDecoder::new(
            &include_bytes!("../../../tests/fixtures/iso-primary.iso.gz")[..],
        );
        io::copy(&mut fixture, &mut File::create(&iso).unwrap()).unwrap();
        let callback = CancellingProgress(AtomicUsize::new(0));
        let progress = ProgressReporter::new(Some(&callback));
        let error = extract_iso(&iso, directory.path(), &progress).unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error}");
        assert!(callback.0.load(Ordering::Relaxed) > 5);
    }

    struct CancelAfterFirstChunk(PathBuf);

    impl Progress for CancelAfterFirstChunk {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            std::fs::metadata(&self.0).is_ok_and(|metadata| metadata.len() > 0)
        }
    }

    #[test]
    fn cancels_iso_payload_copy() {
        let directory = tempfile::tempdir().unwrap();
        let iso = directory.path().join("input.iso");
        let mut fixture = flate2::read::GzDecoder::new(
            &include_bytes!("../../../tests/fixtures/iso-large.iso.gz")[..],
        );
        io::copy(&mut fixture, &mut File::create(&iso).unwrap()).unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let target = output.join("large.bin");
        let callback = CancelAfterFirstChunk(target.clone());
        let progress = ProgressReporter::new(Some(&callback));
        let error = extract_iso(&iso, &output, &progress).unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error}");
        let written = std::fs::metadata(target).unwrap().len();
        assert!(written > 0 && written < 300 * 1024);
    }
}

#[cfg(test)]
mod helper_coverage_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn import_passwords_and_tar_metadata_apply_only_matching_paths() {
        let mut passwords = InputArchivePasswords::default();
        passwords.insert("input.zip", b"first");
        passwords.insert("input.zip", b"second");
        assert_eq!(
            passwords.get(Path::new("input.zip")),
            Some(b"second".as_slice())
        );
        assert_eq!(passwords.get(Path::new("other.zip")), None);
        assert!(format!("{passwords:?}").contains("entry_count: 1"));

        let metadata = EntryMetadata {
            path: ArchivePath::new("file").unwrap(),
            platform: "unix".to_owned(),
            owner: Some(7),
            owner_name: None,
            group: None,
            group_name: None,
            permissions: Some(0o640),
            modified_unix_millis: Some(1),
            created_unix_millis: None,
            accessed_unix_millis: None,
        };
        let extra = imported_tree_entry(
            ArchivePath::new("special").unwrap(),
            TreeEntryKind::NamedPipe,
            0,
        );
        let pax = TarImportMetadata {
            entries: HashMap::from([("file".to_owned(), metadata)]),
            warnings: vec!["warning".to_owned()],
            special_entries: vec![extra],
            tree_entries: Vec::new(),
        };
        let mut entries = vec![TreeEntry {
            archive_path: "file".to_owned(),
            source_path: PathBuf::new(),
            kind: TreeEntryKind::File,
            size: 1,
            modified_unix_millis: None,
            created_unix_millis: None,
            accessed_unix_millis: None,
            archive_metadata: None,
        }];
        assert_eq!(pax.apply_to_tree_entries(&mut entries), ["warning"]);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].archive_metadata.as_ref().unwrap().owner, Some(7));
        assert_eq!(entries[0].modified_unix_millis, Some(1));
        assert!(matches!(entries[1].kind, TreeEntryKind::NamedPipe));
    }

    #[test]
    fn import_suffix_detection_is_case_insensitive_and_requires_filename() {
        for (name, supported) in [
            ("file.ZIP", true),
            ("file.7z", true),
            ("file.rar", true),
            ("file.iso", true),
            ("file.tar", true),
            ("file.tar.gz", true),
            ("file.tgz", true),
            ("file.tar.bz2", true),
            ("file.tbz2", true),
            ("file.tar.xz", true),
            ("file.txz", true),
            ("file.tar.zst", true),
            ("file.tzst", true),
            ("file.tar.lzma", true),
            ("file.gz", true),
            ("file.bz2", true),
            ("file.xz", true),
            ("file.zst", true),
            ("file.unknown", false),
        ] {
            assert_eq!(
                import_archive_kind(Path::new(name)).is_some(),
                supported,
                "{name}"
            );
            assert_eq!(
                is_supported_import_archive(Path::new(name)),
                supported,
                "{name}"
            );
        }
        assert!(import_archive_kind(Path::new(".")).is_none());
    }

    #[test]
    fn compressed_file_import_rejects_invalid_names_and_preserves_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        for (input, suffix) in [(".gz", ".gz"), ("file.bz2", ".gz"), ("file.gz", ".gzip")] {
            assert!(
                extract_compressed_file(
                    &b"content"[..],
                    &output,
                    Path::new(input),
                    suffix,
                    &ProgressReporter(None),
                )
                .is_err()
            );
        }
        let target = output.join("file");
        std::fs::write(&target, b"old").unwrap();
        assert!(
            extract_compressed_file(
                &b"new"[..],
                &output,
                Path::new("file.gz"),
                ".gz",
                &ProgressReporter(None),
            )
            .is_err()
        );
        assert_eq!(std::fs::read(target).unwrap(), b"old");
    }

    #[test]
    fn imported_link_and_special_payloads_validate_bounds_and_encodings() {
        assert_eq!(decode_link_target(b"target\0\0").unwrap(), "target");
        let utf16 = [0xff, 0, b't', 0, b'g', 0, 0, 0];
        assert_eq!(decode_link_target(&utf16).unwrap(), "ÿtg");
        for invalid in [&b""[..], b"\xff", b"a\0b", &[0, 0xd8]] {
            assert!(decode_link_target(invalid).is_err(), "{invalid:?}");
        }
        assert!(read_imported_link_data(&mut &b"large"[..], MAX_IMPORTED_LINK_DATA + 1).is_err());
        assert!(read_imported_link_data(&mut &b"short"[..], 4).is_err());
        assert_eq!(
            read_imported_link_data(&mut &b"same"[..], 4).unwrap(),
            b"same"
        );

        assert!(imported_symlink(ArchivePath::new("link").unwrap(), b"target").is_ok());
        assert!(imported_symlink(ArchivePath::new("link").unwrap(), b"\xff").is_err());
        let reparse_data = crate::windows_reparse::payload_from_target(
            crate::windows_reparse::SYMLINK_TAG,
            "target",
        )
        .unwrap();
        let mut reparse_payload = Vec::new();
        reparse_payload.extend_from_slice(&crate::windows_reparse::SYMLINK_TAG.to_le_bytes());
        reparse_payload.extend_from_slice(&(reparse_data.len() as u16).to_le_bytes());
        reparse_payload.extend_from_slice(&0_u16.to_le_bytes());
        reparse_payload.extend_from_slice(&reparse_data);
        assert!(
            imported_reparse_point(ArchivePath::new("link").unwrap(), &reparse_payload, false,)
                .is_ok()
        );
        assert!(imported_reparse_point(ArchivePath::new("link").unwrap(), b"\xff", false).is_err());

        for kind in [
            ImportedUnixSpecialKind::NamedPipe,
            ImportedUnixSpecialKind::UnixSocket,
        ] {
            assert!(
                imported_unix_special_entry(ArchivePath::new("special").unwrap(), kind, b"")
                    .is_ok()
            );
            assert!(
                imported_unix_special_entry(ArchivePath::new("special").unwrap(), kind, b"x")
                    .is_err()
            );
        }
        for kind in [
            ImportedUnixSpecialKind::CharacterDevice,
            ImportedUnixSpecialKind::BlockDevice,
        ] {
            let payload = [1_u32.to_le_bytes(), 2_u32.to_le_bytes()].concat();
            assert!(
                imported_unix_special_entry(ArchivePath::new("device").unwrap(), kind, &payload)
                    .is_ok()
            );
            assert!(
                imported_unix_special_entry(ArchivePath::new("device").unwrap(), kind, b"bad")
                    .is_err()
            );
        }
        assert!(unix_special_entry_kind(0o010000).is_some());
        assert!(unix_special_entry_kind(0o140000).is_some());
        assert!(unix_special_entry_kind(0o020000).is_some());
        assert!(unix_special_entry_kind(0o060000).is_some());
        assert!(unix_special_entry_kind(0o100000).is_none());
        assert!(
            tar_pax_device_number(
                &HashMap::from([("dev".to_owned(), b"4294967296".to_vec())]),
                "dev"
            )
            .is_err()
        );
    }

    #[test]
    fn pax_helpers_cover_overrides_and_malformed_fields() {
        let mut fields = HashMap::from([
            ("path".to_owned(), b"nested/file".to_vec()),
            ("uid".to_owned(), b"42".to_vec()),
            ("custom".to_owned(), b"value".to_vec()),
        ]);
        assert_eq!(pax_path(&fields, "path").unwrap(), Some("nested/file"));
        assert_eq!(pax_u64(&fields, "uid").unwrap(), Some(42));
        assert!(pax_u64(&fields, "custom").is_err());
        assert!(pax_path(&HashMap::from([("path".into(), vec![0xff])]), "path").is_err());
        assert!(is_supported_pax_field("uid"));
        assert!(!is_supported_pax_field("custom"));

        let mut unsupported = HashSet::new();
        assert_eq!(pax_u32(42, "uid", &mut unsupported), Some(42));
        assert_eq!(
            pax_u32(u64::from(u32::MAX) + 1, "uid", &mut unsupported),
            None
        );
        assert!(
            unsupported
                .iter()
                .any(|field| field.contains("32-bit limit"))
        );
        apply_pax_records(
            &mut fields,
            vec![
                ("path".to_owned(), Vec::new()),
                ("uid".to_owned(), b"7".to_vec()),
            ],
        );
        assert!(!fields.contains_key("path"));
        assert_eq!(pax_u64(&fields, "uid").unwrap(), Some(7));
        assert!(pax_u64(&HashMap::from([("uid".into(), b"-1".to_vec())]), "uid").is_err());

        assert!(
            tar_pax_reparse_point(&HashMap::new(), false)
                .unwrap()
                .is_none()
        );
        assert!(
            tar_pax_reparse_point(
                &HashMap::from([("ZAR.reparse_data".into(), b"00".to_vec())]),
                false
            )
            .is_err()
        );
        let missing_data = HashMap::from([("ZAR.reparse_tag".into(), b"1".to_vec())]);
        assert!(tar_pax_reparse_point(&missing_data, false).is_err());
        for encoded in ["0", "zz", "ff"] {
            let pax = HashMap::from([
                (
                    "ZAR.reparse_tag".into(),
                    crate::windows_reparse::SYMLINK_TAG.to_string().into_bytes(),
                ),
                ("ZAR.reparse_data".into(), encoded.as_bytes().to_vec()),
            ]);
            assert!(tar_pax_reparse_point(&pax, false).is_err());
        }
        let data = crate::windows_reparse::payload_from_target(
            crate::windows_reparse::SYMLINK_TAG,
            "target",
        )
        .unwrap();
        let pax = HashMap::from([
            (
                "ZAR.reparse_tag".into(),
                crate::windows_reparse::SYMLINK_TAG.to_string().into_bytes(),
            ),
            (
                "ZAR.reparse_data".into(),
                data.iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
                    .into_bytes(),
            ),
        ]);
        let (tag, restored, is_directory) = tar_pax_reparse_point(&pax, false).unwrap().unwrap();
        assert_eq!(tag, crate::windows_reparse::SYMLINK_TAG);
        assert_eq!(restored, data);
        assert!(!is_directory);

        assert_eq!(parse_pax_timestamp("+1").unwrap(), 1000);
        assert!(parse_pax_timestamp("1.").is_err());
        assert!(parse_pax_timestamp("x").is_err());
        assert!(parse_pax_timestamp("999999999999999999999999999999999999999").is_err());
    }

    #[test]
    fn tar_import_rejects_malformed_special_entries_and_links() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();

        let mut builder = ::tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("SCHILY.filetype", b"unknown-kind".as_slice())])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_size(0);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "unknown", &[][..])
            .unwrap();
        let archive = builder.into_inner().unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();
        assert!(
            imported
                .warnings
                .iter()
                .any(|warning| warning.contains("SCHILY.filetype"))
        );

        let mut builder = ::tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("SCHILY.filetype", b"socket".as_slice())])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "socket", &b"x"[..])
            .unwrap();
        assert!(
            extract_tar(
                &builder.into_inner().unwrap()[..],
                &output,
                &ProgressReporter(None)
            )
            .is_err()
        );

        let mut builder = ::tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("ZAR.reparse_tag", b"not-a-tag".as_slice())])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_size(0);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "reparse", &[][..])
            .unwrap();
        assert!(
            extract_tar(
                &builder.into_inner().unwrap()[..],
                &output,
                &ProgressReporter(None)
            )
            .is_err()
        );

        let mut builder = ::tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("linkpath", b"".as_slice())])
            .unwrap();
        let mut header = ::tar::Header::new_ustar();
        header.set_entry_type(::tar::EntryType::Symlink);
        header.set_size(0);
        header.set_link_name("fallback").unwrap();
        builder.append_data(&mut header, "link", &[][..]).unwrap();
        let imported = extract_tar(
            &builder.into_inner().unwrap()[..],
            &output,
            &ProgressReporter(None),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_link(output.join("link")).unwrap(),
            Path::new("fallback")
        );
        assert!(imported.entries.contains_key("link"));

        let mut builder = ::tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("linkpath", b"../outside".as_slice())])
            .unwrap();
        let mut header = ::tar::Header::new_gnu();
        header.set_entry_type(::tar::EntryType::Link);
        header.set_size(0);
        header.set_link_name("safe").unwrap();
        builder
            .append_data(&mut header, "bad-hardlink", &[][..])
            .unwrap();
        assert!(
            extract_tar(
                &builder.into_inner().unwrap()[..],
                &output,
                &ProgressReporter(None)
            )
            .is_err()
        );
    }

    #[test]
    fn compressed_and_tar_import_paths_scan_extracted_files() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut gzip = flate2::write::GzEncoder::new(
            File::create(root.join("gzip.txt.gz")).unwrap(),
            flate2::Compression::default(),
        );
        gzip.write_all(b"gzip payload").unwrap();
        gzip.finish().unwrap();
        let mut bzip = bzip2::write::BzEncoder::new(
            File::create(root.join("bzip.txt.bz2")).unwrap(),
            bzip2::Compression::default(),
        );
        bzip.write_all(b"bzip payload").unwrap();
        bzip.finish().unwrap();
        let mut tar_builder = ::tar::Builder::new(Vec::new());
        let mut header = ::tar::Header::new_gnu();
        header.set_size(10);
        header.set_mode(0o644);
        tar_builder
            .append_data(&mut header, "inside.txt", &b"tar payload"[..10])
            .unwrap();
        let tar_path = root.join("archive.tar");
        std::fs::write(&tar_path, tar_builder.into_inner().unwrap()).unwrap();

        let inputs = [
            PathBuf::from("gzip.txt.gz"),
            PathBuf::from("bzip.txt.bz2"),
            tar_path,
        ];
        let scanned = scan_input_paths(&inputs, root, root, None).unwrap();
        let contents = scanned
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.archive_path.clone(),
                    std::fs::read(&entry.source_path).unwrap(),
                )
            })
            .collect::<HashMap<_, _>>();
        assert_eq!(contents["gzip.txt"], b"gzip payload");
        assert_eq!(contents["bzip.txt"], b"bzip payload");
        assert_eq!(contents["inside.txt"], b"tar payloa");
    }

    #[test]
    fn bounded_reparse_capture_rejects_oversized_data_and_rar_special_types_map() {
        let payload = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut writer = BoundedCaptureWriter(payload);
        assert_eq!(writer.write(b"small").unwrap(), 5);
        writer.flush().unwrap();

        let payload = std::sync::Arc::new(std::sync::Mutex::new(vec![
            0;
            MAX_IMPORTED_LINK_DATA
                as usize
        ]));
        let mut writer = BoundedCaptureWriter(payload);
        assert!(
            writer
                .write(b"x")
                .unwrap_err()
                .to_string()
                .contains("size limit")
        );

        for (mode, expected) in [
            (0o010000, TreeEntryKind::NamedPipe),
            (0o140000, TreeEntryKind::UnixSocket),
            (
                0o020000,
                TreeEntryKind::Device {
                    kind: DeviceKind::Character,
                    major: 0,
                    minor: 0,
                },
            ),
            (
                0o060000,
                TreeEntryKind::Device {
                    kind: DeviceKind::Block,
                    major: 0,
                    minor: 0,
                },
            ),
        ] {
            let actual = rar_special_kind(rars::AttrSource::Unix, mode).unwrap();
            assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
        }
        assert!(rar_special_kind(rars::AttrSource::Dos, 0o010000).is_none());
    }
}
