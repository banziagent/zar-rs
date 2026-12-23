//! TAR archive writers and compression backends.

#[cfg(not(target_os = "wasi"))]
use super::common::{
    EXPORT_READ_QUEUE_CHUNKS, ExportChunkReader, ExportReaderPool, export_worker_count,
    read_export_file_chunks, with_export_reader_pool,
};
use super::common::{
    ExportCompressionMethod, ExportEntry, ExportEntryKind, export_mode, export_mtime,
};
use crate::DeviceKind;
use crate::operations::common::{
    Progress, ProgressReader, available_compression_workers, available_memory_bytes,
};
#[cfg(not(target_os = "wasi"))]
use crate::operations::worker_priority::{worker_pool, worker_priority};
#[cfg(not(target_os = "wasi"))]
use gzp::ZWriter;
#[cfg(not(target_os = "wasi"))]
use gzp::deflate::Gzip;
#[cfg(not(target_os = "wasi"))]
use gzp::par::compress::{ParCompress, ParCompressBuilder};
use std::fs::File;
#[cfg(not(target_os = "wasi"))]
use std::io::Cursor;
use std::io::{self, Read, Write};
use std::path::Path;

#[cfg(all(feature = "foreign-archives", not(target_os = "wasi")))]
// Smaller independent blocks improved worker utilization and reduced tail latency.
// The encoder raises this to the preset dictionary size when necessary.
pub(super) const TAR_XZ_BLOCK_SIZE: u64 = 8 * 1024 * 1024;
#[cfg(feature = "foreign-archives")]
pub(super) const TAR_XZ_MAX_WORKERS: usize = 64;
#[cfg(feature = "foreign-archives")]
pub(super) const TAR_GZIP_BLOCK_SIZE: usize = 4 * 1024 * 1024;

pub(super) fn tar_gzip_worker_count(compression_level: u8) -> usize {
    tar_gzip_worker_count_for(
        compression_level,
        available_memory_bytes(),
        available_compression_workers(),
    )
}

pub(super) fn tar_gzip_worker_count_for(
    compression_level: u8,
    available_memory: usize,
    requested_workers: usize,
) -> usize {
    if compression_level == 0 {
        return 1;
    }
    crate::operations::common::select_compression_workers(
        TAR_GZIP_BLOCK_SIZE,
        available_memory,
        requested_workers,
    )
    .min(TAR_XZ_MAX_WORKERS)
}

pub(super) fn tar_gzip_writer(file: File, compression_level: u8) -> io::Result<TarWriter> {
    let workers = tar_gzip_worker_count(compression_level);
    #[cfg(target_os = "wasi")]
    {
        let _ = workers;
        Ok(TarWriter::Gzip(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::new(u32::from(compression_level)),
        )))
    }
    #[cfg(not(target_os = "wasi"))]
    {
        if workers > 1 {
            let compressor = ParCompressBuilder::<Gzip>::new()
                .compression_level(gzp::Compression::new(u32::from(compression_level)))
                .buffer_size(gzp::BUFSIZE.saturating_mul(8))
                .map_err(io::Error::other)?
                .num_threads(workers)
                .map_err(io::Error::other)?
                .from_writer(file);
            Ok(TarWriter::GzipMt(compressor))
        } else {
            Ok(TarWriter::Gzip(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::new(u32::from(compression_level)),
            )))
        }
    }
}

pub(super) fn tar_xz_options(compression_level: u8) -> io::Result<lzma_turbo::LzmaEncProps> {
    lzma_turbo::LzmaEncProps::xz_preset(u32::from(compression_level.min(9)), false)
        .map_err(io::Error::other)
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn tar_xz_worker_count(compression_level: u8) -> usize {
    tar_xz_worker_count_for(
        compression_level,
        available_memory_bytes(),
        available_compression_workers(),
    )
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn tar_xz_worker_count_for(
    compression_level: u8,
    available_memory: usize,
    requested_workers: usize,
) -> usize {
    if compression_level == 0 {
        return 1;
    }
    crate::operations::common::select_compression_workers(
        TAR_XZ_BLOCK_SIZE as usize,
        available_memory,
        requested_workers,
    )
    .min(TAR_XZ_MAX_WORKERS)
}

#[cfg(target_os = "wasi")]
pub(super) fn tar_xz_writer(file: File, compression_level: u8) -> io::Result<TarWriter> {
    let options = tar_xz_options(compression_level)?;
    Ok(TarWriter::Xz(Box::new(lzma_turbo::XzWriter::new(
        file, &options,
    )?)))
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn tar_xz_writer(file: File, compression_level: u8) -> io::Result<TarWriter> {
    let workers = tar_xz_worker_count(compression_level);
    let options = tar_xz_options(compression_level)?;
    let mut writer = lzma_turbo::XzWriter::new(file, &options)?;
    if workers > 1 {
        writer.set_block_size(TAR_XZ_BLOCK_SIZE);
        writer.set_threads(workers);
    }
    Ok(TarWriter::Xz(Box::new(writer)))
}

pub(super) enum TarWriter {
    Gzip(flate2::write::GzEncoder<File>),
    #[cfg(not(target_os = "wasi"))]
    GzipMt(ParCompress<'static, Gzip, File>),
    Bzip2(bzip2::write::BzEncoder<File>),
    Xz(Box<lzma_turbo::XzWriter<File>>),
    Zstandard(zstd::stream::write::Encoder<'static, File>),
    Copy(File),
}

impl Write for TarWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Gzip(writer) => writer.write(bytes),
            #[cfg(not(target_os = "wasi"))]
            Self::GzipMt(writer) => writer.write(bytes),
            Self::Bzip2(writer) => writer.write(bytes),
            Self::Xz(writer) => writer.write(bytes),
            Self::Zstandard(writer) => writer.write(bytes),
            Self::Copy(writer) => writer.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Gzip(writer) => writer.flush(),
            #[cfg(not(target_os = "wasi"))]
            Self::GzipMt(writer) => writer.flush(),
            Self::Bzip2(writer) => writer.flush(),
            Self::Xz(writer) => writer.flush(),
            Self::Zstandard(writer) => writer.flush(),
            Self::Copy(writer) => writer.flush(),
        }
    }
}

impl TarWriter {
    pub(super) fn finish(self) -> Result<(), Box<dyn std::error::Error>> {
        match self {
            Self::Gzip(writer) => {
                writer.finish()?;
            }
            #[cfg(not(target_os = "wasi"))]
            Self::GzipMt(mut writer) => {
                writer.finish().map_err(io::Error::other)?;
            }
            Self::Bzip2(writer) => {
                writer.finish()?;
            }
            Self::Xz(writer) => {
                writer.finish()?;
            }
            Self::Zstandard(writer) => {
                writer.finish()?;
            }
            Self::Copy(writer) => writer.sync_all()?,
        }
        Ok(())
    }
}

struct LzmaOutput {
    inner: File,
    error: Option<io::Error>,
}

impl LzmaOutput {
    fn new(inner: File) -> Self {
        Self { inner, error: None }
    }

    fn encoder_result(&mut self, result: Result<(), lzma_turbo::Error>) -> io::Result<()> {
        result.map_err(|error| self.error.take().unwrap_or_else(|| io::Error::other(error)))
    }
}

impl lzma_turbo::SeqOutStream for LzmaOutput {
    fn write(&mut self, data: &[u8]) -> Result<(), lzma_turbo::Error> {
        if let Err(error) = self.inner.write_all(data) {
            self.error = Some(error);
            return Err(lzma_turbo::Error::Write);
        }
        Ok(())
    }

    fn supports_streamed_blocks(&self) -> bool {
        true
    }
}

fn write_lzma_stream(
    mut input: File,
    output: File,
    uncompressed_size: u64,
    compression_level: u8,
) -> io::Result<()> {
    let options = lzma_turbo::LzmaEncProps::xz_preset(u32::from(compression_level.min(9)), false)
        .map_err(io::Error::other)?;
    let mut encoder = lzma_turbo::LzmaPushEncoder::new(&options).map_err(io::Error::other)?;
    let mut output = LzmaOutput::new(output);
    output.inner.write_all(&encoder.properties())?;
    output.inner.write_all(&uncompressed_size.to_le_bytes())?;

    let mut buffer = vec![0_u8; 128 * 1024];
    loop {
        let read = match input.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if read == 0 {
            break;
        }
        let result = encoder.push(&buffer[..read], &mut output);
        output.encoder_result(result)?;
    }
    let result = encoder.finish(&mut output);
    output.encoder_result(result)?;
    output.inner.flush()?;
    if let Some(error) = output.error {
        Err(error)
    } else {
        Ok(())
    }
}

pub(super) fn write_tar_lzma(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_tar_lzma_with_append(
        output,
        entries,
        compression_level,
        progress,
        append_tar_entries,
    )
}

pub(super) fn write_tar_lzma_with_append(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
    append: impl FnOnce(
        &mut ::tar::Builder<File>,
        &[ExportEntry],
        Option<&dyn Progress>,
    ) -> Result<(), Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary_tar = tempfile::Builder::new()
        .prefix(".zar-export-tar-")
        .tempfile_in(parent)?;
    {
        let mut archive = ::tar::Builder::new(temporary_tar.reopen()?);
        append(&mut archive, entries, progress)?;
        archive.into_inner()?;
    }
    let tar_size = temporary_tar.as_file().metadata()?.len();
    write_lzma_stream(
        temporary_tar.reopen()?,
        File::create(output)?,
        tar_size,
        compression_level,
    )?;
    Ok(())
}

pub(super) fn tar_writer(
    file: File,
    method: ExportCompressionMethod,
    compression_level: u8,
) -> Result<TarWriter, Box<dyn std::error::Error>> {
    match method {
        ExportCompressionMethod::Gzip => Ok(tar_gzip_writer(file, compression_level)?),
        ExportCompressionMethod::Bzip2 => Ok(TarWriter::Bzip2(bzip2::write::BzEncoder::new(
            file,
            bzip2::Compression::new(u32::from(compression_level)),
        ))),
        ExportCompressionMethod::Xz => Ok(tar_xz_writer(file, compression_level)?),
        ExportCompressionMethod::Zstandard => Ok(TarWriter::Zstandard(
            zstd::stream::write::Encoder::new(file, i32::from(compression_level))?,
        )),
        ExportCompressionMethod::Copy => Ok(TarWriter::Copy(file)),
        _ => Err(format!("{} compression is not supported for TAR", method.label()).into()),
    }
}

pub(super) fn write_tar_with_append(
    writer: TarWriter,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
    append: impl FnOnce(
        &mut ::tar::Builder<TarWriter>,
        &[ExportEntry],
        Option<&dyn Progress>,
    ) -> Result<(), Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut archive = ::tar::Builder::new(writer);
    append(&mut archive, entries, progress)?;
    archive.into_inner()?.finish()?;
    Ok(())
}

pub(super) fn write_tar(
    output: &Path,
    entries: &[ExportEntry],
    method: ExportCompressionMethod,
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = File::create(output)?;
    if method == ExportCompressionMethod::Lzma {
        drop(file);
        return write_tar_lzma(output, entries, compression_level, progress);
    }
    let writer = tar_writer(file, method, compression_level)?;
    write_tar_with_append(writer, entries, progress, append_tar_entries)
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn write_tar_tree(
    output: &Path,
    entries: &[ExportEntry],
    method: ExportCompressionMethod,
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let workers = export_worker_count(entries);
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    if workers <= 1 || file_count <= 1 {
        return write_tar(output, entries, method, compression_level, progress);
    }
    let file = File::create(output)?;
    if method == ExportCompressionMethod::Lzma {
        drop(file);
        return with_export_reader_pool(workers, progress, |readers| {
            write_tar_lzma_with_append(
                output,
                entries,
                compression_level,
                progress,
                |archive, entries, _| append_tar_entries_from_pool(archive, entries, readers),
            )
        });
    }
    let writer = tar_writer(file, method, compression_level)?;
    with_export_reader_pool(workers, progress, |readers| {
        write_tar_with_append(writer, entries, progress, |archive, entries, _| {
            append_tar_entries_from_pool(archive, entries, readers)
        })
    })
}

#[cfg(target_os = "wasi")]
pub(super) fn write_tar_tree(
    output: &Path,
    entries: &[ExportEntry],
    method: ExportCompressionMethod,
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_tar(output, entries, method, compression_level, progress)
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn append_tar_entries_from_pool<W: Write>(
    archive: &mut ::tar::Builder<W>,
    entries: &[ExportEntry],
    readers: &ExportReaderPool<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    for batch in entries.chunks(readers.workers) {
        let mut pending = Vec::with_capacity(batch.len());
        for entry in batch {
            if readers.progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let reader = if entry.is_file() {
                Some(readers.reader(&entry.source, entry.size)?)
            } else {
                None
            };
            pending.push((entry, reader));
        }
        for (entry, reader) in pending {
            if let Some(reader) = reader {
                append_tar_entry(archive, entry, reader)?;
            } else {
                append_tar_entry(archive, entry, io::empty())?;
            }
        }
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn append_tar_entries<W: Write + Send>(
    archive: &mut ::tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "wasi"))]
    {
        let workers = export_worker_count(entries);
        let file_count = entries.iter().filter(|entry| entry.is_file()).count();
        if workers > 1 && file_count > 1 {
            return append_tar_entries_parallel(archive, entries, progress, workers);
        }
    }
    append_tar_entries_sequential(archive, entries, progress)
}

#[cfg(target_os = "wasi")]
pub(super) fn append_tar_entries<W: Write>(
    archive: &mut ::tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    append_tar_entries_sequential(archive, entries, progress)
}

pub(super) fn append_tar_entries_sequential<W: Write>(
    archive: &mut ::tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if entry.is_file() {
            let mut source = File::open(&entry.source)?;
            let mut reader = ProgressReader::new(&mut source, progress);
            append_tar_entry(archive, entry, &mut reader)?;
        } else {
            append_tar_entry(archive, entry, io::empty())?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn append_tar_entries_parallel<W: Write + Send>(
    archive: &mut ::tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let pool = worker_pool(workers, "zarlib-export-read", worker_priority())?;
    for batch in entries.chunks(workers) {
        pool.scope(|scope| -> io::Result<()> {
            let mut readers = Vec::with_capacity(batch.len());
            for entry in batch {
                if !entry.is_file() {
                    readers.push(None);
                } else {
                    let (sender, receiver) = crossbeam_channel::bounded(EXPORT_READ_QUEUE_CHUNKS);
                    let source = &entry.source;
                    scope.spawn(move |_| {
                        read_export_file_chunks(source, entry.size, progress, sender)
                    });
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
                if !entry.is_file() {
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

pub(super) fn append_tar_entry<W: Write, R: Read>(
    archive: &mut ::tar::Builder<W>,
    entry: &ExportEntry,
    mut reader: R,
) -> io::Result<()> {
    let mut header = ::tar::Header::new_gnu();
    header.set_mode(export_mode(entry));
    header.set_mtime(export_mtime(entry));
    match &entry.kind {
        ExportEntryKind::Directory => {
            header.set_entry_type(::tar::EntryType::Directory);
            header.set_size(0);
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::Symlink(target) => {
            header.set_entry_type(::tar::EntryType::Symlink);
            header.set_size(0);
            archive.append_link(&mut header, &entry.archive_path, target)
        }
        ExportEntryKind::WindowsReparsePoint {
            tag,
            data,
            is_directory,
        } => {
            header.set_entry_type(if *is_directory {
                ::tar::EntryType::Directory
            } else {
                ::tar::EntryType::file()
            });
            header.set_size(0);
            let tag = tag.to_string();
            let data = data
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            archive.append_pax_extensions([
                ("ZAR.reparse_tag", tag.as_bytes()),
                ("ZAR.reparse_data", data.as_bytes()),
            ])?;
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::NamedPipe => {
            header.set_entry_type(::tar::EntryType::fifo());
            header.set_size(0);
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::UnixSocket => {
            header.set_entry_type(::tar::EntryType::file());
            header.set_size(0);
            archive.append_pax_extensions([("SCHILY.filetype", b"socket".as_slice())])?;
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::Device { kind, major, minor } => {
            header.set_entry_type(match kind {
                DeviceKind::Character => ::tar::EntryType::character_special(),
                DeviceKind::Block => ::tar::EntryType::block_special(),
            });
            header.set_size(0);
            header.set_device_major(*major)?;
            header.set_device_minor(*minor)?;
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::File => {
            header.set_size(entry.size);
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, &mut reader)
        }
    }
}
