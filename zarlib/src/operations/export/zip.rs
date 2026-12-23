//! ZIP archive writer implementations.

use crate::operations::common::{Progress, ProgressReader};
#[cfg(not(target_os = "wasi"))]
use crate::operations::worker_priority::{worker_pool, worker_priority};
use omnizip_codecs::Codec;
#[cfg(not(target_os = "wasi"))]
use rayon::prelude::*;
#[cfg(not(target_os = "wasi"))]
use std::fs;
use std::fs::File;
#[cfg(not(target_os = "wasi"))]
use std::io::Read;
use std::io::{self, Cursor, Seek, Write};
use std::path::Path;

use super::common::{ExportCompressionMethod, ExportEntry, ExportEntryKind};
#[cfg(not(target_os = "wasi"))]
use super::common::{ExportReaderPool, export_worker_count, with_export_reader_pool};

#[cfg(feature = "foreign-archives")]
pub(super) const MAX_DEFLATE64_ENTRY_SIZE: u64 = 64 * 1024 * 1024;
#[cfg(not(target_os = "wasi"))]
const ZIP_TREE_SEQUENTIAL_MIN_FILES: usize = 1024;
#[cfg(not(target_os = "wasi"))]
const ZIP_TREE_SEQUENTIAL_MAX_AVERAGE_BYTES: u128 = 1024 * 1024;

#[cfg(not(target_os = "wasi"))]
pub(super) fn prefer_sequential_zip_tree(file_count: usize, total_size: u128) -> bool {
    file_count >= ZIP_TREE_SEQUENTIAL_MIN_FILES
        && total_size <= (file_count as u128) * ZIP_TREE_SEQUENTIAL_MAX_AVERAGE_BYTES
}

fn zip_options_with_password<'k, 'n>(
    options: ::zip::write::FileOptions<'k, 'n, ()>,
    password: Option<&'k str>,
) -> io::Result<::zip::write::FileOptions<'k, 'n, ()>> {
    #[cfg(feature = "encryption")]
    {
        Ok(password.map_or(options, |password| {
            options.with_aes_encryption(::zip::AesMode::Aes256, password)
        }))
    }
    #[cfg(not(feature = "encryption"))]
    {
        if password.is_some() {
            Err(io::Error::other(
                "encryption support is disabled for ZIP export",
            ))
        } else {
            Ok(options)
        }
    }
}

pub(super) fn write_zip(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    if method == ExportCompressionMethod::Deflate64 {
        if password.is_some() {
            return Err("Deflate64 ZIP export does not support encryption".into());
        }
        return write_zip_deflate64(output, entries, compression_level, progress);
    }
    #[cfg(not(target_os = "wasi"))]
    {
        let workers = export_worker_count(entries);
        let file_count = entries.iter().filter(|entry| entry.is_file()).count();
        if password.is_none()
            && method == ExportCompressionMethod::Deflate
            && workers > 1
            && file_count > 1
            && entries.iter().all(|entry| {
                entry.payload.is_none()
                    && matches!(
                        entry.kind,
                        ExportEntryKind::File | ExportEntryKind::Directory
                    )
            })
        {
            return write_zip_parallel(
                output,
                entries,
                compression_level,
                method,
                password,
                progress,
                workers,
            );
        }
    }
    write_zip_sequential(
        output,
        entries,
        compression_level,
        method,
        password,
        progress,
    )
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_zip_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let workers = export_worker_count(entries);
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    if workers <= 1 || file_count <= 1 {
        return write_zip(
            output,
            entries,
            compression_level,
            method,
            password,
            progress,
        );
    }
    if method == ExportCompressionMethod::Deflate64 {
        return write_zip_deflate64_tree(output, entries, compression_level, progress, workers);
    }
    if password.is_none()
        && method == ExportCompressionMethod::Deflate
        && entries.iter().all(|entry| {
            entry.payload.is_none()
                && matches!(
                    entry.kind,
                    ExportEntryKind::File | ExportEntryKind::Directory
                )
        })
    {
        if cfg!(windows)
            && prefer_sequential_zip_tree(
                file_count,
                entries
                    .iter()
                    .filter(|entry| entry.is_file())
                    .map(|entry| u128::from(entry.size))
                    .sum(),
            )
        {
            return write_zip_sequential(
                output,
                entries,
                compression_level,
                method,
                password,
                progress,
            );
        }
        return write_zip_parallel_tree(
            output,
            entries,
            compression_level,
            method,
            password,
            progress,
            workers,
        );
    }
    with_export_reader_pool(workers, progress, |readers| {
        write_zip_sequential_tree(
            output,
            entries,
            compression_level,
            method,
            password,
            progress,
            readers,
        )
    })
}

#[cfg(target_os = "wasi")]
pub(super) fn write_zip_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_zip(
        output,
        entries,
        compression_level,
        method,
        password,
        progress,
    )
}

pub(super) fn zip_file_options(
    compression_level: u8,
    method: ExportCompressionMethod,
) -> ::zip::write::SimpleFileOptions {
    let method = match method {
        ExportCompressionMethod::Deflate if compression_level == 0 => {
            ::zip::CompressionMethod::Stored
        }
        ExportCompressionMethod::Deflate => ::zip::CompressionMethod::Deflated,
        ExportCompressionMethod::Deflate64 => ::zip::CompressionMethod::Deflate64,
        ExportCompressionMethod::Bzip2 => ::zip::CompressionMethod::Bzip2,
        ExportCompressionMethod::Zstandard => ::zip::CompressionMethod::Zstd,
        ExportCompressionMethod::Xz => ::zip::CompressionMethod::Xz,
        ExportCompressionMethod::Ppmd => ::zip::CompressionMethod::Ppmd,
        _ => ::zip::CompressionMethod::Stored,
    };
    let level = if matches!(
        method,
        ::zip::CompressionMethod::Bzip2 | ::zip::CompressionMethod::Ppmd
    ) {
        compression_level.max(1)
    } else {
        compression_level
    };
    ::zip::write::SimpleFileOptions::default()
        .compression_method(method)
        .compression_level(
            (level > 0 && method != ::zip::CompressionMethod::Stored).then_some(i64::from(level)),
        )
}

pub(super) fn write_zip_deflate64(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_zip_deflate64_with_reader(output, entries, compression_level, progress, |entry| {
        entry.zip_data_with_progress(progress)
    })
}

pub(super) fn write_zip_deflate64_with_reader(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
    read_entry: impl Fn(&ExportEntry) -> io::Result<Vec<u8>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = File::create(output)?;
    let mut central_directory = Vec::new();
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if matches!(entry.kind, ExportEntryKind::Directory) {
            let directory_name = format!("{}/", entry.archive_path.trim_end_matches('/'));
            let name = directory_name.as_bytes();
            let method = 0_u16;
            let offset = writer.stream_position()?;
            let local = local_file_header(name, method, 0, 0, 0)?;
            writer.write_all(&local)?;
            let central = central_file_header(
                name,
                method,
                0,
                0,
                0,
                offset,
                entry.zip_external_attributes(),
            )?;
            central_directory.extend_from_slice(&central);
            continue;
        }
        if entry.is_file() && entry.size > MAX_DEFLATE64_ENTRY_SIZE {
            return Err(format!(
                "Deflate64 export currently limits each file to {} MiB",
                MAX_DEFLATE64_ENTRY_SIZE / (1024 * 1024)
            )
            .into());
        }
        let input = read_entry(entry)?;
        let compressed = omnizip_deflate64::Deflate64Codec
            .compress(
                &input,
                omnizip_codecs::CompressionLevel::new(compression_level),
            )
            .map_err(io::Error::other)?;
        let name = entry.archive_path.as_bytes();
        let offset = writer.stream_position()?;
        let method = 9_u16;
        let crc = crc32fast::hash(&input);
        let compressed_len = u32::try_from(compressed.len())
            .map_err(|_| io::Error::other("Deflate64 ZIP entry is too large"))?;
        let input_len = u32::try_from(input.len())
            .map_err(|_| io::Error::other("Deflate64 ZIP entry is too large"))?;
        let local = local_file_header(name, method, crc, compressed_len, input_len)?;
        writer.write_all(&local)?;
        writer.write_all(&compressed)?;
        let central = central_file_header(
            name,
            method,
            crc,
            compressed_len,
            input_len,
            offset,
            entry.zip_external_attributes(),
        )?;
        central_directory.extend_from_slice(&central);
    }
    let central_offset = u32::try_from(writer.stream_position()?)
        .map_err(|_| io::Error::other("Deflate64 ZIP archive exceeds 4 GiB"))?;
    let central_size = u32::try_from(central_directory.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP archive exceeds 4 GiB"))?;
    writer.write_all(&central_directory)?;
    let entries_count = u16::try_from(entries.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP archive has too many entries"))?;
    writer.write_all(&0x06054b50_u32.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&entries_count.to_le_bytes())?;
    writer.write_all(&entries_count.to_le_bytes())?;
    writer.write_all(&central_size.to_le_bytes())?;
    writer.write_all(&central_offset.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.sync_all()?;
    Ok(())
}

pub(super) fn local_file_header(
    name: &[u8],
    method: u16,
    crc: u32,
    compressed_size: u32,
    uncompressed_size: u32,
) -> io::Result<Vec<u8>> {
    let name_len = u16::try_from(name.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP filename is too long"))?;
    let mut bytes = Vec::with_capacity(30 + name.len());
    bytes.extend_from_slice(&0x04034b50_u32.to_le_bytes());
    bytes.extend_from_slice(
        &(if method == 9 {
            21_u16
        } else if method == 14 {
            63_u16
        } else {
            20_u16
        })
        .to_le_bytes(),
    );
    bytes.extend_from_slice(&0x0800_u16.to_le_bytes());
    bytes.extend_from_slice(&method.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&crc.to_le_bytes());
    bytes.extend_from_slice(&compressed_size.to_le_bytes());
    bytes.extend_from_slice(&uncompressed_size.to_le_bytes());
    bytes.extend_from_slice(&name_len.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(name);
    Ok(bytes)
}

pub(super) fn central_file_header(
    name: &[u8],
    method: u16,
    crc: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    local_offset: u64,
    external_attributes: u32,
) -> io::Result<Vec<u8>> {
    let name_len = u16::try_from(name.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP filename is too long"))?;
    let local_offset = u32::try_from(local_offset)
        .map_err(|_| io::Error::other("Deflate64 ZIP archive exceeds 4 GiB"))?;
    let mut bytes = Vec::with_capacity(46 + name.len());
    bytes.extend_from_slice(&0x02014b50_u32.to_le_bytes());
    bytes.extend_from_slice(&0x031e_u16.to_le_bytes());
    bytes.extend_from_slice(
        &(if method == 9 {
            21_u16
        } else if method == 14 {
            63_u16
        } else {
            20_u16
        })
        .to_le_bytes(),
    );
    bytes.extend_from_slice(&0x0800_u16.to_le_bytes());
    bytes.extend_from_slice(&method.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&crc.to_le_bytes());
    bytes.extend_from_slice(&compressed_size.to_le_bytes());
    bytes.extend_from_slice(&uncompressed_size.to_le_bytes());
    bytes.extend_from_slice(&name_len.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&external_attributes.to_le_bytes());
    bytes.extend_from_slice(&local_offset.to_le_bytes());
    bytes.extend_from_slice(name);
    Ok(bytes)
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_zip_deflate64_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    with_export_reader_pool(workers, progress, |readers| {
        write_zip_deflate64_with_reader(output, entries, compression_level, progress, |entry| {
            if entry.is_file() && entry.payload.is_none() {
                let mut reader = readers.reader(&entry.source, entry.size)?;
                entry.zip_data_from_reader(&mut reader)
            } else {
                entry.zip_data_with_progress(progress)
            }
        })
    })
}

pub(super) fn write_zip_sequential(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = ::zip::ZipWriter::new(File::create(output)?);
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        let options = entry.zip_options(compression_level, method);
        if matches!(entry.kind, ExportEntryKind::Directory) {
            writer.add_directory(&entry.archive_path, options)?;
        } else {
            let file_options = zip_options_with_password(options, password)?;
            writer.start_file(&entry.archive_path, file_options)?;
            if let ExportEntryKind::Symlink(target) = &entry.kind {
                let mut cursor = Cursor::new(target.as_bytes());
                let mut reader = ProgressReader::new(&mut cursor, progress);
                io::copy(&mut reader, &mut writer)?;
            } else if let Some(payload) = &entry.payload {
                let mut cursor = Cursor::new(payload);
                let mut reader = ProgressReader::new(&mut cursor, progress);
                io::copy(&mut reader, &mut writer)?;
            } else {
                let mut source = File::open(&entry.source)?;
                let mut reader = ProgressReader::new(&mut source, progress);
                io::copy(&mut reader, &mut writer)?;
            }
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_zip_sequential_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
    readers: &ExportReaderPool<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = ::zip::ZipWriter::new(File::create(output)?);
    for batch in entries.chunks(readers.workers) {
        let mut pending = Vec::with_capacity(batch.len());
        for entry in batch {
            if progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let reader = if entry.is_file() && entry.payload.is_none() {
                Some(readers.reader(&entry.source, entry.size)?)
            } else {
                None
            };
            pending.push(reader);
        }
        for (entry, pooled) in batch.iter().zip(pending) {
            if progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let options = entry.zip_options(compression_level, method);
            if matches!(entry.kind, ExportEntryKind::Directory) {
                writer.add_directory(&entry.archive_path, options)?;
            } else {
                let file_options = zip_options_with_password(options, password)?;
                writer.start_file(&entry.archive_path, file_options)?;
                if let ExportEntryKind::Symlink(target) = &entry.kind {
                    let mut cursor = Cursor::new(target.as_bytes());
                    let mut reader = ProgressReader::new(&mut cursor, progress);
                    io::copy(&mut reader, &mut writer)?;
                } else if let Some(payload) = &entry.payload {
                    let mut cursor = Cursor::new(payload);
                    let mut reader = ProgressReader::new(&mut cursor, progress);
                    io::copy(&mut reader, &mut writer)?;
                } else if let Some(mut reader) = pooled {
                    io::copy(&mut reader, &mut writer)?;
                } else {
                    let mut source = File::open(&entry.source)?;
                    let mut reader = ProgressReader::new(&mut source, progress);
                    io::copy(&mut reader, &mut writer)?;
                }
            }
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_zip_parallel(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let pool = worker_pool(workers, "zarlib-export-zip", worker_priority())?;
    let spool_directory = tempfile::Builder::new()
        .prefix("zar-export-zip-entries-")
        .tempdir()?;
    let options = zip_file_options(compression_level, method);
    let mut writer = ::zip::ZipWriter::new(File::create(output)?);
    for (batch_index, batch) in entries.chunks(workers).enumerate() {
        let first_entry = batch_index * workers;
        let spools = pool.install(|| {
            batch
                .par_iter()
                .enumerate()
                .map(|(index, entry)| {
                    if !entry.is_file() {
                        return Ok(None);
                    }
                    if progress.is_some_and(Progress::is_cancelled) {
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "operation cancelled",
                        ));
                    }
                    let spool = spool_directory
                        .path()
                        .join(format!("{}.zip", first_entry + index));
                    write_zip_entry_spool(&spool, entry, options, method, password, progress)?;
                    Ok(Some(spool))
                })
                .collect::<Result<Vec<_>, io::Error>>()
        })?;
        for (entry, spool) in batch.iter().zip(spools) {
            if progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let options = entry.zip_options(compression_level, method);
            if matches!(entry.kind, ExportEntryKind::Directory) {
                writer.add_directory(&entry.archive_path, options)?;
            } else {
                let spool = spool.ok_or_else(|| io::Error::other("missing ZIP entry spool"))?;
                let mut source = ::zip::ZipArchive::new(File::open(&spool)?)?;
                let file = source.by_index(0)?;
                writer.raw_copy_file_rename(file, &entry.archive_path)?;
                drop(source);
                fs::remove_file(spool)?;
            }
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_zip_parallel_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    with_export_reader_pool(workers, progress, |readers| {
        let pool = worker_pool(workers, "zarlib-export-zip", worker_priority())?;
        let spool_directory = tempfile::Builder::new()
            .prefix("zar-export-zip-entries-")
            .tempdir()?;
        let options = zip_file_options(compression_level, method);
        let mut writer = ::zip::ZipWriter::new(File::create(output)?);
        for (batch_index, batch) in entries.chunks(workers).enumerate() {
            let first_entry = batch_index * workers;
            let spools = pool.install(|| {
                batch
                    .par_iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        if !entry.is_file() {
                            return Ok(None);
                        }
                        if progress.is_some_and(Progress::is_cancelled) {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "operation cancelled",
                            ));
                        }
                        let spool = spool_directory
                            .path()
                            .join(format!("{}.zip", first_entry + index));
                        let reader = readers.reader(&entry.source, entry.size)?;
                        write_zip_entry_spool_channel(
                            &spool, entry, options, method, password, reader,
                        )?;
                        Ok(Some(spool))
                    })
                    .collect::<Result<Vec<_>, io::Error>>()
            })?;
            for (entry, spool) in batch.iter().zip(spools) {
                if progress.is_some_and(Progress::is_cancelled) {
                    return Err(
                        io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                    );
                }
                let options = entry.zip_options(compression_level, method);
                if matches!(entry.kind, ExportEntryKind::Directory) {
                    writer.add_directory(&entry.archive_path, options)?;
                } else {
                    let spool = spool.ok_or_else(|| io::Error::other("missing ZIP entry spool"))?;
                    let mut source = ::zip::ZipArchive::new(File::open(&spool)?)?;
                    let file = source.by_index(0)?;
                    writer.raw_copy_file_rename(file, &entry.archive_path)?;
                    drop(source);
                    fs::remove_file(spool)?;
                }
            }
        }
        writer.finish()?;
        Ok(())
    })
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_zip_entry_spool(
    output: &Path,
    entry: &ExportEntry,
    options: ::zip::write::SimpleFileOptions,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> io::Result<()> {
    let mut writer = ::zip::ZipWriter::new(File::create(output)?);
    let options = entry.zip_options(options.get_compression_level().unwrap_or(0) as u8, method);
    let options = zip_options_with_password(options, password)?;
    writer
        .start_file(&entry.archive_path, options)
        .map_err(io::Error::other)?;
    if let Some(payload) = &entry.payload {
        let mut cursor = Cursor::new(payload);
        let mut reader = ProgressReader::new(&mut cursor, progress);
        io::copy(&mut reader, &mut writer)?;
    } else {
        let mut source = File::open(&entry.source)?;
        let mut reader = ProgressReader::new(&mut source, progress);
        io::copy(&mut reader, &mut writer)?;
    }
    writer.finish().map_err(io::Error::other)?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_zip_entry_spool_channel<R: Read>(
    output: &Path,
    entry: &ExportEntry,
    options: ::zip::write::SimpleFileOptions,
    method: ExportCompressionMethod,
    password: Option<&str>,
    mut reader: R,
) -> io::Result<()> {
    let mut writer = ::zip::ZipWriter::new(File::create(output)?);
    let options = entry.zip_options(options.get_compression_level().unwrap_or(0) as u8, method);
    let options = zip_options_with_password(options, password)?;
    writer
        .start_file(&entry.archive_path, options)
        .map_err(io::Error::other)?;
    io::copy(&mut reader, &mut writer)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(())
}
