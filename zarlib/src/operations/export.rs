//! Export the current ZAR archive state to common archive formats.

#[cfg(not(target_os = "wasi"))]
use super::common::{CREATE_BLOCK_SIZE, compression_worker_count};
use super::common::{PasswordSet, Progress, ProgressReader};
use super::extract::{CollisionPolicy, ExistingPolicy, ExtractionOptions, PreparedExtraction};
use super::filters::FilterSet;
#[cfg(not(target_os = "wasi"))]
use super::worker_priority::{worker_pool, worker_priority};
use crate::TocEntry;
#[cfg(not(target_os = "wasi"))]
use rayon::prelude::*;
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "wasi"))]
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(not(target_os = "wasi"))]
/// Bounds each active TAR file reader to one queued and one in-flight chunk.
const EXPORT_READ_CHUNK_SIZE: usize = 256 * 1024;

/// Supported external archive formats, selected from the output filename.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExportFormat {
    /// ZIP archive (`.zip`).
    #[default]
    Zip,
    /// 7-Zip archive (`.7z`).
    SevenZip,
    /// Gzip-compressed TAR archive (`.tar.gz`).
    TarGzip,
    /// XZ-compressed TAR archive (`.tar.xz`).
    TarXz,
}

impl ExportFormat {
    pub const ALL: [Self; 4] = [Self::Zip, Self::SevenZip, Self::TarGzip, Self::TarXz];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZip => "7-Zip",
            Self::TarGzip => "TAR.GZ",
            Self::TarXz => "TAR.XZ",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZip => "7z",
            Self::TarGzip => "tar.gz",
            Self::TarXz => "tar.xz",
        }
    }

    pub const fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip)
    }

    /// Resolves an export format from a supported filename suffix.
    pub fn from_path(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let filename = path
            .file_name()
            .and_then(|filename| filename.to_str())
            .ok_or("export path must have a valid filename")?;
        let filename = filename.to_ascii_lowercase();
        if filename.ends_with(".tar.gz") {
            Ok(Self::TarGzip)
        } else if filename.ends_with(".tar.xz") {
            Ok(Self::TarXz)
        } else if filename.ends_with(".zip") {
            Ok(Self::Zip)
        } else if filename.ends_with(".7z") {
            Ok(Self::SevenZip)
        } else {
            Err("export filename must end in .zip, .7z, .tar.gz, or .tar.xz".into())
        }
    }
}

/// Options that control the archive state and destination behavior during export.
#[derive(Clone, Copy, Debug)]
pub struct ExportOptions<'a> {
    /// Export the archive state through this commit, or the latest state when absent.
    pub to: Option<&'a str>,
    /// Compression level from 0 (fastest) to 9 (best compression).
    pub compression_level: u8,
    /// Optional destination password; supported by ZIP and 7-Zip only.
    pub password: Option<&'a str>,
    /// Replace an existing destination file.
    pub overwrite: bool,
}

impl Default for ExportOptions<'_> {
    fn default() -> Self {
        Self {
            to: None,
            compression_level: 6,
            password: None,
            overwrite: false,
        }
    }
}

struct ExportEntry {
    source: PathBuf,
    archive_path: String,
    is_directory: bool,
    size: u64,
    #[cfg(unix)]
    mode: u32,
    read_only: bool,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    accessed: Option<SystemTime>,
}

/// Exports regular files and directories from a validated ZAR state.
///
/// Output format is inferred from `output` and may be ZIP, 7z, TAR.GZ, or TAR.XZ.
/// Compression levels range from 0 (fastest) to 9 (best compression). Password
/// encryption is available only for ZIP and 7z.
/// Symbolic links and special filesystem entries are skipped with a progress warning.
/// The destination is only installed after the complete external archive is written.
pub fn export_archive_with_progress(
    archive: &str,
    output: &Path,
    options: ExportOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let format = ExportFormat::from_path(output)?;
    if options.compression_level > 9 {
        return Err("export compression level must be between 0 and 9".into());
    }
    if options.password.is_some_and(str::is_empty) {
        return Err("export password must not be empty".into());
    }
    if options.password.is_some() && !format.supports_password() {
        return Err("password encryption is supported only for ZIP and 7-Zip exports".into());
    }
    validate_export_paths(archive, output, options.overwrite)?;
    let progress = super::common::ProgressReporter::new(progress);
    progress.check_cancelled()?;

    progress.set_message("Validating archive contents");
    let prepared =
        PreparedExtraction::new_complete_with_progress(archive, options.to, passwords, progress.0)?;
    let skipped = prepared
        .toc()
        .iter()
        .filter(|(_, entry)| !matches!(entry, TocEntry::File(_) | TocEntry::Directory))
        .count();
    if skipped > 0
        && let Some(callback) = progress.0
    {
        callback.warning(&format!(
            "Skipped {skipped} symbolic-link or special entries that cannot be exported as regular files."
        ));
    }

    let extraction_directory = tempfile::Builder::new()
        .prefix("zar-export-contents-")
        .tempdir()?;
    progress.set_message("Preparing archive contents");
    prepared.extract(
        extraction_directory.path(),
        ExtractionOptions {
            dry_run: false,
            to: options.to,
            collision_policy: CollisionPolicy::Error,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: true,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        },
        progress.0,
        &FilterSet::default(),
    )?;
    progress.check_cancelled()?;

    let entries = collect_export_entries(extraction_directory.path())?;
    let output_size = entries.iter().try_fold(0_u64, |total, entry| {
        if entry.is_directory {
            Ok(total)
        } else {
            total
                .checked_add(entry.size)
                .ok_or_else(|| io::Error::other("export size exceeds supported range"))
        }
    })?;
    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary_output = tempfile::Builder::new()
        .prefix(".zar-export-")
        .tempfile_in(output_parent)?
        .into_temp_path();

    progress.start_phase(
        match format {
            ExportFormat::Zip => "Writing ZIP archive",
            ExportFormat::SevenZip => "Writing 7-Zip archive",
            ExportFormat::TarGzip => "Writing TAR.GZ archive",
            ExportFormat::TarXz => "Writing TAR.XZ archive",
        },
        if format == ExportFormat::SevenZip {
            0
        } else {
            output_size
        },
    );
    match format {
        ExportFormat::Zip => write_zip(
            &temporary_output,
            &entries,
            options.compression_level,
            options.password,
            progress.0,
        )?,
        ExportFormat::SevenZip => write_7z(
            &temporary_output,
            &entries,
            options.compression_level,
            options.password,
            progress.0,
        )?,
        ExportFormat::TarGzip => write_tar_gzip(
            &temporary_output,
            &entries,
            options.compression_level,
            progress.0,
        )?,
        ExportFormat::TarXz => write_tar_xz(
            &temporary_output,
            &entries,
            options.compression_level,
            progress.0,
        )?,
    }
    progress.check_cancelled()?;
    if options.overwrite {
        temporary_output.persist(output)?;
    } else {
        temporary_output.persist_noclobber(output)?;
    }
    Ok(())
}

fn validate_export_paths(
    archive: &str,
    output: &Path,
    overwrite: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let archive = fs::canonicalize(archive)?;
    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let output_name = output.file_name().ok_or("export path must name a file")?;
    let output_parent = fs::canonicalize(output_parent)?;
    let destination = output_parent.join(output_name);
    let existing_destination = if destination.exists() {
        fs::canonicalize(&destination)?
    } else {
        destination
    };
    if paths_equal(&archive, &existing_destination) {
        return Err("export destination must differ from the source archive".into());
    }
    if output.is_dir() {
        return Err("export destination is a directory".into());
    }
    if !overwrite && output.exists() {
        return Err(format!("export destination already exists: {}", output.display()).into());
    }
    Ok(())
}

#[cfg(windows)]
fn paths_equal(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

#[cfg(not(windows))]
fn paths_equal(left: &Path, right: &Path) -> bool {
    left == right
}

#[cfg(not(target_os = "wasi"))]
fn collect_export_entries(root: &Path) -> Result<Vec<ExportEntry>, Box<dyn std::error::Error>> {
    #[cfg(unix)]
    let root_metadata = fs::metadata(root)?;
    #[cfg(windows)]
    let root_identity =
        jwalk_meta::DirEntry::<((), ())>::from_path(0, root, true, true, false, None)
            .ok()
            .and_then(|entry| entry.metadata_ext);
    let results = scandir::Scandir::new(root, None)?
        .sorted(true)
        .return_type(scandir::ReturnType::Ext)
        .collect()?;
    let mut entries = Vec::new();
    for result in &results.results {
        let Some(metadata) = result.ext() else {
            continue;
        };
        #[cfg(unix)]
        if is_scanned_export_root(metadata, &root_metadata) {
            continue;
        }
        #[cfg(windows)]
        if is_scanned_export_root(metadata, root_identity.as_ref()) {
            continue;
        }
        if metadata.is_symlink {
            continue;
        }
        let relative_components = metadata
            .path
            .components()
            .filter_map(|component| match component {
                std::path::Component::Normal(name) => {
                    Some(name.to_str().ok_or("file name is not valid UTF-8"))
                }
                std::path::Component::CurDir => None,
                _ => Some(Err("scanned path escaped export root")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let relative = relative_components.join("/");
        if relative.is_empty() {
            continue;
        }
        if !metadata.is_dir && !metadata.is_file {
            continue;
        }
        #[cfg(unix)]
        let read_only = metadata.st_mode & 0o222 == 0;
        #[cfg(not(unix))]
        let read_only = metadata.st_mode & 1 != 0;
        #[cfg(windows)]
        let created = metadata.st_ctime.or(metadata.st_btime);
        #[cfg(not(windows))]
        let created = metadata.st_btime;
        entries.push(ExportEntry {
            source: root.join(&relative),
            archive_path: relative,
            is_directory: metadata.is_dir,
            size: metadata.st_size,
            #[cfg(unix)]
            mode: metadata.st_mode,
            read_only,
            modified: metadata.st_mtime,
            created,
            accessed: metadata.st_atime,
        });
    }
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    Ok(entries)
}

#[cfg(unix)]
fn is_scanned_export_root(entry: &scandir::DirEntryExt, root: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    entry.is_dir && entry.st_dev == root.dev() && entry.st_ino == root.ino()
}

#[cfg(windows)]
fn is_scanned_export_root(
    entry: &scandir::DirEntryExt,
    root: Option<&jwalk_meta::MetaDataExt>,
) -> bool {
    entry.is_dir
        && root.is_some_and(|identity| {
            identity
                .volume_serial_number
                .is_some_and(|device| entry.st_dev == u64::from(device))
                && identity
                    .file_index
                    .is_some_and(|inode| entry.st_ino == inode)
        })
}

#[cfg(target_os = "wasi")]
fn collect_export_entries(root: &Path) -> Result<Vec<ExportEntry>, Box<dyn std::error::Error>> {
    let mut entries = Vec::new();
    collect_export_entries_wasi(root, root, &mut entries)?;
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    Ok(entries)
}

#[cfg(target_os = "wasi")]
fn collect_export_entries_wasi(
    root: &Path,
    directory: &Path,
    entries: &mut Vec<ExportEntry>,
) -> io::Result<()> {
    let mut children = fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    children.sort_by_key(std::fs::DirEntry::file_name);
    for child in children {
        let source = child.path();
        let metadata = fs::symlink_metadata(&source)?;
        let is_directory = metadata.is_dir();
        if !is_directory && !metadata.is_file() {
            continue;
        }
        let relative = source
            .strip_prefix(root)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let archive_path = relative
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid export path"))?
            .replace('\\', "/");
        entries.push(ExportEntry {
            source: source.clone(),
            archive_path,
            is_directory,
            size: metadata.len(),
            #[cfg(unix)]
            mode: u32::from(metadata.permissions().readonly()),
            read_only: metadata.permissions().readonly(),
            modified: metadata.modified().ok(),
            created: metadata.created().ok(),
            accessed: metadata.accessed().ok(),
        });
        if is_directory {
            collect_export_entries_wasi(root, &source, entries)?;
        }
    }
    Ok(())
}

fn write_zip(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "wasi"))]
    {
        let workers = export_worker_count(entries);
        let file_count = entries.iter().filter(|entry| !entry.is_directory).count();
        if password.is_none() && workers > 1 && file_count > 1 {
            return write_zip_parallel(
                output,
                entries,
                compression_level,
                password,
                progress,
                workers,
            );
        }
    }
    write_zip_sequential(output, entries, compression_level, password, progress)
}

fn zip_file_options(compression_level: u8) -> zip::write::SimpleFileOptions {
    let method = if compression_level == 0 {
        zip::CompressionMethod::Stored
    } else {
        zip::CompressionMethod::Deflated
    };
    zip::write::SimpleFileOptions::default()
        .compression_method(method)
        .compression_level((compression_level > 0).then_some(i64::from(compression_level)))
}

fn write_zip_sequential(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    let options = zip_file_options(compression_level);
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if entry.is_directory {
            writer.add_directory(&entry.archive_path, options)?;
        } else {
            let file_options = password.map_or(options, |password| {
                options.with_aes_encryption(zip::AesMode::Aes256, password)
            });
            writer.start_file(&entry.archive_path, file_options)?;
            let mut source = File::open(&entry.source)?;
            let mut reader = ProgressReader::new(&mut source, progress);
            io::copy(&mut reader, &mut writer)?;
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn export_worker_count(entries: &[ExportEntry]) -> usize {
    let file_count = entries.iter().filter(|entry| !entry.is_directory).count();
    compression_worker_count(CREATE_BLOCK_SIZE).min(file_count.max(1))
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_parallel(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let pool = worker_pool(workers, "zarlib-export-zip", worker_priority())?;
    let spool_directory = tempfile::Builder::new()
        .prefix("zar-export-zip-entries-")
        .tempdir()?;
    let options = zip_file_options(compression_level);
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    for (batch_index, batch) in entries.chunks(workers).enumerate() {
        let first_entry = batch_index * workers;
        let spools = pool.install(|| {
            batch
                .par_iter()
                .enumerate()
                .map(|(index, entry)| {
                    if entry.is_directory {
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
                    write_zip_entry_spool(&spool, entry, options, password, progress)?;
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
            if entry.is_directory {
                writer.add_directory(&entry.archive_path, options)?;
            } else {
                let spool = spool.ok_or_else(|| io::Error::other("missing ZIP entry spool"))?;
                let mut source = zip::ZipArchive::new(File::open(&spool)?)?;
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
fn write_zip_entry_spool(
    output: &Path,
    entry: &ExportEntry,
    options: zip::write::SimpleFileOptions,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> io::Result<()> {
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    let options = password.map_or(options, |password| {
        options.with_aes_encryption(zip::AesMode::Aes256, password)
    });
    writer
        .start_file(&entry.archive_path, options)
        .map_err(io::Error::other)?;
    let mut source = File::open(&entry.source)?;
    let mut reader = ProgressReader::new(&mut source, progress);
    io::copy(&mut reader, &mut writer)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(())
}

fn write_7z(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let writer = ProgressWriter {
        inner: File::create(output)?,
        progress,
    };
    let mut archive = sevenz_rust2::ArchiveWriter::new(writer)?;
    let compression = sevenz_rust2::EncoderConfiguration::new(sevenz_rust2::EncoderMethod::LZMA2)
        .with_options(
            sevenz_rust2::encoder_options::Lzma2Options::from_level(u32::from(compression_level))
                .into(),
        );
    let methods = match password {
        Some(password) => {
            vec![
                sevenz_rust2::encoder_options::AesEncoderOptions::new(
                    sevenz_rust2::Password::from(password),
                )
                .into(),
                compression,
            ]
        }
        None => vec![compression],
    };
    archive.set_content_methods(methods);
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        let archive_entry = export_7z_entry(entry);
        if entry.is_directory {
            archive.push_archive_entry(archive_entry, Option::<File>::None)?;
        } else {
            let mut source = File::open(&entry.source)?;
            let reader = ProgressReader::new(&mut source, progress);
            archive.push_archive_entry(archive_entry, Some(reader))?;
        }
    }
    archive.finish()?;
    Ok(())
}

fn write_tar_gzip(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let encoder = flate2::write::GzEncoder::new(
        File::create(output)?,
        flate2::Compression::new(u32::from(compression_level)),
    );
    let mut archive = tar::Builder::new(encoder);
    append_tar_entries(&mut archive, entries, progress)?;
    archive.into_inner()?.finish()?;
    Ok(())
}

fn write_tar_xz(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let encoder = lzma_rust2::XzWriter::new(
        File::create(output)?,
        lzma_rust2::XzOptions::with_preset(u32::from(compression_level)),
    )?;
    let mut archive = tar::Builder::new(encoder);
    append_tar_entries(&mut archive, entries, progress)?;
    archive.into_inner()?.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn append_tar_entries<W: Write + Send>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "wasi"))]
    {
        let workers = export_worker_count(entries);
        let file_count = entries.iter().filter(|entry| !entry.is_directory).count();
        if workers > 1 && file_count > 1 {
            return append_tar_entries_parallel(archive, entries, progress, workers);
        }
    }
    append_tar_entries_sequential(archive, entries, progress)
}

#[cfg(target_os = "wasi")]
fn append_tar_entries<W: Write>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    append_tar_entries_sequential(archive, entries, progress)
}

fn append_tar_entries_sequential<W: Write>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if entry.is_directory {
            append_tar_entry(archive, entry, io::empty())?;
        } else {
            let mut source = File::open(&entry.source)?;
            let mut reader = ProgressReader::new(&mut source, progress);
            append_tar_entry(archive, entry, &mut reader)?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn append_tar_entries_parallel<W: Write + Send>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let pool = worker_pool(workers, "zarlib-export-read", worker_priority())?;
    for batch in entries.chunks(workers) {
        pool.scope(|scope| -> io::Result<()> {
            let mut readers = Vec::with_capacity(batch.len());
            for entry in batch {
                if entry.is_directory {
                    readers.push(None);
                } else {
                    let (sender, receiver) = mpsc::sync_channel(1);
                    let source = &entry.source;
                    scope.spawn(move |_| read_export_file_chunks(source, progress, sender));
                    readers.push(Some(receiver));
                }
            }
            for (entry, receiver) in batch.iter().zip(readers) {
                if progress.is_some_and(Progress::is_cancelled) {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "operation cancelled",
                    ));
                }
                if entry.is_directory {
                    append_tar_entry(archive, entry, io::empty())?;
                } else {
                    let reader = ExportChunkReader {
                        receiver: receiver
                            .ok_or_else(|| io::Error::other("missing TAR read channel"))?,
                        current: Cursor::new(Vec::new()),
                    };
                    append_tar_entry(archive, entry, reader)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn read_export_file_chunks(
    path: &Path,
    progress: Option<&dyn Progress>,
    sender: SyncSender<io::Result<Vec<u8>>>,
) {
    let result = (|| {
        let mut source = File::open(path)?;
        let mut reader = ProgressReader::new(&mut source, progress);
        loop {
            let mut chunk = vec![0; EXPORT_READ_CHUNK_SIZE];
            let length = reader.read(&mut chunk)?;
            if length == 0 {
                break;
            }
            chunk.truncate(length);
            if sender.send(Ok(chunk)).is_err() {
                return Ok(());
            }
        }
        Ok::<(), io::Error>(())
    })();
    if let Err(error) = result {
        let _ = sender.send(Err(error));
    }
}

#[cfg(not(target_os = "wasi"))]
struct ExportChunkReader {
    receiver: Receiver<io::Result<Vec<u8>>>,
    current: Cursor<Vec<u8>>,
}

#[cfg(not(target_os = "wasi"))]
impl Read for ExportChunkReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            let read = self.current.read(buffer)?;
            if read > 0 {
                return Ok(read);
            }
            match self.receiver.recv() {
                Ok(Ok(chunk)) => self.current = Cursor::new(chunk),
                Ok(Err(error)) => return Err(error),
                Err(_) => return Ok(0),
            }
        }
    }
}

fn append_tar_entry<W: Write, R: Read>(
    archive: &mut tar::Builder<W>,
    entry: &ExportEntry,
    mut reader: R,
) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_mode(export_mode(entry));
    header.set_mtime(export_mtime(entry));
    if entry.is_directory {
        header.set_entry_type(tar::EntryType::Directory);
        header.set_size(0);
        header.set_cksum();
        archive.append_data(&mut header, &entry.archive_path, io::empty())
    } else {
        header.set_size(entry.size);
        header.set_cksum();
        archive.append_data(&mut header, &entry.archive_path, &mut reader)
    }
}

#[cfg(unix)]
fn export_mode(entry: &ExportEntry) -> u32 {
    let mode = entry.mode & 0o777;
    if mode == 0 {
        if entry.is_directory { 0o755 } else { 0o644 }
    } else {
        mode
    }
}

fn export_7z_entry(entry: &ExportEntry) -> sevenz_rust2::ArchiveEntry {
    let mut archive_entry = if entry.is_directory {
        sevenz_rust2::ArchiveEntry::new_directory(&entry.archive_path)
    } else {
        sevenz_rust2::ArchiveEntry::new_file(&entry.archive_path)
    };
    if let Some(date) = entry
        .created
        .and_then(|time| sevenz_rust2::NtTime::try_from(time).ok())
    {
        archive_entry.creation_date = date;
        archive_entry.has_creation_date = true;
    }
    if let Some(date) = entry
        .modified
        .and_then(|time| sevenz_rust2::NtTime::try_from(time).ok())
    {
        archive_entry.last_modified_date = date;
        archive_entry.has_last_modified_date = true;
    }
    if let Some(date) = entry
        .accessed
        .and_then(|time| sevenz_rust2::NtTime::try_from(time).ok())
    {
        archive_entry.access_date = date;
        archive_entry.has_access_date = true;
    }
    #[cfg(unix)]
    {
        const READ_ONLY_ATTRIBUTE: u32 = 0x1;
        const DIRECTORY_ATTRIBUTE: u32 = 0x10;
        const ARCHIVE_ATTRIBUTE: u32 = 0x20;
        const UNIX_MODE_ATTRIBUTE: u32 = 0x8000;
        let mode = entry.mode;
        let mut attributes = if entry.is_directory {
            DIRECTORY_ATTRIBUTE
        } else {
            ARCHIVE_ATTRIBUTE
        };
        if mode & 0o222 == 0 {
            attributes |= READ_ONLY_ATTRIBUTE;
        }
        archive_entry.has_windows_attributes = true;
        archive_entry.windows_attributes =
            attributes | UNIX_MODE_ATTRIBUTE | ((mode & 0xFFFF) << 16);
    }
    archive_entry
}

#[cfg(not(unix))]
fn export_mode(entry: &ExportEntry) -> u32 {
    if entry.is_directory {
        0o755
    } else if entry.read_only {
        0o444
    } else {
        0o644
    }
}

fn export_mtime(entry: &ExportEntry) -> u64 {
    entry
        .modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_secs())
}

struct ProgressWriter<'a, W> {
    inner: W,
    progress: Option<&'a dyn Progress>,
}

impl<W: Write> Write for ProgressWriter<'_, W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation cancelled",
            ));
        }
        let written = self.inner.write(buffer)?;
        if written > 0
            && let Some(progress) = self.progress
        {
            progress.advance(written as u64);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for ProgressWriter<'_, W> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_formats_can_be_imported_without_changing_contents() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("empty.txt"), []).unwrap();
        fs::write(source.join("nested/hello.txt"), b"hello export").unwrap();
        fs::create_dir(source.join("empty-directory")).unwrap();
        let archive = directory.path().join("source.zar");
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        let original = super::super::extract::extract_archive_to_memory(
            archive.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();

        for extension in ["zip", "7z", "tar.gz", "tar.xz"] {
            let output = directory.path().join(format!("export.{extension}"));
            export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions::default(),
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

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn parallel_zip_writer_preserves_entry_order_and_contents() {
        let directory = tempfile::tempdir().unwrap();
        let entries = ["first", "second"].map(|name| {
            let source = directory.path().join(format!("{name}.txt"));
            fs::write(&source, format!("contents for {name}")).unwrap();
            ExportEntry {
                source,
                archive_path: format!("{name}.txt"),
                is_directory: false,
                size: 0,
                #[cfg(unix)]
                mode: 0o644,
                read_only: false,
                modified: None,
                created: None,
                accessed: None,
            }
        });
        let output = directory.path().join("parallel.zip");

        write_zip_parallel(&output, &entries, 6, None, None, 2).unwrap();

        let mut archive = zip::ZipArchive::new(File::open(output).unwrap()).unwrap();
        let names = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["first.txt".to_owned(), "second.txt".to_owned()]);
        for (index, name) in ["first", "second"].iter().enumerate() {
            let mut entry = archive.by_index(index).unwrap();
            let mut contents = String::new();
            entry.read_to_string(&mut contents).unwrap();
            assert_eq!(contents, format!("contents for {name}"));
        }
    }

    #[test]
    fn output_format_is_selected_from_compound_suffix_case_insensitively() {
        assert_eq!(
            ExportFormat::from_path(Path::new("backup.TAR.XZ")).unwrap(),
            ExportFormat::TarXz
        );
        assert!(ExportFormat::from_path(Path::new("backup.rar")).is_err());
    }

    #[test]
    fn compression_level_boundaries_work_for_every_export_format() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        fs::write(&source, b"compression levels are selectable").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();

        for extension in ["zip", "7z", "tar.gz", "tar.xz"] {
            for compression_level in [0, 9] {
                let output = directory
                    .path()
                    .join(format!("export-{compression_level}.{extension}"));
                export_archive_with_progress(
                    archive.to_str().unwrap(),
                    &output,
                    ExportOptions {
                        compression_level,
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
    fn output_password_protects_zip_and_7z_and_is_rejected_for_tar() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let second = directory.path().join("second.txt");
        let archive = directory.path().join("source.zar");
        fs::write(&source, b"password-protected output").unwrap();
        fs::write(&second, b"parallel password-protected output").unwrap();
        let sources = [source.clone(), second.clone()];
        super::super::create::create_archive(archive.to_str().unwrap(), &sources).unwrap();
        let password = "export-secret";

        for extension in ["zip", "7z"] {
            let output = directory.path().join(format!("protected.{extension}"));
            export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    compression_level: 9,
                    password: Some(password),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap();

            let extracted = directory.path().join(format!("extracted-{extension}"));
            if extension == "zip" {
                let mut zip = zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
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
            } else {
                sevenz_rust2::decompress_file_with_password(
                    &output,
                    &extracted,
                    sevenz_rust2::Password::from(password),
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
            }
        }

        for extension in ["tar.gz", "tar.xz"] {
            let output = directory.path().join(format!("unsupported.{extension}"));
            let error = export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    password: Some(password),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap_err();
            assert!(error.to_string().contains("only for ZIP and 7-Zip"));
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
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        fs::write(&output, b"keep this file").unwrap();

        let error = export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions::default(),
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
                overwrite: true,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        let imported = directory.path().join("overwritten.zar");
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
        assert_eq!(actual.values().next().unwrap(), b"new archive contents");
    }
}
