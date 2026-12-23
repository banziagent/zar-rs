//! 7-Zip archive writer implementations.

use crate::operations::common::{Progress, available_compression_workers, available_memory_bytes};
#[cfg(feature = "encryption")]
use sevenz_turbo::encoder_options::AesEncoderOptions;
use sevenz_turbo::encoder_options::{
    BrotliOptions, Bzip2Options, DeflateOptions, Lz4Options, Lzma2Options, LzmaOptions,
    PpmdOptions, ZstandardOptions,
};
use sevenz_turbo::{EncoderConfiguration, EncoderMethod};
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

#[cfg(not(target_os = "wasi"))]
use super::common::{
    ExportChunkReader, ExportReaderPool, export_worker_count, with_export_reader_pool,
};
use super::common::{
    ExportCompressionMethod, ExportEntry, ExportEntryKind, ExportFormat, SevenZipFilter,
};

#[cfg(feature = "foreign-archives")]
pub(super) const SEVEN_Z_SOLID_FOLDER_SIZE: u64 = 1024 * 1024 * 1024;
#[cfg(feature = "foreign-archives")]
pub(super) const SEVEN_Z_SOLID_FILE_SIZE: u64 = 64 * 1024 * 1024;
#[cfg(feature = "foreign-archives")]
pub(super) const SEVEN_Z_LZMA2_CHUNK_SIZE: u64 = 8 * 1024 * 1024;
#[cfg(feature = "foreign-archives")]
pub(super) const SEVEN_Z_SOLID_FOLDER_FILES: usize = 65_536;
#[cfg(feature = "foreign-archives")]
// Additional block/finder threads beyond this point increased memory without
// improving wall time on large solid folders.
pub(super) const SEVEN_Z_MAX_LZMA2_THREADS: usize = 16;
#[cfg(all(feature = "foreign-archives", target_pointer_width = "64"))]
pub(super) const SEVEN_Z_MAX_LZMA2_MEMORY: usize = 8 * 1024 * 1024 * 1024;
#[cfg(feature = "foreign-archives")]
pub(super) const SEVEN_Z_MIN_LZMA2_DICTIONARY: usize = 64 * 1024;
#[cfg(feature = "foreign-archives")]
// Independent 16 MiB chunks scaled better than larger dictionaries while
// retaining most of the compression ratio on large, mixed-content archives.
pub(super) const SEVEN_Z_MAX_LZMA2_DICTIONARY: usize = 16 * 1024 * 1024;
#[cfg(feature = "foreign-archives")]
pub(super) const SEVEN_Z_BATCH_FILES: usize = 64;
#[cfg(feature = "foreign-archives")]
pub(super) const SEVEN_Z_SOLID_GROUP_MIN_FILES: usize = 4;

#[cfg(feature = "foreign-archives")]
pub(super) fn seven_zip_thread_budget(level: u8) -> (u32, u64, u32) {
    seven_zip_thread_budget_for(
        level,
        available_compression_workers(),
        available_memory_bytes(),
    )
}

#[cfg(feature = "foreign-archives")]
pub(super) fn seven_zip_thread_budget_for(
    level: u8,
    available_workers: usize,
    available_memory: usize,
) -> (u32, u64, u32) {
    // Reserve half of available memory for the rest of the process and system.
    // At levels 5+, the binary-tree match finder runs a helper thread for each
    // block encoder. Request up to two threads per available CPU worker so that
    // the match finder and range coder can keep the logical CPUs busy, capped
    // where additional threads no longer improve wall time. The memory budget
    // below remains the hard cap against oversubscription.
    #[cfg(target_pointer_width = "64")]
    let memory_budget = (available_memory / 2).min(SEVEN_Z_MAX_LZMA2_MEMORY);
    #[cfg(not(target_pointer_width = "64"))]
    let memory_budget = available_memory / 2;
    let dictionary_bytes = seven_zip_dictionary_size(level)
        .min(SEVEN_Z_MAX_LZMA2_DICTIONARY)
        .min((memory_budget / 16).max(SEVEN_Z_MIN_LZMA2_DICTIONARY))
        .max(SEVEN_Z_MIN_LZMA2_DICTIONARY);
    let estimated_bytes_per_thread = dictionary_bytes.saturating_mul(4);
    let requested_threads = available_workers
        .saturating_mul(2)
        .clamp(1, SEVEN_Z_MAX_LZMA2_THREADS);
    let threads = requested_threads.min((memory_budget / estimated_bytes_per_thread).max(1));
    (
        u32::try_from(threads).unwrap_or(SEVEN_Z_MAX_LZMA2_THREADS as u32),
        SEVEN_Z_LZMA2_CHUNK_SIZE.max(dictionary_bytes as u64),
        u32::try_from(dictionary_bytes).unwrap_or(SEVEN_Z_MAX_LZMA2_DICTIONARY as u32),
    )
}

#[cfg(feature = "foreign-archives")]
pub(super) fn seven_zip_methods(
    method: ExportCompressionMethod,
    compression_level: u8,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    threads: u32,
) -> Result<Vec<EncoderConfiguration>, Box<dyn std::error::Error>> {
    let mut methods = Vec::with_capacity(3);
    #[cfg(not(feature = "encryption"))]
    if password.is_some() {
        return Err("encryption support is disabled for 7z export".into());
    }
    #[cfg(feature = "encryption")]
    if let Some(password) = password {
        methods.push(AesEncoderOptions::new(sevenz_turbo::Password::from(password)).into());
    }
    if let Some(filter) = filter {
        if filter == SevenZipFilter::Bcj2 && password.is_some() {
            return Err("BCJ2 filter cannot be combined with 7z password encryption".into());
        }
        if filter == SevenZipFilter::Bcj2 && method == ExportCompressionMethod::Copy {
            return Err("BCJ2 filter requires a compressing 7z method".into());
        }
        if filter != SevenZipFilter::Bcj2 {
            methods.push(filter.configuration());
        }
    }
    let compression = if method == ExportCompressionMethod::Lzma2 {
        let (_, chunk_size, dictionary_size) = seven_zip_thread_budget(compression_level);
        let mut options =
            Lzma2Options::from_level_mt(u32::from(compression_level), threads, chunk_size);
        options.set_dictionary_size(dictionary_size);
        options.into()
    } else {
        seven_zip_compression(method, compression_level)?
    };
    methods.push(compression);
    if filter == Some(SevenZipFilter::Bcj2) {
        methods.push(SevenZipFilter::Bcj2.configuration());
    }
    Ok(methods)
}

#[cfg(feature = "foreign-archives")]
pub(super) fn seven_zip_folder_threads(
    folder_bytes: u64,
    compression_level: u8,
    chunk_size: u64,
    thread_budget: u32,
) -> u32 {
    let blocks = folder_bytes.div_ceil(chunk_size.max(1)).max(1);
    let threads_per_block = if compression_level >= 5 { 2 } else { 1 };
    u32::try_from(blocks.saturating_mul(threads_per_block))
        .unwrap_or(thread_budget)
        .min(thread_budget)
        .max(1)
}

#[cfg(feature = "foreign-archives")]
pub(super) fn seven_zip_dictionary_size(level: u8) -> usize {
    match level {
        0 => 64 * 1024,
        1 => 256 * 1024,
        2 => 1024 * 1024,
        3 => 4 * 1024 * 1024,
        4 => 16 * 1024 * 1024,
        _ => 32 * 1024 * 1024,
    }
}

#[cfg(feature = "foreign-archives")]
pub(super) fn seven_zip_compression(
    method: ExportCompressionMethod,
    level: u8,
) -> Result<EncoderConfiguration, Box<dyn std::error::Error>> {
    let level = u32::from(level);
    let configuration = match method {
        ExportCompressionMethod::Lzma => LzmaOptions::from_level(level).into(),
        ExportCompressionMethod::Lzma2 => {
            let (threads, chunk_size, dictionary_size) = seven_zip_thread_budget(level as u8);
            let mut options = Lzma2Options::from_level_mt(level, threads, chunk_size);
            options.set_dictionary_size(dictionary_size);
            options.into()
        }
        ExportCompressionMethod::Ppmd => PpmdOptions::from_level(level).into(),
        ExportCompressionMethod::Bzip2 => Bzip2Options::from_level(level).into(),
        ExportCompressionMethod::Brotli => BrotliOptions::from_quality_window(level, 22).into(),
        ExportCompressionMethod::Lz4 => Lz4Options::default().into(),
        ExportCompressionMethod::Zstandard => ZstandardOptions::from_level(level).into(),
        ExportCompressionMethod::Deflate => DeflateOptions::from_level(level).into(),
        ExportCompressionMethod::Copy => EncoderMethod::COPY.into(),
        _ => return Err(format!("{} is not a 7z compression method", method.label()).into()),
    };
    Ok(configuration)
}

#[derive(Clone, Copy)]
pub(super) struct SevenZipWriteOptions<'a> {
    pub(super) compression_level: u8,
    pub(super) method: ExportCompressionMethod,
    pub(super) filter: Option<SevenZipFilter>,
    pub(super) password: Option<&'a str>,
}

pub(super) fn write_7z(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_7z_with_reader(
        output,
        entries,
        SevenZipWriteOptions {
            compression_level,
            method,
            filter,
            password,
        },
        progress,
        seven_zip_source_reader,
    )
}

pub(super) fn write_7z_with_reader(
    output: &Path,
    entries: &[ExportEntry],
    options: SevenZipWriteOptions<'_>,
    progress: Option<&dyn Progress>,
    open_reader: impl for<'a> Fn(
        &'a ExportEntry,
        Option<&'a dyn Progress>,
    ) -> io::Result<
        sevenz_turbo::SourceReader<ProgressCallbackReader<'a, SevenZipInputReader<'a>>>,
    > + Sync,
) -> Result<(), Box<dyn std::error::Error>> {
    let SevenZipWriteOptions {
        compression_level,
        method,
        filter,
        password,
    } = options;
    let writer = ProgressWriter {
        inner: File::create(output)?,
        progress,
    };
    let mut archive = sevenz_turbo::ArchiveWriter::new(writer)?;
    archive.set_content_methods(seven_zip_methods(
        method,
        compression_level,
        filter,
        password,
        seven_zip_thread_budget(compression_level).0,
    )?);
    let (lzma2_threads, lzma2_chunk_size, _) = seven_zip_thread_budget(compression_level);
    let mut index = 0;
    while index < entries.len() {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if method == ExportCompressionMethod::Lzma2
            && filter.is_none()
            && password.is_none()
            && entry_can_join_solid_folder(&entries[index])
            && (!entries[index].is_file() || entries[index].size <= SEVEN_Z_SOLID_FILE_SIZE)
        {
            let mut end = index;
            let mut folder_size = 0_u64;
            let mut file_count = 0;
            while end < entries.len()
                && entry_can_join_solid_folder(&entries[end])
                && end - index < SEVEN_Z_SOLID_FOLDER_FILES
            {
                let next_size = entries[end].size;
                if entries[end].is_file()
                    && folder_size.saturating_add(next_size) > SEVEN_Z_SOLID_FOLDER_SIZE
                {
                    break;
                }
                if entries[end].is_file() {
                    folder_size = folder_size.saturating_add(next_size);
                    file_count += 1;
                }
                end += 1;
            }
            if file_count >= SEVEN_Z_SOLID_GROUP_MIN_FILES {
                let batch = &entries[index..end];
                let archive_entries = batch.iter().map(export_7z_entry).collect();
                let readers = batch
                    .iter()
                    .map(|entry| open_reader(entry, progress))
                    .collect::<io::Result<Vec<_>>>()?;
                let batch_bytes = batch
                    .iter()
                    .filter(|entry| entry.is_file())
                    .fold(0_u64, |total, entry| total.saturating_add(entry.size));
                let batch_threads = seven_zip_folder_threads(
                    batch_bytes,
                    compression_level,
                    lzma2_chunk_size,
                    lzma2_threads,
                );
                // Match the coder to this folder's actual block count. Forcing
                // smaller folders to one thread leaves a long single-core tail.
                archive.set_content_methods(seven_zip_methods(
                    method,
                    compression_level,
                    filter,
                    password,
                    batch_threads,
                )?);
                archive.push_archive_entries_send(archive_entries, readers)?;
                archive.set_content_methods(seven_zip_methods(
                    method,
                    compression_level,
                    filter,
                    password,
                    lzma2_threads,
                )?);
                index = end;
                continue;
            }
        }

        let mut end = index + 1;
        while end < entries.len() && end - index < SEVEN_Z_BATCH_FILES {
            if method == ExportCompressionMethod::Lzma2
                && filter.is_none()
                && password.is_none()
                && entry_can_join_solid_folder(&entries[end])
                && (!entries[end].is_file() || entries[end].size <= SEVEN_Z_SOLID_FILE_SIZE)
            {
                break;
            }
            end += 1;
        }
        let batch = &entries[index..end];
        let archive_entries = batch.iter().map(export_7z_entry).collect();
        archive.push_archive_entries_non_solid(
            archive_entries,
            |batch_index, _| {
                let entry = &batch[batch_index];
                if matches!(entry.kind, ExportEntryKind::Directory) {
                    Ok(None)
                } else {
                    Ok(Some(open_reader(entry, progress)?))
                }
            },
            lzma2_threads,
        )?;
        index = end;
    }
    archive.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_7z_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let workers = export_worker_count(entries);
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    if workers <= 1 || file_count <= 1 {
        return write_7z(
            output,
            entries,
            compression_level,
            method,
            filter,
            password,
            progress,
        );
    }
    with_export_reader_pool(workers, progress, |readers| {
        write_7z_with_reader(
            output,
            entries,
            SevenZipWriteOptions {
                compression_level,
                method,
                filter,
                password,
            },
            progress,
            |entry, progress| seven_zip_source_reader_pooled(entry, progress, readers),
        )
    })
}

#[cfg(target_os = "wasi")]
pub(super) fn write_7z_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_7z(
        output,
        entries,
        compression_level,
        method,
        filter,
        password,
        progress,
    )
}

#[cfg(feature = "foreign-archives")]
pub(super) fn entry_can_join_solid_folder(entry: &ExportEntry) -> bool {
    matches!(
        entry.kind,
        ExportEntryKind::File | ExportEntryKind::Directory
    ) && (matches!(entry.kind, ExportEntryKind::Directory)
        || entry.size <= SEVEN_Z_SOLID_FILE_SIZE && entry.payload.is_none())
}

#[cfg(feature = "foreign-archives")]
pub(super) fn seven_zip_source_reader<'a>(
    entry: &'a ExportEntry,
    progress: Option<&'a dyn Progress>,
) -> io::Result<sevenz_turbo::SourceReader<ProgressCallbackReader<'a, SevenZipInputReader<'a>>>> {
    let reader = if matches!(entry.kind, ExportEntryKind::Directory) {
        SevenZipInputReader::Empty(io::empty())
    } else {
        match &entry.payload {
            Some(payload) => SevenZipInputReader::Payload(Cursor::new(payload)),
            None => SevenZipInputReader::File(File::open(&entry.source)?),
        }
    };
    Ok(sevenz_turbo::SourceReader::new(ProgressCallbackReader {
        inner: reader,
        progress,
        cancelled: false,
    }))
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn seven_zip_source_reader_pooled<'a>(
    entry: &'a ExportEntry,
    progress: Option<&'a dyn Progress>,
    readers: &ExportReaderPool<'_>,
) -> io::Result<sevenz_turbo::SourceReader<ProgressCallbackReader<'a, SevenZipInputReader<'a>>>> {
    if entry.is_file() && entry.payload.is_none() {
        let reader = readers.reader(&entry.source, entry.size)?;
        return Ok(sevenz_turbo::SourceReader::new(ProgressCallbackReader {
            inner: SevenZipInputReader::Channel(reader),
            progress: None,
            cancelled: false,
        }));
    }
    seven_zip_source_reader(entry, progress)
}

#[cfg(feature = "foreign-archives")]
pub(super) enum SevenZipInputReader<'a> {
    File(File),
    Payload(Cursor<&'a [u8]>),
    Empty(io::Empty),
    #[cfg(not(target_os = "wasi"))]
    Channel(ExportChunkReader),
}

#[cfg(feature = "foreign-archives")]
impl Read for SevenZipInputReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::File(reader) => reader.read(buffer),
            Self::Payload(reader) => reader.read(buffer),
            Self::Empty(reader) => reader.read(buffer),
            #[cfg(not(target_os = "wasi"))]
            Self::Channel(reader) => reader.read(buffer),
        }
    }
}

#[cfg(feature = "foreign-archives")]
pub(super) struct ProgressCallbackReader<'a, R = SevenZipInputReader<'a>> {
    pub(super) inner: R,
    pub(super) progress: Option<&'a dyn Progress>,
    pub(super) cancelled: bool,
}

#[cfg(feature = "foreign-archives")]
impl<R: Read> Read for ProgressCallbackReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancelled || self.progress.is_some_and(Progress::is_cancelled) {
            self.cancelled = true;
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation cancelled",
            ));
        }
        let read = self.inner.read(buffer)?;
        if read > 0
            && let Some(progress) = self.progress
        {
            progress.advance(read as u64);
        }
        Ok(read)
    }
}

pub(super) fn export_7z_entry(entry: &ExportEntry) -> sevenz_turbo::ArchiveEntry {
    let mut archive_entry = if matches!(entry.kind, ExportEntryKind::Directory) {
        sevenz_turbo::ArchiveEntry::new_directory(&entry.archive_path)
    } else {
        sevenz_turbo::ArchiveEntry::new_file(&entry.archive_path)
    };
    if let Some(date) = entry
        .created
        .and_then(|time| sevenz_turbo::NtTime::try_from(time).ok())
    {
        archive_entry.creation_date = date;
        archive_entry.has_creation_date = true;
    }
    if let Some(date) = entry
        .modified
        .and_then(|time| sevenz_turbo::NtTime::try_from(time).ok())
    {
        archive_entry.last_modified_date = date;
        archive_entry.has_last_modified_date = true;
    }
    if let Some(date) = entry
        .accessed
        .and_then(|time| sevenz_turbo::NtTime::try_from(time).ok())
    {
        archive_entry.access_date = date;
        archive_entry.has_access_date = true;
    }
    {
        pub(super) const READ_ONLY_ATTRIBUTE: u32 = 0x1;
        pub(super) const DIRECTORY_ATTRIBUTE: u32 = 0x10;
        pub(super) const ARCHIVE_ATTRIBUTE: u32 = 0x20;
        pub(super) const UNIX_MODE_ATTRIBUTE: u32 = 0x8000;
        let mode = entry.unix_mode();
        let mut attributes = entry.windows_attributes();
        if attributes & DIRECTORY_ATTRIBUTE == 0 {
            attributes |= ARCHIVE_ATTRIBUTE;
        }
        if entry
            .permissions
            .is_some_and(|permissions| permissions & 0o222 == 0)
        {
            attributes |= READ_ONLY_ATTRIBUTE;
        }
        archive_entry.has_windows_attributes = true;
        archive_entry.windows_attributes =
            attributes | UNIX_MODE_ATTRIBUTE | ((mode & 0xFFFF) << 16);
    }
    archive_entry.size = entry.output_size(ExportFormat::SevenZip);
    archive_entry
}

pub(super) struct ProgressWriter<'a, W> {
    pub(super) inner: W,
    pub(super) progress: Option<&'a dyn Progress>,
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
