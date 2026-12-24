//! Tests for external archive export.

use super::common::*;
use super::rar::*;
use super::seven_zip::*;
use super::tar::*;
use super::zip::*;
use crate::operations::common::{OverwriteDecision, PasswordSet, Progress, ProgressReader};
use crate::operations::extract::{CollisionPolicy, ExistingPolicy};
use crate::operations::filters::FilterSet;
use crate::{DeviceKind, TocEntry};
use sevenz_turbo::EncoderMethod;
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
#[cfg(not(target_os = "wasi"))]
use std::time::{Duration, Instant};

use super::*;

#[cfg(not(target_os = "wasi"))]
#[test]
fn zip_tree_prefers_sequential_for_many_small_files() {
    assert!(!prefer_sequential_zip_tree(1023, 0));
    assert!(prefer_sequential_zip_tree(1024, 1024 * 1024 * 1024));
    assert!(!prefer_sequential_zip_tree(1024, 1024 * 1024 * 1024 + 1));
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn zip_tree_many_small_files_round_trip() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    for index in 0..1024 {
        fs::write(source.join(format!("file-{index:04}")), index.to_string()).unwrap();
    }
    let output = directory.path().join("output.zip");
    create_external_archive_with_progress(
        &output,
        std::slice::from_ref(&source),
        ExternalCreateOptions::default(),
        None,
        &FilterSet::default(),
    )
    .unwrap();
    let mut archive = ::zip::ZipArchive::new(File::open(output).unwrap()).unwrap();
    for index in 0..1024 {
        let mut entry = archive.by_name(&format!("source/file-{index:04}")).unwrap();
        let mut content = String::new();
        entry.read_to_string(&mut content).unwrap();
        assert_eq!(content, index.to_string());
    }
}

#[test]
fn direct_create_outputs_external_formats_without_zar_intermediate() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("empty.txt"), []).unwrap();
    fs::write(source.join("nested/hello.txt"), b"direct archive contents").unwrap();
    fs::create_dir(source.join("empty-directory")).unwrap();

    for (extension, method) in [
        ("zip", ExportCompressionMethod::Deflate),
        ("7z", ExportCompressionMethod::Lzma2),
        ("rar", ExportCompressionMethod::Rar),
        ("tar", ExportCompressionMethod::Copy),
        ("tar.gz", ExportCompressionMethod::Gzip),
        ("tar.xz", ExportCompressionMethod::Xz),
    ] {
        let output = directory.path().join(format!("direct.{extension}"));
        create_external_archive_with_progress(
            &output,
            std::slice::from_ref(&source),
            ExternalCreateOptions {
                compression_method: Some(method),
                ..Default::default()
            },
            None,
            &FilterSet::default(),
        )
        .unwrap_or_else(|error| panic!("direct .{extension} create failed: {error}"));
        let imported = directory.path().join(format!("roundtrip-{extension}.zar"));
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&output),
        )
        .unwrap();
        let contents = super::super::extract::extract_archive_to_memory(
            imported.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(
            contents.get("source/nested/hello.txt"),
            Some(&b"direct archive contents".to_vec()),
            "round trip failed for .{extension}"
        );
    }
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn export_reader_pool_preserves_chunk_boundaries_and_errors() {
    let directory = tempfile::tempdir().unwrap();
    let sizes = [
        0,
        1,
        EXPORT_READ_CHUNK_SIZE - 1,
        EXPORT_READ_CHUNK_SIZE,
        EXPORT_READ_CHUNK_SIZE + 1,
        3 * EXPORT_READ_CHUNK_SIZE + 17,
    ];
    let mut expected = Vec::new();
    for (index, size) in sizes.into_iter().enumerate() {
        let path = directory.path().join(format!("file-{index}"));
        let contents = (0..size)
            .map(|offset| ((offset + index) % 251) as u8)
            .collect::<Vec<_>>();
        fs::write(&path, &contents).unwrap();
        expected.push((path, contents));
    }

    with_export_reader_pool(3, None, |pool| {
        let mut readers = expected
            .iter()
            .map(|(path, contents)| pool.reader(path, contents.len() as u64))
            .collect::<io::Result<Vec<_>>>()?;
        for (reader, (_, contents)) in readers.iter_mut().zip(&expected) {
            let mut actual = Vec::new();
            reader.read_to_end(&mut actual)?;
            assert_eq!(actual.as_slice(), contents.as_slice());
        }

        let mut missing = pool.reader(&directory.path().join("missing"), 1)?;
        let error = missing.read_to_end(&mut Vec::new()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        Ok(())
    })
    .unwrap();
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn export_reader_pool_applies_bounded_chunk_backpressure() {
    let directory = tempfile::tempdir().unwrap();
    let size = (EXPORT_READ_QUEUE_CHUNKS * 3 + 2) * EXPORT_READ_CHUNK_SIZE + 17;
    let contents = (0..size)
        .map(|offset| (offset % 251) as u8)
        .collect::<Vec<_>>();
    let path = directory.path().join("large-file");
    fs::write(&path, &contents).unwrap();

    with_export_reader_pool(1, None, |pool| {
        let mut reader = pool.reader(&path, contents.len() as u64)?;
        assert_eq!(reader.receiver.capacity(), Some(EXPORT_READ_QUEUE_CHUNKS));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !reader.receiver.is_full() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            reader.receiver.is_full(),
            "chunk producer did not fill the bounded queue"
        );

        let mut actual = Vec::new();
        reader.read_to_end(&mut actual)?;
        assert_eq!(actual.as_slice(), contents.as_slice());
        Ok(())
    })
    .unwrap();
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn direct_tree_pool_preserves_multi_batch_order() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    let sizes = [
        0,
        1,
        17,
        EXPORT_READ_CHUNK_SIZE - 1,
        EXPORT_READ_CHUNK_SIZE,
        EXPORT_READ_CHUNK_SIZE + 1,
    ];
    let mut expected = Vec::new();
    for index in 0..20 {
        let name = format!("file-{index:02}.bin");
        let size = sizes[index % sizes.len()];
        let contents = (0..size)
            .map(|offset| (index as u8).wrapping_add((offset % 251) as u8))
            .collect::<Vec<_>>();
        fs::write(source.join(&name), &contents).unwrap();
        expected.push((format!("source/{name}"), contents));
    }

    for extension in ["zip", "tar"] {
        let output = directory.path().join(format!("pooled.{extension}"));
        create_external_archive_with_progress(
            &output,
            std::slice::from_ref(&source),
            ExternalCreateOptions::default(),
            None,
            &FilterSet::default(),
        )
        .unwrap();
        let mut actual = Vec::new();
        if extension == "zip" {
            let mut archive = ::zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index).unwrap();
                if entry.is_dir() {
                    continue;
                }
                let name = entry.name().unwrap().into_owned();
                let mut contents = Vec::new();
                entry.read_to_end(&mut contents).unwrap();
                actual.push((name, contents));
            }
        } else {
            let mut archive = ::tar::Archive::new(File::open(&output).unwrap());
            for entry in archive.entries().unwrap() {
                let mut entry = entry.unwrap();
                if !entry.header().entry_type().is_file() {
                    continue;
                }
                let name = entry.path().unwrap().to_string_lossy().into_owned();
                let mut contents = Vec::new();
                entry.read_to_end(&mut contents).unwrap();
                actual.push((name, contents));
            }
        }
        assert_eq!(actual.as_slice(), expected.as_slice(), ".{extension}");
    }
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn direct_tree_pool_supports_zip_codecs_and_passwords() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("a.txt"), b"first direct-tree payload").unwrap();
    fs::write(source.join("b.txt"), b"second direct-tree payload").unwrap();

    for method in [
        ExportCompressionMethod::Deflate64,
        ExportCompressionMethod::Bzip2,
        ExportCompressionMethod::Zstandard,
        ExportCompressionMethod::Xz,
        ExportCompressionMethod::Ppmd,
    ] {
        let output = directory
            .path()
            .join(format!("direct-{}.zip", method.label()));
        create_external_archive_with_progress(
            &output,
            std::slice::from_ref(&source),
            ExternalCreateOptions {
                compression_method: Some(method),
                ..Default::default()
            },
            None,
            &FilterSet::default(),
        )
        .unwrap();
        let imported = directory
            .path()
            .join(format!("imported-{}.zar", method.label()));
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&output),
        )
        .unwrap();
        let contents = super::super::extract::extract_archive_to_memory(
            imported.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(
            contents.get("source/a.txt"),
            Some(&b"first direct-tree payload".to_vec())
        );
        assert_eq!(
            contents.get("source/b.txt"),
            Some(&b"second direct-tree payload".to_vec())
        );
    }

    let password = "direct-tree-secret";
    let protected_zip = directory.path().join("protected.zip");
    create_external_archive_with_progress(
        &protected_zip,
        std::slice::from_ref(&source),
        ExternalCreateOptions {
            password: Some(password),
            ..Default::default()
        },
        None,
        &FilterSet::default(),
    )
    .unwrap();
    let mut zip = ::zip::ZipArchive::new(File::open(&protected_zip).unwrap()).unwrap();
    let mut entry = zip
        .by_name_decrypt("source/a.txt", password.as_bytes())
        .unwrap();
    let mut contents = Vec::new();
    entry.read_to_end(&mut contents).unwrap();
    assert_eq!(contents, b"first direct-tree payload");

    let protected_7z = directory.path().join("protected.7z");
    create_external_archive_with_progress(
        &protected_7z,
        std::slice::from_ref(&source),
        ExternalCreateOptions {
            password: Some(password),
            ..Default::default()
        },
        None,
        &FilterSet::default(),
    )
    .unwrap();
    let extracted = directory.path().join("protected-7z");
    sevenz_turbo::decompress_file_with_password(
        &protected_7z,
        &extracted,
        sevenz_turbo::Password::from(password),
    )
    .unwrap();
    assert_eq!(
        fs::read(extracted.join("source/b.txt")).unwrap(),
        b"second direct-tree payload"
    );
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn tar_gzip_worker_budget_is_parallel_but_memory_bounded() {
    assert_eq!(tar_gzip_worker_count_for(0, usize::MAX, 16), 1);
    let workers = tar_gzip_worker_count_for(6, 8 * 1024 * 1024 * 1024, 16);
    assert!(workers > 1);
    assert!(workers <= TAR_XZ_MAX_WORKERS);
    assert_eq!(tar_gzip_worker_count_for(6, 1, 16), 1);
    assert!(tar_gzip_worker_count_for(6, 512 * 1024 * 1024, 16) < 16);
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn tar_gzip_parallel_members_round_trip() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    let contents = vec![b'G'; 10 * 1024 * 1024];
    fs::write(source.join("payload.bin"), &contents).unwrap();
    let output = directory.path().join("parallel.tar.gz");
    create_external_archive_with_progress(
        &output,
        std::slice::from_ref(&source),
        ExternalCreateOptions {
            compression_method: Some(ExportCompressionMethod::Gzip),
            ..Default::default()
        },
        None,
        &FilterSet::default(),
    )
    .unwrap();

    let mut decoded = Vec::new();
    flate2::read::MultiGzDecoder::new(File::open(&output).unwrap())
        .read_to_end(&mut decoded)
        .unwrap();
    let mut archive = ::tar::Archive::new(decoded.as_slice());
    let mut payload = Vec::new();
    archive
        .entries()
        .unwrap()
        .find_map(|entry| {
            let mut entry = entry.unwrap();
            (entry.path().unwrap().as_ref() == Path::new("source/payload.bin"))
                .then(|| entry.read_to_end(&mut payload).unwrap())
        })
        .expect("payload entry exists");
    assert_eq!(payload, contents);
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn tar_xz_worker_budget_is_parallel_but_memory_bounded() {
    assert_eq!(tar_xz_worker_count_for(0, usize::MAX, 16), 1);
    let workers = tar_xz_worker_count_for(6, 8 * 1024 * 1024 * 1024, 16);
    assert!(
        workers > 1,
        "TAR.XZ should use multiple workers on a multicore host"
    );
    assert!(workers <= TAR_XZ_MAX_WORKERS);
    assert_eq!(tar_xz_worker_count_for(6, 1, 16), 1);
    assert!(tar_xz_worker_count_for(6, 512 * 1024 * 1024, 16) < 16);
}

#[test]
fn tar_lzma_streaming_round_trip_exceeds_encoder_queue() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    let contents = (0..1024 * 1024)
        .map(|offset| (offset % 251) as u8)
        .collect::<Vec<_>>();
    fs::write(source.join("payload.bin"), &contents).unwrap();
    let output = directory.path().join("streaming.tar.lzma");
    create_external_archive_with_progress(
        &output,
        std::slice::from_ref(&source),
        ExternalCreateOptions {
            compression_level: 1,
            compression_method: Some(ExportCompressionMethod::Lzma),
            ..Default::default()
        },
        None,
        &FilterSet::default(),
    )
    .unwrap();

    let reader = lzma_turbo::LzmaReader::new(File::open(&output).unwrap()).unwrap();
    let mut archive = ::tar::Archive::new(reader);
    let mut payload = Vec::new();
    archive
        .entries()
        .unwrap()
        .find_map(|entry| {
            let mut entry = entry.unwrap();
            (entry.path().unwrap().as_ref() == Path::new("source/payload.bin"))
                .then(|| entry.read_to_end(&mut payload).unwrap())
        })
        .expect("payload entry exists");
    assert_eq!(payload, contents);
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn tar_xz_large_members_round_trip() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    let contents = (0..10 * 1024 * 1024)
        .map(|offset| (offset % 251) as u8)
        .collect::<Vec<_>>();
    fs::write(source.join("payload.bin"), &contents).unwrap();
    let output = directory.path().join("large.tar.xz");
    let parallel = tar_xz_worker_count(1) > 1;
    create_external_archive_with_progress(
        &output,
        std::slice::from_ref(&source),
        ExternalCreateOptions {
            compression_level: 1,
            compression_method: Some(ExportCompressionMethod::Xz),
            ..Default::default()
        },
        None,
        &FilterSet::default(),
    )
    .unwrap();

    if parallel {
        let inspector = lzma_turbo::XzParallelReader::with_options(
            File::open(&output).unwrap(),
            lzma_turbo::XzOptions::default().with_threads(2),
        )
        .unwrap();
        assert!(inspector.block_count() > 1);
    }
    let reader = lzma_turbo::XzReader::new(File::open(&output).unwrap());
    let mut archive = ::tar::Archive::new(reader);
    let mut payload = Vec::new();
    archive
        .entries()
        .unwrap()
        .find_map(|entry| {
            let mut entry = entry.unwrap();
            (entry.path().unwrap().as_ref() == Path::new("source/payload.bin"))
                .then(|| entry.read_to_end(&mut payload).unwrap())
        })
        .expect("payload entry exists");
    assert_eq!(payload, contents);
}

#[test]
fn seven_zip_lzma2_budget_is_bounded_and_threaded() {
    let (threads, chunk_size, dictionary_size) =
        seven_zip_thread_budget_for(6, 16, 8 * 1024 * 1024 * 1024);
    assert_eq!(
        threads, 16,
        "level 6 should cap block and finder threads for 16 cores"
    );
    assert_eq!(
        seven_zip_thread_budget_for(5, 16, 8 * 1024 * 1024 * 1024).0,
        16,
        "level 5 should use the same bounded thread budget"
    );
    assert_eq!(
        seven_zip_folder_threads(16 * 1024 * 1024, 5, chunk_size, threads),
        2
    );
    assert_eq!(
        seven_zip_folder_threads(512 * 1024 * 1024, 5, chunk_size, threads),
        16
    );
    assert!(seven_zip_folder_threads(0, 5, chunk_size, threads) >= 1);
    assert!(threads <= SEVEN_Z_MAX_LZMA2_THREADS as u32);
    let (low_memory_threads, _, _) = seven_zip_thread_budget_for(6, 64, 256 * 1024 * 1024);
    assert!(
        low_memory_threads < threads,
        "memory budget must cap LZMA2 workers"
    );
    let (cpu_limited_threads, _, _) = seven_zip_thread_budget_for(6, 8, 8 * 1024 * 1024 * 1024);
    assert_eq!(
        cpu_limited_threads, 16,
        "honor block and finder threads for 8 cores"
    );
    assert!(chunk_size >= u64::from(dictionary_size));
    assert!(dictionary_size as usize <= SEVEN_Z_MAX_LZMA2_DICTIONARY);
    let configuration = seven_zip_compression(ExportCompressionMethod::Lzma2, 6).unwrap();
    assert_eq!(configuration.method, EncoderMethod::LZMA2);
    assert_eq!(
        configuration.options.unwrap().get_lzma_dict_size(),
        dictionary_size
    );
}

#[test]
fn seven_zip_batches_solid_small_files_and_parallelizes_large_files() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    for index in 0..12 {
        fs::write(
            source.join(format!("small-{index:02}.txt")),
            format!("repeated small-file payload {index}\n").repeat(32),
        )
        .unwrap();
    }
    let nested = source.join("small-dir");
    fs::create_dir(&nested).unwrap();
    for index in 0..4 {
        fs::write(
            nested.join(format!("nested-{index:02}.txt")),
            format!("nested solid content {index}\n").repeat(64),
        )
        .unwrap();
    }
    for index in 0..8 {
        let path = source.join(format!("large-{index:02}.bin"));
        let mut file = File::create(path).unwrap();
        let pattern = [index as u8; 64 * 1024];
        for _ in 0..272 {
            file.write_all(&pattern).unwrap();
        }
    }
    let output = directory.path().join("batched.7z");
    create_external_archive_with_progress(
        &output,
        std::slice::from_ref(&source),
        ExternalCreateOptions::default(),
        None,
        &FilterSet::default(),
    )
    .unwrap();

    let archive =
        sevenz_turbo::ArchiveReader::open(&output, sevenz_turbo::Password::empty()).unwrap();
    let solid_sizes = archive
        .archive()
        .blocks
        .iter()
        .map(|block| block.get_unpack_size())
        .collect::<Vec<_>>();
    assert_eq!(
        solid_sizes.len(),
        1,
        "small files should share one solid folder; all entries fit one solid folder"
    );
    assert!(
        solid_sizes
            .iter()
            .all(|size| *size <= SEVEN_Z_SOLID_FOLDER_SIZE)
    );

    let extracted = directory.path().join("extracted");
    sevenz_turbo::decompress_file(&output, &extracted).unwrap();
    for index in 0..12 {
        assert_eq!(
            fs::read(
                extracted
                    .join("source")
                    .join(format!("small-{index:02}.txt"))
            )
            .unwrap(),
            fs::read(source.join(format!("small-{index:02}.txt"))).unwrap()
        );
    }
    for index in 0..4 {
        assert_eq!(
            fs::read(
                extracted
                    .join("source")
                    .join("small-dir")
                    .join(format!("nested-{index:02}.txt"))
            )
            .unwrap(),
            fs::read(nested.join(format!("nested-{index:02}.txt"))).unwrap()
        );
    }
    for index in 0..8 {
        let name = format!("large-{index:02}.bin");
        assert_eq!(
            fs::read(extracted.join("source").join(&name)).unwrap(),
            fs::read(source.join(name)).unwrap()
        );
    }
}

#[test]
fn direct_create_rejects_output_inside_source_and_preserves_existing_output() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("file.txt"), b"contents").unwrap();
    let nested_output = source.join("inside.zip");
    assert!(
        create_external_archive_with_progress(
            &nested_output,
            std::slice::from_ref(&source),
            ExternalCreateOptions::default(),
            None,
            &FilterSet::default(),
        )
        .unwrap_err()
        .to_string()
        .contains("inside a source directory")
    );

    let output = directory.path().join("existing.zip");
    fs::write(&output, b"preserve me").unwrap();
    assert!(
        create_external_archive_with_progress(
            &output,
            std::slice::from_ref(&source),
            ExternalCreateOptions::default(),
            None,
            &FilterSet::default(),
        )
        .is_err()
    );
    assert_eq!(fs::read(output).unwrap(), b"preserve me");
}

#[test]
fn exported_formats_can_be_imported_without_changing_contents() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("empty.txt"), []).unwrap();
    fs::write(source.join("nested/hello.txt"), b"hello export").unwrap();
    fs::create_dir(source.join("empty-directory")).unwrap();
    let archive = directory.path().join("source.zar");
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    let original = super::super::extract::extract_archive_to_memory(
        archive.to_str().unwrap(),
        None,
        None,
        None,
        0,
    )
    .unwrap();

    for (extension, method) in [
        ("zip", ExportCompressionMethod::Deflate),
        ("7z", ExportCompressionMethod::Lzma2),
        ("tar.gz", ExportCompressionMethod::Gzip),
        ("tar.xz", ExportCompressionMethod::Xz),
        ("tar.bz2", ExportCompressionMethod::Bzip2),
        ("tar.zst", ExportCompressionMethod::Zstandard),
        ("tar", ExportCompressionMethod::Copy),
        ("tar.lzma", ExportCompressionMethod::Lzma),
    ] {
        let output = directory.path().join(format!("export.{extension}"));
        export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                compression_method: Some(method),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        let imported = directory.path().join(format!("roundtrip-{extension}.zar"));
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&output),
        )
        .unwrap();
        let actual = super::super::extract::extract_archive_to_memory(
            imported.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(actual, original, "round trip failed for .{extension}");
    }
}

#[test]
fn tar_lzma_export_round_trips_using_lzma_suffix() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("export.tar.lzma");
    let imported = directory.path().join("imported.zar");
    fs::write(&source, b"TAR LZMA round-trip contents").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    export_archive_with_progress(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            compression_method: Some(ExportCompressionMethod::Lzma),
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    super::super::create::create_archive(imported.to_str().unwrap(), std::slice::from_ref(&output))
        .unwrap();
    let contents = super::super::extract::extract_archive_to_memory(
        imported.to_str().unwrap(),
        None,
        None,
        None,
        0,
    )
    .unwrap();
    assert_eq!(
        contents.values().next().unwrap(),
        b"TAR LZMA round-trip contents"
    );
}

#[test]
fn zip_export_supported_codecs_round_trip() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    fs::write(&source, b"ZIP codec round trip test data. ".repeat(100)).unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();

    for method in [
        ExportCompressionMethod::Deflate,
        ExportCompressionMethod::Deflate64,
        ExportCompressionMethod::Bzip2,
        ExportCompressionMethod::Zstandard,
        ExportCompressionMethod::Xz,
        ExportCompressionMethod::Ppmd,
    ] {
        let external = directory
            .path()
            .join(format!("test-{}.zip", method.label()));
        export_archive_with_progress(
            archive.to_str().unwrap(),
            &external,
            ExportOptions {
                compression_method: Some(method),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap_or_else(|error| panic!("{method:?} export failed: {error}"));
        let mut zip = ::zip::ZipArchive::new(File::open(&external).unwrap()).unwrap();
        let filenames = zip
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect::<Vec<_>>();
        let filename = filenames
            .iter()
            .find(|name| name.as_str() == "source.txt")
            .unwrap();
        assert_eq!(
            zip.by_name(filename).unwrap().compression(),
            match method {
                ExportCompressionMethod::Deflate => ::zip::CompressionMethod::Deflated,
                ExportCompressionMethod::Deflate64 => ::zip::CompressionMethod::Deflate64,
                ExportCompressionMethod::Bzip2 => ::zip::CompressionMethod::Bzip2,
                ExportCompressionMethod::Zstandard => ::zip::CompressionMethod::Zstd,
                ExportCompressionMethod::Xz => ::zip::CompressionMethod::Xz,
                ExportCompressionMethod::Ppmd => ::zip::CompressionMethod::Ppmd,
                _ => unreachable!(),
            }
        );
        drop(zip);
        let imported = directory
            .path()
            .join(format!("imported-{}.zar", method.label()));
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&external),
        )
        .unwrap();
        let contents = super::super::extract::extract_archive_to_memory(
            imported.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(
            contents.values().next().unwrap(),
            &fs::read(&source).unwrap()
        );
    }
}

fn write_single_entry_zip(path: &Path, name: &[u8], method: u16, contents: &[u8], packed: &[u8]) {
    let crc = crc32fast::hash(contents);
    let packed_size = u32::try_from(packed.len()).unwrap();
    let unpacked_size = u32::try_from(contents.len()).unwrap();
    let mut file = File::create(path).unwrap();
    let local = local_file_header(name, method, crc, packed_size, unpacked_size).unwrap();
    file.write_all(&local).unwrap();
    file.write_all(packed).unwrap();
    let central_offset = file.stream_position().unwrap();
    let central = central_file_header(
        name,
        method,
        crc,
        packed_size,
        unpacked_size,
        0,
        (0o100644 << 16) | 0x20,
    )
    .unwrap();
    file.write_all(&central).unwrap();
    file.write_all(&0x06054b50_u32.to_le_bytes()).unwrap();
    file.write_all(&0_u16.to_le_bytes()).unwrap();
    file.write_all(&0_u16.to_le_bytes()).unwrap();
    file.write_all(&1_u16.to_le_bytes()).unwrap();
    file.write_all(&1_u16.to_le_bytes()).unwrap();
    file.write_all(&u32::try_from(central.len()).unwrap().to_le_bytes())
        .unwrap();
    file.write_all(&u32::try_from(central_offset).unwrap().to_le_bytes())
        .unwrap();
    file.write_all(&0_u16.to_le_bytes()).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn zip_xz_method_95_imports_stream_padding() {
    let directory = tempfile::tempdir().unwrap();
    let zip_path = directory.path().join("xz-method-95-padding.zip");
    let imported_zar = directory.path().join("xz-method-95-padding.zar");
    let contents = b"ZIP XZ stream padding import fixture";
    let options = lzma_turbo::LzmaEncProps::xz_preset(1, false).unwrap();
    let mut encoder = lzma_turbo::XzWriter::new(Vec::new(), &options).unwrap();
    encoder.write_all(contents).unwrap();
    let mut packed = encoder.finish().unwrap();
    packed.extend_from_slice(&[0; 4]);
    write_single_entry_zip(&zip_path, b"xz.txt", 95, contents, &packed);

    super::super::create::create_archive(
        imported_zar.to_str().unwrap(),
        std::slice::from_ref(&zip_path),
    )
    .unwrap();
    let extracted_contents = super::super::extract::extract_archive_to_memory(
        imported_zar.to_str().unwrap(),
        None,
        None,
        None,
        0,
    )
    .unwrap();
    assert_eq!(extracted_contents.values().next().unwrap(), contents);
}

#[test]
fn zip_lzma_method_14_imports() {
    let directory = tempfile::tempdir().unwrap();
    let zip_path = directory.path().join("lzma-method-14.zip");
    let imported_zar = directory.path().join("lzma-method-14.zar");
    let contents = b"ZIP LZMA method 14 import fixture";

    let options = lzma_turbo::LzmaEncProps::xz_preset(1, false)
        .unwrap()
        .with_end_mark(true);
    let mut encoder = lzma_turbo::LzmaPushEncoder::new(&options).unwrap();
    let properties = encoder.properties();
    let mut compressed = Vec::new();
    encoder.push(contents, &mut compressed).unwrap();
    encoder.finish(&mut compressed).unwrap();
    let mut packed = Vec::new();
    packed.extend_from_slice(&0x0409_u16.to_le_bytes());
    packed.extend_from_slice(&5_u16.to_le_bytes());
    packed.extend_from_slice(&properties);
    packed.extend_from_slice(&compressed);

    write_single_entry_zip(&zip_path, b"lzma.txt", 14, contents, &packed);

    super::super::create::create_archive(
        imported_zar.to_str().unwrap(),
        std::slice::from_ref(&zip_path),
    )
    .unwrap();
    let extracted_contents = super::super::extract::extract_archive_to_memory(
        imported_zar.to_str().unwrap(),
        None,
        None,
        None,
        0,
    )
    .unwrap();
    assert_eq!(extracted_contents.values().next().unwrap(), contents);
}

#[test]
fn seven_zip_filters_are_optional_and_round_trip() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("filtered.7z");
    fs::write(&source, b"7z filter test content").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    for filter in SevenZipFilter::ALL {
        export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                seven_zip_filter: Some(filter),
                overwrite: true,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap_or_else(|error| panic!("{filter:?} filter failed: {error}"));
        let extracted = directory
            .path()
            .join(format!("extracted-{}", filter.label()));
        sevenz_turbo::decompress_file(&output, &extracted).unwrap();
        assert_eq!(
            fs::read(extracted.join("source.txt")).unwrap(),
            b"7z filter test content"
        );
    }
}

#[test]
fn bcj2_filter_rejects_password_encryption() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("filtered.7z");
    fs::write(&source, b"BCJ2 filter requires unencrypted 7z output").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    let error = export_archive_with_progress(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            seven_zip_filter: Some(SevenZipFilter::Bcj2),
            password: Some("secret"),
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("BCJ2 filter cannot be combined"));
    assert!(!output.exists());
}

#[test]
fn exported_formats_preserve_links_reparse_points_and_special_entries() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("special.zar");
    let root = crate::ArchivePath::new("root").unwrap();
    let archive_entry_path = |name: &str| crate::ArchivePath::new(format!("root/{name}")).unwrap();
    let reparse_data =
        crate::windows_reparse::payload_from_target(crate::windows_reparse::SYMLINK_TAG, "target")
            .unwrap();
    let changes = vec![
        crate::TocChange::PutDirectory { path: root },
        crate::TocChange::PutSymlink {
            path: archive_entry_path("link"),
            target: "target".into(),
        },
        crate::TocChange::PutWindowsReparsePoint {
            path: archive_entry_path("reparse"),
            tag: crate::windows_reparse::SYMLINK_TAG,
            data: reparse_data.clone(),
            is_directory: false,
        },
        crate::TocChange::PutNamedPipe {
            path: archive_entry_path("pipe"),
        },
        crate::TocChange::PutUnixSocket {
            path: archive_entry_path("socket"),
        },
        crate::TocChange::PutDevice {
            path: archive_entry_path("character"),
            kind: DeviceKind::Character,
            major: 1,
            minor: 2,
        },
        crate::TocChange::PutDevice {
            path: archive_entry_path("block"),
            kind: DeviceKind::Block,
            major: 3,
            minor: 4,
        },
    ];
    let mut output = Cursor::new(Vec::new());
    super::super::stream::create_archive_from_readers_with_entries(
        &mut output,
        &mut [],
        &changes,
        &[],
        super::super::common::EncodingOptions::default(),
        None,
    )
    .unwrap();
    fs::write(&archive, output.into_inner()).unwrap();

    let expected = [
        (
            "link",
            TocEntry::Symlink {
                target: "target".into(),
            },
        ),
        (
            "reparse",
            TocEntry::WindowsReparsePoint {
                tag: crate::windows_reparse::SYMLINK_TAG,
                data: reparse_data,
                is_directory: false,
            },
        ),
        ("pipe", TocEntry::NamedPipe),
        ("socket", TocEntry::UnixSocket),
        (
            "character",
            TocEntry::Device {
                kind: DeviceKind::Character,
                major: 1,
                minor: 2,
            },
        ),
        (
            "block",
            TocEntry::Device {
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            },
        ),
    ];
    let mut mount_data = crate::windows_reparse::payload_from_target(
        crate::windows_reparse::MOUNT_POINT_TAG,
        r"C:\\target",
    )
    .unwrap();
    let mount_change = crate::TocChange::PutWindowsReparsePoint {
        path: archive_entry_path("mount"),
        tag: crate::windows_reparse::MOUNT_POINT_TAG,
        data: mount_data.clone(),
        is_directory: true,
    };
    let mut full_changes = changes.clone();
    full_changes.push(mount_change);
    let mut full_archive = Cursor::new(Vec::new());
    super::super::stream::create_archive_from_readers_with_entries(
        &mut full_archive,
        &mut [],
        &full_changes,
        &[],
        super::super::common::EncodingOptions::default(),
        None,
    )
    .unwrap();
    let full_archive_path = directory.path().join("special-full.zar");
    fs::write(&full_archive_path, full_archive.into_inner()).unwrap();
    let mut expected = expected.to_vec();
    expected.push((
        "mount",
        TocEntry::WindowsReparsePoint {
            tag: crate::windows_reparse::MOUNT_POINT_TAG,
            data: std::mem::take(&mut mount_data),
            is_directory: true,
        },
    ));
    for (extension, method) in [
        ("zip", ExportCompressionMethod::Deflate),
        ("7z", ExportCompressionMethod::Lzma2),
        ("tar.gz", ExportCompressionMethod::Gzip),
        ("tar.xz", ExportCompressionMethod::Xz),
        ("tar.bz2", ExportCompressionMethod::Bzip2),
        ("tar.zst", ExportCompressionMethod::Zstandard),
        ("tar", ExportCompressionMethod::Copy),
        ("tar.lzma", ExportCompressionMethod::Lzma),
    ] {
        let external = directory.path().join(format!("special.{extension}"));
        export_archive_with_progress(
            full_archive_path.to_str().unwrap(),
            &external,
            ExportOptions {
                compression_method: Some(method),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        let imported = directory.path().join(format!("roundtrip-{extension}.zar"));
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&external),
        )
        .unwrap();
        let actual =
            super::super::list::list_archive(imported.to_str().unwrap(), None, None).unwrap();
        for (name, entry) in &expected {
            let imported_path = archive_entry_path(name);
            assert_eq!(
                actual.get(&imported_path),
                Some(entry),
                "entry {name} did not round trip through .{extension}"
            );
        }
    }
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn parallel_zip_writers_preserve_order_contents_and_encryption() {
    let directory = tempfile::tempdir().unwrap();
    let entries = ["first", "second"].map(|name| {
        let source = directory.path().join(format!("{name}.txt"));
        let contents = format!("contents for {name}");
        fs::write(&source, &contents).unwrap();
        ExportEntry {
            source,
            archive_path: format!("{name}.txt"),
            kind: ExportEntryKind::File,
            payload: None,
            is_directory: false,
            size: u64::try_from(contents.len()).unwrap(),
            #[cfg(unix)]
            mode: 0o644,
            permissions: Some(0o644),
            modified: None,
            created: None,
            accessed: None,
        }
    });

    for (tree, password) in [
        (false, None),
        (false, Some("parallel-secret")),
        (true, None),
        (true, Some("parallel-secret")),
    ] {
        let kind = if tree { "tree" } else { "entries" };
        let protection = if password.is_some() {
            "encrypted"
        } else {
            "plain"
        };
        let output = directory
            .path()
            .join(format!("parallel-{kind}-{protection}.zip"));
        if tree {
            write_zip_parallel_tree(
                &output,
                &entries,
                6,
                ExportCompressionMethod::Deflate,
                password,
                None,
                2,
            )
            .unwrap();
        } else {
            write_zip_parallel(
                &output,
                &entries,
                6,
                ExportCompressionMethod::Deflate,
                password,
                None,
                2,
            )
            .unwrap();
        }

        let mut archive = ::zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
        let names = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["first.txt".to_owned(), "second.txt".to_owned()]);
        let mut salts = std::collections::HashSet::new();
        for (index, name) in ["first", "second"].iter().enumerate() {
            let mut entry = match password {
                Some(password) => archive.by_index_decrypt(index, password.as_bytes()),
                None => archive.by_index(index),
            }
            .unwrap();
            assert_eq!(entry.encrypted(), password.is_some());
            if password.is_some() {
                let mut raw = File::open(&output).unwrap();
                raw.seek(SeekFrom::Start(entry.header_start())).unwrap();
                let mut header = [0; 30];
                raw.read_exact(&mut header).unwrap();
                assert_eq!(&header[..4], b"PK\x03\x04");
                assert_eq!(u16::from_le_bytes([header[8], header[9]]), 99);
                raw.seek(SeekFrom::Start(entry.data_start().unwrap()))
                    .unwrap();
                let mut salt = [0; 16];
                raw.read_exact(&mut salt).unwrap();
                assert!(salts.insert(salt), "duplicate AES salt in {output:?}");
            }
            let mut contents = String::new();
            entry.read_to_string(&mut contents).unwrap();
            assert_eq!(contents, format!("contents for {name}"));
        }
        if password.is_some() {
            assert_eq!(salts.len(), entries.len());
        }
    }
}

#[test]
fn rar_writer_preserves_contents_times_and_unix_special_entries() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("file.txt");
    fs::write(&source, b"file bytes").unwrap();
    let entry = |source: PathBuf, archive_path: &str, kind, size| {
        let is_directory = matches!(&kind, ExportEntryKind::Directory);
        ExportEntry {
            source,
            archive_path: archive_path.to_owned(),
            kind,
            payload: None,
            is_directory,
            size,
            #[cfg(unix)]
            mode: 0o644,
            permissions: Some(0o644),
            modified: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000)),
            created: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_001)),
            accessed: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_002)),
        }
    };
    let entries = vec![
        entry(source, "file.txt", ExportEntryKind::File, 10),
        entry(PathBuf::new(), "empty", ExportEntryKind::Directory, 0),
        entry(
            PathBuf::new(),
            "link",
            ExportEntryKind::Symlink("file.txt".to_owned()),
            0,
        ),
        entry(PathBuf::new(), "pipe", ExportEntryKind::NamedPipe, 0),
        entry(PathBuf::new(), "socket", ExportEntryKind::UnixSocket, 0),
        entry(
            PathBuf::new(),
            "character",
            ExportEntryKind::Device {
                kind: DeviceKind::Character,
                major: 1,
                minor: 2,
            },
            0,
        ),
        entry(
            PathBuf::new(),
            "block",
            ExportEntryKind::Device {
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            },
            0,
        ),
    ];
    let output = directory.path().join("special.rar");
    write_rar(
        &output,
        &entries,
        6,
        ExportCompressionMethod::Rar,
        None,
        None,
    )
    .unwrap();

    let parsed = rars::ArchiveReader::read_owned(fs::read(&output).unwrap()).unwrap();
    let member = parsed
        .members()
        .find(|member| member.meta.name == b"file.txt")
        .unwrap();
    let times = member.times().unwrap();
    assert_eq!(
        times.modified.map(|time| time.unix_seconds()),
        Some(1_600_000_000)
    );
    assert_eq!(
        times.created.map(|time| time.unix_seconds()),
        Some(1_600_000_001)
    );
    assert_eq!(
        times.accessed.map(|time| time.unix_seconds()),
        Some(1_600_000_002)
    );

    let imported = directory.path().join("imported.zar");
    super::super::create::create_archive(imported.to_str().unwrap(), std::slice::from_ref(&output))
        .unwrap();
    let contents = super::super::extract::extract_archive_to_memory(
        imported.to_str().unwrap(),
        None,
        None,
        None,
        0,
    )
    .unwrap();
    assert_eq!(contents.get("file.txt"), Some(&b"file bytes".to_vec()));
    let toc = super::super::list::list_archive(imported.to_str().unwrap(), None, None).unwrap();
    let path = |name: &str| crate::ArchivePath::new(name).unwrap();
    assert_eq!(
        toc.get(&path("link")),
        Some(&TocEntry::Symlink {
            target: "file.txt".to_owned()
        })
    );
    assert_eq!(toc.get(&path("pipe")), Some(&TocEntry::NamedPipe));
    assert_eq!(toc.get(&path("socket")), Some(&TocEntry::UnixSocket));
    assert_eq!(
        toc.get(&path("character")),
        Some(&TocEntry::Device {
            kind: DeviceKind::Character,
            major: 0,
            minor: 0,
        })
    );
    assert_eq!(
        toc.get(&path("block")),
        Some(&TocEntry::Device {
            kind: DeviceKind::Block,
            major: 0,
            minor: 0,
        })
    );
}

#[test]
fn rar_writer_encrypts_headers_and_rejects_reparse_points() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("file.txt");
    fs::write(&source, b"secret contents").unwrap();
    let entry = ExportEntry {
        source,
        archive_path: "file.txt".to_owned(),
        kind: ExportEntryKind::File,
        payload: None,
        is_directory: false,
        size: 15,
        #[cfg(unix)]
        mode: 0o644,
        permissions: Some(0o644),
        modified: None,
        created: None,
        accessed: None,
    };
    let output = directory.path().join("encrypted.rar");
    write_rar(
        &output,
        std::slice::from_ref(&entry),
        6,
        ExportCompressionMethod::Rar,
        Some("secret"),
        None,
    )
    .unwrap();
    let bytes = fs::read(&output).unwrap();
    assert!(rars::ArchiveReader::read_owned(bytes.clone()).is_err());
    assert!(
        rars::ArchiveReader::read_owned_with_options(
            bytes.clone(),
            rars::ArchiveReadOptions::with_password(b"wrong"),
        )
        .is_err()
    );
    let archive = rars::ArchiveReader::read_owned_with_options(
        bytes,
        rars::ArchiveReadOptions::with_password(b"secret"),
    )
    .unwrap();
    assert_eq!(archive.members().next().unwrap().meta.name, b"file.txt");

    let reparse = ExportEntry {
        kind: ExportEntryKind::WindowsReparsePoint {
            tag: 1,
            data: vec![0xab],
            is_directory: false,
        },
        ..entry
    };
    let rejected = directory.path().join("rejected.rar");
    let error = write_rar(
        &rejected,
        std::slice::from_ref(&reparse),
        6,
        ExportCompressionMethod::Rar,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("does not support Windows reparse points")
    );
    assert!(!rejected.exists());
}

#[test]
fn rar_compression_levels_map_to_the_native_scale() {
    let expected = [0, 1, 1, 2, 2, 3, 3, 4, 4, 5];
    for (level, expected) in expected.into_iter().enumerate() {
        assert_eq!(rar_compression_level(level as u8), expected);
    }
    assert_eq!(
        ExportCompressionMethod::default_for(ExportFormat::Rar),
        ExportCompressionMethod::Rar
    );
    assert_eq!(
        ExportCompressionMethod::Rar.output_suffix(ExportFormat::Rar),
        ".rar"
    );
    assert!(ExportFormat::Rar.supports_password());
}

#[test]
fn output_format_is_selected_from_compound_suffix_case_insensitively() {
    assert_eq!(
        ExportFormat::from_path(Path::new("backup.TAR.XZ")).unwrap(),
        ExportFormat::Tar
    );
    assert_eq!(
        ExportFormat::from_path(Path::new("backup.rar")).unwrap(),
        ExportFormat::Rar
    );
}

#[test]
fn export_method_defaults_and_suffixes_are_container_specific() {
    assert_eq!(
        ExportCompressionMethod::default_for(ExportFormat::Zip),
        ExportCompressionMethod::Deflate
    );
    assert_eq!(
        ExportCompressionMethod::default_for(ExportFormat::SevenZip),
        ExportCompressionMethod::Lzma2
    );
    assert_eq!(
        ExportCompressionMethod::default_for(ExportFormat::Tar),
        ExportCompressionMethod::Gzip
    );
    assert!(
        ExportCompressionMethod::Bzip2
            .matches_output_path(ExportFormat::Tar, Path::new("backup.tar.bz2"))
    );
    assert!(
        !ExportCompressionMethod::Xz
            .matches_output_path(ExportFormat::Tar, Path::new("backup.tar.gz"))
    );
    assert_eq!(
        default_compression_for_path(ExportFormat::Tar, Path::new("backup.tar.xz")),
        ExportCompressionMethod::Xz
    );
    assert_eq!(
        default_compression_for_path(ExportFormat::Tar, Path::new("backup.txz")),
        ExportCompressionMethod::Xz
    );
    assert_eq!(
        default_compression_for_path(ExportFormat::Tar, Path::new("backup.tar")),
        ExportCompressionMethod::Copy
    );
}

#[test]
fn export_tar_xz_defaults_to_xz_and_round_trips() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("output.tar.xz");
    fs::write(&source, b"default xz export").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();

    export_archive_with_progress(
        archive.to_str().unwrap(),
        &output,
        ExportOptions::default(),
        &PasswordSet::default(),
        None,
    )
    .unwrap();

    let mut decoded = Vec::new();
    lzma_turbo::XzReader::new(File::open(&output).unwrap())
        .read_to_end(&mut decoded)
        .unwrap();
    let mut tar = ::tar::Archive::new(decoded.as_slice());
    let mut entries = tar.entries().unwrap();
    let mut entry = entries.next().unwrap().unwrap();
    let mut contents = Vec::new();
    entry.read_to_end(&mut contents).unwrap();
    assert_eq!(contents, b"default xz export");
}

#[test]
fn compression_level_boundaries_work_for_every_export_format() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    fs::write(&source, b"compression levels are selectable").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();

    for (extension, method) in [
        ("zip", ExportCompressionMethod::Deflate),
        ("7z", ExportCompressionMethod::Lzma2),
        ("rar", ExportCompressionMethod::Rar),
        ("tar.gz", ExportCompressionMethod::Gzip),
        ("tar.xz", ExportCompressionMethod::Xz),
    ] {
        for compression_level in [0, 9] {
            let output = directory
                .path()
                .join(format!("export-{compression_level}.{extension}"));
            export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    compression_level,
                    compression_method: Some(method),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap();
            let imported = directory
                .path()
                .join(format!("roundtrip-{compression_level}-{extension}.zar"));
            super::super::create::create_archive(
                imported.to_str().unwrap(),
                std::slice::from_ref(&output),
            )
            .unwrap();
            let actual = super::super::extract::extract_archive_to_memory(
                imported.to_str().unwrap(),
                None,
                None,
                None,
                0,
            )
            .unwrap();
            assert_eq!(
                actual.values().next().unwrap(),
                b"compression levels are selectable",
                "round trip failed for .{extension} at level {compression_level}"
            );
        }
    }
}

#[test]
fn export_existing_policies_return_outcomes_and_preserve_skipped_files() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("output.zip");
    fs::write(&source, b"new contents").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    fs::write(&output, b"keep me").unwrap();

    let outcome = export_archive_with_progress_outcome(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            existing_policy: ExistingPolicy::Skip,
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    assert_eq!(outcome, ExportOutcome::Skipped);
    assert_eq!(fs::read(&output).unwrap(), b"keep me");

    let outcome = export_archive_with_progress_outcome(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            existing_policy: ExistingPolicy::Overwrite,
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    assert_eq!(outcome, ExportOutcome::Exported);
    assert!(::zip::ZipArchive::new(File::open(&output).unwrap()).is_ok());

    fs::write(&output, b"keep me").unwrap();
    let error = export_archive_with_progress_outcome(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            overwrite: true,
            existing_policy: ExistingPolicy::Skip,
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("cannot be combined"));
    assert_eq!(fs::read(&output).unwrap(), b"keep me");

    let outcome = export_archive_with_progress_outcome(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            overwrite: true,
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    assert_eq!(outcome, ExportOutcome::Exported);
    assert!(::zip::ZipArchive::new(File::open(&output).unwrap()).is_ok());
}

#[test]
fn export_existing_ask_policy_honors_confirmation_and_interactivity() {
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
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("output.zip");
    fs::write(&source, b"new contents").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();

    for (decision, expected) in [
        (OverwriteDecision::No, ExportOutcome::Skipped),
        (OverwriteDecision::Never, ExportOutcome::Skipped),
        (OverwriteDecision::Yes, ExportOutcome::Exported),
        (OverwriteDecision::Always, ExportOutcome::Exported),
    ] {
        fs::write(&output, b"keep me").unwrap();
        let outcome = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                existing_policy: ExistingPolicy::Ask,
                ..Default::default()
            },
            &PasswordSet::default(),
            Some(&Decide(decision)),
        )
        .unwrap();
        assert_eq!(outcome, expected);
        if expected == ExportOutcome::Skipped {
            assert_eq!(fs::read(&output).unwrap(), b"keep me");
        } else {
            assert!(::zip::ZipArchive::new(File::open(&output).unwrap()).is_ok());
        }
    }

    fs::write(&output, b"keep me").unwrap();
    let error = export_archive_with_progress_outcome(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            existing_policy: ExistingPolicy::Ask,
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("interactive terminal"));
    assert_eq!(fs::read(&output).unwrap(), b"keep me");
}

#[test]
fn export_collision_policies_match_filesystem_case_sensitivity() {
    fn contents(output: &Path, name: &str) -> Option<Vec<u8>> {
        let mut archive = ::zip::ZipArchive::new(File::open(output).unwrap()).unwrap();
        let mut entry = archive.by_name(name).ok()?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        Some(bytes)
    }

    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("collisions.zar");
    let mut old = Cursor::new(b"old".to_vec());
    let mut new = Cursor::new(b"new".to_vec());
    let mut inputs = [
        super::super::stream::StreamInput {
            path: "file.txt",
            reader: &mut old,
        },
        super::super::stream::StreamInput {
            path: "FILE.txt",
            reader: &mut new,
        },
    ];
    let mut encoded = Cursor::new(Vec::new());
    super::super::stream::create_archive_from_readers_with_entries(
        &mut encoded,
        &mut inputs,
        &[],
        &[],
        super::super::common::EncodingOptions::default(),
        None,
    )
    .unwrap();
    fs::write(&archive, encoded.into_inner()).unwrap();
    let case_sensitive = super::super::extract::is_case_sensitive(directory.path()).unwrap();

    for policy in [
        CollisionPolicy::Error,
        CollisionPolicy::First,
        CollisionPolicy::Latest,
        CollisionPolicy::Rename,
    ] {
        let output = directory.path().join(format!("{policy:?}.zip"));
        let result = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                collision_policy: policy,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        );
        if case_sensitive {
            assert_eq!(result.unwrap(), ExportOutcome::Exported);
            assert_eq!(contents(&output, "file.txt").unwrap(), b"old");
            assert_eq!(contents(&output, "FILE.txt").unwrap(), b"new");
            continue;
        }
        match policy {
            CollisionPolicy::Error => {
                assert!(result.is_err());
                assert!(!output.exists());
            }
            CollisionPolicy::First => {
                assert_eq!(result.unwrap(), ExportOutcome::Exported);
                assert_eq!(contents(&output, "file.txt").unwrap(), b"old");
                assert!(contents(&output, "FILE.txt").is_none());
            }
            CollisionPolicy::Latest => {
                assert_eq!(result.unwrap(), ExportOutcome::Exported);
                assert_eq!(contents(&output, "FILE.txt").unwrap(), b"new");
                assert!(contents(&output, "file.txt").is_none());
            }
            CollisionPolicy::Rename => {
                assert_eq!(result.unwrap(), ExportOutcome::Exported);
                assert_eq!(contents(&output, "file.txt").unwrap(), b"old");
                assert_eq!(contents(&output, "FILE (1).txt").unwrap(), b"new");
            }
            CollisionPolicy::Ask => unreachable!(),
        }
    }
}

#[test]
fn export_existing_policy_rechecks_destination_before_publication() {
    struct Race(PathBuf);
    impl Progress for Race {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn start_phase(&self, message: &str, _: u64) {
            if message == "Writing ZIP archive" {
                fs::write(&self.0, b"raced destination").unwrap();
            }
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("output.zip");
    fs::write(&source, b"new contents").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();

    let outcome = export_archive_with_progress_outcome(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            existing_policy: ExistingPolicy::Skip,
            ..Default::default()
        },
        &PasswordSet::default(),
        Some(&Race(output.clone())),
    )
    .unwrap();
    assert_eq!(outcome, ExportOutcome::Skipped);
    assert_eq!(fs::read(&output).unwrap(), b"raced destination");
}

#[test]
fn rar_copy_method_stores_members() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("copy.rar");
    fs::write(&source, b"stored without compression").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    export_archive_with_progress(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            compression_method: Some(ExportCompressionMethod::Copy),
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    let parsed = rars::ArchiveReader::read_owned(fs::read(output).unwrap()).unwrap();
    assert!(parsed.members().next().unwrap().meta.is_stored);
}

#[test]
fn output_password_protects_zip_7z_and_rar_and_is_rejected_for_tar() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let second = directory.path().join("second.txt");
    let archive = directory.path().join("source.zar");
    fs::write(&source, b"password-protected output").unwrap();
    fs::write(&second, b"parallel password-protected output").unwrap();
    let sources = [source.clone(), second.clone()];
    super::super::create::create_archive(archive.to_str().unwrap(), &sources).unwrap();
    let password = "export-secret";

    for extension in ["zip", "7z", "rar"] {
        let output = directory.path().join(format!("protected.{extension}"));
        export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                compression_level: 9,
                compression_method: Some(if extension == "zip" {
                    ExportCompressionMethod::Deflate
                } else if extension == "7z" {
                    ExportCompressionMethod::Lzma2
                } else {
                    ExportCompressionMethod::Rar
                }),
                password: Some(password),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();

        let extracted = directory.path().join(format!("extracted-{extension}"));
        if extension == "zip" {
            let mut zip = ::zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
            for (name, expected) in [
                ("source.txt", b"password-protected output".as_slice()),
                (
                    "second.txt",
                    b"parallel password-protected output".as_slice(),
                ),
            ] {
                let mut entry = zip.by_name_decrypt(name, password.as_bytes()).unwrap();
                let mut contents = Vec::new();
                io::copy(&mut entry, &mut contents).unwrap();
                assert_eq!(contents, expected);
            }
        } else if extension == "7z" {
            sevenz_turbo::decompress_file_with_password(
                &output,
                &extracted,
                sevenz_turbo::Password::from(password),
            )
            .unwrap();
            assert_eq!(
                fs::read(extracted.join("source.txt")).unwrap(),
                b"password-protected output"
            );
            assert_eq!(
                fs::read(extracted.join("second.txt")).unwrap(),
                b"parallel password-protected output"
            );
        } else {
            let bytes = fs::read(&output).unwrap();
            assert!(rars::ArchiveReader::read(&bytes).is_err());
            let archive = rars::ArchiveReader::read_with_options(
                &bytes,
                rars::ArchiveReadOptions::with_password(password.as_bytes()),
            )
            .unwrap();
            archive.test(Some(password.as_bytes())).unwrap();
            assert!(archive.test(Some(b"wrong")).is_err());
            for (name, expected) in [
                ("source.txt", b"password-protected output".as_slice()),
                (
                    "second.txt",
                    b"parallel password-protected output".as_slice(),
                ),
            ] {
                let index = archive
                    .members()
                    .position(|member| member.meta.name == name.as_bytes())
                    .unwrap();
                let contents = archive
                    .read_member_at(index, Some(password.as_bytes()))
                    .unwrap()
                    .unwrap();
                assert_eq!(contents, expected);
            }
        }
    }

    for (extension, method) in [
        ("tar.gz", ExportCompressionMethod::Gzip),
        ("tar.xz", ExportCompressionMethod::Xz),
    ] {
        let output = directory.path().join(format!("unsupported.{extension}"));
        let error = export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                password: Some(password),
                compression_method: Some(method),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("only for ZIP, 7-Zip, and RAR"));
        assert!(!output.exists());
    }
}

#[test]
fn existing_output_is_preserved_unless_overwrite_is_enabled() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("export.zip");
    fs::write(&source, b"new archive contents").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    fs::write(&output, b"keep this file").unwrap();

    let error = export_archive_with_progress(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            compression_method: Some(ExportCompressionMethod::Deflate),
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("already exists"));
    assert_eq!(fs::read(&output).unwrap(), b"keep this file");

    export_archive_with_progress(
        archive.to_str().unwrap(),
        &output,
        ExportOptions {
            compression_method: Some(ExportCompressionMethod::Deflate),
            overwrite: true,
            ..Default::default()
        },
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    let imported = directory.path().join("overwritten.zar");
    super::super::create::create_archive(imported.to_str().unwrap(), std::slice::from_ref(&output))
        .unwrap();
    let actual = super::super::extract::extract_archive_to_memory(
        imported.to_str().unwrap(),
        None,
        None,
        None,
        0,
    )
    .unwrap();
    assert_eq!(actual.values().next().unwrap(), b"new archive contents");
}

#[test]
fn format_helpers_cover_each_suffix_and_7z_mapping() {
    for suffix in [
        "tar", "tar.gz", "tgz", "tar.bz2", "tbz2", "tar.xz", "txz", "tar.lzma", "tar.zst", "tzst",
    ] {
        assert_eq!(
            ExportFormat::from_path(Path::new(&format!("archive.{suffix}"))).unwrap(),
            ExportFormat::Tar
        );
    }
    assert_eq!(
        ExportFormat::from_path(Path::new("ARCHIVE.ZIP")).unwrap(),
        ExportFormat::Zip
    );
    assert_eq!(
        ExportFormat::from_path(Path::new("ARCHIVE.7Z")).unwrap(),
        ExportFormat::SevenZip
    );
    assert!(ExportFormat::from_path(Path::new(".")).is_err());
    assert!(ExportFormat::from_path(Path::new("archive.unknown")).is_err());

    for method in [
        ExportCompressionMethod::Lzma,
        ExportCompressionMethod::Lzma2,
        ExportCompressionMethod::Ppmd,
        ExportCompressionMethod::Bzip2,
        ExportCompressionMethod::Brotli,
        ExportCompressionMethod::Lz4,
        ExportCompressionMethod::Zstandard,
        ExportCompressionMethod::Deflate,
        ExportCompressionMethod::Copy,
    ] {
        seven_zip_compression(method, 3).unwrap();
    }
    assert!(seven_zip_compression(ExportCompressionMethod::Deflate64, 3).is_err());
    assert!(seven_zip_compression(ExportCompressionMethod::Gzip, 3).is_err());

    assert_eq!(ExportCompressionMethod::Deflate64.label(), "Deflate64");
    assert_eq!(ExportCompressionMethod::Bzip2.label(), "BZip2");
    assert_eq!(ExportCompressionMethod::Zstandard.label(), "Zstandard");
    assert_eq!(ExportCompressionMethod::Xz.label(), "XZ");
    assert_eq!(ExportCompressionMethod::Ppmd.label(), "PPMd");
    assert_eq!(ExportCompressionMethod::Lzma.label(), "LZMA");
    assert_eq!(ExportCompressionMethod::Lzma2.label(), "LZMA2");
    assert_eq!(ExportCompressionMethod::Brotli.label(), "Brotli");
    assert_eq!(ExportCompressionMethod::Lz4.label(), "LZ4");
    assert_eq!(ExportCompressionMethod::Copy.label(), "Copy");
    assert_eq!(ExportCompressionMethod::Gzip.label(), "Gzip");
}

#[test]
fn export_entry_attributes_and_embedded_payloads_are_consistent() {
    let base = |kind, is_directory, permissions| ExportEntry {
        source: PathBuf::new(),
        archive_path: "entry".to_owned(),
        kind,
        payload: None,
        is_directory,
        size: 0,
        #[cfg(unix)]
        mode: 0,
        permissions,
        modified: None,
        created: None,
        accessed: None,
    };

    let symlink = base(ExportEntryKind::Symlink("target".to_owned()), false, None);
    assert_eq!(
        ExportEntry::embedded_data(&symlink.kind).unwrap(),
        Some(b"target".to_vec())
    );
    assert_eq!(symlink.unix_mode() & 0o170000, 0o120000);
    let pipe = base(ExportEntryKind::NamedPipe, false, None);
    assert_eq!(
        ExportEntry::embedded_data(&pipe.kind).unwrap(),
        Some(Vec::new())
    );
    assert_eq!(pipe.unix_mode() & 0o170000, 0o010000);
    let socket = base(ExportEntryKind::UnixSocket, false, None);
    assert_eq!(socket.unix_mode() & 0o170000, 0o140000);
    let character = base(
        ExportEntryKind::Device {
            kind: DeviceKind::Character,
            major: 1,
            minor: 2,
        },
        false,
        None,
    );
    assert_eq!(character.unix_mode() & 0o170000, 0o020000);
    assert_eq!(
        ExportEntry::embedded_data(&character.kind).unwrap(),
        Some([1_u32.to_le_bytes(), 2_u32.to_le_bytes()].concat())
    );
    let block = base(
        ExportEntryKind::Device {
            kind: DeviceKind::Block,
            major: 3,
            minor: 4,
        },
        false,
        None,
    );
    assert_eq!(block.unix_mode() & 0o170000, 0o060000);
    let directory = base(ExportEntryKind::Directory, true, Some(0o750));
    assert_eq!(directory.unix_mode(), 0o040750);
    let reparse = base(
        ExportEntryKind::WindowsReparsePoint {
            tag: 7,
            data: vec![1, 2],
            is_directory: true,
        },
        false,
        None,
    );
    assert_eq!(reparse.windows_attributes() & 0x410, 0x410);
    assert_eq!(reparse.unix_mode() & 0o170000, 0o100000);
    assert!(ExportEntry::embedded_data(&reparse.kind).unwrap().is_some());
    assert_eq!(
        ExportCompressionMethod::Deflate.output_suffix(ExportFormat::Zip),
        ".zip"
    );
    assert_eq!(
        ExportCompressionMethod::Copy.output_suffix(ExportFormat::Tar),
        ".tar"
    );
    assert_eq!(
        ExportCompressionMethod::Lzma.output_suffix(ExportFormat::Tar),
        ".tar.lzma"
    );
    assert_eq!(
        ExportCompressionMethod::Bzip2.output_suffix(ExportFormat::Tar),
        ".tar.bz2"
    );
    assert_eq!(
        ExportCompressionMethod::Zstandard.output_suffix(ExportFormat::Tar),
        ".tar.zst"
    );
    assert!(
        !ExportCompressionMethod::Lzma
            .matches_output_path(ExportFormat::Tar, Path::new("wrong.tar.gz"))
    );
    assert!(
        ExportCompressionMethod::Gzip
            .matches_output_path(ExportFormat::Tar, Path::new("upper.TGZ"))
    );
}

#[test]
fn export_validation_rejects_unsupported_options_before_writing() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    fs::write(&source, b"contents").unwrap();
    super::super::create::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    let options = |output: &Path, options: ExportOptions<'_>| {
        export_archive_with_progress(
            archive.to_str().unwrap(),
            output,
            options,
            &PasswordSet::default(),
            None,
        )
        .unwrap_err()
        .to_string()
    };

    assert!(options(Path::new("bad.unknown"), ExportOptions::default()).contains("filename"));
    let bad_zip = directory.path().join("bad.zip");
    let wrong_zip = directory.path().join("wrong.zip");
    let wrong_tar = directory.path().join("wrong.tar.gz");
    assert!(
        options(
            &bad_zip,
            ExportOptions {
                compression_level: 10,
                ..Default::default()
            }
        )
        .contains("between 0 and 9")
    );
    assert!(
        options(
            &wrong_zip,
            ExportOptions {
                compression_method: Some(ExportCompressionMethod::Gzip),
                ..Default::default()
            }
        )
        .contains("not supported")
    );
    assert!(
        options(
            &wrong_tar,
            ExportOptions {
                compression_method: Some(ExportCompressionMethod::Xz),
                ..Default::default()
            }
        )
        .contains("suffix")
    );
    assert!(
        options(
            &wrong_zip,
            ExportOptions {
                seven_zip_filter: Some(SevenZipFilter::Delta),
                ..Default::default()
            }
        )
        .contains("only valid for 7z")
    );
    assert!(
        options(
            &wrong_zip,
            ExportOptions {
                password: Some(""),
                ..Default::default()
            }
        )
        .contains("must not be empty")
    );
    assert!(
        options(
            &wrong_zip,
            ExportOptions {
                password: Some("secret"),
                compression_method: Some(ExportCompressionMethod::Deflate64),
                ..Default::default()
            }
        )
        .contains("does not support password")
    );
    assert!(validate_export_paths(archive.to_str().unwrap(), &archive).is_err());
    assert!(validate_export_paths(archive.to_str().unwrap(), directory.path()).is_err());
    assert!(
        validate_export_paths(
            archive.to_str().unwrap(),
            &directory.path().join("absent/output.zip"),
        )
        .is_err()
    );
}

#[test]
fn entry_readers_and_7z_metadata_preserve_payload_and_attributes() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("contents");
    fs::write(&source, b"file bytes").unwrap();
    let entry = ExportEntry {
        source: source.clone(),
        archive_path: "file".to_owned(),
        kind: ExportEntryKind::File,
        payload: None,
        is_directory: false,
        size: 10,
        #[cfg(unix)]
        mode: 0o644,
        permissions: Some(0o444),
        modified: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000)),
        created: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_001)),
        accessed: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_002)),
    };
    assert!(entry.is_file());
    assert_eq!(entry.output_size(ExportFormat::Zip), 10);
    assert_eq!(entry.zip_data_with_progress(None).unwrap(), b"file bytes");
    let zip_options = entry.zip_options(6, ExportCompressionMethod::Deflate);
    let _ = zip_options;
    assert_ne!(entry.zip_external_attributes(), 0);
    assert_eq!(entry.windows_attributes() & 0x20, 0x20);
    let archive_entry = export_7z_entry(&entry);
    assert!(archive_entry.has_creation_date);
    assert!(archive_entry.has_last_modified_date);
    assert!(archive_entry.has_access_date);
    assert!(archive_entry.windows_attributes & 0x1 != 0);

    let payload = ExportEntry {
        payload: Some(b"embedded".to_vec()),
        ..entry
    };
    assert_eq!(payload.zip_data_with_progress(None).unwrap(), b"embedded");
    assert_eq!(
        ExportEntry {
            kind: ExportEntryKind::Symlink("target".to_owned()),
            payload: Some(b"embedded".to_vec()),
            source: payload.source.clone(),
            archive_path: payload.archive_path.clone(),
            is_directory: payload.is_directory,
            size: payload.size,
            #[cfg(unix)]
            mode: payload.mode,
            permissions: payload.permissions,
            modified: payload.modified,
            created: payload.created,
            accessed: payload.accessed,
        }
        .output_size(ExportFormat::SevenZip),
        8
    );
    let unix_epoch = ExportEntry {
        modified: Some(UNIX_EPOCH - std::time::Duration::from_secs(1)),
        ..payload
    };
    assert_eq!(export_mtime(&unix_epoch), 0);
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn parallel_tar_writer_preserves_file_order_and_data() {
    let directory = tempfile::tempdir().unwrap();
    let entries = ["one", "two"].map(|name| {
        let source = directory.path().join(name);
        fs::write(&source, format!("contents-{name}")).unwrap();
        ExportEntry {
            source,
            archive_path: format!("{name}.txt"),
            kind: ExportEntryKind::File,
            payload: None,
            is_directory: false,
            size: 10 + name.len() as u64,
            #[cfg(unix)]
            mode: 0o644,
            permissions: Some(0o644),
            modified: None,
            created: None,
            accessed: None,
        }
    });
    let output = tempfile::tempfile().unwrap();
    let mut builder = ::tar::Builder::new(output);
    append_tar_entries_parallel(&mut builder, &entries, None, 2).unwrap();
    let mut output = builder.into_inner().unwrap();
    output.seek(SeekFrom::Start(0)).unwrap();
    let mut archive = ::tar::Archive::new(output);
    let found = archive
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_string_lossy().into_owned();
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents).unwrap();
            while contents.last() == Some(&0) {
                contents.pop();
            }
            (path, contents)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            ("one.txt".to_owned(), b"contents-one".to_vec()),
            ("two.txt".to_owned(), b"contents-two".to_vec()),
        ]
    );
}

#[test]
fn zip_tar_and_rar_writers_honor_cancellation_and_tar_finishes_formats() {
    struct Cancelled;
    impl Progress for Cancelled {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            true
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"data").unwrap();
    let entry = ExportEntry {
        source: source.clone(),
        archive_path: "source".to_owned(),
        kind: ExportEntryKind::File,
        payload: None,
        is_directory: false,
        size: 4,
        #[cfg(unix)]
        mode: 0o644,
        permissions: Some(0o644),
        modified: None,
        created: None,
        accessed: None,
    };
    let output = directory.path().join("cancelled.zip");
    assert!(
        write_zip_sequential(
            &output,
            std::slice::from_ref(&entry),
            6,
            ExportCompressionMethod::Deflate,
            None,
            Some(&Cancelled),
        )
        .unwrap_err()
        .to_string()
        .contains("cancelled")
    );
    assert!(
        write_tar(
            &directory.path().join("cancelled.tar"),
            std::slice::from_ref(&entry),
            ExportCompressionMethod::Copy,
            3,
            Some(&Cancelled),
        )
        .is_err()
    );
    let cancelled_rar = directory.path().join("cancelled.rar");
    assert!(
        write_rar(
            &cancelled_rar,
            std::slice::from_ref(&entry),
            6,
            ExportCompressionMethod::Rar,
            None,
            Some(&Cancelled),
        )
        .unwrap_err()
        .to_string()
        .contains("cancelled")
    );
    assert!(!cancelled_rar.exists());

    for method in [
        ExportCompressionMethod::Gzip,
        ExportCompressionMethod::Bzip2,
        ExportCompressionMethod::Xz,
        ExportCompressionMethod::Zstandard,
        ExportCompressionMethod::Copy,
        ExportCompressionMethod::Lzma,
    ] {
        let output = directory.path().join(
            method
                .output_suffix(ExportFormat::Tar)
                .trim_start_matches('.'),
        );
        write_tar(&output, std::slice::from_ref(&entry), method, 1, None).unwrap();
        assert!(fs::metadata(output).unwrap().len() > 0);
    }
}

#[test]
fn tar_entry_writer_preserves_all_supported_types_and_defaults() {
    let mut builder = ::tar::Builder::new(Vec::new());
    let entry = |archive_path: &str, kind, payload| {
        let is_directory = matches!(kind, ExportEntryKind::Directory);
        ExportEntry {
            source: PathBuf::new(),
            archive_path: archive_path.to_owned(),
            kind,
            payload,
            is_directory,
            size: 0,
            #[cfg(unix)]
            mode: 0,
            permissions: None,
            modified: None,
            created: None,
            accessed: None,
        }
    };
    let entries = [
        entry("dir", ExportEntryKind::Directory, None),
        entry("link", ExportEntryKind::Symlink("target".to_owned()), None),
        entry(
            "reparse",
            ExportEntryKind::WindowsReparsePoint {
                tag: 1,
                data: vec![0xab],
                is_directory: false,
            },
            None,
        ),
        entry("pipe", ExportEntryKind::NamedPipe, None),
        entry("socket", ExportEntryKind::UnixSocket, None),
        entry(
            "device",
            ExportEntryKind::Device {
                kind: DeviceKind::Character,
                major: 1,
                minor: 2,
            },
            None,
        ),
    ];
    for item in &entries {
        append_tar_entry(&mut builder, item, io::empty()).unwrap();
    }
    let mut archive = ::tar::Archive::new(Cursor::new(builder.into_inner().unwrap()));
    let entries = archive
        .entries()
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let kind = entry.header().entry_type();
            (name, kind)
        })
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 6);
    assert!(
        entries
            .iter()
            .any(|(name, kind)| name == "dir" && kind.is_dir())
    );
    assert!(
        entries
            .iter()
            .any(|(name, kind)| name == "link" && kind.is_symlink())
    );
    assert!(
        entries
            .iter()
            .any(|(name, kind)| name == "pipe" && kind.is_fifo())
    );
    assert!(
        entries
            .iter()
            .any(|(name, kind)| name == "device" && kind.is_character_special())
    );
    assert_eq!(
        export_mode(&entry("default", ExportEntryKind::File, None)),
        0o644
    );
    assert_eq!(
        export_mode(&entry("default-dir", ExportEntryKind::Directory, None)),
        0o755
    );
    assert_eq!(
        export_mtime(&entry("no-time", ExportEntryKind::File, None)),
        0
    );
    assert!(
        entry("file", ExportEntryKind::File, None)
            .zip_data_with_progress(None)
            .is_err()
    );
}

#[test]
fn progress_wrappers_forward_io_and_stop_when_cancelled() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    struct Callback {
        cancelled: AtomicBool,
        advanced: AtomicU64,
    }
    impl Progress for Callback {
        fn message(&self, _: &str) {}
        fn advance(&self, amount: u64) {
            self.advanced.fetch_add(amount, Ordering::Relaxed);
        }
        fn is_cancelled(&self) -> bool {
            self.cancelled.load(Ordering::Relaxed)
        }
    }

    let callback = Callback {
        cancelled: AtomicBool::new(false),
        advanced: AtomicU64::new(0),
    };
    let mut inner = Cursor::new(Vec::new());
    {
        let mut writer = ProgressWriter {
            inner: &mut inner,
            progress: Some(&callback),
        };
        writer.write_all(b"bytes").unwrap();
        writer.flush().unwrap();
        writer.seek(SeekFrom::Start(0)).unwrap();
    }
    assert_eq!(inner.into_inner(), b"bytes");
    assert_eq!(callback.advanced.load(Ordering::Relaxed), 5);

    callback.cancelled.store(true, Ordering::Relaxed);
    let mut writer = ProgressWriter {
        inner: Vec::new(),
        progress: Some(&callback),
    };
    assert_eq!(
        writer.write(b"nope").unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert!(writer.flush().is_ok());

    callback.cancelled.store(false, Ordering::Relaxed);
    let mut source = Cursor::new(b"read bytes".to_vec());
    let mut reader = ProgressReader::new(&mut source, Some(&callback));
    let mut bytes = [0; 4];
    assert_eq!(reader.read(&mut bytes).unwrap(), 4);
    assert_eq!(&bytes, b"read");
    assert_eq!(reader.seek(SeekFrom::Start(5)).unwrap(), 5);
    assert_eq!(callback.advanced.load(Ordering::Relaxed), 9);
}

#[test]
fn parallel_zip_writer_handles_directories_payloads_and_missing_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let file_path = directory.path().join("file");
    fs::write(&file_path, b"file data").unwrap();
    let entries = [
        ExportEntry {
            source: file_path.clone(),
            archive_path: "dir".to_owned(),
            kind: ExportEntryKind::Directory,
            payload: None,
            is_directory: true,
            size: 0,
            #[cfg(unix)]
            mode: 0o755,
            permissions: Some(0o755),
            modified: None,
            created: None,
            accessed: None,
        },
        ExportEntry {
            source: file_path,
            archive_path: "file".to_owned(),
            kind: ExportEntryKind::File,
            payload: Some(b"inline".to_vec()),
            is_directory: false,
            size: 6,
            #[cfg(unix)]
            mode: 0o644,
            permissions: Some(0o644),
            modified: None,
            created: None,
            accessed: None,
        },
    ];
    let output = directory.path().join("parallel.zip");
    write_zip_parallel(
        &output,
        &entries,
        6,
        ExportCompressionMethod::Deflate,
        None,
        None,
        2,
    )
    .unwrap();
    let archive = ::zip::ZipArchive::new(File::open(output).unwrap()).unwrap();
    assert_eq!(archive.file_names().count(), 2);

    let missing = ExportEntry {
        source: directory.path().join("missing"),
        archive_path: "missing".to_owned(),
        kind: ExportEntryKind::File,
        payload: None,
        is_directory: false,
        size: 1,
        #[cfg(unix)]
        mode: 0o644,
        permissions: None,
        modified: None,
        created: None,
        accessed: None,
    };
    assert!(
        write_zip_entry_spool(
            &directory.path().join("missing-spool"),
            &missing,
            zip_file_options(6, ExportCompressionMethod::Deflate),
            ExportCompressionMethod::Deflate,
            None,
            None,
        )
        .is_err()
    );
}
